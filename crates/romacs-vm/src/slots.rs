//! The VM's symbol slots, and which of them were written since the last
//! collection.
//!
//! A minor collection reads no slot but those: one written may name what
//! was made since, and every other names only what a collection promoted.
//! Slots are written by plain field assignment all over the VM, so the
//! table hands out `&mut Slot` through nothing but `IndexMut`, which marks
//! the card of the slot it reaches, one byte for `CARD` slots, and takes a
//! new slot through `push`, which marks its card: a write that marks no
//! card does not compile. The collector's own rewrite (`collector_iter_mut`) changes where
//! values are, not which, and marks nothing. Mutable slot access also sets
//! the symbol's written-since-restore bit, which outlives collections.
use crate::Slot;
use crate::heap_part::{Image, SlotImage};
use crate::stamps::Stamps;
use crate::Value;
use crate::table::{L1, RECORDS};

/// Slots to a card.
const CARD: usize = 64;

impl crate::Vm {
    /// SLOT's value cell: the stored value, no buffer-local, forwarding or
    /// watcher (`Vm::variable_value` reads those on top of it). Every read of
    /// a value cell enters here.
    #[inline(always)]
    pub(crate) fn var(&self, slot: usize) -> Value {
        self.slots[slot].value
    }
    /// Store VALUE in SLOT's value cell, through the slot's write handout
    /// (its card, its written bit, L1's image). Every write enters here.
    #[inline(always)]
    pub(crate) fn set_var(&mut self, slot: usize, value: Value) {
        self.slots[slot].value = value;
    }
    /// Store VALUE in SLOT's value cell, as `set_var`; the value it held.
    #[inline(always)]
    pub(crate) fn replace_var(&mut self, slot: usize, value: Value) -> Value {
        std::mem::replace(&mut self.slots[slot].value, value)
    }
    /// The current buffer's cell: the buffer its slot holds, nil before the
    /// first one (D5: the cell R3b makes per mutator).
    #[inline(always)]
    pub(crate) fn buffer_cell(&self) -> Value {
        self.slots[self.buffer_slot].value
    }
    /// Make VALUE the current buffer's cell's value.
    #[inline(always)]
    pub(crate) fn set_buffer_cell(&mut self, value: Value) {
        let slot = self.buffer_slot;
        self.slots[slot].value = value;
    }
    /// As `set_buffer_cell`; the value it held.
    #[inline(always)]
    pub(crate) fn replace_buffer_cell(&mut self, value: Value) -> Value {
        let slot = self.buffer_slot;
        std::mem::replace(&mut self.slots[slot].value, value)
    }
}

#[derive(Default, romacs_snapshot::Snapshot)]
pub(crate) struct Slots {
    list: Vec<Slot>,
    /// One byte for each `CARD` slots: nonzero when one of them may have
    /// been written since the last collection.
    cards: Vec<u8>,
    /// This heap's flag byte (`table::L1`): any bit set sends a write to the
    /// slow path, out of line.
    flags: u8,
    /// L1's stamp of each slot while `L1` is set (`stamps.rs`).
    stamps: Stamps,
}

impl std::ops::Deref for Slots {
    type Target = [Slot];
    #[inline(always)]
    fn deref(&self) -> &[Slot] {
        &self.list
    }
}
impl std::ops::Index<usize> for Slots {
    type Output = Slot;
    #[inline(always)]
    fn index(&self, i: usize) -> &Slot {
        &self.list[i]
    }
}
impl std::ops::IndexMut<usize> for Slots {
    #[inline(always)]
    fn index_mut(&mut self, i: usize) -> &mut Slot {
        if self.flags != 0 {
            return self.index_mut_flagged(i);
        }
        self.write_handout(i)
    }
}
impl<'a> IntoIterator for &'a Slots {
    type Item = &'a Slot;
    type IntoIter = std::slice::Iter<'a, Slot>;
    fn into_iter(self) -> Self::IntoIter {
        self.list.iter()
    }
}

