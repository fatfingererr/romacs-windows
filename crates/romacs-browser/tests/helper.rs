//! The helper binary, run as a session runs it: staged beside a CEF
//! runtime, with a control socket.
//!
//! What needs a real CEF runs when `/usr/lib/cef/libcef.so` exists and says
//! `skipped:` otherwise. The ABI and loader refusals run everywhere: their
//! libcef is the build's stub, or none.

use std::io::{Read, Write};
use std::os::fd::AsFd;
use std::os::unix::net::UnixStream;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use romacs_browser_proto::stage::{self, Runtime};
use romacs_browser_proto::{PageEvent, PageState, Push, Request, Viewport, exit};
use romacs_record::{Decoder, Hello};

const CEF: &str = "/usr/lib/cef";
/// Bound on any one wait: CEF starts in about a second, and much later on a
/// loaded host.
const BOUND: Duration = Duration::from_mins(1);

fn helper() -> &'static Path { Path::new(env!("CARGO_BIN_EXE_romacs-browser")) }

/// A fresh directory for TEST under the target's scratch space, emptied of
/// the last run's.
fn scratch(test: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("romacs-browser").join(test);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("scratch directory");
    dir
}

fn cef() -> Option<Runtime> {
    let runtime = Runtime::at(Path::new(CEF));
    if runtime.is_none() {
        // Straight to stderr, which the test harness does not capture: a
        // skip must never read as a pass of the body.
        let _ = writeln!(std::io::stderr(), "skipped: no CEF at {CEF}");
    }
    runtime
}

/// Children spawned, and helpers staged, one at a time. The session's end
/// of a socket pair is inheritable only while its helper is being spawned,
/// so no other child keeps it open; and a helper being copied into its
/// staged directory is open for writing, so a child forked meanwhile holds
/// it open and its exec fails with ETXTBSY.
static SPAWN: Mutex<()> = Mutex::new(());

fn staged(runtime: &Runtime, root: &Path) -> PathBuf {
    let _guard = SPAWN.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    stage::stage(runtime, helper(), root).expect("staged")
}

/// The helper staged in DIR, run on PROFILE with a control socket, headless,
/// in a process group of its own, away from any display.
fn spawn(dir: &Path, profile: &Path) -> (Child, Session) {
    let (ours, theirs) = UnixStream::pair().expect("socket pair");
    let guard = SPAWN.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    rustix::io::fcntl_setfd(theirs.as_fd(), rustix::io::FdFlags::empty()).expect("inheritable");
    let fd = std::os::fd::AsRawFd::as_raw_fd(&theirs).to_string();
    let child = Command::new(dir.join(stage::HELPER))
        .args(["--control-fd", &fd, "--profile"])
        .arg(profile)
        .arg("--headless")
        .env_remove("DISPLAY")
        .env_remove("WAYLAND_DISPLAY")
        .env_remove("WAYLAND_SOCKET")
        .process_group(0)
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn the helper");
    drop(theirs);
    drop(guard);
    (child, Session::new(ours))
}

/// The test's side of the control socket.
struct Session {
    stream: UnixStream,
    decoder: Decoder,
    seq: u64,
}

impl Session {
    fn new(stream: UnixStream) -> Self {
        let mut bytes = Vec::new();
        Hello { epoch: 0, pid: std::process::id(), classes: vec![romacs_browser_proto::class()] }.record().encode_into(&mut bytes);
        let mut session = Self { stream, decoder: Decoder::default(), seq: 0 };
        session.stream.write_all(&bytes).expect("send the hello");
        session
    }

    fn send(&mut self, request: &Request) {
        let (kind, payload) = request.encode();
        self.seq += 1;
        let mut bytes = Vec::new();
        romacs_record::record::encode(self.seq, romacs_browser_proto::CLASS, kind, &payload, &mut bytes);
        self.stream.write_all(&bytes).expect("send a request");
    }

    /// The next record, the helper's hello included; `None` at EOF.
    fn record(&mut self, deadline: Instant) -> Option<romacs_record::Record> {
        let mut buffer = [0u8; 16 << 10];
        loop {
            if let Some(record) = self.decoder.pop().expect("well-formed records") {
                return Some(record);
            }
            let left = deadline.checked_duration_since(Instant::now()).expect("the helper answered within the bound");
            self.stream.set_read_timeout(Some(left)).expect("timeout");
            match self.stream.read(&mut buffer) {
                Ok(0) => return None,
                Ok(count) => self.decoder.push(&buffer[..count]),
                Err(error) => panic!("reading the control socket: {error}"),
            }
        }
    }

