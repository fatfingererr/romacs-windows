//! The session's side of its web pages: the `BrowserHost` the VM talks to.
//!
//! One helper process (`romacs-browser`) hosts every page. The first `open`
//! (and the first after the helper died) asks the service thread to start
//! one (`browser_start.rs`) and returns at once: requests wait in order in
//! the link (`browser_link.rs`) until the helper is ready, then go out,
//! and a start that fails ends every waiting page with a `start-failed`
//! event. A reader thread applies the helper's pushes to the mirror
//! (`browser_mirror.rs`), wakes a waiting call's descriptor, and wakes the
//! session's wait when page events queue, setting the flag the idle round
//! reads (`romacs_vm::BrowserHost::pending_flag`). When the helper ends,
//! every page is dead and every waiting call fails.
//!
//! The service thread spawns every helper, and ends every one the session
//! lets go of: the evaluator's thread never waits on a helper. It lives as
//! long as the service, which the helper's parent-death signal needs: it
//! follows the thread that spawned it, not the process.
//!
//! A page's decision (a helper runs, starts, or must), its entry in the
//! mirror and its first request are one step under the link's lock, then
//! the mirror's: a helper's reader that ends meanwhile sees a generation
//! that is no longer its own, and leaves the page alone.

use std::cell::RefCell;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use romacs_browser_proto::{self as proto, Request, Viewport};
use romacs_record::{Decoder, channel};
use romacs_vm::{BrowserEvent, BrowserGo, BrowserHost, BrowserOpen, BrowserPageState, BrowserStatus, BrowserTicket};

use crate::browser_link::{self, Link, Owned, Retired, lock, wire};
pub use crate::browser_link::Shutdown;
use crate::browser_mirror::Mirror;
use crate::browser_start::{self, Helper, Start};

/// What the reader thread and the session share.
struct Shared {
    mirror: Mutex<Mirror>,
    pending: Arc<AtomicBool>,
    wake: Arc<dyn Fn() + Send + Sync>,
}

impl Shared {
    fn mirror(&self) -> MutexGuard<'_, Mirror> { self.mirror.lock().unwrap_or_else(std::sync::PoisonError::into_inner) }

    /// Publish whether events wait, and wake the session's wait if they do.
    fn publish(&self, mirror: &Mirror) {
        let pending = mirror.pending();
        self.pending.store(pending, Ordering::Release);
        if pending { (self.wake)(); }
    }
}

/// A descriptor its waiter blocks on, and the mirror's copy that wakes it.
fn eventfd() -> Result<(std::os::fd::OwnedFd, std::os::fd::OwnedFd), String> {
    use rustix::event::EventfdFlags;
    let ours = rustix::event::eventfd(0, EventfdFlags::CLOEXEC | EventfdFlags::NONBLOCK).map_err(|e| e.to_string())?;
    let theirs = ours.try_clone().map_err(|e| e.to_string())?;
    Ok((ours, theirs))
}

/// The service thread's work, done in order.
enum Job {
    /// End a helper the session let go of.
    End(Retired),
    /// Start a helper for the open that asked, serving the mirror's
    /// GENERATION.
    Start { open: BrowserOpen, generation: u64 },
}

/// The session's pages, behind one helper.
pub struct Service {
    shared: Arc<Shared>,
    owned: Arc<Mutex<Owned>>,
    /// The service thread's queue, once it runs.
    jobs: Option<Sender<Job>>,
    next_page: u64,
    next_request: u64,
}

impl Service {
    /// A service with no helper yet, which wakes the session's wait with WAKE.
    #[must_use]
    pub fn new(wake: Arc<dyn Fn() + Send + Sync>) -> Self {
        let shared = Arc::new(Shared { mirror: Mutex::default(), pending: Arc::default(), wake });
        Self { shared, owned: Arc::default(), jobs: None, next_page: 0, next_request: 0 }
    }

    /// The handle that ends the helper where the session exits without
    /// dropping the service.
    #[must_use]
    pub fn shutdown_handle(&self) -> Shutdown { Shutdown(self.owned.clone()) }

    fn owned(&self) -> MutexGuard<'_, Owned> { lock(&self.owned) }

