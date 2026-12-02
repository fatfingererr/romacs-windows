//! The worker threads: each takes jobs off the shared queue and keeps its
//! own `MuPDF` handle per open document, opened when it first needs one.

use std::collections::HashMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};

use mupdf::Document;

use crate::queue::{Lane, Queue};
use crate::registry::{Registry, lock};
use crate::{DocId, Error, mupdf_doc};

/// What a job does, given the handles of the worker that runs it.
pub(crate) type Work = Box<dyn FnOnce(&mut Handles) + Send>;

pub(crate) struct Job {
    pub(crate) cancelled: Arc<AtomicBool>,
    pub(crate) work: Work,
}

#[derive(Default)]
pub(crate) struct State {
    pub(crate) queue: Queue<Job>,
    pub(crate) stopping: bool,
}

/// What the engine and its workers share.
#[derive(Default)]
pub(crate) struct Shared {
    pub(crate) state: Mutex<State>,
    pub(crate) wake: Condvar,
    pub(crate) registry: Arc<Registry>,
}

impl Shared {
    pub(crate) fn push(&self, lane: Lane, doc: Option<DocId>, job: Job) {
        lock(&self.state).queue.push(lane, doc, job);
        self.wake.notify_one();
    }

    /// Drops `doc`'s pending jobs, and wakes idle workers to drop its handles.
    pub(crate) fn drop_doc(&self, doc: DocId) {
        let dropped = lock(&self.state).queue.remove_doc(doc);
        drop(dropped);
        self.wake.notify_all();
    }

    pub(crate) fn stop(&self) {
        lock(&self.state).stopping = true;
        self.wake.notify_all();
    }
}

/// One worker's open documents.
pub(crate) struct Handles {
    registry: Arc<Registry>,
    docs: HashMap<DocId, Document>,
}

impl Handles {
    pub(crate) fn registry(&self) -> &Registry {
        &self.registry
    }

    /// This worker's handle on `id`, opened now if it has none.
    pub(crate) fn document(&mut self, id: DocId) -> Result<&Document, Error> {
        if !self.docs.contains_key(&id) {
            let source = self.registry.entry(id)?.source.clone();
            self.docs.insert(id, mupdf_doc::open(&source)?);
        }
        self.docs.get(&id).ok_or(Error::NotOpen(id))
    }

    pub(crate) fn adopt(&mut self, id: DocId, doc: Document) {
        self.docs.insert(id, doc);
    }

    /// Runs `f`, turning a panic into an error and dropping `id`'s handle,
    /// which the panic may have left half-changed.
    pub(crate) fn guarded<T>(
        &mut self,
        id: DocId,
        f: impl FnOnce(&mut Handles) -> Result<T, Error>,
    ) -> Result<T, Error> {
        catch_unwind(AssertUnwindSafe(|| f(self))).unwrap_or_else(|panic| {
            self.docs.remove(&id);
            Err(Error::Panicked(panic_message(panic.as_ref())))
        })
    }

    fn prune(&mut self) {
        let registry = &self.registry;
        self.docs.retain(|id, _| registry.is_open(*id));
    }
}

fn panic_message(panic: &(dyn std::any::Any + Send)) -> String {
    panic
        .downcast_ref::<&str>()
        .map(|message| (*message).to_owned())
        .or_else(|| panic.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "a panic with no message".to_owned())
}

/// A worker's life: run jobs until the engine stops.
pub(crate) fn run(shared: &Shared) {
    let mut handles = Handles {
        registry: Arc::clone(&shared.registry),
        docs: HashMap::new(),
    };
    while let Some(job) = next_job(shared, &mut handles) {
        if !job.cancelled.load(Ordering::Acquire) {
            // A panicking callback must not take the worker with it.
            let _ = catch_unwind(AssertUnwindSafe(|| (job.work)(&mut handles)));
        }
    }
}

/// The next job, waiting for one; when idle, first drops closed documents.
fn next_job(shared: &Shared, handles: &mut Handles) -> Option<Job> {
    let mut state = lock(&shared.state);
    loop {
        if state.stopping {
            return None;
        }
        if let Some(job) = state.queue.pop() {
            return Some(job);
        }
        handles.prune();
        state = shared
            .wake
            .wait(state)
            .unwrap_or_else(std::sync::PoisonError::into_inner);
    }
}
