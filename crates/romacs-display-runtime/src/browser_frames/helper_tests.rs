//! The import thread against the real browser helper: a page CEF paints
//! lands, through the helper's DMA-BUF and this thread's import, in the
//! texture the render thread would show, read back here.
//!
//! Each test says `skipped:` on stderr without a CEF at `/usr/lib/cef`,
//! without the helper binary (`cargo build -p romacs-browser` into the same
//! target directory, or `ROMACS_BROWSER_HELPER`), or without a GPU that
//! imports DMA-BUFs; the X11 run says it without an `Xvfb`
//! (`ROMACS_TEST_XVFB` or on `PATH`).

use std::io::{Read, Write};
use std::os::fd::AsFd;
use std::os::unix::net::UnixStream;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use romacs_browser_proto::stage::{self, Runtime};
use romacs_browser_proto::{Push, Request, Viewport};
use romacs_dmabuf::testing::{read_back, verdict};
use romacs_record::{Decoder, Hello};
use romacs_renderer_wgpu::gpu_policy::test_gpu;

use super::{Gpu, Shared, lock, run};

const CEF: &str = "/usr/lib/cef";
/// Bound on any one wait: CEF starts in about a second, much later loaded.
const BOUND: Duration = Duration::from_mins(1);
/// The page's surface in these tests.
const SURFACE: u32 = 7;

fn skip(why: &str) {
    // Straight to stderr, which the harness does not capture: a skip must
    // never read as a pass of the body.
    let _ = writeln!(std::io::stderr(), "skipped: {why}");
}

/// The helper binary: `ROMACS_BROWSER_HELPER`, or the one built into this
/// test's target directory.
fn helper_binary() -> Option<PathBuf> {
    let path = std::env::var_os("ROMACS_BROWSER_HELPER").map(PathBuf::from).or_else(|| {
        let exe = std::env::current_exe().ok()?;
        Some(exe.parent()?.parent()?.join(stage::HELPER))
    })?;
    path.is_file().then_some(path)
}

/// What a real-helper test needs, or a visible skip.
struct Rig {
    runtime: Runtime,
    helper: PathBuf,
    gpu: Gpu,
    display: romacs_dmabuf::Display,
}

/// The renderer's device, when it imports DMA-BUFs, or a visible skip.
pub(crate) fn importing_device() -> Option<(wgpu::Device, wgpu::Queue)> {
    let device = test_gpu::renderer_device("Romacs Browser Helper Test").filter(|(device, _)| romacs_dmabuf::device_has_interop(device));
    if device.is_none() {
        skip("no GPU that imports DMA-BUFs");
    }
    device
}

fn rig() -> Option<Rig> {
    let (device, queue) = importing_device()?;
    rig_on(Gpu { device, queue, generation: 1 })
}

/// A rig on GPU, or a visible skip.
fn rig_on(gpu: Gpu) -> Option<Rig> {
    let Some(runtime) = Runtime::at(Path::new(CEF)) else {
        skip(&format!("no CEF at {CEF}"));
        return None;
    };
    let Some(helper) = helper_binary() else {
        skip("no romacs-browser helper beside the test (cargo build -p romacs-browser, or ROMACS_BROWSER_HELPER)");
        return None;
    };
    let Some(display) = romacs_dmabuf::display(&gpu.device) else {
        skip("the renderer's device names no render node or format");
        return None;
    };
    Some(Rig { runtime, helper, gpu, display })
}

/// The real helper, framed on GPU, painting an animated page 1 into the
/// import thread over SHARED, which copies on GPU and must bind page 1; WATCH is called until SPAN
/// has passed since the first paint arrived. The helper's frame counts
/// (sent, acked, dropped); `None` after a visible skip.
pub(crate) fn watch_an_animated_page(gpu: Gpu, shared: &Arc<Shared>, span: Duration, mut watch: impl FnMut()) -> Option<(u64, u64, u64)> {
    let rig = rig_on(gpu)?;
    let dir = scratch("watched");
    shared.set_gpu(Some(rig.gpu.clone()));
    let (mut child, mut session, frames) = spawn(&rig, &dir, None);
    let thread_shared = Arc::clone(shared);
    let import = std::thread::spawn(move || run(&frames, thread_shared, || {}));
    session.send(&Request::Display { render_node: rig.display.render_node, formats: rig.display.formats.clone() });
    session.until("Ready", |push| matches!(push, Push::Ready { .. }));
    session.send(&Request::Open { page: 1, url: animation(&dir), viewport: Viewport { width: 800, height: 600, scale: 1.0 }, hidden: false, load: 1 });
    let deadline = Instant::now() + BOUND;
    while lock(&shared.copies).is_empty() {
        assert!(Instant::now() < deadline, "no paint within {BOUND:?}");
        std::thread::sleep(Duration::from_millis(5));
    }
    let end = Instant::now() + span;
    while Instant::now() < end {
        watch();
    }
    session.send(&Request::Shutdown);
    let (code, stderr) = wait(&mut child);
    import.join().expect("the import thread ends with the helper");
    assert_eq!(code, Some(0), "{stderr}");
    let _ = std::fs::remove_dir_all(&dir);
    Some(counts(&stderr))
}

