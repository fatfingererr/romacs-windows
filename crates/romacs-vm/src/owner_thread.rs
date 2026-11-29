//! A thread owner's shared mode (`owner-heaps`, P2-BUILD-PLAN §3 P1; the
//! lane's P1 plan §5 rev 5): while a twin mutator runs on another thread over
//! the same tables, both mutators are in shared mode, and neither writes what
//! the other reads. Each rule is guarded at the write or call itself, before
//! the first protected mutation:
//! - no world writer, by semantics: no symbol slot written or made, no name
//!   unintern'd, no forwarded global set unless this mutator let-binds it and
//!   no forwarded value filled cold, no function id made or changed, no
//!   buffer made, killed, renamed, reordered, swapped, converted or made
//!   indirect, no collection, no load, no new owner heap;
//! - a thread owner (the twin's thread) makes no host call, so its run
//!   depends on the heap alone and a replay can run it again exactly.
//!
//! **In P1 a refusal ends the process.** `refuse` writes one bounded line,
//! `(owner-refused KIND NAME)`, to the diagnostic file the rig opened before
//! the phase, and aborts: nothing unwinds, nothing is recovered, and abort
//! ends every thread at once. Any other panic while a shared mode is on ends
//! the process the same way (`install_abort_hook`). A contained failure, the
//! twin discarded and the master going on, is the `owner-call` thread
//! substrate's requirement, not P1's.
use std::cell::Cell;
use std::io::Write as _;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::Vm;

/// How many shared modes are on in the process: the shared phase is on while
/// any is. While it is, no string's position memo is written
/// (`LispString::byte_offset`), and a panic aborts.
static SHARED_MODES: AtomicUsize = AtomicUsize::new(0);

/// Whether any shared mode is on in the process.
#[inline(always)]
pub(crate) fn any_shared() -> bool {
    SHARED_MODES.load(Ordering::Relaxed) != 0
}

thread_local! {
    /// This thread runs a thread owner: its host calls are refused.
    static THREAD_OWNER: Cell<bool> = const { Cell::new(false) };
}

/// How many threads are marked thread owners: while none is, no thread
/// reads its own mark (`thread_owner`), so the probes and host accesses a
/// thread owner refuses cost one relaxed load everywhere else.
static THREAD_OWNERS: AtomicUsize = AtomicUsize::new(0);

/// Mark this thread as a thread owner's, or no longer one.
pub(crate) fn set_thread_owner(on: bool) {
    THREAD_OWNER.with(|t| {
        if t.replace(on) != on {
            if on { THREAD_OWNERS.fetch_add(1, Ordering::SeqCst); } else { THREAD_OWNERS.fetch_sub(1, Ordering::SeqCst); }
        }
    });
}

/// Whether this thread runs a thread owner. A thread marks itself before
/// it runs as one, so its own reads see its count.
#[inline(always)]
pub(crate) fn thread_owner() -> bool {
    THREAD_OWNERS.load(Ordering::Relaxed) != 0 && THREAD_OWNER.with(Cell::get)
}

/// Refuse the host call NAME on a thread owner's thread, before it is made.
#[inline]
#[track_caller]
pub(crate) fn refuse_host(name: &str) {
    if thread_owner() {
        refuse(Kind::Host, name);
    }
}

/// What a refusal refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    Load,
    Intern,
    Buffer,
    Collect,
    Treesit,
    Sqlite,
    Function,
    Owner,
    Host,
    Slot,
    Forwarded,
    Obarray,
}

impl Kind {
    /// KIND as the diagnostic names it.
    fn name(self) -> &'static str {
        match self {
            Kind::Load => "load",
            Kind::Intern => "intern",
            Kind::Buffer => "buffer",
            Kind::Collect => "collect",
            Kind::Treesit => "treesit",
            Kind::Sqlite => "sqlite",
            Kind::Function => "function",
            Kind::Owner => "owner",
            Kind::Host => "host",
            Kind::Slot => "slot",
            Kind::Forwarded => "forwarded",
            Kind::Obarray => "obarray",
        }
    }
}

