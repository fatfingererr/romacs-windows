//! A live session's console on Windows (W32-CONSOLE-CONTROL): its close
//! ends the session as a hangup does, `kill-emacs` writing the checkpoint of
//! the unsaved text, which the next session recovers, within the five
//! seconds Windows gives. The editor runs on a pseudoconsole of this test's
//! own, so no console but that one is sent anything, and nothing else is
//! ended. Ctrl-C and Ctrl-Break are `host/process_windows.rs`'s test: a
//! pseudoconsole raises no Ctrl-C for a 0x03 written to it here. It opens an
//! editor window, so it runs only when asked for (`--ignored`).
#![cfg(windows)]
use alacritty_terminal::event::{VoidListener, WindowSize};
use alacritty_terminal::event_loop::{EventLoop, PtyTap};
use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::sync::FairMutex;
use alacritty_terminal::term::{Config, Term};
use alacritty_terminal::tty::{self, Options, Shell};
use alacritty_terminal::vte::ansi::Processor;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

struct Size;
impl Dimensions for Size {
    fn total_lines(&self) -> usize { 24 }
    fn screen_lines(&self) -> usize { 24 }
    fn columns(&self) -> usize { 80 }
}

/// Keeps what the editor writes on its console, to say on a failure.
struct Kept(Arc<Mutex<Vec<u8>>>);
impl PtyTap<VoidListener> for Kept {
    fn parse(&mut self, _: &mut Processor, _: &mut Term<VoidListener>, bytes: &[u8]) {
        self.0.lock().unwrap().extend_from_slice(bytes);
    }
}

/// The unsaved text, in a file of a name and in a folder that are not ASCII.
const TEXT: &str = "unsaved 未存的 text\n";

/// The live session's steps, from the environment so no word needs quoting:
/// checkpoints only at the end (an idle one would hold the text too); a note
/// when `kill-emacs`'s hook begins (first) and when it is done (last); the
/// file visited and changed; then READY.
const STEPS: &str = "(progn (setq romacs-checkpoint-idle-delay 3600) (require 'romacs-checkpoint) \
  (romacs-checkpoint-mode -1) (romacs-checkpoint-mode 1) \
  (add-hook 'kill-emacs-hook (lambda () (write-region \"begun\" nil (getenv \"T_BEGUN\") nil 'quiet))) \
  (add-hook 'kill-emacs-hook (lambda () (write-region \"done\" nil (getenv \"T_DONE\") nil 'quiet)) t) \
  (with-current-buffer (find-file-noselect (getenv \"T_FILE\")) (goto-char (point-max)) (insert (getenv \"T_TEXT\"))) \
  (write-region \"ready\" nil (getenv \"T_READY\") nil 'quiet))";

/// What the next session recovers of the file, on standard output.
const RECOVER: &str = "(progn (require 'romacs-checkpoint) (romacs-checkpoint-recover) \
  (princ (with-current-buffer (find-buffer-visiting (getenv \"T_FILE\")) (buffer-string))))";

fn wait(what: &str, seconds: u64, done: impl Fn() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(seconds);
    while !done() {
        assert!(Instant::now() < deadline, "{what}: not within {seconds} s");
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// Ends the editor should the test fail while it runs: no window stays.
struct Ends(Arc<alacritty_terminal::tty::Session>);
impl Drop for Ends {
    fn drop(&mut self) { self.0.kill(); }
}

#[test]
#[ignore = "opens an editor window: run with --ignored, on the owner's word"]
fn a_closed_console_s_text_is_recovered() {
    let folder = tempfile::Builder::new().prefix("romacs-console 控制台 ").tempdir().unwrap();
    let file = folder.path().join("筆記 note.txt");
    std::fs::write(&file, "on disk\n").unwrap();
    let (ready, begun, done) = (folder.path().join("ready"), folder.path().join("begun"), folder.path().join("done"));
    let env: Vec<(String, String)> = [
        ("HOME", folder.path().to_path_buf()), ("XDG_STATE_HOME", folder.path().join("state")),
        ("T_FILE", file.clone()), ("T_READY", ready.clone()), ("T_BEGUN", begun.clone()), ("T_DONE", done.clone()),
    ].into_iter().map(|(name, path)| (name.to_owned(), path.to_string_lossy().replace('\\', "/")))
        .chain([("T_TEXT".to_owned(), TEXT.to_owned())]).collect();
    let exe = env!("CARGO_BIN_EXE_romacs-vm-gui");
    let line = format!("\"{exe}\" -Q --loadup --geometry 640x400 --eval \"{}\"", STEPS.replace('"', "\\\""));
    let options = Options {
        shell: Some(Shell::new(line, Vec::new())),
        working_directory: Some(folder.path().into()),
        drain_on_exit: true,
        env: env.iter().cloned().collect(),
        escape_args: false,
    };
    let pty = tty::new(&options, WindowSize { num_cols: 80, num_lines: 24, cell_width: 1, cell_height: 1 }, 0).unwrap();
    let session = pty.session();
    let _ends = Ends(session.clone());
    let term = Arc::new(FairMutex::new(Term::new(Config::default(), &Size, VoidListener)));
    let mut events = EventLoop::new(term, VoidListener, pty, true, false).unwrap();
    let kept = Arc::new(Mutex::new(Vec::new()));
    events.set_tap(Box::new(Kept(kept.clone())));
    let running = events.spawn();
    wait("the editor's READY", 180, || ready.exists());

    // The console closes: Windows ends the process five seconds on, whatever it does.
    let closed = Instant::now();
    session.hang_up();
    wait("the editor's end after its console closed", 30, || running.is_finished());
    let took = closed.elapsed();
    let said = String::from_utf8_lossy(&kept.lock().unwrap()).into_owned();
    println!("ended {took:?} after the close; kill-emacs begun: {}, done: {}", begun.exists(), done.exists());
    assert!(begun.exists(), "kill-emacs never began, {took:?} after the close; the console said: {said}");
    assert!(done.exists(), "kill-emacs began, and its hook did not finish, {took:?} after the close; the console said: {said}");
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "on disk\n", "the file itself was written");

    // The next session gets the text back from the checkpoint the end wrote.
    let output = std::process::Command::new(exe).args(["-Q", "--batch", "--eval", RECOVER])
        .envs(env.iter().map(|(name, value)| (name.as_str(), value.as_str()))).output().unwrap();
    let recovered = String::from_utf8_lossy(&output.stdout);
    assert!(output.status.success(), "{recovered}{}", String::from_utf8_lossy(&output.stderr));
    assert_eq!(recovered, format!("on disk\n{TEXT}"), "{}", String::from_utf8_lossy(&output.stderr));
}
