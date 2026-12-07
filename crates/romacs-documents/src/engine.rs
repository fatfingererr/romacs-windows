//! The engine: the public face of the pool. Each call becomes a job on the
//! shared queue; queries wait for their answer, renders call back.

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::sync_channel;
use std::sync::{Arc, Once, OnceLock};

use mupdf::Page;

use crate::queue::Lane;
use crate::registry::{Entry, Source};
use crate::select::select;
use crate::worker::{self, Handles, Job, Shared};
use crate::{
    DocId, DocInfo, Error, Heading, Link, Pixels, Rect, RenderJob, Selection, Word, mupdf_doc,
    render,
};

/// The document engine: a cheap handle on one pool of worker threads.
#[derive(Clone)]
pub struct Engine(Arc<Pool>);

struct Pool {
    shared: Arc<Shared>,
    workers: usize,
    started: Once,
}

impl Drop for Pool {
    fn drop(&mut self) {
        self.shared.stop();
    }
}

/// A queued render, which [`JobHandle::cancel`] withdraws.
#[derive(Clone, Debug)]
pub struct JobHandle(Arc<AtomicBool>);

impl JobHandle {
    /// Withdraws the job: one not yet started never runs, and a cancelled
    /// job never calls back.
    pub fn cancel(&self) {
        self.0.store(true, Ordering::Release);
    }
}

/// The pool size for `cores` available threads: half of them, at least 2.
fn pool_size(cores: usize) -> usize {
    (cores / 2).max(2)
}

impl Default for Engine {
    fn default() -> Self {
        let cores = std::thread::available_parallelism().map_or(4, usize::from);
        Self::with_workers(pool_size(cores))
    }
}

