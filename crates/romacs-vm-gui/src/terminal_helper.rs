//! A terminal's helper process: `romacs-vm-gui --terminal-helper SHELL`.
//!
//! One process per terminal, for the terminal's whole life: the pty, the
//! shell (its child: Alacritty forks it), the emulator and its reader
//! thread. It is spawned through the session's keeper, or by a session
//! without one, with one descriptor of its own: 3, a control socket.
//!
//! A session attaches by passing one end of a fresh socketpair over the
//! control socket. That conversation carries records (`terminal_proto.rs`);
//! the newest conversation replaces any older one, so a session that died
//! in the middle of a record leaves nothing its successor could misread.
//! With no conversation the helper goes on reading the pty and emulating:
//! the shell never blocks on a session that is away, and what it printed is
//! in the grid when one comes.
//!
//! The end of the control socket is the helper's end: every holder of the
//! other side (the keeper, or the one session) has closed it.

use std::borrow::Cow;
use std::collections::HashMap;
use std::io::Write;
use std::os::fd::{AsFd, FromRawFd, OwnedFd};
use std::os::unix::net::UnixStream;
use std::sync::{Arc, mpsc};

use alacritty_terminal::event::{Event, EventListener, WindowSize};
use alacritty_terminal::event_loop::{EventLoop, EventLoopSender, Msg};
use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::{Column, Line};
use alacritty_terminal::sync::FairMutex;
use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::term::{Config, TermMode};
use alacritty_terminal::vte::ansi::{Color, NamedColor, Rgb};
use alacritty_terminal::{Term, tty};
use romacs_record::{Decoder, Hello, Reader, channel, record};

use crate::terminal_proto::{self as proto, Cell, Push, Row, kind};
use crate::terminal_publication::Publisher;

/// The control socket's descriptor in a helper.
pub const CONTROL: i32 = 3;

/// The pty's slave end in a helper whose spawner made the pty, so that the
/// keeper holds the master too and the terminal's pty outlives a helper.
/// The first session to open the terminal passes the master.
pub const SLAVE: i32 = 4;

/// A flag bit Alacritty does not define, set on the first cell of the
/// newest history line at each push. Lines enter history only below it and
/// history is never rewritten, so its distance from the bottom at the next
/// push is exactly how many lines scrolled in. It is never sent.
const MARK: u16 = 1 << 15;

/// What wakes the helper's one loop.
enum Wake {
    /// The emulator has news.
    Terminal,
    Conversation(UnixStream),
    Record(u64, record::Record, Vec<OwnedFd>),
    Written(u64),
    Gone(u64),
    ControlClosed,
}

#[derive(Clone)]
struct Listener(mpsc::Sender<Event>, crossbeam_channel::Sender<()>);

