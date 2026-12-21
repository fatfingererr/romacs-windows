//! C-g in `call-process`'s wait on Windows, with children that Windows has:
//! it ends the wait and the child with all it started; held, it lets the
//! child end by itself.
use super::*;
use std::os::windows::fs::OpenOptionsExt;
use std::path::Path;
use std::time::{Duration, Instant};

/// The arguments of `romacs--call-process-run` for cmd running SCRIPT, with
/// as much of an environment as ping needs.
fn cmd(script: &str) -> String {
    format!(r#"(list '("C:/Windows/System32/cmd.exe" "/d" "/c" {script:?}) '("SystemRoot=C:\\Windows" "PATH=C:\\Windows\\System32") "C:/" "NUL" nil nil t (cons nil nil))"#)
}

/// PRESSES, one after another, once FILE is there, as the child makes it.
fn press_once_there(signal: &Arc<QuitSignal>, file: &Path, presses: usize) -> std::thread::JoinHandle<Instant> {
    let (signal, file) = (signal.clone(), file.to_owned());
    std::thread::spawn(move || {
        let started = Instant::now();
        while !file.exists() {
            assert!(started.elapsed() < Duration::from_secs(20), "the child never began");
            std::thread::sleep(Duration::from_millis(10));
        }
        for _ in 0..presses {
            std::thread::sleep(Duration::from_millis(500));
            assert!(signal.interrupt());
        }
        Instant::now()
    })
}

/// The output of cmd's own child stays open while it runs, so no one can
/// have the file alone until both are gone. As on Unix, a child that the
/// interrupt ends, and one that goes on after it (ping says how far it is)
/// and takes a second C-g.
#[test]
fn a_quit_in_call_process_leaves_no_child_running() {
    for (child, presses) in [("waitfor /t 30 RomacsQuitTest", 1), ("ping -n 30 127.0.0.1", 2)] {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("said");
        let (mut vm, signal) = busy_vm();
        let call = prepare(&mut vm, "romacs--call-process-run", &cmd(&format!("{child} > {}", file.display())));
        let presser = press_once_there(&signal, &file, presses);
        let outcome = invoke(&mut vm, call);
        let pressed = presser.join().unwrap();
        assert!(quit_signalled(&mut vm, &outcome), "{child}: the wait did not quit");
        assert!(pressed.elapsed() < Duration::from_secs(10), "{child}: the wait outlasted the press: {:?}", pressed.elapsed());
        let alone = || std::fs::OpenOptions::new().read(true).share_mode(0).open(&file);
        while let Err(held) = alone() {
            assert!(pressed.elapsed() < Duration::from_secs(10), "{child}: what cmd started still runs: {held}");
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

#[test]
fn a_press_held_by_inhibit_quit_lets_the_child_end() {
    let dir = tempfile::tempdir().unwrap();
    let (file, done) = (dir.path().join("said"), dir.path().join("done"));
    let (mut vm, signal) = busy_vm();
    eval(&mut vm, "(setq inhibit-quit t)");
    let script = format!("ping -n 3 127.0.0.1 > {} & echo x > {}", file.display(), done.display());
    let call = prepare(&mut vm, "romacs--call-process-run", &cmd(&script));
    let presser = press_once_there(&signal, &file, 1);
    let outcome = invoke(&mut vm, call);
    presser.join().unwrap();
    assert!(!quit_signalled(&mut vm, &outcome), "the press ended the wait");
    assert!(done.exists(), "the wait ended with the child");
    assert_ne!(vm.quit_variables()[0], Value::NIL, "inhibit-quit holds the press in quit-flag");
}
