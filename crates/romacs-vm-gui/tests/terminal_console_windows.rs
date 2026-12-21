//! The pseudoconsole behind a terminal's helper, driven by Alacritty's event
//! loop as the helper drives it (crates/vendor/alacritty-terminal/ROMACS.md),
//! but with a parser slower than the program. A fast one keeps nothing waiting
//! and hides what is lost, or never asked for again, when something does wait.
#![cfg(windows)]
use alacritty_terminal::event::{VoidListener, WindowSize};
use alacritty_terminal::event_loop::{EventLoop, EventLoopSender, Msg, PtyTap};
use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::sync::FairMutex;
use alacritty_terminal::term::{Config, Term};
use alacritty_terminal::tty::{self, ChildEvent, EventedPty, EventedReadWrite, Options, Session, Shell};
use alacritty_terminal::vte::ansi::Processor;
use std::io::Read;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

struct Size;
impl Dimensions for Size {
    fn total_lines(&self) -> usize { 24 }
    fn screen_lines(&self) -> usize { 24 }
    fn columns(&self) -> usize { 80 }
}

/// Keeps what it is given, and takes its time.
struct Slow(Arc<Mutex<Vec<u8>>>, Duration);
impl PtyTap<VoidListener> for Slow {
    fn parse(&mut self, _: &mut Processor, _: &mut Term<VoidListener>, bytes: &[u8]) {
        self.0.lock().unwrap().extend_from_slice(bytes);
        std::thread::sleep(self.1);
    }
}

struct Running {
    said: Arc<Mutex<Vec<u8>>>,
    session: Arc<Session>,
    channel: EventLoopSender,
    done: std::thread::JoinHandle<()>,
}

/// cmd.exe given REST, in FOLDER, on a pseudoconsole.
fn console(rest: &str, folder: &Path) -> tty::Pty {
    let program = std::env::var("ComSpec").unwrap();
    let options = Options {
        shell: Some(Shell::new(format!("\"{program}\" {rest}"), Vec::new())),
        working_directory: Some(folder.into()),
        drain_on_exit: true,
        env: [("ROMACS_PROBE".to_owned(), "漢".to_owned())].into(),
        escape_args: false,
    };
    tty::new(&options, WindowSize { num_cols: 80, num_lines: 24, cell_width: 1, cell_height: 1 }, 0).unwrap()
}

/// `console`, its output read with PAUSE after each piece.
fn cmd(rest: &str, folder: &Path, pause: u64) -> Running {
    run(console(rest, folder), pause)
}

fn run(pty: tty::Pty, pause: u64) -> Running {
    let session = pty.session();
    let term = Arc::new(FairMutex::new(Term::new(Config::default(), &Size, VoidListener)));
    let mut events = EventLoop::new(term, VoidListener, pty, true, false).unwrap();
    let said = Arc::default();
    events.set_tap(Box::new(Slow(Arc::clone(&said), Duration::from_millis(pause))));
    let channel = events.channel();
    let thread = events.spawn();
    Running { said, session, channel, done: std::thread::spawn(move || drop(thread.join())) }
}

impl Running {
    fn said(&self) -> String {
        String::from_utf8_lossy(&self.said.lock().unwrap()).into_owned()
    }