    /// Queue JOB for the service thread, starting the thread the first time.
    fn post(&mut self, job: Job) -> Result<(), String> {
        if self.jobs.is_none() {
            let (jobs, queue) = std::sync::mpsc::channel();
            let (shared, owned) = (self.shared.clone(), self.owned.clone());
            std::thread::Builder::new().name("browser-service".into()).spawn(move || serve(&queue, &shared, &owned))
                .map_err(|e| format!("No browser service thread: {e}"))?;
            self.jobs = Some(jobs);
        }
        let jobs = self.jobs.as_ref().ok_or("No browser service thread")?;
        jobs.send(job).map_err(|_| "The browser service thread ended".to_owned())
    }

    /// Hand RETIRED to the service thread to end, if there is anything.
    fn retire(&mut self, retired: Retired) {
        if !retired.is_empty() { let _ = self.post(Job::End(retired)); }
    }

    /// Send REQUEST to the helper, or queue it behind its start.
    fn send(&self, request: &Request) -> Result<(), String> {
        let wire = wire(request)?;
        let mut owned = self.owned();
        owned.enqueue(wire).map_err(|()| self.shared.mirror().gone.clone().unwrap_or_else(|| "The browser is not running".to_owned()))
    }

    /// Send the request MAKE gives for PAGE's load serial, a new one when it
    /// starts a load (LOADS). The serial is taken only once the request has
    /// passed the size check: one refused must leave the page settled, or
    /// a wait on it would never end. A serial's width is fixed, so the
    /// request with the current one is the size of the one sent.
    fn send_load(&self, page: u64, loads: bool, make: impl Fn(u32) -> Request) -> Result<(), String> {
        let current = self.shared.mirror().load_serial(page, false)?;
        wire(&make(current))?;
        let load = self.shared.mirror().load_serial(page, loads)?;
        self.send(&make(load))
    }

    /// PAGE, if it is one of this session's.
    fn page(&self, page: u64) -> Result<u64, String> { self.shared.mirror().state(page).map(|_| page) }

    /// Enter page PAGE for OPEN and queue its WIRE, as one step: on the
    /// running or starting helper, else on a new start, whose generation
    /// comes back with the helper it lets go of.
    fn enter(&self, page: u64, open: &BrowserOpen, wire: Vec<u8>) -> (Retired, Option<u64>) {
        let mut owned = self.owned();
        let mut mirror = self.shared.mirror();
        let serving = match owned.link { Link::Starting(_) => true, Link::Running(_) => mirror.gone.is_none(), Link::Idle => false };
        let (retired, generation) = if serving { (Retired::default(), None) } else {
            let retired = owned.let_go();
            (owned.link, owned.error) = (Link::Starting(Vec::new()), None);
            mirror.gone = None;
            mirror.generation += 1;
            (retired, Some(mirror.generation))
        };
        mirror.open(page, &open.url);
        let _ = owned.enqueue(wire);
        (retired, generation)
    }
}

impl Drop for Service {
    fn drop(&mut self) { self.shutdown_handle().run(); }
}

/// The service thread: end and start helpers as the jobs say, until the
/// service is dropped.
fn serve(jobs: &Receiver<Job>, shared: &Arc<Shared>, owned: &Arc<Mutex<Owned>>) {
    for job in jobs {
        match job {
            Job::End(retired) => browser_link::end(retired, owned),
            Job::Start { open, generation } => {
                let made = RefCell::new(Vec::new());
                let started = start(&open, shared, owned, generation, &made);
                settle(shared, owned, generation, started, &made.into_inner());
            }
        }
    }
}

