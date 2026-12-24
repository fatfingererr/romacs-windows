//! What a `child` supervisor's harness leaves running on Windows ends when
//! that supervisor ends, even one that ends by itself, as the editor lets
//! its own job for the supervisor go then (`host_windows.rs`, `own_harness`).
//! The harness and what it leaves are this test program run again, and the
//! leftover holds a file no other process may open while it lives: nothing
//! else is looked for or ended.
#![cfg(windows)]
use std::os::windows::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// What this test program is when run again: `harness` or `leftover`.
const ROLE: &str = "ROMACS_LEFTOVER_ROLE";
/// The file the leftover holds.
const HELD: &str = "ROMACS_LEFTOVER_HELD";
const TEST: &str = "a_harness_s_leftovers_end_with_its_stdio_supervisor";

/// This test program, run again as ROLE about HELD.
fn again(role: &str, held: &Path) -> Command {
    let mut command = Command::new(std::env::current_exe().unwrap());
    command.args(["--exact", TEST, "--nocapture", "--test-threads", "1"]).env(ROLE, role).env(HELD, held);
    command
}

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

/// Ends the supervisor should the test fail before it ended by itself.
struct Ends(Option<std::process::Child>);
impl Drop for Ends {
    fn drop(&mut self) {
        if let Some(child) = &mut self.0 { let _ = child.kill(); }
    }
}

#[test]
fn a_harness_s_leftovers_end_with_its_stdio_supervisor() {
    let held = std::env::var_os(HELD).map(PathBuf::from);
    match (std::env::var(ROLE).as_deref(), held) {
        // Held while it lives; it ends by itself in a minute should nothing end it.
        (Ok("leftover"), Some(held)) => {
            let _file = std::fs::OpenOptions::new().write(true).create_new(true).share_mode(0).open(held).unwrap();
            std::thread::sleep(Duration::from_mins(1));
            return;
        }
        // Starts the leftover, then ends by itself while it runs.
        (Ok("harness"), Some(held)) => {
            #[expect(clippy::zombie_processes, reason = "the harness ends while what it started runs on: what the test is about")]
            let _leftover = again("leftover", &held).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap();
            assert!(wait("the leftover's start", 60, || held.exists()));
            return;
        }
        _ => {}
    }
    let place = std::env::temp_dir().join(format!("romacs-leftovers-{}", std::process::id()));
    let (session, held) = (place.join("session"), place.join("held"));
    std::fs::create_dir_all(&session).unwrap();
    let mut host = Ends(Some(Command::new(env!("CARGO_BIN_EXE_romacs-agent-host"))
        .arg("--dir").arg(&session).args(["--stdio", "--"])
        .arg(std::env::current_exe().unwrap()).args(["--exact", TEST, "--nocapture", "--test-threads", "1"])
        .env(ROLE, "harness").env(HELD, &held)
        .stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::piped()).spawn().unwrap()));
    assert!(wait("the leftover's start", 60, || held.exists()));
    // The harness ends by itself, then its supervisor: the editor is still there.
    let running = host.0.as_mut().unwrap();
    assert!(wait("the supervisor's end", 60, || running.try_wait().unwrap().is_some()), "the supervisor did not end");
    let ended = host.0.take().unwrap().wait_with_output().unwrap();
    assert!(ended.status.success(), "{}", String::from_utf8_lossy(&ended.stderr));
    let gone = wait("the leftover's end", 10, || std::fs::remove_file(&held).is_ok());
    let _ = std::fs::remove_dir_all(&place);
    assert!(gone, "what the harness left running outlived its supervisor");
}