impl EventListener for Listener {
    fn send_event(&self, event: Event) {
        if matches!(event, Event::PtyWrite(_) | Event::TextAreaSizeRequest(_) | Event::ColorRequest(_, _) | Event::Exit) {
            let _ = self.0.send(event);
        }
        let _ = self.1.try_send(());
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Size(u16, u16);

impl Dimensions for Size {
    fn total_lines(&self) -> usize { usize::from(self.1) }
    fn screen_lines(&self) -> usize { usize::from(self.1) }
    fn columns(&self) -> usize { usize::from(self.0) }
}

impl Size {
    fn window(self) -> WindowSize { WindowSize { num_cols: self.0, num_lines: self.1, cell_width: 1, cell_height: 1 } }

    fn checked(columns: u16, rows: u16) -> Result<Self, String> {
        if columns < 2 || rows == 0 { Err("Terminal dimensions require at least two columns and one row".into()) } else { Ok(Self(columns, rows)) }
    }
}

/// The pty, the shell and the emulator.
struct Terminal {
    term: Arc<FairMutex<Term<Listener>>>,
    channel: EventLoopSender,
    events: mpsc::Receiver<Event>,
    finished: mpsc::Receiver<()>,
    running: bool,
    size: Size,
    child: Option<OwnedFd>,
    /// A duplicate of the pty's master, and the shell's pid.
    foreground: Option<(std::fs::File, i32)>,
    /// What the last push described, to tell what the next must carry.
    pushed: Option<Pushed>,
}

struct Pushed {
    size: Size,
    alternate: bool,
    /// Whether a history line was marked.
    marked: bool,
}

/// A history line by its distance above the screen.
fn back(lines: usize) -> Line { Line(-i32::try_from(lines).unwrap_or(i32::MAX)) }

fn narrow<T: TryFrom<usize> + Default>(value: usize) -> T { T::try_from(value).unwrap_or_default() }

/// What a program is told a colour is, when it asks and set none itself.
fn default_rgb(index: usize) -> Rgb {
    let [r, g, b] = proto::default_color(index);
    Rgb { r, g, b }
}

/// A grid line as it is sent: cells up to the last that is not a default
/// blank, without the mark.
fn row_of(row: &alacritty_terminal::grid::Row<alacritty_terminal::term::cell::Cell>, columns: usize) -> Row {
    let plain = |cell: &alacritty_terminal::term::cell::Cell| {
        cell.c == ' ' && cell.fg == Color::Named(NamedColor::Foreground) && cell.bg == Color::Named(NamedColor::Background)
            && cell.flags.bits() & !MARK == 0 && cell.zerowidth().is_none()
    };
    let mut end = columns;
    while end > 0 && plain(&row[Column(end - 1)]) { end -= 1; }
    (0..end).map(|column| {
        let cell = &row[Column(column)];
        Cell { c: cell.c, zero_width: cell.zerowidth().map(<[char]>::to_vec).unwrap_or_default(), fg: cell.fg, bg: cell.bg,
               flags: Flags::from_bits_truncate(cell.flags.bits() & !MARK) }
    }).collect()
}

impl Terminal {
    fn start(shell: &str, size: Size, wake: crossbeam_channel::Sender<()>, kept: Option<(OwnedFd, OwnedFd)>) -> Result<Self, String> {
        let (events_tx, events) = mpsc::channel();
        let listener = Listener(events_tx, wake.clone());
        let term = Arc::new(FairMutex::new(Term::new(Config { scrolling_history: 10_000, ..Config::default() }, &size, listener.clone())));
        let mut env = HashMap::new();
        env.insert("TERM".into(), "xterm-256color".into());
        env.insert("COLORTERM".into(), "truecolor".into());
        let shell = if shell.is_empty() {
            std::env::var("SHELL").ok().filter(|s| !s.is_empty()).unwrap_or_else(|| "/bin/sh".into())
        } else { shell.into() };
        let options = tty::Options { shell: Some(tty::Shell::new(shell, vec!["-i".into()])), working_directory: std::env::current_dir().ok(),
                                     drain_on_exit: true, env };
        let pty = match kept {
            Some((master, slave)) => {
                let _ = rustix::termios::tcsetwinsize(&master, rustix::termios::Winsize { ws_row: size.1, ws_col: size.0, ws_xpixel: 0, ws_ypixel: 0 });
                tty::from_fd(&options, 0, master, slave)
            }
            None => tty::new(&options, size.window(), 0),
        }.map_err(|e| e.to_string())?;
        let shell_pid = pty.child().id().cast_signed();
        let foreground = pty.file().try_clone().ok().map(|master| (master, shell_pid));
        let shell = rustix::process::Pid::from_raw(shell_pid).ok_or("the shell has no pid")?;
        let child = rustix::process::pidfd_open(shell, rustix::process::PidfdFlags::empty()).map_err(|e| e.to_string())?;
        let event_loop = EventLoop::new(term.clone(), listener, pty, true, false).map_err(|e| e.to_string())?;
        let channel = event_loop.channel();
        let handle = event_loop.spawn();
        let (done, finished) = mpsc::channel();
        std::thread::spawn(move || {
            drop(handle.join());
            let _ = done.send(());
            let _ = wake.try_send(());
        });
        Ok(Self { term, channel, events, finished, running: true, size, child: Some(child), foreground, pushed: None })
    }

    fn input(&self, bytes: Vec<u8>) {
        if !bytes.is_empty() { let _ = self.channel.send(Msg::Input(Cow::Owned(bytes))); }
    }

    /// Answer what the program asked the terminal, and note the shell's end.
    fn events(&mut self) {
        while let Ok(event) = self.events.try_recv() {
            match event {
                Event::PtyWrite(text) => self.input(text.into_bytes()),
                Event::TextAreaSizeRequest(format) => self.input(format(self.size.window()).into_bytes()),
                Event::ColorRequest(index, format) => {
                    let color = {
                        let term = self.term.lock();
                        if index < proto::COLORS { term.colors()[index].unwrap_or_else(|| default_rgb(index)) } else { default_rgb(index) }
                    };
                    self.input(format(color).into_bytes());
                }
                Event::Exit => self.running = false,
                _ => {}
            }
        }
        if self.finished.try_recv().is_ok() { self.running = false; }
    }

    fn resize(&mut self, size: Size, publisher: Option<&mut Publisher>) {
        if !self.running || size == self.size { return; }
        let mut term = self.term.lock();
        if self.channel.send(Msg::Resize(size.window())).is_err() {
            return;
        }
        self.size = size;
        let lineage = term.resize_with_lineage(size);
        if let Some(publisher) = publisher {
            let (primary, alternate) = term.grids_mut();
            publisher.resized(lineage, primary, alternate);
        }
    }

    fn publish_rows(&self, publisher: &mut Publisher, history: bool, revision: u64) -> Option<proto::damage::Damage> {
        let shell_foreground = self.shell_foreground();
        let mut term = self.term.lock();
        let mode = *term.mode();
        let state = Push {
            columns: self.size.0,
            rows: self.size.1,
            mode: mode.bits(),
            running: self.running,
            shell_foreground,
            colors: (0..proto::COLORS).filter_map(|i| term.colors()[i].map(|rgb| (narrow(i), [rgb.r, rgb.g, rgb.b]))).collect(),
            ..Push::default()
        };
        let active_alt = mode.contains(TermMode::ALT_SCREEN);
        let (primary, alternate) = term.grids_mut();
        publisher.capture(primary, alternate, active_alt, history, state, revision, row_of)
    }

    fn shell_foreground(&self) -> bool {
        self.running && self.foreground.as_ref().is_some_and(|(master, pid)| {
            rustix::termios::tcgetpgrp(master).is_ok_and(|group| group.as_raw_nonzero().get() == *pid)
        })
    }

    /// The push that brings a session from the last push to now: the lines
    /// that scrolled into history and the screen, or with FULL (and
    /// whenever the mark cannot vouch for a delta) every line. With
    /// `SCREEN_ONLY` it is the screen alone, as a terminal with no history:
    /// what a session that has just attached paints first. History follows
    /// in the next push, which is then in full.
    fn collect(&mut self, full: bool, screen_only: bool) -> Push {
        let shell_foreground = self.shell_foreground();
        let mut term = self.term.lock();
        let mode = *term.mode();
        let alternate = mode.contains(TermMode::ALT_SCREEN);
        let colors = (0..proto::COLORS).filter_map(|i| term.colors()[i].map(|rgb| (narrow(i), [rgb.r, rgb.g, rgb.b]))).collect();
        let grid = term.grid_mut();
        let (columns, rows, history) = (grid.columns(), grid.screen_lines(), grid.history_size());
        let marked = |grid: &alacritty_terminal::Grid<alacritty_terminal::term::cell::Cell>, lines: usize| grid[back(lines)][Column(0)].flags.bits() & MARK != 0;
        // How many lines entered history since the last push, if that can be
        // known: the old mark's distance from the bottom, or all of history
        // when there was none to mark.
        let same = self.pushed.as_ref().filter(|p| !full && p.size == self.size && p.alternate == alternate && Flags::all().bits() & MARK == 0);
        let scrolled = same.and_then(|p| if p.marked { (1..=history).find(|lines| marked(grid, *lines)).map(|lines| lines - 1) } else { Some(history) });
        let first = if screen_only { 0 } else { scrolled.map_or(history, |scrolled| scrolled.min(history)) };
        let lines = (back(first).0..narrow(rows)).map(|line| (line, row_of(&grid[Line(line)], columns))).collect();
        // Move the mark to the newest history line. Not for the screen
        // alone: that push must not cost a walk of the history, and the
        // full one that follows clears every mark before it sets its own.
        if !screen_only {
            let stale = match scrolled { Some(scrolled) => scrolled + 1..scrolled + 2, None => 1..history + 1 };
            for lines in stale.filter(|lines| *lines <= history) {
                let flags = &mut grid[back(lines)][Column(0)].flags;
                *flags = Flags::from_bits_retain(flags.bits() & !MARK);
            }
            if history > 0 {
                let flags = &mut grid[Line(-1)][Column(0)].flags;
                *flags = Flags::from_bits_retain(flags.bits() | MARK);
            }
        }
        // After the screen alone nothing is known of the session's history:
        // the next push carries everything.
        self.pushed = (!screen_only).then_some(Pushed { size: self.size, alternate, marked: history > 0 });
        let cursor = grid.cursor.point;
        Push { revision: 0, scrolled: scrolled.filter(|_| !screen_only).map(narrow), columns: self.size.0, rows: self.size.1,
               history: if screen_only { 0 } else { narrow(history) }, cursor_line: u16::try_from(cursor.line.0).unwrap_or(0), cursor_column: narrow(cursor.column.0),
               cursor_wraps: grid.cursor.input_needs_wrap, mode: mode.bits(), running: self.running, shell_foreground, colors, lines }
    }

    /// Hang the shell up, and kill it if it stays.
    fn shutdown(&mut self) {
        use rustix::process::{Signal, pidfd_send_signal};
        let Some(child) = self.child.take() else { return };
        // The owned pidfd targets this child without PID reuse. HUP lets
        // the shell retire its own jobs.
        let _ = pidfd_send_signal(&child, Signal::HUP);
        // A second for the shell to pass the hangup on to its jobs: this
        // is the helper's own end, and holds up no session.
        if self.finished.recv_timeout(std::time::Duration::from_secs(1)).is_err() {
            // The pidfd is still owned here, so escalation cannot target a
            // later process even if the child has already exited.
            let _ = pidfd_send_signal(&child, Signal::KILL);
            let _ = self.channel.send(Msg::Shutdown);
            let _ = self.finished.recv_timeout(std::time::Duration::from_millis(500));
        }
    }
}

/// What a push must carry.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Next {
    /// What changed since the last push.
    Delta,
    /// Every line.
    Full,
    /// The screen alone: the first push after an attach, so a session
    /// paints a terminal before it has its history. Every line follows.
    Screen,
}

/// The session now talking to this helper.
struct Conversation {
    id: u64,
    stream: UnixStream,
    writer: crossbeam_channel::Sender<Publication>,
    version: u16,
    /// Whether the session has applied the last push.
    acked: bool,
    writing: bool,
    /// What the next push must carry.
    next: Next,
    publisher: Publisher,
    last: Vec<u8>,
    /// Descriptors the session sent and no record has taken yet. They can
    /// arrive in the same read as an earlier record than the one they
    /// are for, so they wait here for the OPEN.
    fds: Vec<OwnedFd>,
}

enum Publication {
    Legacy(Vec<u8>),
    Identified(proto::damage::Damage),
}

impl Drop for Conversation {
    fn drop(&mut self) {
        let _ = self.stream.shutdown(std::net::Shutdown::Both);
    }
}

fn send(stream: &mut UnixStream, kind: u16, payload: &[u8]) -> bool {
    let mut wire = Vec::new();
    record::encode(0, proto::CLASS, kind, payload, &mut wire);
    stream.write_all(&wire).is_ok()
}

impl Conversation {
    fn open(id: u64, mut stream: UnixStream, wake: &crossbeam_channel::Sender<Wake>) -> Option<Self> {
        let mut wire = Vec::new();
        Hello { epoch: 0, pid: std::process::id(), classes: vec![proto::helper_class()] }.record().encode_into(&mut wire);
        stream.write_all(&wire).ok()?;
        listen(id, stream.try_clone().ok()?, wake.clone());
        let writer = write_publications(id, stream.try_clone().ok()?, wake.clone());
        Some(Self { id, stream, writer, version: 0, acked: true, writing: false, next: Next::Screen,
                    publisher: Publisher::default(), last: Vec::new(), fds: Vec::new() })
    }