/// A ready helper for OPEN, from the first runtime that gives one, unless
/// the session gives up on start GENERATION first. Each temporary profile
/// it makes is noted in MADE.
fn start(open: &BrowserOpen, shared: &Shared, owned: &Arc<Mutex<Owned>>, generation: u64, made: &RefCell<Vec<PathBuf>>) -> Result<Helper, String> {
    let helper = open.helper.clone().unwrap_or_else(default_helper);
    let temporary = || {
        let dir = temporary_profile()?;
        lock(owned).temporary.push(dir.clone());
        made.borrow_mut().push(dir.clone());
        Ok(dir)
    };
    let profile = match &open.profile {
        Some(dir) => { std::fs::create_dir_all(dir).map_err(|e| format!("The browser profile {}: {e}", dir.display()))?; dir.clone() }
        None => temporary().map_err(|e| format!("No temporary browser profile: {e}"))?,
    };
    let waiting = |child: Option<&romacs_keeper::spawn::Child>| {
        lock(owned).waiting = child.and_then(|child| Some((child.pid, child.pidfd.try_clone().ok()?)));
    };
    let wanted = || matches!(lock(owned).link, Link::Starting(_)) && shared.mirror().generation == generation;
    browser_start::start(&Start { cef_path: &open.cef_path, helper: &helper, profile: &profile, stage_root: &stage_root(),
                                  temporary: &temporary, waiting: &waiting, wanted: &wanted })
}

/// Settle the start of GENERATION: a ready helper takes the queued
/// requests, in order, and a reader; a failure ends the waiting pages. A
/// start the session no longer waits on (shut down, or started again) is
/// ended. The temporary profiles MADE that no running helper uses go: each
/// helper that used one has exited.
fn settle(shared: &Arc<Shared>, owned: &Arc<Mutex<Owned>>, generation: u64, started: Result<Helper, String>, made: &[PathBuf]) {
    let kept = started.as_ref().ok().map(|helper| helper.profile.clone());
    let (running, failure) = match started.map(|helper| connect(shared, owned, generation, helper, made)) {
        Ok(Ok(running)) => (running, None),
        Ok(Err(error)) | Err(error) => (false, Some(error)),
    };
    if let Some(error) = failure { fail_start(shared, owned, generation, &error); }
    for dir in made.iter().filter(|dir| !running || Some(*dir) != kept.as_ref()) { browser_link::remove_profile(owned, dir); }
}

/// The start of GENERATION failed with ERROR, if the session still waits
/// on it: the link is idle with the error, and every waiting page ends
/// with a `start-failed` event.
fn fail_start(shared: &Shared, owned: &Mutex<Owned>, generation: u64, error: &str) {
    let mut link = lock(owned);
    let mut mirror = shared.mirror();
    if mirror.generation == generation && matches!(link.link, Link::Starting(_)) {
        (link.link, link.error) = (Link::Idle, Some(error.to_owned()));
        mirror.fail_start(error);
        shared.publish(&mirror);
    }
}

/// HELPER, ready, as the running helper of GENERATION, if the session
/// still waits on it (true); else it is ended here (false).
fn connect(shared: &Arc<Shared>, owned: &Arc<Mutex<Owned>>, generation: u64, mut helper: Helper, made: &[PathBuf]) -> Result<bool, String> {
    let mut link = lock(owned);
    if shared.mirror().generation != generation || !matches!(link.link, Link::Starting(_)) {
        drop(link);
        browser_start::end(&helper.child, Duration::from_secs(1));
        return Ok(false);
    }
    let decoder = std::mem::take(&mut helper.decoder);
    let reader = helper.stream.try_clone().map_err(|e| e.to_string());
    let Link::Starting(queued) = std::mem::take(&mut link.link) else { return Ok(false) };
    let temporary = made.contains(&helper.profile);
    // The reader runs before the queue goes out: the helper answers as it
    // reads, and blocks once nobody reads it.
    let connected = match reader.and_then(|reader| listen(reader, decoder, shared.clone(), generation)) {
        Ok(()) => browser_link::connect(helper, queued, temporary),
        Err(error) => Err((helper, error)),
    };
    match connected {
        Ok(connection) => { link.link = Link::Running(connection); Ok(true) }
        Err((helper, error)) => {
            link.link = Link::Starting(Vec::new());
            drop(link);
            browser_start::end(&helper.child, Duration::from_secs(1));
            Err(error)
        }
    }
}

/// `romacs-browser` beside the running executable.
fn default_helper() -> PathBuf {
    std::env::current_exe().ok().and_then(|exe| exe.parent().map(Path::to_path_buf)).unwrap_or_default().join(proto::stage::HELPER)
}

/// The session's browser files that live as long as it: under the user's
/// runtime directory, else the temporary one.
fn runtime_root() -> PathBuf {
    std::env::var_os("XDG_RUNTIME_DIR").map_or_else(std::env::temp_dir, PathBuf::from).join("romacs/browser")
}

