//! The session's side of its web pages: the `BrowserHost` the VM talks to.
//!
//! One helper process (`romacs-browser`) hosts every page. The first `open`
//! (and the first after the helper died) asks the service thread to start
//! one (`browser_start.rs`) and returns at once: requests wait in order in
//! the link until the helper is ready, then go out, and a start that fails
//! ends every waiting page with a `start-failed` event. Once it runs, the
//! session sends requests down its control socket and never waits on it
//! here: a reader thread applies the helper's pushes to the mirror
//! (`browser_mirror.rs`), wakes a waiting call's descriptor, and wakes the
//! session's wait when page events queue, setting the flag the idle round
//! reads (`romacs_vm::BrowserHost::pending_flag`). When the helper ends,
//! every page is dead and every waiting call fails.
//!
//! The service thread spawns every helper and lives as long as the
//! service: the helper's parent-death signal follows the thread that
//! spawned it, not the process.
//!
//! Shutdown sends `Shutdown`, waits briefly, and kills the helper's process
//! group: on drop, or through [`Shutdown`] where the session exits without
//! dropping (`batch.rs`).

use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use romacs_browser_proto::{self as proto, Request, Viewport};
use romacs_record::{Decoder, channel, record};
use romacs_vm::{BrowserEvent, BrowserGo, BrowserHost, BrowserOpen, BrowserPageState, BrowserStatus, BrowserTicket};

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

/// The running helper.
struct Connection {
    stream: UnixStream,
    child: romacs_keeper::spawn::Child,
    cef_dir: PathBuf,
    cef_version: String,
    note: Option<String>,
}

/// How the session's link to its helper stands.
#[derive(Default)]
enum Link {
    /// No helper: the next open starts one.
    #[default]
    Idle,
    /// The service thread is starting one; the requests wait, in order.
    Starting(Vec<Request>),
    Running(Connection),
}

/// The link, the temporary profiles and the last start's failure, shared
/// with the service thread and with [`Shutdown`]. Taken before the mirror
/// when both are.
#[derive(Default)]
struct Owned {
    link: Link,
    /// The helper a start waits on to be ready: its pid and pidfd.
    waiting: Option<(i32, std::os::fd::OwnedFd)>,
    temporary: Vec<PathBuf>,
    error: Option<String>,
}

fn lock(owned: &Mutex<Owned>) -> MutexGuard<'_, Owned> { owned.lock().unwrap_or_else(std::sync::PoisonError::into_inner) }

impl Owned {
    /// Let go of the helper, waiting on nothing: the link drops, a helper
    /// not ready yet has its group killed (its start then fails and is
    /// dropped), and what is left to end comes back as a job.
    fn let_go(&mut self) -> Job {
        // The start reaps it, so its pid still names its group.
        if let Some((pid, pidfd)) = &self.waiting { let _ = romacs_keeper::spawn::signal(pidfd, Some(*pid), libc::SIGKILL); }
        let connection = match std::mem::take(&mut self.link) { Link::Running(connection) => Some(connection), _ => None };
        Job::End { connection, temporary: std::mem::take(&mut self.temporary) }
    }
}

/// End CONNECTION's helper: send it `Shutdown`, give it a moment, then
/// kill its group. Then remove the TEMPORARY profiles it used.
fn end_helper(connection: Option<Connection>, temporary: Vec<PathBuf>) {
    if let Some(connection) = connection {
        let _ = send(&connection.stream, &Request::Shutdown);
        browser_start::end(&connection.child, Duration::from_secs(1));
    }
    for dir in temporary { let _ = std::fs::remove_dir_all(dir); }
}

/// Ends the session's helper from wherever the session ends.
#[derive(Clone)]
pub struct Shutdown(Arc<Mutex<Owned>>);

impl Shutdown {
    /// Let go of the helper and end it here, waiting up to a second or so.
    pub fn run(&self) {
        let end = lock(&self.0).let_go();
        if let Job::End { connection, temporary } = end { end_helper(connection, temporary); }
    }
}

