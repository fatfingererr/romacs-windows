//! Segment boundaries: the one boundary routine every kind runs, and the
//! wait pair. Each closes the open segment and opens the next through
//! `Vm::segment_boundary`, the one advance of `S`.
use crate::Vm;

/// What closed a segment: the start record's kind of the one it opened.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, romacs_snapshot::Snapshot)]
pub(crate) enum Kind {
    /// No boundary yet in this VM.
    #[default]
    None,
    /// A turn's dispatch opens (command-loop's `turn_open`).
    Dispatch,
    /// A dispatched turn ends (`turn_close`).
    TurnEnd,
    /// A wait's entry (`Vm::wait`).
    WaitEntry,
    /// A wait's return.
    WaitReturn,
    /// `garbage-collect`, before the mark.
    Collect,
}

impl Kind {
    /// The kinds a boundary has, in `Boundaries::counts`' order.
    pub(crate) const ALL: [Kind; 5] = [Kind::Dispatch, Kind::TurnEnd, Kind::WaitEntry, Kind::WaitReturn, Kind::Collect];

    /// The kind's name, as `romacs-turn-log-summary` shows it.
    pub(crate) fn name(self) -> &'static str {
        match self {
            Kind::None => "none",
            Kind::Dispatch => "dispatch",
            Kind::TurnEnd => "turn-end",
            Kind::WaitEntry => "wait-entry",
            Kind::WaitReturn => "wait-return",
            Kind::Collect => "collect",
        }
    }
}

/// The boundaries this mutator ran, and the entries and wait it is in.
#[derive(Clone, Debug, Default, romacs_snapshot::Snapshot)]
pub(crate) struct Boundaries {
    /// Boundaries run, by `Kind::ALL`'s order.
    pub(crate) counts: [u64; 5],
    /// The kind of the boundary that opened the current segment.
    pub(crate) start: Kind,
    /// The name of the last wait entered, a wait boundary's start record's.
    pub(crate) wait: String,
    /// How many entries from Rust run (`execute_args_on`): a capture's check
    /// (`boundaries_at_rest`), put back after a caught panic (`Vm::catching`).
    pub(crate) entries: u32,
    /// Inside `Vm::wait`: a caught panic ends it (`recover_boundaries`).
    pub(crate) waiting: bool,
}

impl Vm {
    /// The one boundary routine, for every KIND: P2's commit and freeze
    /// point and O7's version and pin publication (both empty on beta), then
    /// `segment_boundary`, last. It runs no Lisp.
    pub(crate) fn boundary(&mut self, kind: Kind) {
        let b = &mut self.mutator.boundaries;
        // `Kind::ALL`'s order is the enum's, past `None`.
        if let Some(i) = (kind as usize).checked_sub(1) {
            b.counts[i] += 1;
        }
        b.start = kind;
        self.segment_boundary();
    }

    /// Whether no entry runs: a capture's check (`world_quiescent`).
    pub(crate) fn boundaries_at_rest(&self) -> bool {
        self.mutator.boundaries.entries == 0
    }

    /// After a caught panic (`Vm::catching`): a wait the panic left ends
    /// with its return boundary, so the pair is whole, before the entries
    /// are put back.
    pub(crate) fn recover_boundaries(&mut self) {
        if std::mem::take(&mut self.mutator.boundaries.waiting) {
            self.boundary(Kind::WaitReturn);
        }
    }

    /// The wait pair around F, the blocking host work a wait primitive does,
    /// named WHAT in its start record: a full boundary at entry and at F's
    /// return, its value or its error. F holds no `Vm`. A panic out of F leaves
    /// the pair for `Vm::catching` to complete, the supported way to catch one
    /// (`recover_boundaries`).
    pub fn wait<R>(&mut self, what: &'static str, f: impl FnOnce() -> R) -> R {
        self.boundary(Kind::WaitEntry);
        let b = &mut self.mutator.boundaries;
        if b.wait != what {
            b.wait.clear();
            b.wait.push_str(what);
        }
        // No guard: after a caught panic `Vm::catching` ends the wait, as it
        // puts `eval_depth` back.
        b.waiting = true;
        let result = f();
        self.mutator.boundaries.waiting = false;
        self.boundary(Kind::WaitReturn);
        result
    }

    /// The open segment, `S` (`romacs-turn-log-summary`'s `:segment`).
    pub(crate) fn segment(&self) -> u64 {
        self.segment
    }
}

#[cfg(test)]
#[path = "boundary_tests.rs"]
mod tests;