fn scratch(test: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("romacs-browser-frames-{}", std::process::id())).join(test);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("scratch directory");
    dir
}

/// Children spawned, and helpers staged, one at a time, so no other child
/// inherits a socket end or holds the helper open for writing.
static SPAWN: Mutex<()> = Mutex::new(());

fn inheritable_pair() -> (UnixStream, UnixStream, String) {
    let (ours, theirs) = UnixStream::pair().expect("socket pair");
    rustix::io::fcntl_setfd(theirs.as_fd(), rustix::io::FdFlags::empty()).expect("inheritable");
    let fd = std::os::fd::AsRawFd::as_raw_fd(&theirs).to_string();
    (ours, theirs, fd)
}

/// The helper staged in DIR and spawned framed, away from the user's
/// display, beside the X display when given: the child, its control socket and
/// its frame socket.
fn spawn(rig: &Rig, dir: &Path, x_display: Option<&str>) -> (Child, Session, UnixStream) {
    let guard = lock(&SPAWN);
    let staged = stage::stage(&rig.runtime, &rig.helper, &dir.join("staged")).expect("staged");
    let (control, control_theirs, control_fd) = inheritable_pair();
    let (frames, frames_theirs, frames_fd) = inheritable_pair();
    let mut command = Command::new(staged.join(stage::HELPER));
    command.args(["--control-fd", &control_fd, "--frames-fd", &frames_fd, "--profile"]).arg(dir.join("profile"));
    for name in ["DISPLAY", "WAYLAND_DISPLAY", "WAYLAND_SOCKET", "XDG_SESSION_TYPE"] {
        command.env_remove(name);
    }
    if let Some(display) = x_display {
        command.env("DISPLAY", display).env("XDG_SESSION_TYPE", "x11");
    }
    let child = command.process_group(0).stdout(Stdio::null()).stderr(Stdio::piped()).spawn().expect("spawn the helper");
    drop((control_theirs, frames_theirs, guard));
    (child, Session::new(control), frames)
}

/// The test's side of the control socket.
struct Session {
    stream: UnixStream,
    decoder: Decoder,
    seq: u64,
}

impl Session {
    fn new(mut stream: UnixStream) -> Self {
        let mut bytes = Vec::new();
        Hello { epoch: 0, pid: std::process::id(), classes: vec![romacs_browser_proto::class()] }.record().encode_into(&mut bytes);
        stream.write_all(&bytes).expect("send the hello");
        Self { stream, decoder: Decoder::default(), seq: 0 }
    }

    fn send(&mut self, request: &Request) {
        let (kind, payload) = request.encode();
        self.seq += 1;
        let mut bytes = Vec::new();
        romacs_record::record::encode(self.seq, romacs_browser_proto::CLASS, kind, &payload, &mut bytes);
        self.stream.write_all(&bytes).expect("send a request");
    }

    /// Pushes until one that FOUND accepts.
    fn until(&mut self, what: &str, found: impl Fn(&Push) -> bool) {
        let deadline = Instant::now() + BOUND;
        let mut buffer = [0u8; 16 << 10];
        loop {
            while let Some(record) = self.decoder.pop().expect("well-formed records") {
                if record.class == romacs_browser_proto::CLASS
                    && Push::decode(record.kind, &record.payload).expect("a push").is_some_and(|push| found(&push))
                {
                    return;
                }
            }
            let left = deadline.checked_duration_since(Instant::now()).unwrap_or_else(|| panic!("no {what} within {BOUND:?}"));
            self.stream.set_read_timeout(Some(left)).expect("timeout");
            match self.stream.read(&mut buffer) {
                Ok(0) => panic!("the helper hung up waiting for {what}"),
                Ok(count) => self.decoder.push(&buffer[..count]),
                Err(error) => panic!("reading the control socket waiting for {what}: {error}"),
            }
        }
    }
}

