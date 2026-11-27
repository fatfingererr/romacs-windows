//! L1's store-barrier substrate (P2-BUILD-PLAN §7, P1C-BARRIER r4 §1): each
//! heap's flag byte, which the store path's one branch reads, the stamps
//! beside its entries, and the segment counter `S` they are read against.
//!
//! A segment runs from one boundary to the next (`Vm::segment_boundary`).
//! `S` only grows and never repeats, so a stamp kept anywhere as `S` itself
//! (a text family's, an anchor's) can never read born again. The heaps'
//! stamps are narrower: they count from an offset, `Vm::stamp_base`, so the
//! segment's born stamp is `B = 2(S - base)`, captured into every heap at the
//! boundary and fixed for the segment. An entry's stamp says, against `B`:
//! - below `B`: old, made before the segment and not stored into in it;
//! - `B`: born in the segment;
//! - `B + 1`: logged, first-stored in the segment.
//!
//! A boundary clears no stamp: `S` only grows, so every stamp of an earlier
//! segment reads old. While a heap's `L1` bit is clear it has no stamps at
//! all, and neither its stores nor its allocations touch one; switching L1 on
//! is itself a boundary, so whatever was stamped before reads old.
//!
//! A first store's before-image stays beside the stamps, in the heap's part
//! (`heap_part.rs`), until the boundary empties it. While Lisp is replayed
//! (`Vm::set_replaying`) every heap's `L1` bit is clear, so nothing is
//! recorded and `S` stays.
use crate::heap_part::Image;
use crate::table::{L1, REPLAYING};
use crate::{Value, Vm};

/// The last segment past the heaps' offset whose `B + 1` fits a stamp.
const LAST_SEGMENT: u64 = (u32::MAX / 2) as u64;

/// `B` of the segment just past the heaps' offset.
const FIRST_BORN: u32 = 2;

/// The heaps' stamps have no room for segment S: they would wrap.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct SegmentsExhausted;

/// Segment S's born stamp in the heaps, counted from BASE, never wrapping.
pub(crate) fn born_stamp(s: u64, base: u64) -> Result<u32, SegmentsExhausted> {
    let past = s.checked_sub(base).filter(|&past| past <= LAST_SEGMENT).ok_or(SegmentsExhausted)?;
    Ok(2 * u32::try_from(past).map_err(|_| SegmentsExhausted)?)
}

/// The ordered receiver's calls, by kind: what L1b's turn log will take.
#[derive(Clone, Debug, Default, PartialEq, Eq, romacs_snapshot::Snapshot)]
pub(crate) struct OrderedCalls {
    /// Slot writes into vectors over `SMALL` slots and records.
    pub(crate) slots: u64,
    /// Each slot write's holder, slot and old value, for tests.
    #[cfg(test)]
    pub(crate) slot_log: Vec<(usize, usize, Value)>,
    /// Records' slot vectors replaced whole.
    pub(crate) reshapes: u64,
    /// Symbol slots made or reused for an interned symbol.
    pub(crate) born: u64,
}

/// What an entry's stamp says in the open segment.
#[cfg(test)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Stamp {
    Old,
    Born,
    Logged,
}