/// The file a refusal's or a panic's one line goes to: a regular file the rig
/// opens in its run directory before the phase (`O_WRONLY|O_CREAT|O_APPEND`),
/// so the write never blocks on a reader and stderr is never touched.
static DIAGNOSTIC: OnceLock<(std::path::PathBuf, std::fs::File)> = OnceLock::new();

/// Open PATH as the process's diagnostic file, once. A later call naming the
/// same file keeps it; one naming another is an error, before any phase.
pub(crate) fn open_diagnostic(path: &std::path::Path) -> std::io::Result<()> {
    if let Some((open, _)) = DIAGNOSTIC.get() {
        return if open == path { Ok(()) } else { Err(std::io::Error::other(format!("{} is the diagnostic file already", open.display()))) };
    }
    let file = open_regular(path)?;
    match DIAGNOSTIC.set((path.to_owned(), file)) {
        Ok(()) => Ok(()),
        Err(_) => open_diagnostic(path),
    }
}

/// PATH open to append to, made if absent: a regular file, or an error naming
/// it. Another kind (a FIFO, whose full pipe would block the refusal's write
/// before its abort) is refused on the descriptor, before anything holds it;
/// `O_NONBLOCK`, so the open itself waits for no reader.
fn open_regular(path: &std::path::Path) -> std::io::Result<std::fs::File> {
    let flags = rustix::fs::OFlags::WRONLY | rustix::fs::OFlags::CREATE | rustix::fs::OFlags::APPEND
        | rustix::fs::OFlags::NONBLOCK | rustix::fs::OFlags::CLOEXEC;
    let mode = rustix::fs::Mode::from_raw_mode(0o666);
    // TODO(#436): the rig's own open, before its phase, outside an issuance until the phase's entry is a logged host call
    // HOST(rustix::file, acquisition): the rig's diagnostic file, opened before its unit; the refusal path's
    // own, so no thread owner's guard precedes it
    let fd = rustix::fs::open(path, flags, mode)?;
    // TODO(#436): as the open's
    // HOST(rustix::file, acquisition): the kind of the file just opened, the refusal path's own
    let stat = rustix::fs::fstat(&fd)?;
    if rustix::fs::FileType::from_raw_mode(stat.st_mode) != rustix::fs::FileType::RegularFile {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, format!("{} is not a regular file", path.display())));
    }
    Ok(fd.into())
}

/// The longest line the diagnostic writes; a longer one is cut.
const LINE: usize = 256;

/// Write LINE's text, formatted on the stack and cut at `LINE` bytes, in one
/// `write(2)` to the diagnostic file: no allocation, no lock, no host guard,
/// no flight recorder. Best effort: a missing file or a short write is
/// ignored, since the process ends next.
fn diagnose(text: std::fmt::Arguments<'_>) {
    let mut line = [0u8; LINE];
    let mut cursor = std::io::Cursor::new(&mut line[..]);
    let _ = cursor.write_fmt(text);
    let end = usize::try_from(cursor.position()).unwrap_or(LINE);
    if end < LINE {
        line[end] = b'\n';
    }
    if let Some((_, file)) = DIAGNOSTIC.get() {
        // TODO(#436): no Vm in the refusal path; the abort ends every segment, so no rollback follows the write
        // HOST(escape): a refusal's or a panic's one line, the refusal path's own, so no thread owner's guard
        // precedes it (it would refuse again)
        let _ = rustix::io::write(file, &line[..(end + 1).min(LINE)]);
    }
}

/// `refuse`, its name made only when refused: a guard on a hot path keeps
/// no formatting inline.
#[cold]
#[inline(never)]
#[track_caller]
pub(crate) fn refuse_with(kind: Kind, name: impl FnOnce() -> String) {
    refuse(kind, &name());
}

/// Refuse KIND's NAME: its line in the diagnostic file, then the process
/// ends. It runs before the write it guards.
#[cold]
#[inline(never)]
#[track_caller]
pub(crate) fn refuse(kind: Kind, name: &str) {
    diagnose(format_args!("(owner-refused {} {name:?})", kind.name()));
    // A test's refusal says where, on stderr past the test harness's capture.
    #[cfg(test)]
    {
        let thread = std::thread::current();
        let report = format!("owner-refused {} {name:?} in {:?}\n{}\n", kind.name(), thread.name(), std::backtrace::Backtrace::force_capture());
        let _ = std::io::Write::write_all(&mut std::io::stderr(), report.as_bytes());
    }
    std::process::abort()
}