    fn acknowledge(&mut self, payload: &[u8]) -> bool {
        if self.version >= proto::IDENTIFIED_VERSION {
            let mut reader = Reader(payload);
            if reader.u64().ok() != Some(self.publisher.sent()) || !reader.is_empty() {
                return false;
            }
        }
        self.acked = true;
        true
    }

    fn publish(&mut self, terminal: &mut Terminal, revision: &mut u64) -> bool {
        let screen_first = self.next == Next::Screen;
        let next = *revision + 1;
        let mut screen_first = screen_first;
        let push = if self.version >= proto::IDENTIFIED_VERSION {
            let Some(mut damage) = terminal.publish_rows(&mut self.publisher, !screen_first, next) else { return true };
            if !damage.header_fits() {
                self.publisher = Publisher::default();
                screen_first = true;
                let Some(fresh) = terminal.publish_rows(&mut self.publisher, false, next) else { return false };
                damage = fresh;
            }
            Publication::Identified(damage)
        } else {
            let mut push = terminal.collect(self.next != Next::Delta, screen_first);
            let body = push.encode();
            // A delta that scrolled still has to advance the session's row order.
            if push.scrolled == Some(0) && body == self.last { return true; }
            self.last = body;
            push.revision = next;
            Publication::Legacy(push.encode())
        };
        *revision = next;
        self.acked = false;
        self.writing = true;
        self.next = if screen_first { Next::Full } else { Next::Delta };
        self.writer.try_send(push).is_ok()
    }
}

/// The writer may wait for a stalled session without holding the PTY or
/// processing its control records. There is one unacknowledged publication.
fn write_publications(id: u64, mut stream: UnixStream, wake: crossbeam_channel::Sender<Wake>)
    -> crossbeam_channel::Sender<Publication>
{
    let (writer, pending) = crossbeam_channel::bounded(1);
    std::thread::spawn(move || {
        while let Ok(push) = pending.recv() {
            let sent = match push {
                Publication::Legacy(bytes) => write_legacy(&mut stream, &bytes),
                Publication::Identified(damage) => damage.write_frames(|kind, bytes| send(&mut stream, kind, bytes)),
            };
            if !sent {
                let _ = wake.send(Wake::Gone(id));
                return;
            }
            let _ = wake.send(Wake::Written(id));
        }
    });
    writer
}

fn write_legacy(stream: &mut UnixStream, bytes: &[u8]) -> bool {
    let mut chunks = bytes.chunks(1 << 20).peekable();
    while let Some(chunk) = chunks.next() {
        let kind = if chunks.peek().is_some() { kind::PART } else { kind::PUSH };
        if !send(stream, kind, chunk) { return false; }
    }
    true
}

/// Read a conversation's records into the loop until it ends.
fn listen(id: u64, stream: UnixStream, wake: crossbeam_channel::Sender<Wake>) {
    std::thread::spawn(move || {
        let (mut decoder, mut buffer) = (Decoder::default(), vec![0u8; 1 << 16]);
        let mut fds = Vec::new();
        'read: while let Ok(count @ 1..) = channel::receive(&stream, &mut buffer, &mut fds) {
            decoder.push(&buffer[..count]);
            loop {
                match decoder.pop() {
                    // Descriptors ride with the record they arrived beside.
                    Ok(Some(record)) => if wake.send(Wake::Record(id, record, std::mem::take(&mut fds))).is_err() { break 'read },
                    Ok(None) => break,
                    Err(_) => break 'read,
                }
            }
        }
        let _ = wake.send(Wake::Gone(id));
    });
}

#[derive(Default)]
struct Helper {
    terminal: Option<Terminal>,
    conversation: Option<Conversation>,
    conversations: u64,
    revision: u64,
    dirty: bool,
    foreground: bool,
}

impl Helper {
    fn record(&mut self, id: u64, record: record::Record, fds: Vec<OwnedFd>, shell: &str,
              notify: &crossbeam_channel::Sender<()>, slave: &mut Option<OwnedFd>) -> Result<bool, String> {
        let Some(talk) = self.conversation.as_mut().filter(|talk| talk.id == id) else { return Ok(true); };
        let mut r = Reader(&record.payload);
        talk.fds.extend(fds);
        match record.kind {
            _ if talk.version == 0 => {
                // A session of another framing, or one that does not
                // speak this helper's version, is not talked to.
                talk.version = Hello::read(&record).ok().and_then(|theirs| {
                    romacs_record::hello::agree(&proto::helper_class(), &theirs.classes).version().ok()
                }).unwrap_or(0);
                if talk.version == 0 { self.conversation = None; }
            }
            kind::OPEN => if let (Ok(columns), Ok(rows)) = (r.u16(), r.u16()) && let Ok(size) = Size::checked(columns, rows) {
                match &mut self.terminal {
                    Some(terminal) => {
                        let publisher = (talk.version >= proto::IDENTIFIED_VERSION).then_some(&mut talk.publisher);
                        terminal.resize(size, publisher);
                    }
                    // A pty the spawner made: its master comes with
                    // the first OPEN, its slave was inherited.
                    None => match Terminal::start(shell, size, notify.clone(), talk.fds.drain(..).next().zip(slave.take())) {
                        Ok(started) => self.terminal = Some(started),
                        // No terminal to speak of: the helper's end
                        // is what tells the session, and the keeper.
                        Err(error) => return Err(format!("Cannot start {shell}: {error}")),
                    },
                }
                // A master sent to a terminal that already runs is let go.
                talk.fds.clear();
                if talk.next == Next::Delta { talk.next = Next::Full; }
                self.dirty = true;
            },
            kind::INPUT => if let Some(terminal) = &self.terminal { terminal.input(record.payload); self.dirty = true; },
            kind::ACK => self.dirty |= talk.acknowledge(&record.payload),
            kind::REFRESH if talk.version >= proto::IDENTIFIED_VERSION => {
                talk.publisher = Publisher::default();
                talk.acked = true;
                talk.next = Next::Screen;
                self.dirty = true;
            }
            kind::CLOSE => return Ok(false),
            _ => {}
        }
        Ok(true)
    }

