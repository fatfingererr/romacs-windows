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
//! values are, not which, and marks nothing. Mutable slot access also
//! stamps the symbol with the table's write generation, which outlives
//! collections: 0 for a symbol not written since the world's restore, and
//! past a live image's generation for one written since that image
//! (`Slots::advance`).
use crate::heap_part::{Image, SlotImage};
use crate::stamps::Stamps;
use crate::Value;
use crate::table::{L1, RECORDS};

/// Slots to a card.
const CARD: usize = 64;

/// A symbol's slot. Its value cell is this module's: every read and write of
/// it goes through the funnel below (`Vm::var`, `Vm::set_var` and the
/// current buffer's), where a per-mutator cell and a pinned world version
/// can come in; the collector, the image and the restore read it raw
/// (`Slot::raw_value`, registered in `tests/no_remote_references.rs`'s
/// `PAST_THE_BARRIER`, which holds every name past the funnel).
#[derive(romacs_snapshot::Snapshot)]
pub(crate) struct Slot {
    value: Value,
    pub(crate) function: Value,
    pub(crate) version: u64,
    /// GNU `u.s.plist` (lisp.h): the symbol's own property list, owned by the
    /// symbol OBJECT, never by its name. A moving heap Value: a collector
    /// root, marked and forwarded with the slot (gc.rs).
    pub(crate) plist: Value,
    /// Whether and how the variable may have buffer-local values, which
    /// each buffer keeps in its own store (`local_vars.rs`).
    pub(crate) localness: crate::Localness,
    /// Object-owned declaration flag for uninterned symbols.
    pub(crate) declared_special: bool,
    /// The write generation of the last write (`Slots::generation`), 0 when
    /// none since the world's restore.
    written: u32,
    /// The slot's per-mutator cell (`value_cells.rs`), 0 for none.
    #[cfg(feature = "owner-heaps")]
    cell: u32,
}
impl Slot {
    pub(crate) const fn new() -> Self {
        Self {
            value: Value::UNBOUND,
            function: Value::UNBOUND,
            version: 1,
            plist: Value::NIL,
            localness: crate::Localness::Never,
            declared_special: false,
            written: 0,
            #[cfg(feature = "owner-heaps")]
            cell: 0,
        }
    }
    /// The slot's per-mutator cell, 0 for none (`value_cells.rs`).
    #[cfg(feature = "owner-heaps")]
    #[inline(always)]
    pub(crate) fn cell(&self) -> u32 {
        self.cell
    }
    /// Whether the symbol was written since the world was restored: its
    /// definitions are not the world's (`romacs--written-p').
    #[inline(always)]
    pub(crate) fn written_since_restore(&self) -> bool {
        self.written != 0
    }
    /// Whether the symbol was written since the write generation GENERATION
    /// ended: since a live image of it (`Slots::advance`).
    pub(crate) fn written_after(&self, generation: u32) -> bool {
        self.written > generation
    }
}

impl Slot {
    /// The value cell as stored, past the funnel: what the collector, the
    /// image and the restore read (`PAST_THE_BARRIER` holds their files).
    #[inline(always)]
    pub(crate) fn raw_value(&self) -> Value {
        self.value
    }
    /// A slot restored from an image, its value cell VALUE and its function
    /// cell FUNCTION, past the funnel (the code image's restore).
    pub(crate) fn image_slot(value: Value, function: Value) -> Self {
        Self { value, function, ..Self::new() }
    }
    /// As `raw_value`, to rewrite in place (the collector's forwarding, the
    /// restore's relocation).
    #[inline(always)]
    pub(crate) fn raw_value_mut(&mut self) -> &mut Value {
        &mut self.value
    }
}

