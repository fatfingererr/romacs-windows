//! The session's side of its web pages: the `BrowserHost` the VM talks to.
//!
//! One helper process (`romacs-browser`) hosts every page; it starts at the
//! first `open` (`browser_start.rs`) and, once dead, again at the next. The
//! session sends requests down its control socket and never waits on it
//! here: a reader thread applies the helper's pushes to the mirror
//! (`browser_mirror.rs`), wakes a waiting call's descriptor, and wakes the
//! session's wait when page events queue, setting the flag the idle round
//! reads (`romacs_vm::BrowserHost::pending_flag`). When the helper ends,
//! every page is dead and every waiting call fails.
//!
//! The helper is spawned on the evaluator's thread, which lives as long as
//! the session: the helper's parent-death signal follows the thread that
//! spawned it, not the process.
//!
//! Shutdown sends `Shutdown`, waits briefly, and kills the helper's process
//! group: on drop, or through [`Shutdown`] where the session exits without
//! dropping (`batch.rs`).

use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use romacs_browser_proto::{self as proto, Request, Viewport};
use romacs_record::{Decoder, channel, record};
use romacs_vm::{
    BrowserButton, BrowserEvent, BrowserGo, BrowserHost, BrowserKey, BrowserMouse, BrowserOpen, BrowserPageState, BrowserPointer, BrowserStatus,
    BrowserTicket,
};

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

/// Where the session's helper and its temporary profiles are, shared with
/// [`Shutdown`].
#[derive(Default)]
struct Owned {
    connection: Option<Connection>,
    temporary: Vec<PathBuf>,
}

/// Ends the session's helper from wherever the session ends.
#[derive(Clone)]
pub struct Shutdown(Arc<Mutex<Owned>>);