    fn wait(&self, what: &str, ready: impl Fn(&Self) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(40);
        while !ready(self) {
            let said = self.said();
            assert!(Instant::now() < deadline, "{what}, after {} bytes: ...{:?}", said.len(), &said[said.ceil_char_boundary(said.len().saturating_sub(200))..]);
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

/// A folder with a file of COUNT numbered lines, each of 64 bytes.
fn long(count: usize) -> tempfile::TempDir {
    let folder = tempfile::tempdir().unwrap();
    let lines: String = (1..=count).map(|n| format!("line-{n:05}. {}\r\n", "x".repeat(50))).collect();
    std::fs::write(folder.path().join("long.txt"), lines).unwrap();
    folder
}

fn all_there(said: &str, count: usize) {
    let had: std::collections::HashSet<usize> = said.split("line-").filter_map(|rest| rest.split('.').next()?.parse().ok()).collect();
    let missing: Vec<usize> = (1..=count).filter(|n| !had.contains(n)).collect();
    assert!(missing.is_empty(), "{} of {count} lines missing, from {:?}; {} bytes came", missing.len(), missing.first(), said.len());
}

/// The last of a burst is read with nothing else to wake the reader: no key,
/// no size, no end.
#[test]
fn a_slow_reader_is_called_back_for_the_rest() {
    let folder = long(20_000);
    let shell = cmd("/d /k type long.txt", folder.path(), 40);
    shell.wait("the last line", |shell| shell.said().contains("line-20000."));
    all_there(&shell.said(), 20_000);
    shell.session.hang_up();
    shell.wait("its end", |shell| shell.done.is_finished());
}

/// One gone before the event loop listens is told of too: a machine under load
/// has that of a command that does little.
#[test]
fn a_shell_that_ended_before_anyone_listened_has_ended() {
    let folder = tempfile::tempdir().unwrap();
    let pty = console("/d /c echo EARLY", folder.path());
    let session = pty.session();
    let deadline = Instant::now() + Duration::from_secs(20);
    while session.is_alone() {
        assert!(Instant::now() < deadline, "the shell did not end");
        std::thread::sleep(Duration::from_millis(10));
    }
    // Its process has gone; now the wait on it has had its time too.
    std::thread::sleep(Duration::from_millis(500));
    let shell = run(pty, 0);
    shell.wait("its end", |shell| shell.done.is_finished());
    assert!(shell.said().contains("EARLY"));
}

/// Past the longest side a console lives through, it would end, and its shell with it.
#[test]
fn a_size_past_the_largest_is_the_largest() {
    let folder = tempfile::tempdir().unwrap();
    let shell = cmd("/d /q", folder.path(), 0);
    shell.wait("a prompt", |shell| shell.said().contains('>'));
    shell.channel.send(Msg::Resize(WindowSize { num_cols: 40_000, num_lines: 10, cell_width: 1, cell_height: 1 })).unwrap();
    shell.channel.send(Msg::Input(b"mode con\r".into())).unwrap();
    shell.wait("the largest", |shell| shell.said().contains("32766"));
    shell.session.hang_up();
    shell.wait("its end", |shell| shell.done.is_finished());
}

#[test]
fn a_slow_reader_has_all_a_shell_wrote_before_it_ended() {
    let folder = long(20_000);
    let shell = cmd("/d /c type long.txt", folder.path(), 40);
    shell.wait("its end", |shell| shell.done.is_finished());
    all_there(&shell.said(), 20_000);
}

/// A shell's end is the terminal's only once its output is read to the end.
/// An older Windows writes the last of it when the console is closed, which
/// only that end does; this one hides it, so the order itself is asked for.
#[test]
fn the_end_is_not_told_before_the_output_is_read() {
    let folder = tempfile::tempdir().unwrap();
    let mut pty = console("/d /c echo LAST& exit 3", folder.path());
    let session = pty.session();
    let ended = Instant::now() + Duration::from_secs(20);
    while session.is_alone() {
        assert!(Instant::now() < ended, "the shell did not end");
        std::thread::sleep(Duration::from_millis(10));
    }
    let until = Instant::now() + Duration::from_millis(700);
    while Instant::now() < until {
        assert_eq!(pty.next_child_event(), None, "told with its output unread");
        std::thread::sleep(Duration::from_millis(10));
    }
    let (mut said, mut piece) = (Vec::new(), [0; 4096]);
    let told = loop {
        let count = pty.reader().read(&mut piece).unwrap();
        said.extend_from_slice(&piece[..count]);
        if let Some(told) = pty.next_child_event() {
            break told;
        }
        assert!(Instant::now() < ended, "never told: {:?}", String::from_utf8_lossy(&said));
    };
    assert!(matches!(told, ChildEvent::Exited(Some(status)) if status.code() == Some(3)), "{told:?}");
    assert!(String::from_utf8_lossy(&said).contains("LAST"));
}

/// Closing under full output, with a reader that barely reads, and sizes asked
/// for before, during and after: it ends, and nothing waits for ever.
#[test]
fn a_console_is_closed_while_its_output_waits() {
    let folder = long(50_000);
    let shell = cmd("/d /k type long.txt", folder.path(), 40);
    shell.wait("output", |shell| shell.said().contains("line-00100."));
    let size = |lines| Msg::Resize(WindowSize { num_cols: 80, num_lines: lines, cell_width: 1, cell_height: 1 });
    for lines in 10..20 {
        shell.channel.send(size(lines)).unwrap();
    }
    shell.session.hang_up();
    let _ = shell.channel.send(size(30));
    shell.wait("its end", |shell| shell.done.is_finished());
    assert!(!shell.session.is_alone());
    shell.session.hang_up();
    shell.session.kill();
}

#[test]
fn a_shell_is_alone_until_it_runs_something_and_hears_its_environment() {
    let folder = tempfile::tempdir().unwrap();
    let shell = cmd("/d /q", folder.path(), 0);
    shell.wait("a prompt", |shell| shell.said().contains('>'));
    assert!(shell.session.is_alone());
    shell.channel.send(Msg::Input(b"ping -n 100 127.0.0.1\r".into())).unwrap();
    // One that is not on the console yet does not hear it.
    shell.wait("a program", |shell| !shell.session.is_alone() && shell.said().contains("TTL"));
    shell.channel.send(Msg::Input(b"\x03".into())).unwrap();
    shell.wait("the shell alone again", |shell| shell.session.is_alone());
    shell.channel.send(Msg::Input(b"echo [%ROMACS_PROBE%]\r".into())).unwrap();
    shell.wait("its environment", |shell| shell.said().contains("[漢]"));
    shell.session.kill();
    shell.wait("its end", |shell| shell.done.is_finished());
}

/// What cannot be started is an error, at once and each time.
#[test]
fn a_program_that_cannot_start_is_an_error() {
    let window = WindowSize { num_cols: 80, num_lines: 24, cell_width: 1, cell_height: 1 };
    for (program, folder) in [("\"c:\\no such\\program.exe\"", "c:\\"), ("\"c:\\windows\\system32\\cmd.exe\"", "c:\\no such folder")] {
        let options = Options { shell: Some(Shell::new(program.into(), Vec::new())), working_directory: Some(folder.into()), ..Options::default() };
        for _ in 0..20 {
            assert!(tty::new(&options, window, 0).is_err(), "{program} {folder}");
        }
    }
}
