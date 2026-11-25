//! L1's store-barrier substrate (P2-BUILD-PLAN §7, P1C-BARRIER r4 §1): each
//! heap's flag byte, which the store path's one branch reads, the stamps
//! beside its entries, and the segment counter `S` they are read against.
//!
//! A segment runs from one boundary to the next (`Vm::segment_boundary`).
//! Its born stamp is `B = 2S`, captured into every heap at the boundary, so
//! it is fixed for the segment. An entry's stamp says, against `B`:
//! - below `B`: old, made before the segment and not stored into in it;
//! - `B`: born in the segment;
//! - `B + 1`: logged, first-stored in the segment.
//!
//! A boundary clears no stamp: `S` only grows, so every stamp of an earlier
//! segment reads old. While a heap's `L1` bit is clear it has no stamps at
//! all, and neither its stores nor its allocations touch one; switching L1 on
//! is itself a boundary, so whatever was stamped before reads old.
use crate::Vm;
use crate::table::L1;

/// The last segment whose `B + 1` fits a stamp.
const LAST_SEGMENT: u32 = u32::MAX / 2;

/// `S` has no next: its stamps would wrap.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct SegmentsExhausted;

/// The segment after S, never wrapping.
pub(crate) fn next_segment(s: u32) -> Result<u32, SegmentsExhausted> {
    s.checked_add(1).filter(|&next| next <= LAST_SEGMENT).ok_or(SegmentsExhausted)
}

/// Segment S's born stamp, `B`.
pub(crate) fn born_stamp(s: u32) -> u32 {
    2 * s
}

/// What an entry's stamp says in the open segment.
#[cfg(test)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Stamp {
    Old,
    Born,
    Logged,
}

/// One heap's stamps, beside its entries, and the open segment's `B`.
#[derive(Clone, Debug, Default, romacs_snapshot::Snapshot)]
pub(crate) struct Stamps {
    /// `B`, captured at the segment's boundary.
    born: u32,
    /// One an entry while the heap's `L1` bit is set; none while it is clear.
    of: Vec<u32>,
}

impl Stamps {
    /// Entry I, reused from the free entries, was born. The caller tested
    /// the heap's `L1` bit.
    #[inline(always)]
    pub(crate) fn born_at(&mut self, i: usize) {
        if let Some(stamp) = self.of.get_mut(i) {
            *stamp = self.born;
        }
    }
    /// An entry was born at the end. The caller tested the heap's `L1` bit.
    #[inline(always)]
    pub(crate) fn pushed(&mut self) {
        self.of.push(self.born);
    }
    /// The slow path's load, compare and set: whether a store into entry I is
    /// the first of the segment into an old entry, now logged.
    #[inline]
    pub(crate) fn first(&mut self, i: usize) -> bool {
        match self.of.get_mut(i) {
            Some(stamp) if *stamp < self.born => {
                *stamp = self.born + 1;
                true
            }
            _ => false,
        }
    }
    /// What entry I's stamp says, while the heap has stamps.
    #[cfg(test)]
    pub(crate) fn state(&self, i: usize) -> Option<Stamp> {
        let stamp = *self.of.get(i)?;
        Some(if stamp < self.born { Stamp::Old } else if stamp == self.born { Stamp::Born } else { Stamp::Logged })
    }
    /// Whether the heap holds any stamp.
    pub(crate) fn is_empty(&self) -> bool {
        self.of.is_empty()
    }
    /// Stamps held.
    pub(crate) fn len(&self) -> usize {
        self.of.len()
    }
    /// A boundary: BORN is the new segment's `B`.
    fn open(&mut self, born: u32) {
        self.born = born;
    }
    /// L1 went ON, with LEN entries all old, or off, with no stamp left.
    fn enable(&mut self, on: bool, len: usize) {
        self.of = if on { vec![0; len] } else { Vec::new() };
    }
    /// `S` started over: every stamp old.
    fn renormalise(&mut self) {
        self.of.fill(0);
    }
    /// The heap was cut to LEN entries.
    pub(crate) fn truncate(&mut self, len: usize) {
        self.of.truncate(len);
    }
    /// A compaction kept the entries MAP does not send to `usize::MAX`, in
    /// order: their stamps go with them.
    pub(crate) fn compact(&mut self, map: &[usize]) {
        if self.of.is_empty() {
            return;
        }
        let mut i = 0;
        self.of.retain(|_| {
            let live = map[i] != usize::MAX;
            i += 1;
            live
        });
    }
    /// N free fillers went in front of every entry: old, as a free entry's
    /// stamp is until its reuse writes `B`.
    pub(crate) fn prepend(&mut self, n: usize) {
        if !self.of.is_empty() {
            self.of.splice(0..0, std::iter::repeat_n(0, n));
        }
    }
    /// Give back what is held beyond KEEP stamps.
    pub(crate) fn shrink_to(&mut self, keep: usize) {
        self.of.shrink_to(keep);
    }
}

/// A heap the barrier covers: on beta each table, `Slots` and `Functions`.
pub(crate) trait Heap {
    /// Its flag byte, its stamps and how many entries it has.
    fn l1_parts(&mut self) -> (&mut u8, &mut Stamps, usize);
}

impl Vm {
    /// Every heap the barrier covers.
    fn heaps(&mut self) -> [&mut dyn Heap; 6] {
        [&mut self.conses, &mut self.cells, &mut self.closures, &mut self.objects, &mut self.slots, &mut self.functions]
    }
    /// Whether the write log's barrier is on.
    pub(crate) fn l1(&self) -> bool {
        self.conses.flags() & L1 != 0
    }
    /// `S`, the open segment.
    pub(crate) fn segment(&self) -> u32 {
        self.segment
    }
    /// A segment boundary, the one entry point of every kind (a wait, an
    /// escape, a frame end, `garbage-collect`, a turn's dispatch and end):
    /// `S` advances and every heap takes the new segment's `B`, once, fixed
    /// until the next. No stamp is cleared. Should `S` have no next, every
    /// stamp becomes old and `S` starts over at 1: on beta's one mutator a
    /// boundary has no segment open, so that only logs more.
    pub(crate) fn segment_boundary(&mut self) {
        self.segment = match next_segment(self.segment) {
            Ok(next) => next,
            Err(SegmentsExhausted) => {
                for heap in self.heaps() {
                    heap.l1_parts().1.renormalise();
                }
                1
            }
        };
        let born = born_stamp(self.segment);
        for heap in self.heaps() {
            heap.l1_parts().1.open(born);
        }
    }
    /// Turn the write log's barrier ON or off, in every heap, at a boundary:
    /// `S` advances first, so every stamp from before, an index reused while
    /// L1 was off included, reads old. Beta has one mutator, so the boundary
    /// is quiescent; with two, both must be.
    pub(crate) fn set_l1(&mut self, on: bool) {
        self.segment_boundary();
        let flags = if on { L1 } else { 0 };
        for heap in self.heaps() {
            let (flag, stamps, len) = heap.l1_parts();
            *flag = flags;
            stamps.enable(on, len);
        }
    }
    /// Set `S`, for a test of its exhaustion.
    #[cfg(test)]
    pub(crate) fn set_segment(&mut self, s: u32) {
        self.segment = s;
    }
}

#[cfg(test)]
#[path = "stamps_tests.rs"]
mod tests;