/// One heap's stamps, beside its entries, the open segment's `B`, and the
/// heap's part: the before-images of its first stores in the segment.
#[derive(Clone, Debug, Default, romacs_snapshot::Snapshot)]
pub(crate) struct Stamps {
    /// `B`, captured at the segment's boundary.
    born: u32,
    /// One an entry while the heap's `L1` bit is set; none while it is clear.
    of: Vec<u32>,
    /// Each entry first stored into in the segment, once, and what it held.
    part: Vec<(usize, Image)>,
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
    /// Whether entry I was born in the segment: L1's own funnels log nothing
    /// for it. False while the heap has no stamps.
    #[inline]
    pub(crate) fn born(&self, i: usize) -> bool {
        self.of.get(i) == Some(&self.born)
    }
    /// Keep IMAGE, entry I's before its first store in the segment.
    #[inline]
    pub(crate) fn take(&mut self, i: usize, image: Image) {
        self.part.push((i, image));
    }
    /// The heap's part: each entry first stored into in the segment, once.
    #[cfg(test)]
    pub(crate) fn part(&self) -> &[(usize, Image)] {
        &self.part
    }
    /// Zero every image entry I has in the part (`Image::wipe`).
    pub(crate) fn wipe_images(&mut self, i: usize) {
        for (_, image) in self.part.iter_mut().filter(|(at, _)| *at == i) {
            image.wipe();
        }
    }
    /// Whether the heap's part holds no image.
    pub(crate) fn part_is_empty(&self) -> bool {
        self.part.is_empty()
    }
    /// The part's function images: each id and the function it held.
    pub(crate) fn images(&self) -> impl Iterator<Item = (usize, &crate::Function)> {
        self.part.iter().filter_map(|(i, image)| match image {
            Image::Fn(function) => Some((*i, &**function)),
            _ => None,
        })
    }
    /// Every entry of the part and its image, to mark or rewrite.
    pub(crate) fn part_mut(&mut self) -> &mut [(usize, Image)] {
        &mut self.part
    }
    /// What entry I's stamp says, while the heap has stamps.
    #[cfg(test)]
    pub(crate) fn state(&self, i: usize) -> Option<Stamp> {
        let stamp = *self.of.get(i)?;
        Some(if stamp < self.born { Stamp::Old } else if stamp == self.born { Stamp::Born } else { Stamp::Logged })
    }
    /// Whether the heap holds any stamp.
    #[cfg(test)]
    pub(crate) fn is_empty(&self) -> bool {
        self.of.is_empty()
    }
    /// Stamps held.
    pub(crate) fn len(&self) -> usize {
        self.of.len()
    }
    /// A boundary: the part is emptied, and BORN is the new segment's `B`.
    fn open(&mut self, born: u32) {
        if !self.part.is_empty() {
            self.part.clear();
        }
        self.born = born;
    }
    /// L1 went ON, with LEN entries all old, or off, with no stamp left.
    fn enable(&mut self, on: bool, len: usize) {
        self.of = if on { vec![0; len] } else { Vec::new() };
        self.part.clear();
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
    /// order: their stamps go with them. The caller tested the heap's `L1` bit.
    pub(crate) fn compact(&mut self, map: &[usize]) {
        let mut i = 0;
        self.of.retain(|_| {
            let live = map[i] != usize::MAX;
            i += 1;
            live
        });
    }
    /// N free fillers went in front of every entry: old, as a free entry's
    /// stamp is until its reuse writes `B`. The caller tested the heap's `L1`
    /// bit.
    pub(crate) fn prepend(&mut self, n: usize) {
        self.of.splice(0..0, std::iter::repeat_n(0, n));
    }
    /// The heap grew to LEN entries, the new ones free fillers: old, as
    /// `prepend`'s are (`owner-heaps`' new cards). The caller tested the
    /// heap's `L1` bit.
    #[cfg(feature = "owner-heaps")]
    pub(crate) fn extend_to(&mut self, len: usize) {
        self.of.resize(len, 0);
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
    /// Its part's targets, as Values, and every Value of its images, to mark
    /// or rewrite (a target rewritten moves its entry's index).
    fn visit_part(&mut self, f: &mut dyn FnMut(&mut Value));
}

impl Vm {
    /// Every heap the barrier covers.
    pub(crate) fn heaps(&mut self) -> [&mut dyn Heap; 6] {
        [&mut self.conses, &mut self.cells, &mut self.closures, &mut self.objects, &mut self.slots, &mut self.functions]
    }
    /// Whether the write log's barrier is on.
    pub(crate) fn l1(&self) -> bool {
        self.l1
    }
    /// Whether every heap's part is empty.
    pub(crate) fn heap_parts_empty(&self) -> bool {
        self.conses.part_is_empty() && self.cells.part_is_empty() && self.closures.part_is_empty()
            && self.objects.part_is_empty() && self.slots.part_is_empty() && self.functions.part_is_empty()
    }
    /// Ready the heap for an exporter, which writes it for another process
    /// to load: no L1 image may reach the artifact (P0A-9, P0A-10). With a
    /// part open, the segment ends (its images dropped, text zeroed:
    /// `heap_part.rs`) and a full collection frees what only they kept
    /// alive, which an exporter walking a table by position would publish.
    /// With none open it does nothing. Every exporter enters through here;
    /// one that cannot settle the heap itself refuses (`require_no_l1_images`).
    pub fn settle_l1_for_export(&mut self) -> Result<(), String> {
        if !self.heap_parts_empty() {
            self.segment_boundary();
            // REENTRY(collect_garbage, collector): an exporter's entry: no engine runs, and the exporter keeps no heap Value across it
            self.collect_garbage();
        }
        self.require_no_l1_images()
    }
    /// Refuse an export while a heap part holds an image.
    pub(crate) fn require_no_l1_images(&self) -> Result<(), String> {
        if self.heap_parts_empty() {
            Ok(())
        } else {
            Err("no export: l1_parts hold first-store images (end the segment first: Vm::settle_l1_for_export)".into())
        }
    }
    /// Every heap part's targets and images' Values: collector roots,
    /// rewritten by a compaction (`heap_part.rs`).
    pub(crate) fn visit_heap_parts(&mut self, f: &mut dyn FnMut(&mut Value)) {
        for heap in self.heaps() {
            heap.visit_part(f);
        }
    }
    /// Lisp is being replayed, or no longer: with L1 on, every heap's
    /// `REPLAYING` bit is set while it is, so the slow paths record nothing.
    /// The `L1` bit stays, so stamps go on following their tables; `S`
    /// stays, and no stamp is touched.
    #[cfg_attr(not(test), expect(dead_code, reason = "L1c's replay sets it"))]
    pub(crate) fn set_replaying(&mut self, replaying: bool) {
        self.mutator.replaying = replaying;
        let set = self.l1 && replaying;
        for heap in self.heaps() {
            let flag = heap.l1_parts().0;
            *flag = if set { *flag | REPLAYING } else { *flag & !REPLAYING };
        }
        #[cfg(feature = "owner-heaps")]
        self.sync_owner_heap_flags();
    }
    /// Whether the ordered receiver records now: L1 is on and nothing is
    /// replayed.
    fn ordered_on(&self) -> bool {
        self.l1 && !self.mutator.replaying
    }
    /// The ordered receiver's call points (`Mutator`'s turn log, L1b's; a
    /// count until then). A slot write into a vector over `SMALL` slots or a
    /// record, before the write (`Vm::update_element`).
    fn l1_slot_write(&mut self, i: usize, k: usize, old: Value) {
        let _ = (i, k, old);
        self.mutator.l1_ordered.slots += 1;
        #[cfg(test)]
        self.mutator.l1_ordered.slot_log.push((i, k, old));
    }
    /// Record I's slot vector OLD is replaced whole (`records_reshape`),
    /// before the replacement.
    pub(crate) fn l1_record_reshape(&mut self, i: usize, old: &[Value]) {
        if self.ordered_on() && !self.objects.born(i) {
            let _ = old;
            self.mutator.l1_ordered.reshapes += 1;
        }
    }
    /// Symbol slot SLOT was made for a new interned symbol, or reused for one
    /// from the obarray's free slots: L1's Born record.
    pub(crate) fn l1_born_symbol(&mut self, slot: usize) {
        if self.ordered_on() {
            let _ = slot;
            self.mutator.l1_ordered.born += 1;
        }
    }
    /// Store NEW in slot K of the vector or record at entry I: every slot
    /// write's one seam. With L1 on, a slot of an ordered holder (a vector
    /// over `SMALL` slots, a record) gives its old value to the ordered
    /// receiver first, once K is valid and unless the holder was born in the
    /// segment. GC's card and `DIRTY`, and the heap's own hook (`Holder`),
    /// are `Table::update_element`'s.
    #[inline]
    pub(crate) fn update_element(&mut self, i: usize, k: usize, new: Value) -> Result<(), crate::table::SlotFault> {
        if self.objects.flags() & L1 != 0 {
            self.ordered_slot(i, k)?;
        }
        self.objects.update_element(i, k, new)
    }
    /// The slots RANGE of the vector or record at entry I, to rewrite in
    /// place (a reverse, a fill): `update_element`'s seam for many slots.
    /// With L1 on, each slot of an ordered holder gives its old value to the
    /// ordered receiver first, once RANGE is valid.
    pub(crate) fn update_elements(&mut self, i: usize, range: std::ops::Range<usize>) -> Result<&mut [Value], crate::table::SlotFault> {
        if self.objects.flags() & L1 != 0 {
            self.ordered_range(i, range.clone())?;
        }
        self.objects.elements_mut(i, range)
    }
    /// `update_elements`' capture, out of line.
    #[cold]
    #[inline(never)]
    fn ordered_range(&mut self, i: usize, range: std::ops::Range<usize>) -> Result<(), crate::table::SlotFault> {
        let start = range.start;
        if let Some(old) = self.objects.ordered_slots(i, range)?
            && self.ordered_on()
        {
            let old = old.to_vec();
            for (k, old) in old.into_iter().enumerate() {
                self.l1_slot_write(i, start + k, old);
            }
        }
        Ok(())
    }
    /// `update_element`'s capture, out of line.
    #[cold]
    #[inline(never)]
    fn ordered_slot(&mut self, i: usize, k: usize) -> Result<(), crate::table::SlotFault> {
        if let Some(old) = self.objects.ordered_slot(i, k)?
            && self.ordered_on()
        {
            self.l1_slot_write(i, k, old);
        }
        Ok(())
    }
    /// A segment boundary, the one entry point of every kind (a wait, an
    /// escape, a frame end, `garbage-collect`, a turn's dispatch and end):
    /// `S` advances, and with L1 on every heap takes the new segment's `B`,
    /// once, fixed until the next, and empties its part (`open_heaps`); with
    /// L1 off that is all. No stamp is cleared. On beta's one mutator a
    /// boundary has no segment open, so the reset at the end of the heaps'
    /// stamp room only logs more.
    pub(crate) fn segment_boundary(&mut self) {
        // A u64: at a boundary a nanosecond, 584 years to wrap.
        self.segment += 1;
        // Off, no heap holds a stamp or an image: `S` alone moves (L1b's
        // boundaries run at every turn and wait).
        if self.l1 {
            self.open_heaps();
        }
    }
    /// Every heap takes the open segment's `B` and empties its part. Should
    /// the heaps' stamps have no room for `S`, every one of them becomes old
    /// and their offset moves to just below `S`.
    fn open_heaps(&mut self) {
        let born = match born_stamp(self.segment, self.stamp_base) {
            Ok(born) => born,
            Err(SegmentsExhausted) => {
                for heap in self.heaps() {
                    heap.l1_parts().1.renormalise();
                }
                self.stamp_base = self.segment - 1;
                born_stamp(self.segment, self.stamp_base).unwrap_or(FIRST_BORN)
            }
        };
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
        self.l1 = on;
        let flags = match (on, self.mutator.replaying) {
            (false, _) => 0,
            (true, false) => L1,
            (true, true) => L1 | REPLAYING,
        };
        for heap in self.heaps() {
            let (flag, stamps, len) = heap.l1_parts();
            // Only L1's own bits: an owner's turn keeps its (`owner-heaps`).
            *flag = (*flag & !(L1 | REPLAYING)) | flags;
            stamps.enable(on, len);
        }
        #[cfg(feature = "owner-heaps")]
        self.sync_owner_heap_flags();
        if on {
            self.open_heaps();
        }
    }
}

#[cfg(test)]
#[path = "stamps_tests.rs"]
mod tests;