    fn publish(&mut self) {
        let Some(terminal) = &mut self.terminal else { return };
        terminal.events();
        // Who has the terminal changes without a byte of output.
        let now = terminal.shell_foreground();
        self.dirty |= std::mem::replace(&mut self.foreground, now) != now;
        if let Some(talk) = self.conversation.as_mut().filter(|c| c.version != 0 && c.acked && !c.writing && self.dirty) {
            self.dirty = talk.next == Next::Screen;
            if !talk.publish(terminal, &mut self.revision) { self.conversation = None; }
        }
    }
}

fn accept(control: UnixStream, wake: crossbeam_channel::Sender<Wake>) {
    std::thread::spawn(move || {
        let mut current = None::<UnixStream>;
        let mut byte = [0u8; 16];
        loop {
            let mut fds = Vec::new();
            match channel::receive(&control, &mut byte, &mut fds) {
                Ok(1..) => for fd in fds {
                    let stream = UnixStream::from(fd);
                    let Ok(newest) = stream.try_clone() else { continue };
                    if let Some(old) = current.replace(newest) {
                        let _ = old.shutdown(std::net::Shutdown::Both);
                    }
                    let _ = wake.send(Wake::Conversation(stream));
                },
                _ => break,
            }
        }
        if let Some(stream) = current { let _ = stream.shutdown(std::net::Shutdown::Both); }
        let _ = wake.send(Wake::ControlClosed);
    });
}

/// Run a helper for SHELL (empty for the user's) until its control socket
/// closes or a session closes the terminal.
///
/// # Errors
/// No control socket at descriptor 3.
pub fn run(shell: &str) -> Result<(), String> {
    // Descriptors inherited by number are adopted directly: no safe API
    // can own a descriptor it did not open, and asking whether 4 is open
    // at all takes a raw `fcntl`, as rustix's asks for one already owned.
    // SAFETY: a helper is started with its control socket at descriptor 3
    // (`CONTROL`), which nothing else in this process owns.
    let control = UnixStream::from(unsafe { OwnedFd::from_raw_fd(CONTROL) });
    // Before any thread runs or any descriptor is made, so that 4 can only
    // be what the spawner put there.
    // SAFETY: F_GETFD only asks whether descriptor 4 is open; when it is,
    // the spawner put the pty's slave there for this process alone.
    let mut slave = unsafe { (libc::fcntl(SLAVE, libc::F_GETFD) >= 0).then(|| OwnedFd::from_raw_fd(SLAVE)) };
    control.as_fd().try_clone_to_owned().map_err(|_| "a terminal helper needs its control socket at descriptor 3")?;
    let (wake, woken) = crossbeam_channel::unbounded();
    let (notify, notified) = crossbeam_channel::bounded(1);
    accept(control, wake.clone());
    let mut helper = Helper::default();
    loop {
        let event = crossbeam_channel::select_biased! {
            recv(woken) -> command => Some(command.unwrap_or(Wake::ControlClosed)),
            recv(notified) -> _ => Some(Wake::Terminal),
            default(std::time::Duration::from_millis(100)) => None,
        };
        match event {
            Some(Wake::Terminal) => helper.dirty = true,
            Some(Wake::Conversation(stream)) => {
                helper.conversations += 1;
                helper.conversation = Conversation::open(helper.conversations, stream, &wake);
            }
            Some(Wake::Record(id, record, fds)) => {
                if !helper.record(id, record, fds, shell, &notify, &mut slave)? { break; }
            }
            Some(Wake::Written(id)) => if let Some(talk) = helper.conversation.as_mut().filter(|talk| talk.id == id) {
                talk.writing = false;
            },
            Some(Wake::Gone(id)) => if helper.conversation.as_ref().is_some_and(|c| c.id == id) { helper.conversation = None; },
            Some(Wake::ControlClosed) => break,
            None => {}
        }
        helper.publish();
    }
    if let Some(terminal) = &mut helper.terminal { terminal.shutdown(); }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The mark is sound only while Alacritty leaves its bit undefined. A
    /// pin that defines it fails here; until someone looks, `collect`
    /// sends every line, since it checks the same thing.
    #[test]
    fn the_mark_is_a_bit_alacritty_does_not_define() {
        assert_eq!(Flags::all().bits() & MARK, 0);
        assert_ne!(MARK, 0);
    }
}
