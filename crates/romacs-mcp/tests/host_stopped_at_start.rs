//! A Stop given while a session's supervisor starts holds: the supervisor
//! finds the session's `stopped` mark once it holds the session's lock and
//! starts no harness (`host.rs`, `stopped_since_launch`).  The editor takes
//! the mark away before it launches a supervisor, so a mark found then was
//! written after the launch.  The race is made by the lock itself: the test
//! holds `host.lock`, so the real supervisor waits for it as it waits behind
//! another supervisor of the session, for as long as the test likes.  The
//! harness is this test program run again, and its start is a file it makes.
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

/// Set in the harness: the file it makes as it starts.
const STARTED: &str = "ROMACS_STOPPED_AT_START_FILE";

fn harness_role() -> Option<PathBuf> { std::env::var_os(STARTED).map(PathBuf::from) }

/// The harness: say it started, then end.
fn harness(started: &Path) { std::fs::write(started, b"started").unwrap(); }

fn wait(what: &str, seconds: u64, mut done: impl FnMut() -> bool) -> bool {
    let deadline = Instant::now() + Duration::from_secs(seconds);
    while !done() {
        if Instant::now() > deadline {
            eprintln!("{what}: not within {seconds} s");
            return false;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    true
}

/// Ends the supervisor should a test fail before it ended by itself.
struct Ends(Option<Child>);
impl Drop for Ends {
    fn drop(&mut self) {
        if let Some(child) = &mut self.0 { let _ = child.kill(); }
    }
}

/// A place of the test's own: the session's directory, the supervisor's
/// endpoint, and the harness's start file.
struct Place { root: PathBuf, session: PathBuf, socket: PathBuf, started: PathBuf }
impl Place {
    fn new(name: &str) -> Place {
        let root = std::env::temp_dir().join(format!("romacs-stopped-at-start-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let session = root.join("session");
        std::fs::create_dir_all(&session).unwrap();
        Place { socket: root.join("run").join("host.sock"), started: root.join("started"), session, root }
    }
    /// The real supervisor of the session, its harness this program run again as TEST.
    fn supervisor(&self, test: &str) -> Ends {
        Ends(Some(Command::new(env!("CARGO_BIN_EXE_romacs-agent-host"))
            .arg("--dir").arg(&self.session).arg("--socket").arg(&self.socket).arg("--")
            .arg(std::env::current_exe().unwrap()).args(["--exact", test, "--nocapture", "--test-threads", "1"])
            .env(STARTED, &self.started)
            .stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped()).spawn().unwrap()))
    }
}
impl Drop for Place {
    fn drop(&mut self) { let _ = std::fs::remove_dir_all(&self.root); }
}

/// SUPERVISOR's end: (it ended within SECONDS with success, its stderr).
fn ended(supervisor: &mut Ends, seconds: u64) -> (bool, String) {
    let running = supervisor.0.as_mut().unwrap();
    if !wait("the supervisor's end", seconds, || running.try_wait().unwrap().is_some()) { return (false, String::new()); }
    let output = supervisor.0.take().unwrap().wait_with_output().unwrap();
    (output.status.success(), String::from_utf8_lossy(&output.stderr).into_owned())
}

#[test]
fn a_supervisor_stopped_while_it_waits_for_its_lock_starts_no_harness() {
    if let Some(started) = harness_role() { return harness(&started); }
    let place = Place::new("lock");
    // The test holds the session's lock: the supervisor waits for it.
    let lock = std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(place.session.join("host.lock")).unwrap();
    lock.lock().unwrap();
    let mut supervisor = place.supervisor("a_supervisor_stopped_while_it_waits_for_its_lock_starts_no_harness");
    std::thread::sleep(Duration::from_secs(1));
    assert!(supervisor.0.as_mut().unwrap().try_wait().unwrap().is_none(), "the supervisor did not wait for the lock");
    assert!(!place.started.exists(), "a harness started while the lock was held");
    // Its user's Stop, as the editor writes it, then the lock let go.
    std::fs::write(place.session.join("stopped"), b"").unwrap();
    drop(lock);
    let (success, stderr) = ended(&mut supervisor, 30);
    assert!(success, "{stderr}");
    std::thread::sleep(Duration::from_millis(500));
    assert!(!place.started.exists(), "the harness started after the Stop");
    assert!(!place.socket.exists(), "its endpoint was left");
}

#[test]
fn a_supervisor_put_to_sleep_since_its_launch_starts_no_harness() {
    if let Some(started) = harness_role() { return harness(&started); }
    let place = Place::new("reaped");
    std::fs::write(place.session.join("stopped"), b"reaped").unwrap();
    let mut supervisor = place.supervisor("a_supervisor_put_to_sleep_since_its_launch_starts_no_harness");
    let (success, stderr) = ended(&mut supervisor, 30);
    assert!(success, "{stderr}");
    assert!(!place.started.exists(), "the harness started after the reaper's mark");
    assert!(!place.socket.exists(), "its endpoint was left");
}

#[test]
fn a_supervisor_not_stopped_starts_its_harness() {
    if let Some(started) = harness_role() { return harness(&started); }
    let place = Place::new("run");
    let mut supervisor = place.supervisor("a_supervisor_not_stopped_starts_its_harness");
    assert!(wait("the harness's start", 60, || place.started.exists()), "no harness started");
    let (success, stderr) = ended(&mut supervisor, 60);
    assert!(success, "{stderr}");
}