impl Shutdown {
    /// Send `Shutdown`, give the helper a moment, then kill its group and
    /// remove the temporary profiles.
    pub fn run(&self) {
        let mut owned = self.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(connection) = owned.connection.take() {
            let _ = send(&connection.stream, &Request::Shutdown);
            browser_start::end(&connection.child, Duration::from_secs(1));
        }
        for dir in owned.temporary.drain(..) { let _ = std::fs::remove_dir_all(dir); }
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

/// The session's pages, behind one helper.
pub struct Service {
    shared: Arc<Shared>,
    owned: Arc<Mutex<Owned>>,
    last_error: Option<String>,
    next_page: u64,
    next_request: u64,
}

impl Service {
    /// A service with no helper yet, which wakes the session's wait with WAKE.
    #[must_use]
    pub fn new(wake: Arc<dyn Fn() + Send + Sync>) -> Self {
        let shared = Arc::new(Shared { mirror: Mutex::default(), pending: Arc::default(), wake });
        Self { shared, owned: Arc::default(), last_error: None, next_page: 0, next_request: 0 }
    }

    /// The handle that ends the helper where the session exits without
    /// dropping the service.
    #[must_use]
    pub fn shutdown_handle(&self) -> Shutdown { Shutdown(self.owned.clone()) }

    fn owned(&self) -> MutexGuard<'_, Owned> { self.owned.lock().unwrap_or_else(std::sync::PoisonError::into_inner) }

    /// The helper, started for OPEN if none runs or the last one died.
    fn ensure_started(&mut self, open: &BrowserOpen) -> Result<(), String> {
        if self.owned().connection.is_some() && !self.shared.mirror().dead { return Ok(()); }
        self.shutdown_handle().run();
        let helper = self.start(open).inspect_err(|error| self.last_error = Some(error.clone()))?;
        self.last_error = None;
        let generation = {
            let mut mirror = self.shared.mirror();
            mirror.dead = false;
            mirror.generation += 1;
            mirror.generation
        };
        let Helper { child, stream, decoder, cef_dir, cef_version, note } = helper;
        listen(stream.try_clone().map_err(|e| e.to_string())?, decoder, self.shared.clone(), generation)?;
        self.owned().connection = Some(Connection { stream, child, cef_dir, cef_version, note });
        Ok(())
    }

    fn start(&mut self, open: &BrowserOpen) -> Result<Helper, String> {
        let helper = open.helper.clone().unwrap_or_else(default_helper);
        let owned = self.owned.clone();
        let temporary = move || {
            let dir = temporary_profile()?;
            owned.lock().unwrap_or_else(std::sync::PoisonError::into_inner).temporary.push(dir.clone());
            Ok(dir)
        };
        let profile = match &open.profile {
            Some(dir) => { std::fs::create_dir_all(dir).map_err(|e| format!("The browser profile {}: {e}", dir.display()))?; dir.clone() }
            None => temporary().map_err(|e| format!("No temporary browser profile: {e}"))?,
        };
        browser_start::start(&Start { cef_path: &open.cef_path, helper: &helper, profile: &profile, stage_root: &stage_root(), temporary: &temporary })
    }

    /// Send REQUEST to the running helper.
    fn send(&self, request: &Request) -> Result<(), String> {
        let owned = self.owned();
        let connection = owned.connection.as_ref().ok_or("The browser is not running")?;
        send(&connection.stream, request).map_err(|_| "browser helper exited".to_owned())
    }

    /// PAGE, if it is one of this session's.
    fn page(&self, page: u64) -> Result<u64, String> { self.shared.mirror().state(page).map(|_| page) }
}

impl Drop for Service {
    fn drop(&mut self) { self.shutdown_handle().run(); }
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

/// A key's or the pointer's modifiers as the helper's bits.
fn modifiers(shift: bool, control: bool, alt: bool) -> u8 {
    [(shift, proto::modifier::SHIFT), (control, proto::modifier::CONTROL), (alt, proto::modifier::ALT)]
        .into_iter().filter(|(on, _)| *on).fold(0, |mods, (_, bit)| mods | bit)
}

fn pointer(action: BrowserPointer) -> proto::Mouse {
    let button = |button| match button {
        BrowserButton::Left => proto::Button::Left,
        BrowserButton::Middle => proto::Button::Middle,
        BrowserButton::Right => proto::Button::Right,
    };
    match action {
        BrowserPointer::Move => proto::Mouse::Move,
        BrowserPointer::Down { button: b, clicks } => proto::Mouse::Down { button: button(b), clicks },
        BrowserPointer::Up { button: b, clicks } => proto::Mouse::Up { button: button(b), clicks },
        BrowserPointer::Wheel { dx, dy } => proto::Mouse::Wheel { dx, dy },
        BrowserPointer::Leave => proto::Mouse::Leave,
    }
}

impl BrowserHost for Service {
    fn open(&mut self, open: &BrowserOpen) -> Result<u64, String> {
        self.ensure_started(open)?;
        let page = self.next_page + 1;
        self.next_page = page;
        self.shared.mirror().open(page, &open.url);
        self.send(&Request::Open { page, url: open.url.clone(), viewport: viewport(open.width, open.height, open.scale), hidden: open.hidden })?;
        Ok(page)
    }

    fn navigate(&mut self, page: u64, url: &str) -> Result<(), String> {
        self.page(page)?;
        self.shared.mirror().expect_load(page, false);
        self.send(&Request::Navigate { page, url: url.to_owned() })
    }

    fn go(&mut self, page: u64, go: BrowserGo) -> Result<(), String> {
        self.page(page)?;
        let go = match go { BrowserGo::Back => proto::Go::Back, BrowserGo::Forward => proto::Go::Forward,
                            BrowserGo::Reload => proto::Go::Reload, BrowserGo::Stop => proto::Go::Stop };
        let state = self.shared.mirror().state(page)?;
        // A move the history allows starts a load; a stop ends one.
        let loads = match go { proto::Go::Back => state.can_go_back, proto::Go::Forward => state.can_go_forward, proto::Go::Reload => true, proto::Go::Stop => false };
        self.shared.mirror().expect_load(page, !loads);
        self.send(&Request::Go { page, go })
    }

    fn resize(&mut self, page: u64, width: u32, height: u32, scale: f32) -> Result<(), String> {
        self.send(&Request::Resize { page: self.page(page)?, viewport: viewport(width, height, scale) })
    }

    fn set_hidden(&mut self, page: u64, hidden: bool) -> Result<(), String> { self.send(&Request::Hidden { page: self.page(page)?, hidden }) }

    fn focus(&mut self, page: u64, focused: bool) -> Result<(), String> { self.send(&Request::Focus { page: self.page(page)?, focused }) }

    fn key(&mut self, page: u64, key: &BrowserKey) -> Result<(), String> {
        let mods = modifiers(key.shift, key.control, key.alt);
        self.send(&Request::Key { page: self.page(page)?, key: key.code, mods, text: key.text.clone() })
    }

    fn text(&mut self, page: u64, text: &str) -> Result<(), String> { self.send(&Request::Text { page: self.page(page)?, text: text.to_owned() }) }

    fn mouse(&mut self, page: u64, mouse: &BrowserMouse) -> Result<(), String> {
        let mods = modifiers(mouse.shift, mouse.control, mouse.alt);
        self.send(&Request::Mouse { page: self.page(page)?, action: pointer(mouse.action), x: mouse.x, y: mouse.y, mods })
    }

    fn close(&mut self, page: u64) -> Result<(), String> { self.send(&Request::Close { page: self.page(page)? }) }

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
        let dead = self.shared.mirror().dead;
        let owned = self.owned();
        let running = owned.connection.as_ref().filter(|_| !dead);
        BrowserStatus { running: running.is_some(), cef_dir: running.map(|c| c.cef_dir.display().to_string()),
                        cef_version: running.map(|c| c.cef_version.clone()), note: running.and_then(|c| c.note.clone()),
                        error: self.last_error.clone() }
    }

    fn shutdown(&mut self) {
        self.shutdown_handle().run();
        let mut mirror = self.shared.mirror();
        mirror.die();
        self.shared.publish(&mirror);
    }

    fn pending_flag(&mut self) -> Arc<AtomicBool> { self.shared.pending.clone() }
}