/// Send REQUEST on STREAM.
fn send(stream: &UnixStream, request: &Request) -> std::io::Result<()> {
    let (kind, payload) = request.encode();
    let mut wire = Vec::new();
    record::encode(0, proto::CLASS, kind, &payload, &mut wire);
    channel::send_all(stream, &wire, &[])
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
    /// End a helper the session let go of (`end_helper`).
    End { connection: Option<Connection>, temporary: Vec<PathBuf> },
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

    /// Whether a helper runs or is starting, to take requests.
    fn serving(&self) -> bool {
        let gone = self.shared.mirror().gone.is_some();
        match self.owned().link { Link::Starting(_) => true, Link::Running(_) => !gone, Link::Idle => false }
    }

    /// Ask the service thread for a helper for OPEN, FIRST its first
    /// request: never waits. The helper before it, dead or lingering, is
    /// the thread's to end first.
    fn start(&mut self, open: &BrowserOpen, first: Request) -> Result<(), String> {
        self.retire()?;
        let generation = {
            let mut mirror = self.shared.mirror();
            mirror.gone = None;
            mirror.generation += 1;
            mirror.generation
        };
        let mut owned = self.owned();
        (owned.link, owned.error) = (Link::Starting(vec![first]), None);
        drop(owned);
        self.post(Job::Start { open: open.clone(), generation })
    }

    /// Let go of the helper, and hand what is left of it to the service
    /// thread to end.
    fn retire(&mut self) -> Result<(), String> {
        let end = self.owned().let_go();
        match end {
            Job::End { connection: None, temporary } if temporary.is_empty() => Ok(()),
            end => self.post(end),
        }
    }

    /// Queue JOB for the service thread.
    fn post(&mut self, job: Job) -> Result<(), String> {
        self.jobs()?.send(job).map_err(|_| "The browser service thread ended".to_owned())
    }

    /// The service thread's queue, starting the thread the first time.
    fn jobs(&mut self) -> Result<&Sender<Job>, String> {
        if self.jobs.is_none() {
            let (jobs, queue) = std::sync::mpsc::channel();
            let (shared, owned) = (self.shared.clone(), self.owned.clone());
            std::thread::Builder::new().name("browser-service".into()).spawn(move || serve(&queue, &shared, &owned))
                .map_err(|e| format!("No browser service thread: {e}"))?;
            self.jobs = Some(jobs);
        }
        self.jobs.as_ref().ok_or_else(|| "No browser service thread".to_owned())
    }

    /// Send REQUEST to the helper, or queue it behind its start.
    fn send(&self, request: Request) -> Result<(), String> {
        match &mut self.owned().link {
            Link::Running(connection) => send(&connection.stream, &request).map_err(|_| "browser helper exited".to_owned()),
            Link::Starting(queue) => { queue.push(request); Ok(()) }
            Link::Idle => Err(self.shared.mirror().gone.clone().unwrap_or_else(|| "The browser is not running".to_owned())),
        }
    }

    /// PAGE, if it is one of this session's.
    fn page(&self, page: u64) -> Result<u64, String> { self.shared.mirror().state(page).map(|_| page) }
}

impl Drop for Service {
    fn drop(&mut self) { self.shutdown_handle().run(); }
}

/// The service thread: end and start helpers as the jobs say, until the
/// service is dropped.
fn serve(jobs: &Receiver<Job>, shared: &Arc<Shared>, owned: &Arc<Mutex<Owned>>) {
    for job in jobs {
        match job {
            Job::End { connection, temporary } => end_helper(connection, temporary),
            Job::Start { open, generation } => {
                let started = start(&open, shared, owned, generation);
                settle(shared, owned, generation, started);
            }
        }
    }
}