#[expect(
    clippy::missing_errors_doc,
    reason = "every error is an `Error`, whose variants say when each happens"
)]
impl Engine {
    /// The process's engine; its workers start with its first job.
    pub fn global() -> &'static Engine {
        static GLOBAL: OnceLock<Engine> = OnceLock::new();
        GLOBAL.get_or_init(Engine::default)
    }

    /// An engine of its own with `workers` threads (at least one), started
    /// with its first job and stopped when its last clone drops.
    #[must_use]
    pub fn with_workers(workers: usize) -> Engine {
        Engine(Arc::new(Pool {
            shared: Arc::default(),
            workers: workers.max(1),
            started: Once::new(),
        }))
    }

    fn submit(&self, lane: Lane, doc: Option<DocId>, job: Job) {
        let pool = &self.0;
        pool.started.call_once(|| spawn_workers(&pool.shared, pool.workers));
        pool.shared.push(lane, doc, job);
    }

    /// Runs `f` on a worker, ahead of Ahead and Background renders, and
    /// waits for its answer.
    fn query<T: Send + 'static>(
        &self,
        doc: DocId,
        f: impl FnOnce(&mut Handles) -> Result<T, Error> + Send + 'static,
    ) -> Result<T, Error> {
        let (sender, receiver) = sync_channel(1);
        let work = Box::new(move |handles: &mut Handles| {
            let _ = sender.send(f(handles));
        });
        let job = Job {
            cancelled: Arc::default(),
            work,
        };
        self.submit(Lane::Query, Some(doc), job);
        receiver.recv().unwrap_or(Err(Error::Dropped))
    }

    /// Runs `f` on `id`'s `MuPDF` document on a worker.
    fn doc_query<T: Send + 'static>(
        &self,
        id: DocId,
        f: impl FnOnce(&mupdf::Document) -> Result<T, Error> + Send + 'static,
    ) -> Result<T, Error> {
        self.0.shared.registry.entry(id)?;
        self.query(id, move |handles| {
            handles.guarded(id, |handles| f(handles.document(id)?))
        })
    }

    /// Runs `f` on page `page` of `id` on a worker.
    fn page_query<T: Send + 'static>(
        &self,
        id: DocId,
        page: u32,
        f: impl FnOnce(&Page) -> Result<T, Error> + Send + 'static,
    ) -> Result<T, Error> {
        self.doc_query(id, move |doc| f(&mupdf_doc::load_page(doc, page)?))
    }

    fn entry(&self, id: DocId) -> Result<Arc<Entry>, Error> {
        self.0.shared.registry.entry(id)
    }

    /// Opens the document at `path` on the calling thread, so an open never
    /// waits behind other documents' jobs; workers open their own handles
    /// when they first need one. The same path, file revision and password
    /// give the same id while it stays open.
    pub fn open(&self, path: &Path, password: Option<&str>) -> Result<DocInfo, Error> {
        let path = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
        let revision = std::fs::metadata(&path).ok().and_then(|m| Some((m.len(), m.modified().ok()?)));
        let source = Source {
            path,
            revision,
            password: password.map(str::to_owned),
        };
        if let Some(info) = self.0.shared.registry.find(&source) {
            return Ok(info);
        }
        let summary = catch_panic(|| mupdf_doc::summary(&mupdf_doc::open(&source)?))?;
        Ok(self.0.shared.registry.register(source, summary).0)
    }

    /// Forgets `id` everywhere: its pending jobs never run, and each worker
    /// drops its handle when next idle.
    pub fn close(&self, id: DocId) {
        self.0.shared.registry.forget(id);
        self.0.shared.drop_doc(id);
    }

    /// Every page's (width, height) in points, computed once.
    pub fn page_sizes(&self, id: DocId) -> Result<Arc<Vec<(f32, f32)>>, Error> {
        let entry = self.entry(id)?;
        if let Some(sizes) = entry.sizes.get() {
            return Ok(Arc::clone(sizes));
        }
        let sizes = Arc::new(self.doc_query(id, mupdf_doc::page_sizes)?);
        Ok(Arc::clone(entry.sizes.get_or_init(|| sizes)))
    }

    /// Page `page`'s label, as the document numbers it, if it defines labels.
    pub fn label(&self, id: DocId, page: u32) -> Result<Option<String>, Error> {
        let labels = self.cached_labels(id)?;
        let pages = u32::try_from(labels.len()).unwrap_or(u32::MAX);
        let index = mupdf_doc::page_index(page, pages)?;
        Ok(labels[usize::try_from(index).unwrap_or(0)].clone())
    }

    /// Every page's label, all `None` when the document defines none.
    pub fn labels(&self, id: DocId) -> Result<Vec<Option<String>>, Error> {
        Ok(self.cached_labels(id)?.as_ref().clone())
    }

    fn cached_labels(&self, id: DocId) -> Result<Arc<Vec<Option<String>>>, Error> {
        let entry = self.entry(id)?;
        if let Some(labels) = entry.labels.get() {
            return Ok(Arc::clone(labels));
        }
        let labels = Arc::new(self.doc_query(id, mupdf_doc::labels)?);
        Ok(Arc::clone(entry.labels.get_or_init(|| labels)))
    }

    /// The page's text in reading order.
    pub fn text(&self, id: DocId, page: u32) -> Result<String, Error> {
        self.page_query(id, page, mupdf_doc::text)
    }

    /// The page's words in reading order, with their boxes.
    pub fn words(&self, id: DocId, page: u32) -> Result<Vec<Word>, Error> {
        self.page_query(id, page, mupdf_doc::words)
    }

    /// The page's links that lead somewhere.
    pub fn links(&self, id: DocId, page: u32) -> Result<Vec<Link>, Error> {
        self.page_query(id, page, mupdf_doc::links)
    }

    /// The outline, flattened depth-first, levels from 1.
    pub fn outline(&self, id: DocId) -> Result<Vec<Heading>, Error> {
        self.doc_query(id, mupdf_doc::outline)
    }

    /// Each hit of `needle` on the page, ignoring case: its boxes, one per
    /// line it covers.
    pub fn search(&self, id: DocId, page: u32, needle: &str) -> Result<Vec<Vec<Rect>>, Error> {
        let needle = needle.to_owned();
        self.page_query(id, page, move |page| mupdf_doc::search(page, &needle))
    }

    /// The text between two points in reading order, one box per line.
    pub fn select(
        &self,
        id: DocId,
        page: u32,
        from: (f32, f32),
        to: (f32, f32),
    ) -> Result<Selection, Error> {
        let glyphs = self.page_query(id, page, mupdf_doc::glyphs)?;
        Ok(select(&glyphs, from, to))
    }

    /// Queues a render; `done` runs on the worker thread with the pixels,
    /// unless the job is cancelled or its document closes first.
    #[expect(
        clippy::must_use_candidate,
        reason = "a caller may queue a render it never cancels"
    )]
    pub fn render(
        &self,
        job: RenderJob,
        done: Box<dyn FnOnce(Result<Pixels, Error>) + Send>,
    ) -> JobHandle {
        self.render_with_limit(job, None, done)
    }

    /// Queues a render at the requested width, scaled down to fit both
    /// dimensions within `max_edge` pixels when a limit is supplied.
    #[expect(clippy::must_use_candidate, reason = "a caller may queue a render it never cancels")]
    pub fn render_with_limit(
        &self,
        job: RenderJob,
        max_edge: Option<u32>,
        done: Box<dyn FnOnce(Result<Pixels, Error>) + Send>,
    ) -> JobHandle {
        let cancelled = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&cancelled);
        let work = Box::new(move |handles: &mut Handles| {
            let result = handles.guarded(job.doc, |handles| render_page(handles, job, max_edge));
            if !flag.load(Ordering::Acquire) {
                done(result);
            }
        });
        let queued = Job {
            cancelled: Arc::clone(&cancelled),
            work,
        };
        self.submit(job.priority.into(), Some(job.doc), queued);
        JobHandle(cancelled)
    }
}

fn render_page(handles: &mut Handles, job: RenderJob, max_edge: Option<u32>) -> Result<Pixels, Error> {
    let doc = handles.document(job.doc)?;
    let page = mupdf_doc::load_page(doc, job.page)?;
    render::render(&page, job.rect, job.width, max_edge, job.invert)
}

fn catch_panic<T>(f: impl FnOnce() -> Result<T, Error>) -> Result<T, Error> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(f))
        .unwrap_or_else(|_| Err(Error::Panicked("opening the document".to_owned())))
}

fn spawn_workers(shared: &Arc<Shared>, workers: usize) {
    for index in 0..workers {
        let shared = Arc::clone(shared);
        let spawned = std::thread::Builder::new()
            .name(format!("romacs-documents-{index}"))
            .spawn(move || worker::run(&shared));
        if let Err(error) = spawned {
            eprintln!("romacs-documents: could not start worker {index}: {error}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_pool_takes_half_the_cores_at_least_two() {
        assert_eq!(pool_size(1), 2);
        assert_eq!(pool_size(6), 3);
        assert_eq!(pool_size(32), 16);
    }
}