    /// Pushes until one that FOUND accepts, which is returned.
    fn until(&mut self, what: &str, mut found: impl FnMut(&Push) -> bool) -> Push {
        let deadline = Instant::now() + BOUND;
        loop {
            let record = self.record(deadline).unwrap_or_else(|| panic!("the helper closed the socket waiting for {what}"));
            if record.class != romacs_browser_proto::CLASS {
                assert!(Hello::read(&record).is_ok(), "a record of another class: {record:?}");
                continue;
            }
            let push = Push::decode(record.kind, &record.payload).expect("a push").expect("a known push");
            println!("push {push:?}");
            if found(&push) {
                return push;
            }
        }
    }
}

/// CHILD's status, within the bound; its stderr when it ends.
fn wait(child: &mut Child) -> (Option<i32>, String) {
    let deadline = Instant::now() + BOUND;
    let status = loop {
        if let Some(status) = child.try_wait().expect("wait") {
            break status;
        }
        assert!(Instant::now() < deadline, "the helper did not end within {BOUND:?}");
        std::thread::sleep(Duration::from_millis(20));
    };
    let mut stderr = String::new();
    child.stderr.take().map(|mut pipe| pipe.read_to_string(&mut stderr));
    (status.code(), stderr)
}

/// The processes of process group GROUP still alive.
fn group(group: u32) -> Vec<u32> {
    let Ok(entries) = std::fs::read_dir("/proc") else { return Vec::new() };
    entries
        .filter_map(|entry| entry.ok()?.file_name().to_str()?.parse::<u32>().ok())
        .filter(|pid| {
            std::fs::read_to_string(format!("/proc/{pid}/stat")).ok().and_then(|stat| {
                // pid (comm) state ppid pgrp ...: comm may hold spaces.
                let rest = &stat[stat.rfind(')')? + 2..];
                rest.split(' ').nth(2)?.parse::<u32>().ok()
            }) == Some(group)
        })
        .collect()
}

/// The sandboxed processes of process group GROUP, whose browser process is
/// BROWSER: each forked inside the sandbox's user namespace (not the
/// browser's) into a pid namespace of its own, as the sandboxed zygote forks
/// each renderer; the zygote itself, which made the namespace, is not one. Sandboxed means seccomp's filter mode, no new
/// privileges, and a network namespace of its own.
fn sandbox_report(group_id: u32, browser: u32) -> Vec<(u32, bool, String)> {
    let ns = |pid: u32, name: &str| std::fs::read_link(format!("/proc/{pid}/ns/{name}")).map(|link| link.display().to_string()).unwrap_or_default();
    let field = |status: &str, name: &str| status.lines().find_map(|line| line.strip_prefix(name)).map_or("?", str::trim).to_owned();
    group(group_id)
        .into_iter()
        .filter_map(|pid| {
            let status = std::fs::read_to_string(format!("/proc/{pid}/status")).ok()?;
            let parent = field(&status, "PPid:").parse::<u32>().ok()?;
            let renderer = ns(pid, "user") != ns(browser, "user") && ns(pid, "user") == ns(parent, "user") && ns(pid, "pid") != ns(parent, "pid");
            renderer.then(|| {
                let (seccomp, no_new_privs) = (field(&status, "Seccomp:"), field(&status, "NoNewPrivs:"));
                let own_net = ns(pid, "net") != ns(browser, "net");
                let sandboxed = seccomp == "2" && no_new_privs == "1" && own_net;
                (pid, sandboxed, format!("Seccomp {seccomp}, NoNewPrivs {no_new_privs}, own user and pid namespaces, own net namespace: {own_net}"))
            })
        })
        .collect()
}

fn fixture(dir: &Path, name: &str, title: &str) -> String {
    let path = dir.join(name);
    std::fs::write(&path, format!("<!doctype html><title>{title}</title><p>{title}</p>")).expect("fixture");
    format!("file://{}", path.display())
}

fn viewport() -> Viewport { Viewport { width: 800, height: 600, scale: 1.0 } }

#[test]
fn a_stub_libcef_is_refused_by_its_abi() {
    let dir = scratch("abi");
    let runtime = dir.join("runtime");
    std::fs::create_dir_all(&runtime).expect("runtime");
    std::fs::copy(env!("ROMACS_BROWSER_STUB_LIBCEF"), runtime.join("libcef.so")).expect("the stub");
    std::fs::write(runtime.join("icudtl.dat"), b"").expect("icu data");
    let staged = staged(&Runtime::at(&runtime).expect("a runtime"), &dir.join("staged"));
    let mut child = spawn(&staged, &dir.join("profile")).0;
    let (code, stderr) = wait(&mut child);
    println!("exit {code:?}: {stderr}");
    assert_eq!(code, Some(exit::ABI), "{stderr}");
    assert!(stderr.contains("does not serve CEF API 15100"), "{stderr}");
}