impl crate::Vm {
    /// SLOT's value cell: the stored value, no buffer-local, forwarding or
    /// watcher (`Vm::variable_value` reads those on top of it). Every read of
    /// a value cell enters here.
    /// With `owner-heaps`, the running mutator's cell when it is on
    /// (`value_cells.rs`).
    #[inline(always)]
    pub(crate) fn var(&self, slot: usize) -> Value {
        #[cfg(feature = "owner-heaps")]
        if let Some(&v) = self.on_cell(slot) {
            return v;
        }
        self.slots[slot].value
    }
    /// Store VALUE in SLOT's value cell, through the slot's write handout
    /// (its card, its written bit, L1's image). Every write enters here.
    /// With `owner-heaps`, into the running mutator's cell when it is on.
    #[inline(always)]
    pub(crate) fn set_var(&mut self, slot: usize, value: Value) {
        #[cfg(feature = "owner-heaps")]
        if let Some(v) = self.on_cell_mut(slot) {
            *v = value;
            return;
        }
        self.slots[slot].value = value;
    }
    /// Store VALUE in SLOT's value cell, as `set_var`; the value it held.
    #[inline(always)]
    pub(crate) fn replace_var(&mut self, slot: usize, value: Value) -> Value {
        #[cfg(feature = "owner-heaps")]
        if let Some(v) = self.on_cell_mut(slot) {
            return std::mem::replace(v, value);
        }
        std::mem::replace(&mut self.slots[slot].value, value)
    }
    /// SLOT's cell in the running mutator, if it has one and it is on.
    #[cfg(feature = "owner-heaps")]
    #[inline(always)]
    fn on_cell(&self, slot: usize) -> Option<&Value> {
        let cell = self.slots[slot].cell as usize;
        if cell == 0 { return None; }
        self.mutator.value_cells.get(cell).filter(|&&v| v != crate::value_cells::NO_CELL)
    }
    /// As `on_cell`, to write.
    #[cfg(feature = "owner-heaps")]
    #[inline(always)]
    fn on_cell_mut(&mut self, slot: usize) -> Option<&mut Value> {
        let cell = self.slots[slot].cell as usize;
        if cell == 0 { return None; }
        self.mutator.value_cells.get_mut(cell).filter(|v| **v != crate::value_cells::NO_CELL)
    }
    /// The current buffer's cell: the buffer its slot holds, nil before the
    /// first one. With `owner-heaps`, the running mutator's own (D5).
    #[inline(always)]
    pub(crate) fn buffer_cell(&self) -> Value {
        #[cfg(feature = "owner-heaps")]
        return self.mutator.value_cells[crate::value_cells::BUFFER_CELL as usize];
        #[cfg(not(feature = "owner-heaps"))]
        self.slots[self.buffer_slot].value
    }
    /// Make VALUE the current buffer's cell's value.
    #[inline(always)]
    pub(crate) fn set_buffer_cell(&mut self, value: Value) {
        #[cfg(feature = "owner-heaps")]
        { self.mutator.value_cells[crate::value_cells::BUFFER_CELL as usize] = value; }
        #[cfg(not(feature = "owner-heaps"))]
        {
            let slot = self.buffer_slot;
            self.slots[slot].value = value;
        }
    }
    /// As `set_buffer_cell`; the value it held.
    #[inline(always)]
    pub(crate) fn replace_buffer_cell(&mut self, value: Value) -> Value {
        #[cfg(feature = "owner-heaps")]
        return std::mem::replace(&mut self.mutator.value_cells[crate::value_cells::BUFFER_CELL as usize], value);
        #[cfg(not(feature = "owner-heaps"))]
        {
            let slot = self.buffer_slot;
            std::mem::replace(&mut self.slots[slot].value, value)
        }
    }
}

#[derive(romacs_snapshot::Snapshot)]
pub(crate) struct Slots {
    list: Vec<Slot>,
    /// The write generation a write stamps its slot with (`write_handout`):
    /// 1 at first, one more at each live image's pass (`advance`).
    generation: u32,
    /// One byte for each `CARD` slots: nonzero when one of them may have
    /// been written since the last collection.
    cards: Vec<u8>,
    /// This heap's flag byte (`table::L1`): any bit set sends a write to the
    /// slow path, out of line.
    flags: u8,
    /// L1's stamp of each slot while `L1` is set (`stamps.rs`).
    stamps: Stamps,
}

impl Default for Slots {
    fn default() -> Self {
        Self { list: Vec::new(), generation: 1, cards: Vec::new(), flags: 0, stamps: Stamps::default() }
    }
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
    /// Give slot I the per-mutator cell CELL (`value_cells.rs`): a field of
    /// the slot's own, not its value, so no write handout.
    #[cfg(feature = "owner-heaps")]
    pub(crate) fn set_cell(&mut self, i: usize, cell: u32) {
        self.list[i].cell = cell;
    }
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
        slot.written = self.generation;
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
        self.list[i].written = self.generation;
    }
    /// Start the image's write history with every slot clear.
    pub(crate) fn clear_written_since_restore(&mut self) {
        for slot in &mut self.list {
            slot.written = 0;
        }
    }
    /// A live image's pass begins (`world::save`): the generation it holds
    /// the writes of, after which every write is stamped past it.
    pub(crate) fn advance(&mut self) -> u32 {
        let generation = self.generation;
        // Four billion passes, more than any session makes; past them the
        // generation would stay, and a write after it read as before it.
        self.generation = generation.saturating_add(1);
        generation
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
