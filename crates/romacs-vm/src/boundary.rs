//! Segment boundaries (L1b-0, `owner-log/l1b/SPEC.md` §3): the one boundary
//! routine every kind runs, the wait pair, the issuance of an escaping
//! operation, and the consumed take. Each closes the open segment and opens
//! the next through `Vm::segment_boundary`, P0a's one advance of `S`.
use crate::Vm;
use crate::host::{self, Class, Span, Tally};
use std::rc::Rc;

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
    /// An issued escape, committed by the drain in `take_step`.
    Escape,
    /// A consumed take, settled at its record point (`Vm::settle_take`).
    Take,
    /// `garbage-collect`, before the mark.
    Collect,
}

impl Kind {
    /// The kinds a boundary has, in `Boundaries::counts`' order.
    pub(crate) const ALL: [Kind; 7] = [Kind::Dispatch, Kind::TurnEnd, Kind::WaitEntry, Kind::WaitReturn, Kind::Escape, Kind::Take, Kind::Collect];

    /// The kind's name, as `romacs-turn-log-summary` shows it.
    pub(crate) fn name(self) -> &'static str {
        match self {
            Kind::None => "none",
            Kind::Dispatch => "dispatch",
            Kind::TurnEnd => "turn-end",
            Kind::WaitEntry => "wait-entry",
            Kind::WaitReturn => "wait-return",
            Kind::Escape => "escape",
            Kind::Take => "take",
            Kind::Collect => "collect",
        }
    }
}

/// The boundaries this mutator ran, and the take it has yet to settle
/// (`TAKE`).
#[derive(Clone, Debug, Default, romacs_snapshot::Snapshot)]
pub(crate) struct Boundaries {
    /// Boundaries run, by `Kind::ALL`'s order.
    pub(crate) counts: [u64; 7],
    /// The kind of the boundary that opened the current segment.
    pub(crate) start: Kind,
    /// Input was consumed and its take not yet settled.
    pub(crate) take_pending: bool,
    /// Boundaries of another kind that found a take pending.
    pub(crate) late_takes: u64,
    /// The name of the last wait entered, a wait boundary's start record's.
    pub(crate) wait: String,
    /// The escape span and the crossing counts, which host crossings reach
    /// while this mutator is in scope (`host::scoped`).
    pub(crate) tally: Rc<Tally>,
}

/// F on CARRIER (a `Vm`, or a `Leaf` over one, which VM reaches) with the
/// VM's tally in its thread's scope, which host crossings reach: at once
/// when an outer entry put it there (one test), else entered for F's
/// extent, the scope put back on every exit (`host::enter`).
pub(crate) fn in_scope_of<C, R>(carrier: &mut C, vm: fn(&mut C) -> &mut Vm, f: impl FnOnce(&mut C) -> R) -> R {
    let _entered = host::enter(&vm(carrier).mutator.boundaries.tally);
    f(carrier)
}

/// F on CARRIER as an issuance of CLASS (`Vm::issue`'s, `Leaf::issue_with`'s
/// one form): its pre-issue point and armed span, F in scope, then the
/// close, `Out` when PROVES says F's result proves it issued or F marked
/// progress. Inside a kept disposition F runs unarmed. An unwind puts the
/// span back as it was before.
pub(crate) fn issue_through<C, R>(carrier: &mut C, vm: fn(&mut C) -> &mut Vm, class: Class,
                                  proves: impl FnOnce(&R) -> bool, f: impl FnOnce(&mut C) -> R) -> R {
    if vm(carrier).mutator.boundaries.tally.kept() {
        return f(carrier);
    }
    let outer = vm(carrier).issue_open(class);
    let armed = host::Flagged::armed(&vm(carrier).mutator.boundaries.tally, outer);
    let result = in_scope_of(carrier, vm, f);
    armed.closed();
    let issued = proves(&result);
    vm(carrier).issue_close(outer, issued);
    result
}