#[test]
fn no_libcef_stops_the_loader() {
    let dir = scratch("loader");
    {
        let _guard = SPAWN.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        std::fs::copy(helper(), dir.join(stage::HELPER)).expect("the helper alone");
    }
    let mut child = spawn(&dir, &dir.join("profile")).0;
    let (code, stderr) = wait(&mut child);
    println!("exit {code:?}: {stderr}");
    assert_eq!(code, Some(exit::LOADER), "{stderr}");
    assert!(stderr.contains("libcef.so"), "{stderr}");
}

#[test]
fn a_page_opens_answers_navigates_and_closes() {
    let Some(runtime) = cef() else { return };
    let dir = scratch("page");
    let staged = staged(&runtime, &dir.join("staged"));
    let (mut child, mut session) = spawn(&staged, &dir.join("profile"));
    let ready = session.until("Ready", |push| matches!(push, Push::Ready { .. }));
    assert!(matches!(&ready, Push::Ready { api: 15100, .. }), "{ready:?}");

    let first = fixture(&dir, "first.html", "First fixture");
    session.send(&Request::Open { page: 1, url: first, viewport: viewport(), hidden: false });
    session.until("the first title", |push| matches!(push, Push::State { page: 1, state: PageState { title, .. } } if title == "First fixture"));
    session.until("the first load", |push| matches!(push, Push::Event { page: 1, event: PageEvent::LoadFinished, .. }));

    session.send(&Request::Call { page: 1, request: 41, method: "Runtime.evaluate".into(), params: r#"{"expression":"1+1","returnByValue":true}"#.into() });
    let Push::Reply { ok, result, .. } = session.until("the reply", |push| matches!(push, Push::Reply { request: 41, .. })) else { unreachable!() };
    let value: serde_json::Value = serde_json::from_str(&result).expect("a JSON result");
    assert!(ok, "{result}");
    assert_eq!(value["result"]["value"], 2, "{result}");

    // A renderer being forked is in its namespaces a moment before its
    // seccomp filter: look again, within a bound, until every one has both.
    let pid = child.id();
    let deadline = Instant::now() + Duration::from_secs(10);
    let renderers = loop {
        let renderers = sandbox_report(pid, pid);
        if (!renderers.is_empty() && renderers.iter().all(|(_, sandboxed, _)| *sandboxed)) || Instant::now() > deadline {
            break renderers;
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    for (renderer, sandboxed, report) in &renderers {
        println!("sandbox: renderer {renderer} sandboxed={sandboxed}: {report}");
    }
    assert!(!renderers.is_empty() && renderers.iter().all(|(_, sandboxed, _)| *sandboxed), "renderers not sandboxed: {renderers:?}");

    let second = fixture(&dir, "second.html", "Second fixture");
    session.send(&Request::Navigate { page: 1, url: second });
    session.until("the second title", |push| matches!(push, Push::State { page: 1, state: PageState { title, .. } } if title == "Second fixture"));

    session.send(&Request::Close { page: 1 });
    session.until("Closed", |push| matches!(push, Push::Closed { page: 1 }));
    session.send(&Request::Shutdown);
    let (code, stderr) = wait(&mut child);
    println!("exit {code:?}: {stderr}");
    assert_eq!(code, Some(0), "{stderr}");
    let deadline = Instant::now() + Duration::from_secs(10);
    while !group(pid).is_empty() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(50));
    }
    assert_eq!(group(pid), Vec::<u32>::new(), "processes left in the helper's group");
}

#[test]
fn a_second_helper_on_a_profile_in_use_is_refused() {
    let Some(runtime) = cef() else { return };
    let dir = scratch("lock");
    let staged = staged(&runtime, &dir.join("staged"));
    let profile = dir.join("profile");
    let (mut first, mut session) = spawn(&staged, &profile);
    session.until("Ready", |push| matches!(push, Push::Ready { .. }));
    let (mut second, _second_session) = spawn(&staged, &profile);
    let (code, stderr) = wait(&mut second);
    println!("second exit {code:?}: {stderr}");
    assert_eq!(code, Some(exit::INIT), "{stderr}");
    assert!(stderr.contains("profile-locked:") && stderr.contains(&profile.display().to_string()), "{stderr}");
    session.send(&Request::Shutdown);
    assert_eq!(wait(&mut first).0, Some(0));
}