/// Install, once, the hook that ends the process on any panic while the
/// shared phase is on (its location and message in the diagnostic file),
/// and otherwise calls the hook it replaced. The embedder calls it at
/// process start, before any other thread exists; it is never replaced
/// during a run.
pub(crate) fn install_abort_hook() {
    ABORT_HOOK.call_once(|| {
        let previous = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            if any_shared() {
                diagnose(format_args!("(owner-panicked {info})"));
                std::process::abort();
            }
            previous(info);
        }));
    });
}

/// The panic hook's installation (`install_abort_hook`).
static ABORT_HOOK: std::sync::Once = std::sync::Once::new();

/// The shared mode's state on one mutator.
#[derive(Default)]
pub(crate) struct SharedMode {
    /// The mode is on.
    on: bool,
}

impl Drop for SharedMode {
    /// A mutator dropped in shared mode leaves it: the process's count stays
    /// right.
    fn drop(&mut self) {
        if self.on {
            SHARED_MODES.fetch_sub(1, Ordering::Relaxed);
        }
    }
}

impl SharedMode {
    /// Whether the mode is on.
    pub(crate) fn on(&self) -> bool {
        self.on
    }
}

impl Vm {
    /// Whether this mutator is in shared mode.
    #[inline(always)]
    pub(crate) fn shared(&self) -> bool {
        self.owner_turns.shared.on
    }
    /// Begin shared mode on this mutator.
    /// Its home is the open turn's heap and buffer: every Lisp run in the
    /// mode is inside it, so no allocation is the world's.
    pub(crate) fn enter_shared(&mut self) {
        assert!(!self.shared(), "shared mode entered twice");
        let Some(home) = self.home_buffer() else {
            refuse(Kind::Owner, "no home turn");
            std::process::abort()
        };
        // The home buffer's handle sits in `H_BUF`, where its side is its
        // owner's: one in a world card would be no side (`reader_check`).
        if self.objects.heap_of(home) != crate::table::H_BUF {
            refuse(Kind::Owner, "home buffer outside H_BUF");
        }
        // Every lazy setting a thread owner's matching would read from the
        // environment, read now, on the master, before the phase.
        romacs_regex::resolve_process_settings();
        assert!(romacs_regex::process_settings_resolved(), "the regex settings read before shared mode");
        self.owner_turns.shared.on = true;
        self.functions.set_shared(true);
        self.slots.set_shared(true);
        self.set_tables_shared(true, home);
        SHARED_MODES.fetch_add(1, Ordering::Relaxed);
    }
    /// End shared mode on this mutator.
    pub(crate) fn leave_shared(&mut self) {
        assert!(self.shared(), "shared mode left while off");
        self.owner_turns.shared.on = false;
        self.functions.set_shared(false);
        self.slots.set_shared(false);
        self.set_tables_shared(false, usize::MAX);
        SHARED_MODES.fetch_sub(1, Ordering::Relaxed);
    }
    /// Turn the implicit debugger and signal hook off or on (rule 3): while
    /// off, a signal calls no `signal-hook-function`, an error enters no
    /// debugger, and neither `debug-on-next-call` nor a debug-on-exit flag
    /// stops a call. Each is tested first, before any name is looked up, so
    /// a run reads the same names whatever those variables hold.
    pub(crate) fn set_implicit_debug_off(&mut self, off: bool) {
        self.owner_turns.implicit_debug_off = off;
    }
    /// In shared mode, refuse KIND's NAME: the process ends.
    #[inline(always)]
    #[track_caller]
    pub(crate) fn refuse_if_shared(&self, kind: Kind, name: impl FnOnce() -> String) {
        if self.shared() {
            refuse(kind, &name());
        }
    }
}

#[cfg(test)]
#[path = "owner_thread_tests.rs"]
mod tests;
