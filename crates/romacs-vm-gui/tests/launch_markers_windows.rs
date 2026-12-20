//! `launch_markers.rs`'s promise on Windows: the launch markers
//! (`romacs_vm::host::LAUNCH_MARKERS`) are a process's own, so its Lisp does
//! not see them and no child it starts inherits them, by `call-process` or
//! by `make-process` on a pipe. A variable beside them passes through, so
//! each child's environment is read.
#![cfg(windows)]
#[path = "support/installed.rs"]
mod installed;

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