/// CHILD's exit code and stderr, within the bound.
fn wait(child: &mut Child) -> (Option<i32>, String) {
    let deadline = Instant::now() + BOUND;
    let status = loop {
        if let Some(status) = child.try_wait().expect("wait") {
            break status;
        }
        if Instant::now() > deadline {
            let _ = child.kill();
            panic!("the helper did not end within {BOUND:?}");
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    let mut stderr = String::new();
    child.stderr.take().map(|mut pipe| pipe.read_to_string(&mut stderr));
    (status.code(), stderr)
}

/// The helper's frame counts from its last words: (sent, acked, dropped).
fn counts(stderr: &str) -> (u64, u64, u64) {
    let line = stderr.lines().find_map(|line| line.strip_prefix("frames: ")).unwrap_or_else(|| panic!("no frame counts in: {stderr}"));
    let field = |name: &str| line.split(' ').find_map(|part| part.strip_prefix(name)?.parse().ok()).unwrap_or_else(|| panic!("no {name} in {line}"));
    (field("sent="), field("acked="), field("dropped="))
}

/// The page's colour, `#3060c0`, as its bytes in an AR24 (B, G, R, A) texture.
const PLANTED: [u8; 4] = [0xc0, 0x60, 0x30, 0xff];

fn solid(dir: &Path) -> String {
    let path = dir.join("solid.html");
    std::fs::write(&path, "<!doctype html><title>Solid</title><style>html,body{margin:0;height:100%;background:#3060c0}</style>").expect("fixture");
    format!("file://{}", path.display())
}

/// A page whose square slides back and forth for ever.
fn animation(dir: &Path) -> String {
    let path = dir.join("anim.html");
    let html = "<!doctype html><title>Animation</title><style>body{margin:0;background:white}\
                #anim{position:absolute;left:20px;top:20px;width:80px;height:80px;background:#004080;\
                animation:slide 1s linear infinite alternate}@keyframes slide{to{transform:translateX(400px)}}</style>\
                <div id=anim></div>";
    std::fs::write(&path, html).expect("fixture");
    format!("file://{}", path.display())
}

/// The texture SHARED's import thread installed for the page, within the
/// bound.
fn installed(shared: &Shared) -> wgpu::Texture {
    let deadline = Instant::now() + BOUND;
    loop {
        if let Some(install) = shared.take_mail().installs.pop() {
            assert_eq!((install.surface, install.generation), (SURFACE, 1));
            return install.texture;
        }
        assert!(Instant::now() < deadline, "no paint was imported within {BOUND:?}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// Read TEXTURE back until it is all the planted colour, within the bound:
/// the first paints may come before the page's style.
fn shows_the_planted_colour(gpu: &Gpu, what: &str, texture: &wgpu::Texture) -> bool {
    let deadline = Instant::now() + BOUND;
    loop {
        let pixels = read_back(&gpu.device, &gpu.queue, texture).expect("read back");
        if pixels.chunks(4).all(|pixel| pixel == PLANTED) || Instant::now() > deadline {
            return verdict(what, PLANTED, &pixels);
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn percentile(sorted: &[Duration], percent: usize) -> f64 { sorted[(sorted.len() - 1) * percent / 100].as_secs_f64() * 1e3 }

/// A page painted by the real helper lands in its surface's texture, and an
/// animated one keeps landing: the import cost of each paint, the rate, and
/// the helper's drops.
fn a_real_page_lands_in_its_surface(x_display: Option<&str>) {
    let Some(rig) = rig() else { return };
    let on = x_display.map_or_else(|| "the helper's Wayland endpoint".to_owned(), |display| format!("X display {display}"));
    let dir = scratch(if x_display.is_some() { "x11" } else { "wayland" });
    let (mut child, mut session, frames) = spawn(&rig, &dir, x_display);
    let shared = Arc::new(Shared::default());
    shared.set_gpu(Some(rig.gpu.clone()));
    shared.bind(1, SURFACE);
    let wakes = Arc::new(Mutex::new(Vec::new()));
    let (thread_shared, thread_wakes) = (Arc::clone(&shared), Arc::clone(&wakes));
    let import = std::thread::spawn(move || run(&frames, thread_shared, move || lock(&thread_wakes).push(Instant::now())));

    session.send(&Request::Display { render_node: rig.display.render_node, formats: rig.display.formats.clone() });
    session.until("Ready", |push| matches!(push, Push::Ready { .. }));
    let viewport = Viewport { width: 800, height: 600, scale: 1.0 };
    session.send(&Request::Open { page: 1, url: solid(&dir), viewport, hidden: false, load: 1 });
    let texture = installed(&shared);
    println!("on {on}: a {}x{} {:?} texture", texture.width(), texture.height(), texture.format());
    let planted = shows_the_planted_colour(&rig.gpu, &format!("the solid page on {on}"), &texture);

    session.send(&Request::Navigate { page: 1, url: animation(&dir), load: 2 });
    std::thread::sleep(Duration::from_secs(1));
    let before = (lock(&wakes).len(), lock(&shared.copies).len());
    std::thread::sleep(Duration::from_secs(5));
    let imported = lock(&wakes).len() - before.0;
    let mut copies = lock(&shared.copies)[before.1..].to_vec();
    copies.sort();
    session.send(&Request::Shutdown);
    let (code, stderr) = wait(&mut child);
    import.join().expect("the import thread ends with the helper");
    let (sent, acked, dropped) = counts(&stderr);
    let rate = f64::from(u32::try_from(imported).unwrap_or(u32::MAX)) / 5.0;
    println!(
        "on {on}: animated {rate:.1} imported paints/s; import p50 {:.2} ms, p99 {:.2} ms, max {:.2} ms over {} paints; helper sent={sent} acked={acked} dropped={dropped}; load {}",
        percentile(&copies, 50), percentile(&copies, 99), percentile(&copies, 100), copies.len(), load()
    );
    assert_eq!(code, Some(0), "{stderr}");
    assert!(planted, "the planted colour on {on}");
    assert!(rate >= 30.0, "an animated page imported {rate:.1} paints a second on {on}");
    let _ = std::fs::remove_dir_all(&dir);
}

fn load() -> String { std::fs::read_to_string("/proc/loadavg").unwrap_or_default().split(' ').next().unwrap_or("?").to_owned() }

#[test]
fn a_real_page_lands_in_its_surface_beside_wayland() { a_real_page_lands_in_its_surface(None); }

#[test]
fn a_real_page_lands_in_its_surface_beside_an_x_display() {
    let Some(mut xvfb) = Xvfb::start() else { return };
    a_real_page_lands_in_its_surface(Some(&xvfb.display));
    xvfb.stop();
}

/// A private X server, no TCP, on a display number no server has.
///
/// Never `-displayfd` alone: Xvfb then scans from `:0` and binds a number
/// before it locks it, and beside a compositor's Xwayland that keeps no
/// abstract socket it replaces `:0`'s socket file, cutting the user's X
/// clients off. Named explicitly, the display is locked first, and
/// `-displayfd` only says when it is ready.
struct Xvfb {
    child: Child,
    display: String,
}

impl Xvfb {
    fn start() -> Option<Self> {
        let program = std::env::var_os("ROMACS_TEST_XVFB")
            .map(PathBuf::from)
            .or_else(|| std::env::split_paths(&std::env::var_os("PATH")?).map(|dir| dir.join("Xvfb")).find(|path| path.exists()));
        let Some(program) = program else {
            skip("no Xvfb (ROMACS_TEST_XVFB or PATH)");
            return None;
        };
        let guard = lock(&SPAWN);
        let display = free_x_display();
        let (mut ours, theirs, fd) = inheritable_pair();
        let child = Command::new(program)
            .args([display.as_str(), "-displayfd", &fd, "-screen", "0", "1920x1080x24", "-nolisten", "tcp"])
            .process_group(0)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn Xvfb");
        drop((theirs, guard));
        let mut number = String::new();
        ours.set_read_timeout(Some(BOUND)).expect("timeout");
        let mut byte = [0u8];
        while ours.read(&mut byte).expect("Xvfb's display number") == 1 && byte[0] != b'\n' {
            number.push(char::from(byte[0]));
        }
        let mut xvfb = Self { child, display };
        if xvfb.display != format!(":{}", number.trim()) {
            xvfb.stop();
            skip(&format!("Xvfb did not start on {}", xvfb.display));
            return None;
        }
        Some(xvfb)
    }

    /// Ask the server to end, so it removes its lock and socket, and wait.
    fn stop(&mut self) {
        let pid = rustix::process::Pid::from_raw(i32::try_from(self.child.id()).unwrap_or(0));
        if pid.is_none_or(|pid| rustix::process::kill_process(pid, rustix::process::Signal::TERM).is_err()) {
            let _ = self.child.kill();
        }
        let _ = self.child.wait();
    }
}

/// An X display number with neither a lock nor a socket, high enough to
/// stay clear of the user's servers.
fn free_x_display() -> String {
    let taken = |number: u32| Path::new(&format!("/tmp/.X{number}-lock")).exists() || Path::new(&format!("/tmp/.X11-unix/X{number}")).exists();
    let start = 3000 + std::process::id() % 3000;
    let number = (start..start + 3000).find(|number| !taken(*number)).expect("a free X display number");
    format!(":{number}")
}

impl Drop for Xvfb {
    fn drop(&mut self) { self.stop(); }
}