/// Where staged runtimes go.
fn stage_root() -> PathBuf { runtime_root().join("stage") }

/// A fresh, private profile directory, removed at shutdown: made here,
/// never one that was already there.
fn temporary_profile() -> std::io::Result<PathBuf> {
    use std::os::unix::fs::DirBuilderExt;
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let parent = runtime_root().join("profiles");
    std::fs::DirBuilder::new().mode(0o700).recursive(true).create(&parent)?;
    loop {
        let name = format!("romacs-browser-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed));
        let dir = parent.join(name);
        match std::fs::DirBuilder::new().mode(0o700).create(&dir) {
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
            made => return made.map(|()| dir),
        }
    }
}

/// Apply the helper's pushes on STREAM (DECODER holding what came after
/// its `Ready`) until it ends; then every page is dead. GENERATION is the
/// helper's: once another has started, this one's ending changes nothing.
fn listen(stream: UnixStream, mut decoder: Decoder, shared: Arc<Shared>, generation: u64) -> Result<(), String> {
    std::thread::Builder::new().name("browser-mirror".into()).spawn(move || {
        let mut buffer = vec![0_u8; 1 << 16];
        'read: loop {
            while let Ok(popped) = decoder.pop() {
                let Some(record) = popped else { break };
                let Ok(Some(push)) = proto::Push::decode(record.kind, &record.payload) else { continue };
                let mut mirror = shared.mirror();
                if mirror.generation != generation { break 'read; }
                mirror.apply(push);
                shared.publish(&mirror);
            }
            match channel::receive(&stream, &mut buffer, &mut Vec::new()) {
                Ok(count @ 1..) => decoder.push(&buffer[..count]),
                _ => break 'read,
            }
        }
        let mut mirror = shared.mirror();
        if mirror.generation == generation {
            mirror.die();
            shared.publish(&mirror);
        }
    }).map(drop).map_err(|e| e.to_string())
}

fn viewport(width: u32, height: u32, scale: f32) -> Viewport { Viewport { width, height, scale } }

impl BrowserHost for Service {
    fn open(&mut self, open: &BrowserOpen) -> Result<u64, String> {
        let page = self.next_page + 1;
        let request = Request::Open { page, url: open.url.clone(), viewport: viewport(open.width, open.height, open.scale),
                                      hidden: open.hidden, load: crate::browser_mirror::FIRST_LOAD };
        let wire = wire(&request)?;
        self.next_page = page;
        let (retired, generation) = self.enter(page, open, wire);
        self.retire(retired);
        if let Some(generation) = generation && let Err(error) = self.post(Job::Start { open: open.clone(), generation }) {
            fail_start(&self.shared, &self.owned, generation, &error);
        }
        Ok(page)
    }

    fn navigate(&mut self, page: u64, url: &str) -> Result<(), String> {
        self.send_load(page, true, |load| Request::Navigate { page, url: url.to_owned(), load })
    }

    fn go(&mut self, page: u64, go: BrowserGo) -> Result<(), String> {
        let go = match go { BrowserGo::Back => proto::Go::Back, BrowserGo::Forward => proto::Go::Forward,
                            BrowserGo::Reload => proto::Go::Reload, BrowserGo::Stop => proto::Go::Stop };
        let state = self.shared.mirror().state(page)?;
        // A move the history allows starts a load; a stop starts none.
        let loads = match go { proto::Go::Back => state.can_go_back, proto::Go::Forward => state.can_go_forward, proto::Go::Reload => true, proto::Go::Stop => false };
        self.send_load(page, loads, |load| Request::Go { page, go, load })
    }

    fn resize(&mut self, page: u64, width: u32, height: u32, scale: f32) -> Result<(), String> {
        self.send(&Request::Resize { page: self.page(page)?, viewport: viewport(width, height, scale) })
    }

    fn set_hidden(&mut self, page: u64, hidden: bool) -> Result<(), String> { self.send(&Request::Hidden { page: self.page(page)?, hidden }) }

    fn focus(&mut self, page: u64, focused: bool) -> Result<(), String> { self.send(&Request::Focus { page: self.page(page)?, focused }) }

    fn close(&mut self, page: u64) -> Result<(), String> {
        let mut mirror = self.shared.mirror();
        if mirror.close_orphan(page)? {
            self.shared.publish(&mirror);
            return Ok(());
        }
        drop(mirror);
        self.send(&Request::Close { page })
    }

    fn page_state(&mut self, page: u64) -> Result<BrowserPageState, String> { self.shared.mirror().state(page) }

    fn settled(&mut self, page: u64) -> Result<bool, String> { self.shared.mirror().settled(page) }

    fn call(&mut self, page: u64, method: &str, params: &str) -> Result<BrowserTicket, String> {
        self.page(page)?;
        let (ready, theirs) = eventfd()?;
        let id = self.next_request + 1;
        self.next_request = id;
        self.shared.mirror().expect_reply(id, theirs);
        if let Err(error) = self.send(&Request::Call { page, request: id, method: method.to_owned(), params: params.to_owned() }) {
            self.shared.mirror().cancel(id);
            return Err(error);
        }
        Ok(BrowserTicket { id, ready })
    }

    fn take_reply(&mut self, id: u64) -> Option<Result<String, String>> { self.shared.mirror().take_reply(id) }

    fn cancel(&mut self, id: u64) { self.shared.mirror().cancel(id); }

    fn watch(&mut self, page: u64) -> Result<BrowserTicket, String> {
        let (ready, theirs) = eventfd()?;
        let id = self.next_request + 1;
        self.next_request = id;
        self.shared.mirror().watch(id, page, theirs);
        Ok(BrowserTicket { id, ready })
    }

    fn unwatch(&mut self, id: u64) { self.shared.mirror().unwatch(id); }

    fn take_events(&mut self) -> Vec<BrowserEvent> {
        let mut mirror = self.shared.mirror();
        let events = mirror.take_events();
        self.shared.publish(&mirror);
        events
    }

    fn status(&mut self) -> BrowserStatus {
        let (gone, (pages, _, _)) = { let mirror = self.shared.mirror(); (mirror.gone.is_some(), mirror.sizes()) };
        let owned = self.owned();
        let running = match &owned.link { Link::Running(connection) if !gone => Some(connection), _ => None };
        BrowserStatus { pages, running: running.is_some(), starting: matches!(owned.link, Link::Starting(_)),
                        cef_dir: running.map(|c| c.cef_dir.display().to_string()), cef_version: running.map(|c| c.cef_version.clone()),
                        note: running.and_then(|c| c.note.clone()), error: owned.error.clone() }
    }

    fn shutdown(&mut self) {
        let retired = {
            let mut owned = self.owned();
            let mut mirror = self.shared.mirror();
            let retired = owned.let_go();
            mirror.die();
            // The old reader's end changes nothing now.
            mirror.generation += 1;
            self.shared.publish(&mirror);
            retired
        };
        self.retire(retired);
    }

    fn pending_flag(&mut self) -> Arc<AtomicBool> { self.shared.pending.clone() }
}

#[cfg(test)]
mod tests {
    use super::*;
    use romacs_vm::BrowserEventKind;

    fn open() -> BrowserOpen {
        BrowserOpen { url: "about:blank".into(), width: 8, height: 8, scale: 1.0, hidden: false, cef_path: vec![], profile: None, helper: None }
    }

    /// A start the service thread cannot take fails as a start does: the
    /// page ends with `start-failed`, and the link is idle again, with the
    /// error, so the next open starts afresh.
    #[test]
    fn a_start_the_service_cannot_take_fails_the_start() {
        let mut service = Service::new(Arc::new(|| {}));
        let (jobs, queue) = std::sync::mpsc::channel();
        drop(queue);
        service.jobs = Some(jobs);
        let page = service.open(&open()).expect("the open returns");
        let events = service.take_events();
        assert!(events.iter().any(|event| event.page == page && event.kind == BrowserEventKind::StartFailed), "{events:?}");
        let status = service.status();
        assert!(!status.starting && !status.running, "{status:?}");
        assert_eq!(status.error.as_deref(), Some("The browser service thread ended"));
        assert!(matches!(service.owned().link, Link::Idle));
    }
}