impl Slots {
    /// The slow path of a write to slot I of a flagged heap, before the write.
    #[cold]
    #[inline(never)]
    fn flagged_write(&mut self, i: usize) {
        if self.flags & RECORDS == L1 && self.stamps.first(i) {
            let slot = &self.list[i];
            let image = SlotImage {
                value: slot.value, function: slot.function, plist: slot.plist, localness: slot.localness,
                declared_special: slot.declared_special,
            };
            self.stamps.take(i, Image::Sym(Box::new(image)));
        }
    }
    /// `index_mut` in a flagged heap, out of line: the hook, then the slot,
    /// returned, so the inlined write has nothing to take back from a call.
    #[cold]
    #[inline(never)]
    fn index_mut_flagged(&mut self, i: usize) -> &mut Slot {
        self.flagged_write(i);
        self.write_handout(i)
    }
    /// Slot I as the collector writes it (`reclaim_obarray_symbols`), past
    /// the barrier's hooks.
    pub(crate) fn collector_slot_mut(&mut self, i: usize) -> &mut Slot {
        self.write_handout(i)
    }
    /// Slot I, about to be written: its card set and its symbol marked
    /// written since the world's restore (`romacs--written-p`). Every
    /// handout of a writable slot ends here, flagged or not.
    #[inline(always)]
    fn write_handout(&mut self, i: usize) -> &mut Slot {
        let slot = &mut self.list[i];
        // In bounds: the cards cover every slot (`push`).
        self.cards[i / CARD] = 1;
        slot.written_since_restore = true;
        slot
    }
    /// Slot I, free, is taken for a new symbol (the obarray's free slots):
    /// born, as a pushed one is, so no image is taken of what it held.
    pub(crate) fn reborn(&mut self, i: usize) {
        if self.flags & L1 != 0 {
            self.stamps.born_at(i);
        }
    }
    /// Whether this heap's part holds no first-store image.
    pub(crate) fn part_is_empty(&self) -> bool {
        self.stamps.part_is_empty()
    }
    /// L1's stamps (`stamps.rs`), for tests.
    #[cfg(test)]
    pub(crate) fn stamps(&self) -> &Stamps {
        &self.stamps
    }
    /// SLOT as a new slot, written.
    pub(crate) fn push(&mut self, slot: Slot) {
        let i = self.list.len();
        if i / CARD >= self.cards.len() {
            self.cards.push(0);
        }
        self.cards[i / CARD] = 1;
        self.list.push(slot);
        if self.flags & L1 != 0 { self.stamps.pushed(); }
    }
    pub(crate) fn reserve(&mut self, additional: usize) {
        self.list.reserve(additional);
        self.cards.reserve(additional / CARD + 1);
    }
    /// No slot at all.
    pub(crate) fn clear(&mut self) {
        self.list.clear();
        self.cards.clear();
        self.stamps.truncate(0);
    }
    /// The ranges of slots that may have been written since the last
    /// collection, a card each.
    pub(crate) fn written(&self) -> impl Iterator<Item = std::ops::Range<usize>> + '_ {
        let len = self.list.len();
        self.cards.iter().enumerate().filter(|&(_, &card)| card != 0).map(move |(i, _)| i * CARD..((i + 1) * CARD).min(len))
    }
    pub(crate) fn mark_written_since_restore(&mut self, i: usize) {
        self.list[i].written_since_restore = true;
    }
    /// Start the image's write history with every slot clear.
    pub(crate) fn clear_written_since_restore(&mut self) {
        for slot in &mut self.list {
            slot.written_since_restore = false;
        }
    }
    /// A collection ended: every slot's values are old.
    pub(crate) fn settle(&mut self) {
        self.cards.fill(0);
    }
    /// Whether no slot counts as written: what a completed collection leaves.
    #[cfg(test)]
    pub(crate) fn settled(&self) -> bool {
        self.cards.iter().all(|&card| card == 0)
    }
    /// Every slot, for the collector to rewrite the values of: it marks
    /// nothing.
    pub(crate) fn collector_iter_mut(&mut self) -> std::slice::IterMut<'_, Slot> {
        self.list.iter_mut()
    }
}

impl crate::stamps::Heap for Slots {
    fn l1_parts(&mut self) -> (&mut u8, &mut Stamps, usize) {
        (&mut self.flags, &mut self.stamps, self.list.len())
    }
    /// A slot never moves: its symbol is marked, never rewritten.
    fn visit_part(&mut self, f: &mut dyn FnMut(&mut Value)) {
        for (i, image) in self.stamps.part_mut() {
            f(&mut Value::reference(*i + 1, 7));
            image.visit_values(&mut |v| f(v));
        }
    }
}
