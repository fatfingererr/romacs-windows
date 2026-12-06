//! The evaluator's span of work as the watchdog's thread reads it: when it
//! began, the time the spans before it worked, its CPU baseline and the
//! stalls that ended, all of one moment, and that moment's tick.  The evaluator alone writes them,
//! inside [`publish`]; a reader retries while a write is under way or one
//! came between its loads (a sequence lock), so it never blocks the
//! evaluator and never reads a span's start with another span's sums.
use super::{BUSY, CPU_SINCE, SINCE, STALLS_ENDED, now};
use std::sync::atomic::{AtomicU64, Ordering, fence};

/// Odd while the evaluator writes the span, bumped twice per write.
static SEQUENCE: AtomicU64 = AtomicU64::new(0);

/// The span at one moment, AT: its start ([`SINCE`], 0 between spans),
/// the spans that ended ([`BUSY`]), its CPU baseline ([`CPU_SINCE`]) and
/// the stalls ended so far ([`STALLS_ENDED`]).  AT is read inside the read,
/// so a span open then had not ended by AT (its end is read inside its
/// write): one look judges a stall and a busy window at the same AT.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Span {
    pub(super) at: u64,
    pub(super) since: u64,
    pub(super) busy: u64,
    pub(super) cpu: u64,
    pub(super) stalls: u64,
}

impl Span {
    /// The nanoseconds worked until AT, the span running included.
    pub(super) fn worked(self, at: u64) -> u64 {
        self.busy + if self.since == 0 { 0 } else { at.saturating_sub(self.since) }
    }

    /// How long the span running had run at AT; 0 between spans.
    pub(super) fn ran(self) -> u64 {
        if self.since == 0 { 0 } else { self.at.saturating_sub(self.since) }
    }
}

/// Run WRITE, the evaluator's change to the span, as one change to readers.
pub(super) fn publish<T>(write: impl FnOnce() -> T) -> T {
    let sequence = SEQUENCE.load(Ordering::Relaxed);
    SEQUENCE.store(sequence.wrapping_add(1), Ordering::Relaxed);
    fence(Ordering::Release);
    let written = write();
    SEQUENCE.store(sequence.wrapping_add(2), Ordering::Release);
    written
}

/// The span now, read whole.
pub(super) fn read() -> Span {
    loop {
        let sequence = SEQUENCE.load(Ordering::Acquire);
        if sequence % 2 == 1 {
            std::thread::yield_now();
            continue;
        }
        let span = Span {
            at: now(),
            since: SINCE.load(Ordering::Relaxed),
            busy: BUSY.load(Ordering::Relaxed),
            cpu: CPU_SINCE.load(Ordering::Relaxed),
            stalls: STALLS_ENDED.load(Ordering::Relaxed),
        };
        fence(Ordering::Acquire);
        if SEQUENCE.load(Ordering::Relaxed) == sequence { return span; }
    }
}

/// The span now, as if read at AT: a test's clock.
#[cfg(test)]
pub(super) fn read_at(at: u64) -> Span {
    Span { at, ..read() }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicBool;

    /// A span's start and its CPU baseline, written together, are read
    /// together however the reads fall against the writes.
    #[test]
    fn a_span_is_read_with_its_own_baseline() {
        let _guard = super::super::lock_tests();
        let clear = || publish(|| { SINCE.store(0, Ordering::Relaxed); CPU_SINCE.store(0, Ordering::Relaxed); });
        clear();
        let done = AtomicBool::new(false);
        std::thread::scope(|scope| {
            scope.spawn(|| {
                for n in 1..200_000u64 {
                    publish(|| {
                        CPU_SINCE.store(n, Ordering::Relaxed);
                        SINCE.store(n, Ordering::Relaxed);
                    });
                }
                done.store(true, Ordering::Relaxed);
            });
            while !done.load(Ordering::Relaxed) {
                let span = read();
                assert_eq!(span.since, span.cpu, "a span's start with another span's baseline");
            }
        });
        clear();
    }

    /// The time worked never goes back, read as spans close and begin: a
    /// span closing between a reader's loads is counted once, never twice.
    #[test]
    fn the_time_worked_is_read_whole_across_spans_closing() {
        let _guard = super::super::lock_tests();
        super::super::THRESHOLD.store(u64::MAX - 1, Ordering::Relaxed);
        let done = AtomicBool::new(false);
        std::thread::scope(|scope| {
            scope.spawn(|| {
                for _ in 0..20_000 {
                    super::super::working();
                    super::super::waiting();
                }
                done.store(true, Ordering::Relaxed);
            });
            let mut before = 0;
            while !done.load(Ordering::Relaxed) {
                let span = read();
                let worked = span.worked(span.at);
                assert!(worked >= before, "the time worked went back: {worked} after {before}");
                before = worked;
            }
        });
        super::super::THRESHOLD.store(u64::MAX, Ordering::Relaxed);
    }
}
