//! `launch_markers.rs`'s promise on Windows: the launch markers
//! (`romacs_vm::host::LAUNCH_MARKERS`) are a process's own, so its Lisp does
//! not see them and no child it starts inherits them, by `call-process` or
//! by `make-process` on a pipe, or a terminal's shell. A variable beside them
//! passes through, so each child's environment is read.
#![cfg(windows)]
#[path = "support/installed.rs"]
mod installed;
#[path = "../../romacs-vm/tests/support/own_test.rs"]
mod own_test;
use romacs_vm::{TerminalHost, TerminalPublication};
use romacs_vm_gui::terminal::service::Service;
use std::time::{Duration, Instant};

/// Markers that change nothing in a `--batch` session that builds no world.
const MARKERS: [&str; 2] = ["ROMACS_WORLD_LOCK_FD", "ROMACS_COMPILE_PARENT"];

/// Each child's environment, after a line naming how it was started.
const CHILDREN: &str = r#"(princ (concat "getenv " (prin1-to-string (list (getenv "ROMACS_WORLD_LOCK_FD") (getenv "ROMACS_COMPILE_PARENT"))) "\n"
  "== call-process\n" (with-temp-buffer (call-process "cmd" nil t nil "/d" "/c" "set") (buffer-string))
  "== pipe\n" (let* ((out "")
                     (p (make-process :name "env" :command '("cmd" "/d" "/c" "set") :connection-type 'pipe
                                      :filter (lambda (_ s) (setq out (concat out s))))))
                (while (process-live-p p) (accept-process-output p 0.1))
                (accept-process-output nil 0.1)
                out)))"#;

#[test]
fn lisp_and_its_children_see_no_launch_marker() {
    let home = std::env::temp_dir().join(format!("romacs-launch-markers-{}", std::process::id()));
    std::fs::create_dir_all(&home).unwrap();
    let output = std::process::Command::new(installed::romacs())
        .args(["--batch", "--eval", CHILDREN]).env("HOME", &home)
        .env(MARKERS[0], "999").env(MARKERS[1], std::process::id().to_string()).env("ROMACS_MARKER_PROBE", "passes")
        .output().unwrap();
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    let text = String::from_utf8_lossy(&output.stdout);
    assert!(text.starts_with("getenv (nil nil)"), "Lisp sees a launch marker: {text}");
    let parts: Vec<&str> = text.split("== ").collect();
    assert_eq!(parts.len(), 3, "{text}");
    for part in &parts[1..] {
        let (what, environment) = part.split_once('\n').unwrap();
        let lines: Vec<&str> = environment.lines().map(str::trim_end).collect();
        assert!(lines.contains(&"ROMACS_MARKER_PROBE=passes"), "{what}: its environment was not read: {environment}");
        for marker in MARKERS {
            assert!(!lines.iter().any(|line| line.starts_with(&format!("{marker}="))), "{what} inherited {marker}: {environment}");
        }
    }
    std::fs::remove_dir_all(&home).unwrap();
}

/// Set in the test binary run again, with the markers, for the terminal's
/// shell: the host process is then this one.
const IN_CHILD: &str = "ROMACS_MARKER_TERMINAL_CHILD";

#[test]
fn the_terminal_shell_inherits_no_launch_marker() {
    if std::env::var_os(IN_CHILD).is_none() {
        let test = own_test::name(module_path!(), "the_terminal_shell_inherits_no_launch_marker");
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", &test, "--nocapture", "--test-threads", "1"]).env(IN_CHILD, "1")
            .env(MARKERS[0], "999").env(MARKERS[1], std::process::id().to_string()).env("ROMACS_MARKER_PROBE", "passes")
            .output().unwrap();
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(output.status.success(), "{stdout}{}", String::from_utf8_lossy(&output.stderr));
        // A name that selected nothing would pass with no test run.
        assert!(stdout.contains("test result: ok. 1 passed"), "the child ran no test: {stdout}");
        return;
    }
    let mut service = Service::new();
    let id = service.create("cmd", "c:/", 200, 60).unwrap();
    service.send(id, b"set ROMACS_ & exit\r").unwrap();
    let deadline = Instant::now() + Duration::from_secs(30);
    let text = loop {
        let _ = service.ready().recv_timeout(Duration::from_millis(20));
        service.changed_sessions();
        if let TerminalPublication::Delta(batch) = service.publication(id).unwrap() {
            service.published(id, batch.revision, true).unwrap();
        }
        if !service.input_state(id).unwrap().running {
            break service.projected_text(id).unwrap();
        }
        assert!(Instant::now() < deadline, "the shell did not end: {}", service.projected_text(id).unwrap());
    };
    assert!(text.lines().any(|line| line.trim_end() == "ROMACS_MARKER_PROBE=passes"), "its environment was not read: {text}");
    for marker in MARKERS {
        assert!(!text.lines().any(|line| line.starts_with(&format!("{marker}="))), "the terminal's shell inherited {marker}: {text}");
    }
}
