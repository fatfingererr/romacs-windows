//! The seam between the core and a swappable Lisp client (`CORE-SEAM.md` §2).
//!
//! The core runs turns through [`Lisp`]; a turn asks the core for write
//! claims and echo messages through [`Core`]. Until buffers move into the
//! core, the client keeps each buffer's `romacs-store` text and edits it
//! directly: a claim is the whole write path. A turn's edits land as it
//! makes them; it commits when it ends, and its claims pass to the turns
//! queued behind it.

use std::os::fd::RawFd;
use std::time::Instant;

/// A turn the core started: a command, and later hooks, timers and process
/// callbacks. The core allocates it before the turn runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct TurnId(pub u64);

/// A buffer, by the serial it got when it was made. An indirect buffer is
/// named by its base's, since the family shares one text.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct BufferId(pub u64);

/// Work the core asks a client to run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Turn {
    /// The next command: the client reads its keys and runs it.
    Command,
}

/// What a turn waits on when it gives the core back.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Wait {
    /// Until one of FDS has its poll events, or DEADLINE passes; no fds and
    /// a deadline is a sleep. The client keeps the fds and reads them.
    Poll {
        fds: Vec<(RawFd, i16)>,
        deadline: Option<Instant>,
    },
    /// Until the buffer's claim is handed to this turn.
    Buffer(BufferId),
}

/// Why a parked turn resumes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Woke {
    /// Its poll returned: each fd's events, all zero when the deadline passed.
    Polled(Vec<i16>),
    /// The buffer it waited on is now claimed for it.
    Claimed(BufferId),
    /// C-g in its buffer: it quits at this wait.
    Quit,
}

/// How far a turn got.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Step {
    /// It ended; the core releases its claims.
    Done,
    /// It is parked, holding its claims, until the wait ends.
    Waiting(Wait),
}

/// A claim refused: another turn writes the buffer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Busy {
    pub holder: TurnId,
}

/// What the core asks of a Lisp client.
pub trait Lisp {
    /// Run turn ID until it ends or reaches a wait. Never blocks the core.
    fn run(&mut self, id: TurnId, turn: Turn, core: &mut dyn Core) -> Step;
    /// Continue parked turn ID with what its wait returned.
    fn resume(&mut self, id: TurnId, woke: Woke, core: &mut dyn Core) -> Step;
}

/// What a client asks of the core during a turn: synchronous and cheap.
pub trait Core {
    /// Claim BUFFER for the running turn until it ends.
    ///
    /// # Errors
    /// [`Busy`] when another turn holds it; the running turn is queued for
    /// it, in order, and parks on [`Wait::Buffer`].
    fn claim(&mut self, buffer: BufferId) -> Result<(), Busy>;
    /// Replace the echo line with TEXT.
    fn message(&mut self, text: &str);
}