/// A ready helper for OPEN, from the first runtime that gives one, unless
/// the session gives up on start GENERATION first.
fn start(open: &BrowserOpen, shared: &Shared, owned: &Arc<Mutex<Owned>>, generation: u64) -> Result<Helper, String> {
    let helper = open.helper.clone().unwrap_or_else(default_helper);
    let temporary = || {
        let dir = temporary_profile()?;
        lock(owned).temporary.push(dir.clone());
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
/// ended, or forgotten.
fn settle(shared: &Arc<Shared>, owned: &Arc<Mutex<Owned>>, generation: u64, started: Result<Helper, String>) {
    let mut link = lock(owned);
    let mut mirror = shared.mirror();
    let current = mirror.generation == generation && matches!(link.link, Link::Starting(_));
    let helper = match started {
        Ok(helper) if current => helper,
        Ok(helper) => {
            drop((mirror, link));
            browser_start::end(&helper.child, Duration::from_secs(1));
            return;
        }
        Err(_) if !current => return,
        Err(error) => {
            (link.link, link.error) = (Link::Idle, Some(error.clone()));
            mirror.fail_start(&error);
            shared.publish(&mirror);
            return;
        }
    };
    let Helper { child, stream, decoder, cef_dir, cef_version, note } = helper;
    let Link::Starting(queued) = std::mem::take(&mut link.link) else { return };
    // The reader runs, and takes the mirror, before the queue goes out:
    // the helper answers as it reads, and blocks once nobody reads it.
    drop(mirror);
    if let Err(error) = stream.try_clone().map_err(|e| e.to_string()).and_then(|reader| listen(reader, decoder, shared.clone(), generation)) {
        link.error = Some(error.clone());
        let mut mirror = shared.mirror();
        mirror.fail_start(&error);
        shared.publish(&mirror);
        drop((mirror, link));
        browser_start::end(&child, Duration::from_secs(1));
        return;
    }
    // The link stays held, so requests made meanwhile go out after these.
    // One the helper does not take is the reader's to notice: it sees the end.
    for request in &queued { let _ = send(&stream, request); }
    link.link = Link::Running(Connection { stream, child, cef_dir, cef_version, note });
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
        self.next_page = page;
        let load = self.shared.mirror().open(page, &open.url);
        let request = Request::Open { page, url: open.url.clone(), viewport: viewport(open.width, open.height, open.scale), hidden: open.hidden, load };
        // The page is the mirror's before its helper is asked for: a start
        // that fails at once ends it too.
        if self.serving() { self.send(request) } else { self.start(open, request) }.map(|()| page)
    }

    fn navigate(&mut self, page: u64, url: &str) -> Result<(), String> {
        let load = self.shared.mirror().load_serial(page, true)?;
        self.send(Request::Navigate { page, url: url.to_owned(), load })
    }

    fn go(&mut self, page: u64, go: BrowserGo) -> Result<(), String> {
        let go = match go { BrowserGo::Back => proto::Go::Back, BrowserGo::Forward => proto::Go::Forward,
                            BrowserGo::Reload => proto::Go::Reload, BrowserGo::Stop => proto::Go::Stop };
        let state = self.shared.mirror().state(page)?;
        // A move the history allows starts a load; a stop starts none.
        let loads = match go { proto::Go::Back => state.can_go_back, proto::Go::Forward => state.can_go_forward, proto::Go::Reload => true, proto::Go::Stop => false };
        let load = self.shared.mirror().load_serial(page, loads)?;
        self.send(Request::Go { page, go, load })
    }

    fn resize(&mut self, page: u64, width: u32, height: u32, scale: f32) -> Result<(), String> {
        self.send(Request::Resize { page: self.page(page)?, viewport: viewport(width, height, scale) })
    }

    fn set_hidden(&mut self, page: u64, hidden: bool) -> Result<(), String> { self.send(Request::Hidden { page: self.page(page)?, hidden }) }

    fn focus(&mut self, page: u64, focused: bool) -> Result<(), String> { self.send(Request::Focus { page: self.page(page)?, focused }) }

    fn close(&mut self, page: u64) -> Result<(), String> {
        let mut mirror = self.shared.mirror();
        if mirror.close_orphan(page)? {
            self.shared.publish(&mirror);
            return Ok(());
        }
        drop(mirror);
        self.send(Request::Close { page })
    }

    fn page_state(&mut self, page: u64) -> Result<BrowserPageState, String> { self.shared.mirror().state(page) }

    fn settled(&mut self, page: u64) -> Result<bool, String> { self.shared.mirror().settled(page) }

    fn call(&mut self, page: u64, method: &str, params: &str) -> Result<BrowserTicket, String> {
        self.page(page)?;
        let (ready, theirs) = eventfd()?;
        let id = self.next_request + 1;
        self.next_request = id;
        self.shared.mirror().expect_reply(id, theirs);
        if let Err(error) = self.send(Request::Call { page, request: id, method: method.to_owned(), params: params.to_owned() }) {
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
        let _ = self.retire();
        let mut mirror = self.shared.mirror();
        mirror.die();
        self.shared.publish(&mirror);
    }

    fn pending_flag(&mut self) -> Arc<AtomicBool> { self.shared.pending.clone() }
}