impl Vm {
    /// The one boundary routine (SPEC §0, §3), for every KIND: L1's settle,
    /// then P2's commit and freeze point and O7's version and pin
    /// publication (both empty on beta), then `segment_boundary`, last. It
    /// runs no Lisp and writes nothing logged. A boundary of another kind
    /// finding a take pending settles it late; one finding an issued escape
    /// commits it first, in its own boundary, so no boundary erases it.
    pub(crate) fn boundary(&mut self, kind: Kind) {
        if kind != Kind::Escape && self.mutator.boundaries.tally.span() == Span::Out {
            // The escape's boundary is this one's first step, at this one's
            // point: a take pending is this boundary's to settle, not late
            // to the escape's (SPEC §3.3).
            let pending = std::mem::take(&mut self.mutator.boundaries.take_pending);
            self.boundary(Kind::Escape);
            self.mutator.boundaries.take_pending = pending;
        }
        self.l1_settle();
        let b = &mut self.mutator.boundaries;
        if b.take_pending && kind != Kind::Take {
            b.late_takes += 1;
        }
        b.take_pending = false;
        // `Kind::ALL`'s order is the enum's, past `None`.
        if let Some(i) = (kind as usize).checked_sub(1) {
            b.counts[i] += 1;
        }
        b.start = kind;
        // A boundary commits what was issued before it.
        b.tally.set_span(Span::Idle);
        b.tally.open_segment();
        self.sync_escape();
        self.segment_boundary();
    }

    /// Whether no entry runs and no issuance is open: a capture's check
    /// (`world_quiescent`).
    pub(crate) fn boundaries_at_rest(&self) -> bool {
        let tally = &self.mutator.boundaries.tally;
        host::entries(tally) == 0 && tally.span() == Span::Idle
    }

    /// After a caught panic (`Vm::catching`): a wait the panic left ends
    /// with its return boundary, so the pair is whole, before the entries
    /// are put back (`host::restore_entries`).
    pub(crate) fn recover_boundaries(&mut self) {
        if self.mutator.boundaries.tally.waiting() {
            self.boundary(Kind::WaitReturn);
        }
    }

    /// A world image's restore (`world::image::restore`): the tally's
    /// scope made this process's, and the attention byte to agree.
    pub(crate) fn restore_boundaries(&mut self) {
        self.mutator.boundaries.tally.restored();
        self.sync_escape();
    }

    /// L1's settle (SPEC §4): read-only, reading both receivers. L1b-1
    /// gives it its body; until then there is nothing to read.
    #[expect(clippy::unused_self, reason = "the settle's call point; L1b-1 gives it its body")]
    fn l1_settle(&self) {}

    /// The wait pair (SPEC §3.1) around F, the blocking host work a wait
    /// primitive does, named WHAT in its start record: a full boundary at
    /// entry and at F's return, its value or its error. F holds no `Vm`. An escape
    /// issued before the wait (a write's prefix) commits first (`boundary`).
    /// A panic out of F leaves the pair for `Vm::catching` to complete, the
    /// supported way to catch one (`recover_boundaries`).
    ///
    /// # Panics
    /// In a debug or test-hooks build, when entered inside an armed
    /// issuance, whose span the wait would end unseen.
    pub fn wait<R>(&mut self, what: &'static str, f: impl FnOnce() -> R) -> R {
        // A wait ends any span (its entry is a boundary): one inside an open
        // issuance would end it unseen; a resumed issuance opens a fresh one
        // (SPEC §3.1).
        #[cfg(any(debug_assertions, feature = "test-hooks"))]
        assert_ne!(self.mutator.boundaries.tally.span(), Span::Armed, "a wait inside an armed issuance");
        self.boundary(Kind::WaitEntry);
        let b = &mut self.mutator.boundaries;
        if b.wait != what {
            b.wait.clear();
            b.wait.push_str(what);
        }
        // No guards: after a caught panic `Vm::catching` ends the entry and
        // the wait (`host::restore_entries`), as it puts `eval_depth` back.
        b.tally.set_waiting(true);
        let entry = host::begin(&b.tally);
        let result = f();
        let b = &self.mutator.boundaries;
        host::end(&b.tally, entry);
        b.tally.set_waiting(false);
        self.boundary(Kind::WaitReturn);
        result
    }

    /// Issue F, an escaping operation of CLASS (SPEC §3.2), host or
    /// VM-native: its pre-issue point arms the span, F runs, and the span is
    /// `Out` for the drain in `take_step` to commit once F succeeded or
    /// marked progress (`host::crossing`); an error with nothing out leaves
    /// it as it was. F holds no `Vm`.
    ///
    /// # Errors
    /// F's.
    pub fn issue<T, E>(&mut self, class: Class, f: impl FnOnce() -> Result<T, E>) -> Result<T, E> {
        self.issue_proving(class, true, f)
    }

    /// `issue` for an operation whose success does not prove it issued
    /// anything (a nonblocking send, a writer that can stop part way): only
    /// F's own `host::crossing` marks, one after each positive write, put
    /// the span `Out`.
    ///
    /// # Errors
    /// F's.
    pub fn issue_marked<T, E>(&mut self, class: Class, f: impl FnOnce() -> Result<T, E>) -> Result<T, E> {
        self.issue_proving(class, false, f)
    }

    /// `issue`, or with `SUCCESS_PROVES` false `issue_marked`.
    fn issue_proving<T, E>(&mut self, class: Class, success_proves: bool, f: impl FnOnce() -> Result<T, E>) -> Result<T, E> {
        issue_through(self, |vm| vm, class, |result: &Result<T, E>| success_proves && result.is_ok(), |_| f())
    }

    /// An issuance's opening: the pre-issue point and the armed span, unless
    /// a span is open already; the span before it, for `issue_close`.
    pub(crate) fn issue_open(&mut self, class: Class) -> Span {
        let outer = self.mutator.boundaries.tally.span();
        if outer == Span::Idle {
            self.pre_issue(class);
            self.mutator.boundaries.tally.set_span(Span::Armed);
        }
        outer
    }

    /// The pre-issue point of an escape of CLASS: abort arbitration (L1c),
    /// the held-send flush (L1e) and P3's pre-issue policy, none of which
    /// is on beta.
    #[expect(clippy::unused_self, reason = "the pre-issue point; L1c and P3 give it its body")]
    fn pre_issue(&mut self, _class: Class) {}

    /// An issuance's close, given what the span was before it (OUTER) and
    /// whether its success proves it ISSUED: then `Out`; otherwise back to
    /// OUTER when nothing marked progress, else still `Out`, whatever error
    /// followed the progress.
    pub(crate) fn issue_close(&mut self, outer: Span, issued: bool) {
        let tally = &self.mutator.boundaries.tally;
        match (issued, tally.span()) {
            (true, _) => tally.set_span(Span::Out),
            (false, Span::Armed) => tally.set_span(outer),
            (false, _) => {}
        }
        self.sync_escape();
    }

    /// The step path's one test (`Vm::attention`) follows the span: its
    /// escape bit is set exactly when the span is `Out`.
    fn sync_escape(&mut self) {
        if self.mutator.boundaries.tally.span() == Span::Out {
            self.attention |= crate::ATTEND_ESCAPE;
        } else {
            self.attention &= !crate::ATTEND_ESCAPE;
        }
    }

    /// The drain (SPEC §3.2): an issued escape commits before any Lisp
    /// runs. The step path reaches it through `Vm::attention`'s one test.
    #[expect(clippy::inline_always, reason = "the step path's one test at each exit, which the bars measure (SPEC §8)")]
    #[inline(always)]
    pub(crate) fn drain_escape(&mut self) {
        if self.attention & crate::ATTEND_ESCAPE != 0 {
            self.commit_escape();
        }
    }

    /// Whether a call that must leave no escape pending (a site leaf, a
    /// legacy primitive) left one, BEFORE being `attention`'s escape bit at
    /// its entry. An escape already pending there is the missed drain of the
    /// route before it: counted late, not this call's.
    #[cfg(any(debug_assertions, feature = "test-hooks"))]
    #[inline]
    pub(crate) fn left_an_escape(&self, before: u8) -> bool {
        if before != 0 {
            self.mutator.boundaries.tally.undrained();
            return false;
        }
        self.attention & crate::ATTEND_ESCAPE != 0
    }

    #[cold]
    #[inline(never)]
    fn commit_escape(&mut self) {
        self.boundary(Kind::Escape);
    }

    /// Input was consumed: its take is pending until its record point
    /// settles it (`settle_take`).
    pub(crate) fn note_take(&mut self) {
        self.mutator.boundaries.take_pending = true;
    }

    /// A take's record point (SPEC §3.3): a pending take commits, before
    /// any callback of what it took runs. Nothing when none is pending.
    pub(crate) fn settle_take(&mut self) {
        if self.mutator.boundaries.take_pending {
            self.boundary(Kind::Take);
        }
    }

    /// `note_take` and `settle_take` at once: a take whose record point is
    /// where it was consumed.
    pub(crate) fn take_settled(&mut self) {
        self.note_take();
        self.settle_take();
    }

    /// The open segment, `S` (`romacs-turn-log-summary`'s `:segment`).
    pub(crate) fn segment(&self) -> u64 {
        self.segment
    }
}

#[cfg(test)]
#[path = "boundary_tests.rs"]
mod tests;
