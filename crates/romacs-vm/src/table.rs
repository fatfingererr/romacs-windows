//! A heap table: the entries a Value indexes and, beside them, one colour
//! byte each, which is both the allocator's map and the collector's marks
//! (design note gc-smooth.md 4.1). Entries enter only through this type, so
//! occupancy is exact by construction, and they do not move but in a
//! compaction.
//!
//! A colour is FREE, QUARANTINED (under verify), or in use with bits beside
//! it. MARK is a collection's: marking sets it, after a completed mark the dead
//! are the entries in use without it, and `sweep' frees those and clears it.
//! So after a finished collection a table holds no marks; one a key press or a
//! panic ended keeps them, unread, until the next mark clears them (`raw'),
//! or a settle does.
//!
//! OLD and DIRTY serve the generations (section 4.16 of the design note). A
//! sweep leaves each survivor exactly OLD and clean; an entry allocated since is
//! young. Every store into an entry sets its DIRTY, with no test of the entry
//! or the value: the bit means "written since the last collection", and only
//! on an old entry does a collection read it, by reading the entry again. A
//! put into a strong hash table, which is costly to read again and written
//! often, instead logs the key and the value (`Barrier`). Marks come and go
//! without touching either bit.
//!
//! The restored world image is a third generation, which no collection frees
//! (`Vm::make_image_permanent`), kept beside the colours (`ImageSet`), so the
//! restore writes none. The image is dense and never moves: its entries are the
//! indices below its length. A permanent one is one nothing has written since
//! the restore: to a full it counts as reached, as an old entry does to a
//! minor, so a full never reads it, and never writes its colour. A remembered
//! one, in the image's bitmap, was written since, or is of a kind the mark
//! itself must see: every full reads it as a root. A store makes an image entry
//! dirty, and the next collection, of either kind, remembers it before any
//! sweep clears its DIRTY (`remember_dirty`); a put into an image strong hash
//! table, which logs instead, remembers it at once.
use crate::Value;
use crate::data::Object;
use crate::hash::HashTable;
use crate::heap_part::HeapEntry;
use crate::stamps::Stamps;
use std::ops::Index;
use std::sync::atomic::{AtomicU8, Ordering};

const FREE: u8 = 0;
const IN_USE: u8 = 0x01;
/// This collection's mark reached the entry. The sign bit, so that "in use
/// and not yet reached", a mark's question of every reference it follows, is
/// one test: the colour, as a signed byte, is positive.
const MARK: u8 = 0x80;
/// Free under verify, never to be reused: not in use, and never positive.
const QUARANTINED: u8 = 0x84;
/// The entry was stored into since the last collection.
const DIRTY: u8 = 0x08;
/// The entry survived a collection.
const OLD: u8 = 0x10;
/// The entry is frozen (`owner-heaps`): a store into it takes the slow
/// path, whatever its heap (P2-BUILD-PLAN §7).
#[cfg(feature = "owner-heaps")]
const FROZEN: u8 = 0x20;
const LOW_BITS: u64 = 0x0101_0101_0101_0101;
/// A heap's flag byte, which the barrier's holder test reads at every store
/// and handout: any bit set sends the store to the slow path, out of line.
/// On beta a heap is a table (and `Slots`, and `Functions`). `L1`: the write
/// log is on (P2-BUILD-PLAN §7); with it clear the byte is 0 and a store
/// touches no stamp.
pub(crate) const L1: u8 = 0x01;
/// Beside `L1`: this mutator replays Lisp (`Vm::set_replaying`), so the slow
/// paths record nothing. Stamps still follow the table (`L1` alone says so).
pub(crate) const REPLAYING: u8 = 0x02;
/// The bits under which a first store is recorded: `L1`, not replaying.
pub(crate) const RECORDS: u8 = L1 | REPLAYING;
/// `Slots`' and `Functions`' flag byte, never a table's: shared mode is on
/// (`owner_thread.rs`), so every write reaching the slow path is refused.
#[cfg(feature = "owner-heaps")]
pub(crate) const SHARED: u8 = 0x40;
/// Entries a card covers (`Table::cards`): a multiple of eight, so that a
/// card's colours are whole words.
pub(crate) const CARD: usize = 64;

#[cfg(feature = "owner-heaps")]
mod owner;
#[cfg(feature = "owner-heaps")]
pub(crate) use owner::{Fill, H_BUF, OWNER, WORLD_HEAP};
/// What a free entry of an owner's new card holds (`owner::Fill`): with the
/// feature off, nothing is asked of an entry kind.
#[cfg(not(feature = "owner-heaps"))]
pub(crate) trait Fill {}
#[cfg(not(feature = "owner-heaps"))]
impl<T> Fill for T {}

/// Bytes of entries past which a table stops copying to grow.
const RESERVE_FROM: usize = 1 << 20;
/// The address space such a table takes, once. Pages are committed as they
/// are touched; a table past this copies to grow, as any `Vec`.
const RESERVE_BYTES: usize = 8 << 30;

/// Values a table's log holds before it gives up: only a native loop that
/// never polls puts so many between two collections.
const LOG_GIVES_UP: usize = 1 << 19;

/// Whether an entry of colour COLOR is in use and no mark has reached it.
/// STICKY is `OLD` in a minor collection's mark, to which every old entry
/// counts as reached already, and 0 in any other (to which the image's
/// untouched entries count as reached by their index, `ImageSet`).
#[inline]
fn unreached(color: u8, sticky: u8) -> bool {
    color & (IN_USE | MARK | sticky) == IN_USE
}

#[path = "table_image.rs"]
mod image_set;
mod storage;
use storage::Storage;
#[cfg(test)]
#[path = "table_storage_tests.rs"]
mod storage_tests;
use image_set::ImageSet;
#[path = "table_sweep.rs"]
mod sweep;
use sweep::Sweep;

/// What a sweep of entries did (`RawTable::sweep_range`): how many it freed,
/// the end of the last still in use, and the lowest freed (`usize::MAX` for
/// none). Sweeps of several ranges add up (`RangeSwept::and`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct RangeSwept {
    pub(crate) freed: usize,
    pub(crate) last: usize,
    pub(crate) lowest: usize,
}

impl Default for RangeSwept {
    fn default() -> Self {
        Self { freed: 0, last: 0, lowest: usize::MAX }
    }
}

impl RangeSwept {
    /// This sweep's figures and OTHER's, of ranges apart.
    pub(crate) fn and(self, other: Self) -> Self {
        Self { freed: self.freed + other.freed, last: self.last.max(other.last), lowest: self.lowest.min(other.lowest) }
    }
}

/// A table as a mark's threads see it (gc_mark.rs): entries one at a time, and
/// atomic colours. Good only while the table neither grows nor is otherwise
/// touched, which a stopped mutator ensures.
pub(crate) struct RawTable<T> {
    entries: *mut T,
    colors: *const AtomicU8,
    len: usize,
    /// What the table was when this was made: what `holds' asks again.
    free: usize,
    quarantined: usize,
    generation: u64,
    /// `OLD` for a minor's mark, 0 for any other (`unreached`).
    sticky: u8,
    /// The image's entries, which a full's mark counts as reached unless
    /// remembered: a copy, empty for a minor's.
    image: ImageSet,
}

// SAFETY: the one place a collection's threads meet outside the compiler's
// sight. Colours are atomic; entries are read while nothing writes them, and
// written only by the thread that claimed them, or swept them, alone. A
// thread reads an entry only if its type is `Sync' (`get'), or through a view
// that reads no `Cell' (gc_mark.rs `Seen').
unsafe impl<T> Sync for RawTable<T> {}

impl<T> RawTable<T> {
    #[inline(always)]
    fn color(&self, i: usize) -> &AtomicU8 {
        assert!(i < self.len, "a Value past its table");
        // SAFETY: in bounds, and AtomicU8 has the layout of u8; nothing reads
        // the colours but through this while a mark runs.
        unsafe { &*self.colors.add(i) }
    }
    /// Mark entry I if it is in use: true for the one caller that does.
    #[inline(always)]
    pub(crate) fn claim(&self, i: usize) -> bool {
        let color = self.color(i);
        // Of the threads that saw it unreached, one finds the bit clear.
        unreached(color.load(Ordering::Relaxed), self.sticky) && !self.image.permanent(i) && color.fetch_or(MARK, Ordering::Relaxed) & MARK == 0
    }
    pub(crate) fn is_free(&self, i: usize) -> bool {
        self.color(i).load(Ordering::Relaxed) & IN_USE == 0
    }
    pub(crate) fn len(&self) -> usize {
        self.len
    }
    /// Whether TABLE is still as it was when this was made: the same storage,
    /// entries and colours both, length, free entries and marks. Anything that
    /// allocated, grew, swept or compacted it since would make a sweep through
    /// this write where it must not, or free what was made after the mark; a
    /// mark begun or cleared since would make it free what this one reached.
    /// It is the table's shape and marks, not its entries' contents, which
    /// the VM writes between a mark and its sweep (a cell's value, a weak
    /// table pruned, the dead before a compaction made `Object::Free').
    pub(crate) fn holds(&self, table: &Table<T>) -> bool {
        std::ptr::eq(self.entries, table.entries.as_ptr()) && std::ptr::eq(self.colors.cast::<u8>(), table.colors.as_ptr())
            && self.len == table.entries.len() && self.len == table.colors.len()
            && self.free == table.free && self.quarantined == table.quarantined && self.generation == table.generation
    }
    /// A sweep of entries RANGE: each dead one through DESTROY, which leaves a
    /// tombstone owning nothing, then free (QUARANTINE: quarantined), and
    /// every survivor exactly old. The entries freed, the end of the last
    /// still in use, and the lowest freed (`usize::MAX` for none). SAFETY:
    /// RANGE is this caller's alone, and starts on a multiple of 8.
    pub(crate) unsafe fn sweep_range(&self, range: std::ops::Range<usize>, quarantine: bool, mut destroy: impl FnMut(usize, &mut T)) -> RangeSwept {
        assert!(range.end <= self.len, "a range past its table");
        debug_assert!(range.start % 8 == 0);
        let dead = if quarantine { QUARANTINED } else { FREE };
        // Only this range: other threads hold the ones beside it.
        let base = range.start;
        // SAFETY: RANGE lies in the colours and the entries (asserted: both
        // are `len` long) and is this caller's alone (this function's
        // contract); AtomicU8 has the layout of u8. No mark runs, so nothing
        // else reads an entry of the range while this lives.
        let (colors, entries) = unsafe {
            (std::slice::from_raw_parts_mut((self.colors as *mut u8).add(base), range.len()), std::slice::from_raw_parts_mut(self.entries.add(base), range.len()))
        };
        // OLD's bit of each byte, moved down beside its in-use bit, counts as
        // a mark in a minor's sweep; in a full's, an untouched image entry is
        // reached by its index.
        let old_too = if self.sticky == 0 { 0 } else { LOW_BITS };
        let mut sweep = Sweep { colors, entries, base, sticky: self.sticky, old_too, dead, quarantine, destroy: &mut destroy, freed: 0, last: 0, lowest: usize::MAX };
        // The range below the image's end asks which of its entries are the
        // image's; the rest is swept as if no image were restored.
        let image_end = self.image.len.saturating_sub(base).min(range.len());
        let mut at = 0;
        while at < image_end { at = sweep.step::<true>(at, image_end, &self.image); }
        while at < range.len() { at = sweep.step::<false>(at, range.len(), &self.image); }
        RangeSwept { freed: sweep.freed, last: sweep.last, lowest: sweep.lowest }
    }
    /// Entry I, which any thread may read. SAFETY: nothing writes it for as
    /// long as this lives.
    #[inline(always)]
    pub(crate) unsafe fn get(&self, i: usize) -> &T
    where
        T: Sync,
    {
        // SAFETY: this function's contract, and T: Sync lets any thread read it.
        unsafe { self.get_unsync(i) }
    }
    /// Entry I, for a view that reads no part of it a `Cell' or a lock guards.
    /// SAFETY: as `get', and the caller reads only such parts.
    #[inline(always)]
    pub(crate) unsafe fn get_unsync(&self, i: usize) -> &T {
        assert!(i < self.len, "a Value past its table");
        // SAFETY: in bounds, and nothing writes it while this lives (the contract).
        unsafe { &*self.entries.add(i) }
    }
    /// Entry I, the caller's alone. SAFETY: the caller claimed it, and nothing
    /// else reaches it for as long as this lives.
    #[allow(clippy::mut_from_ref)]
    #[inline(always)]
    pub(crate) unsafe fn get_mut(&self, i: usize) -> &mut T {
        assert!(i < self.len, "a Value past its table");
        // SAFETY: in bounds, and only the caller reaches it while this lives (the contract).
        unsafe { &mut *self.entries.add(i) }
    }
}

/// The keys and values put into a table's old strong hash tables since the
/// last collection. Apart from the entries, so a `Stores` can hold it beside
/// a `&mut HashTable`.
#[derive(Default, romacs_snapshot::Snapshot)]
struct Barrier {
    values: Vec<Value>,
    /// The log overflowed and was dropped: it records nothing until the next
    /// collection, which must not trust the generations.
    lost: bool,
}

/// Whether V can name an entry of a table: an object, a cons, a closure or a
/// cell, by its physical tag, and neither nil nor t, which share two of them.
#[inline]
fn names_entry(v: Value) -> bool {
    (0b0001_1101u64 >> (v.0 & 7)) & 1 != 0 && v.0 > Value::TRUE.0
}

impl Barrier {
    /// NEW goes into a strong hash table coloured COLOR.
    #[inline(always)]
    fn stored(&mut self, color: u8, new: Value) {
        if names_entry(new) && color & OLD != 0 {
            on_store(self, new);
        }
    }
}

/// NEW, which names an entry, was stored in an old one. A reference into the
/// private heap may name a young entry, and a frozen value a young region,
/// which a minor frees unreached (`Vm::sweep_young_regions`); the executable
/// image's values are never collected.
#[cold]
#[inline(never)]
fn on_store(barrier: &mut Barrier, new: Value) {
    if barrier.lost || (crate::Vm::image_value(new) && crate::frozen::executable_image(new.payload())) { return; }
    barrier.values.push(new);
    if barrier.values.len() >= LOG_GIVES_UP {
        *barrier = Barrier { lost: true, ..Barrier::default() };
    }
}

/// Why `Table::update_element` stored nothing. Holds no Value: each caller
/// already has the offending one and builds its own fault from it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SlotFault {
    NotSlots,
    OutOfRange,
}

/// The barrier of the object a `HashTable` lives in, for that table's writing
/// methods to tell each key and value they put in.
pub(crate) struct Stores<'t> {
    barrier: &'t mut Barrier,
    color: &'t mut u8,
    /// A weak table's entries are no strong edges: the table is dirtied, for
    /// the next collection's weak rounds.
    weak: bool,
    /// An image table's word of the remembered bitmap and its bit: a put sets
    /// no DIRTY, so it is remembered here, whatever is put (a symbol of an
    /// obarray of its own, which only a full reclaims, too).
    image: Option<(&'t mut u64, u64)>,
    /// The holder's heap has its `L1` bit set: L1's hash funnels record.
    l1: bool,
    /// The table was born in the open segment: they log nothing for it.
    born: bool,
}

impl Stores<'_> {
    /// Whether L1's own hash funnels record this operation: the heap's `L1`
    /// bit is set and the table is not born in the segment (`hash.rs`'s,
    /// L1b's).
    #[expect(dead_code, reason = "L1b's hash funnels (hash.rs) read it")]
    pub(crate) fn logs(&self) -> bool {
        self.l1 && !self.born
    }
    #[inline]
    pub(crate) fn stored(&mut self, new: Value) {
        if self.weak {
            *self.color |= DIRTY;
        } else {
            if let Some((word, bit)) = &mut self.image { **word |= *bit; }
            self.barrier.stored(*self.color, new);
        }
    }
}

#[derive(romacs_snapshot::Snapshot)]
pub(crate) struct Table<T> {
    entries: Storage<T>,
    colors: Storage<u8>,
    /// No free entry lies below this.
    cursor: usize,
    /// Entries FREE.
    free: usize,
    /// Entries QUARANTINED, which count as free.
    quarantined: usize,
    /// Whether `entries' holds its one reservation: `capacity' then says
    /// what the table has touched, and it never shrinks.
    reserved: bool,
    /// The longest the table has been since its pages were last returned.
    high: usize,
    /// A mark began and no sweep has ended it: marks may be left.
    marking: bool,
    /// `OLD` while a minor's mark stands, to which the old count as
    /// reached (`unreached`), and 0 otherwise.
    sticky: u8,
    /// Which marks the colours hold: a new mark, or marks cleared, is another.
    generation: u64,
    barrier: Barrier,
    /// A byte per `CARD` entries, set when an entry of the card is handed
    /// out or stored into, and cleared when a collection leaves every entry
    /// old and clean. Outside a set card every entry in use is exactly old
    /// and clean (image bits aside), so a minor reads and sweeps the set
    /// cards alone: what changed since the last collection, not the table.
    /// Never shorter than the colours need (`store_parts`).
    cards: Storage<u8>,
    /// The restored image's entries (`ImageSet`).
    image: ImageSet,
    /// This heap's flag byte (`L1`).
    flags: u8,
    /// L1's stamp of each entry while `L1` is set (`stamps.rs`).
    stamps: Stamps,
    /// A full's mark stands: the image's untouched entries count as reached.
    image_reached: bool,
    /// Each card's heap, and each heap's flag byte (`owner-heaps`).
    #[cfg(feature = "owner-heaps")]
    heaps: owner::Heaps,
    /// Free entries `alloc' has handed out again, for tests.
    #[cfg(test)]
    pub(crate) reused: usize,
}

impl<T> Default for Table<T> {
    fn default() -> Self {
        Self {
            entries: Storage::default(), colors: Storage::default(), cursor: 0, free: 0, quarantined: 0, reserved: false, high: 0, marking: false, sticky: 0, generation: 0, barrier: Barrier::default(), image: ImageSet::default(), flags: 0, stamps: Stamps::default(), image_reached: false, cards: Storage::default(),
            #[cfg(feature = "owner-heaps")]
            heaps: owner::Heaps::default(),
            #[cfg(test)]
            reused: 0,
        }
    }
}

impl<T> Index<usize> for Table<T> {
    type Output = T;
    #[inline]
    fn index(&self, i: usize) -> &T {
        #[cfg(feature = "owner-heaps")]
        return match self.entries.exclusive_get(i) { Some(entry) => entry, None => self.index_cold(i) };
        #[cfg(not(feature = "owner-heaps"))]
        &self.entries[i]
    }
}

impl<'a, T> IntoIterator for &'a Table<T> {
    type Item = &'a T;
    type IntoIter = std::slice::Iter<'a, T>;
    fn into_iter(self) -> Self::IntoIter {
        self.entries.iter()
    }
}

impl Table<(Value, Value)> {
    /// As `set_car` or `set_cdr` (FIELD 0 or 1), for a caller that found this
    /// heap's flag byte 0: GC's card and `DIRTY` alone, and no call.
    #[inline(always)]
    pub(crate) fn set_half_unflagged(&mut self, i: usize, field: usize, new: Value) {
        debug_assert_eq!(self.store_flags(i), 0, "the caller found the flag byte clear");
        let (entry, color, _, _) = self.store_parts(i);
        *color |= DIRTY;
        if field == 0 { entry.0 = new } else { entry.1 = new }
    }
    #[inline]
    pub(crate) fn set_car(&mut self, i: usize, new: Value) {
        let (entry, color) = self.store_at(i);
        *color |= DIRTY;
        entry.0 = new;
    }
    #[inline]
    pub(crate) fn set_cdr(&mut self, i: usize, new: Value) {
        let (entry, color) = self.store_at(i);
        *color |= DIRTY;
        entry.1 = new;
    }
    /// As `set_cdr`, for the collector (`apply_undo_edits`): past the
    /// barrier's hooks, its card and `DIRTY` alone.
    pub(crate) fn collector_set_cdr(&mut self, i: usize, new: Value) {
        self.collector_entry_mut(i).1 = new;
    }
}

impl Table<Value> {
    #[inline]
    pub(crate) fn set(&mut self, i: usize, new: Value) {
        let (entry, color) = self.store_at(i);
        *color |= DIRTY;
        *entry = new;
    }
}

impl Table<Object> {
    /// Store NEW in slot K of the vector or record at entry I.
    #[inline]
    pub(crate) fn update_element(&mut self, i: usize, k: usize, new: Value) -> Result<(), SlotFault> {
        let (entry, color) = self.store_at(i);
        let (Object::Vector(items) | Object::Record(items)) = entry else {
            return Err(SlotFault::NotSlots);
        };
        let slot = items.get_mut(k).ok_or(SlotFault::OutOfRange)?;
        *color |= DIRTY;
        *slot = new;
        Ok(())
    }
    /// The old value of slot K of the vector or record at entry I, for the
    /// ordered receiver (`Vm::update_element`), K checked first: none for a
    /// vector of at most `SMALL` slots (its heap part images it whole) or a
    /// holder born in the segment.
    pub(crate) fn ordered_slot(&self, i: usize, k: usize) -> Result<Option<Value>, SlotFault> {
        Ok(self.ordered_slots(i, k..k + 1)?.map(|old| old[0]))
    }
    /// As `ordered_slot`, for the slots RANGE (`Vm::update_elements`).
    pub(crate) fn ordered_slots(&self, i: usize, range: std::ops::Range<usize>) -> Result<Option<&[Value]>, SlotFault> {
        let (ordered, items) = match self.entries.get(i) {
            Some(Object::Vector(items)) => (items.len() > crate::heap_part::SMALL, items),
            Some(Object::Record(items)) => (true, items),
            _ => return Err(SlotFault::NotSlots),
        };
        let old = items.get(range).ok_or(SlotFault::OutOfRange)?;
        Ok((ordered && !self.born(i)).then_some(old))
    }
    /// The slots RANGE of the vector or record at entry I, to rewrite in
    /// place: `update_element` for many slots at once, through the same
    /// barrier (`Vm::update_elements`).
    pub(crate) fn elements_mut(&mut self, i: usize, range: std::ops::Range<usize>) -> Result<&mut [Value], SlotFault> {
        let (entry, color) = self.store_at(i);
        let (Object::Vector(items) | Object::Record(items)) = entry else {
            return Err(SlotFault::NotSlots);
        };
        let slots = items.get_mut(range).ok_or(SlotFault::OutOfRange)?;
        *color |= DIRTY;
        Ok(slots)
    }
    /// The hash table at entry I, if it is one, and what its stores tell. Not
    /// `entry_mut`: a whole-entry hook would re-trace the table on every put.
    /// A flagged heap's hook sees the handout first (a hash table is a
    /// holder: its puts are its own funnels').
    #[inline]
    pub(crate) fn hash_mut(&mut self, i: usize) -> Option<(&mut HashTable, Stores<'_>)> {
        #[cfg(feature = "owner-heaps-count")]
        self.census_holder(i);
        #[cfg(feature = "owner-heaps")]
        let flagged = i < self.entries.len() && self.store_flags(i) != 0;
        #[cfg(not(feature = "owner-heaps"))]
        let flagged = self.flags != 0;
        if flagged {
            if !matches!(self.entries.get(i), Some(Object::HashTable(_))) { return None; }
            self.flagged_store(i);
        }
        let l1 = self.flags & RECORDS == L1;
        let born = l1 && self.born(i);
        let (entry, color, barrier, image) = self.store_parts(i);
        let Object::HashTable(table) = entry else { return None };
        let weak = table.weakness != crate::hash::Weakness::None;
        let image = (i < image.len).then(|| (&mut image.remembered[i / 64], 1 << (i % 64)));
        Some((&mut **table, Stores { barrier, color, weak, image, l1, born }))
    }
    /// A put of VALUE into the hash table at entry I, as far as the barrier
    /// knows, for a test elsewhere of what empties the log.
    #[cfg(test)]
    pub(crate) fn log_a_put(&mut self, i: usize, value: Value) {
        self.hash_mut(i).expect("a hash table").1.stored(value);
    }
    pub(crate) fn swap(&mut self, a: usize, b: usize) {
        *self.store_at(a).1 |= DIRTY;
        *self.store_at(b).1 |= DIRTY;
        self.entries.swap(a, b);
    }
    /// Entry TARGET to change, beside entry SOURCE to read, a different one.
    /// Not with owner heaps, whose callers copy the source first: their storage
    /// borrows one element at a time.
    #[cfg(not(feature = "owner-heaps"))]
    pub(crate) fn entry_mut_with(&mut self, target: usize, source: usize) -> (&mut Object, &Object) {
        *self.store_at(target).1 |= DIRTY;
        self.entries.pair_mut(target, source)
    }
}

/// The kinds of entry a `&mut` may be had to. Not conses or cells, whose few
/// stores `set_car`, `set_cdr` and `set` name.
pub(crate) trait WholeEntry {}
impl WholeEntry for Object {}
impl WholeEntry for crate::Closure {}

impl<T: WholeEntry + HeapEntry + Fill> Table<T> {
    /// Entry I, to change anywhere. The borrow keeps everything else off this
    /// table while it lives, and nothing runs Lisp without the VM it is part of.
    #[inline]
    pub(crate) fn entry_mut(&mut self, i: usize) -> &mut T {
        let (entry, color) = self.store_at(i);
        *color |= DIRTY;
        entry
    }
    /// As `entry_mut`, for an I that may be past the table.
    #[inline]
    pub(crate) fn get_entry_mut(&mut self, i: usize) -> Option<&mut T> {
        if i >= self.entries.len() {
            return None;
        }
        Some(self.entry_mut(i))
    }
}

impl<T: HeapEntry + Fill> Table<T> {
    /// Entry I and its colour, borrowed apart: what a store needs, for one
    /// test of I. Two references, so the flagged path returns them in
    /// registers: a handler that inlines a store keeps its dispatch a jump.
    #[inline(always)]
    fn store_at(&mut self, i: usize) -> (&mut T, &mut u8) {
        #[cfg(feature = "owner-heaps-count")]
        self.census_holder(i);
        // With owner heaps, an entry not inline (a shared table's, parked)
        // takes the flagged path too, so this inlined store makes no cold
        // call that returns, and `store_parts`' own inline test folds into
        // this one.
        #[cfg(feature = "owner-heaps")]
        if i >= self.inline_len() || self.store_flags_inline(i) != 0 {
            return self.store_at_flagged(i);
        }
        #[cfg(not(feature = "owner-heaps"))]
        if self.store_flags(i) != 0 {
            return self.store_at_flagged(i);
        }
        let (entry, color, _, _) = self.store_parts(i);
        (entry, color)
    }
    /// `store_at` in a flagged heap, out of line: the hook, then the parts,
    /// returned, so the inlined store has nothing to take back from a call.
    #[cold]
    #[inline(never)]
    fn store_at_flagged(&mut self, i: usize) -> (&mut T, &mut u8) {
        self.flagged_store(i);
        let (entry, color, _, _) = self.store_parts(i);
        (entry, color)
    }
    /// The slow path of a store or handout into entry I of a flagged heap,
    /// before the write: L1's first store of the segment into an old entry
    /// keeps its before-image, in place, in the heap's part (`heap_part.rs`).
    #[cold]
    #[inline(never)]
    fn flagged_store(&mut self, i: usize) {
        #[cfg(feature = "owner-heaps")]
        self.owner_slow_store(i);
        if self.flags & RECORDS == L1 && self.stamps.first(i) {
            let image = self.entries[i].image();
            self.stamps.take(i, image);
        }
    }
    /// Entry I to wipe (`clear-string`), past L1's hooks: its card and
    /// `DIRTY` alone, and any image of it the heap's part took in the segment
    /// zeroed, so no copy of the secret is left. The wipe is a write L1 does
    /// not log and cannot undo.
    pub(crate) fn unlogged_entry_mut(&mut self, i: usize) -> &mut T {
        // Past the holder test: in shared mode only a home entry is wiped.
        #[cfg(feature = "owner-heaps")]
        if self.store_flags(i) & owner::FOREIGN != 0 {
            crate::owner_thread::refuse_with(crate::owner_thread::Kind::Owner, || format!("wipe entry {i}"));
        }
        self.stamps.wipe_images(i);
        let (entry, color, _, _) = self.store_parts(i);
        *color |= DIRTY;
        entry
    }
    /// Entry I as the collector writes it, past the barrier's hooks: its
    /// card and `DIRTY` alone.
    pub(crate) fn collector_entry_mut(&mut self, i: usize) -> &mut T {
        let (entry, color, _, _) = self.store_parts(i);
        *color |= DIRTY;
        entry
    }
}

impl<T> Table<T> {
    /// Whether this table's storage is its own alone (`Storage::is_exclusive`).
    pub(crate) fn is_exclusive(&self) -> bool {
        self.entries.is_exclusive() && self.colors.is_exclusive() && self.cards.is_exclusive()
    }
    /// Whether entry I was born in the open segment (`Stamps::born`): L1's
    /// own funnels log nothing for it.
    #[inline]
    pub(crate) fn born(&self, i: usize) -> bool {
        self.stamps.born(i)
    }
    /// This heap's flag byte (`L1`): what allocation tests.
    #[inline(always)]
    pub(crate) fn flags(&self) -> u8 {
        self.flags
    }
    /// The flag byte a store into entry I tests (P2-BUILD-PLAN §7): this
    /// heap's, or with `owner-heaps` the flag byte of the heap entry I's card
    /// belongs to, beside the colour's `FROZEN`. Non-zero sends the store to
    /// the slow path.
    #[inline(always)]
    /// How many entries a handler's hot path may reach inline: all of them
    /// while the table is exclusive, none while shared (its storage parked),
    /// so a handler whose index is past it leaves for its general path by
    /// tail call, making no cold call that returns.
    #[inline(always)]
    pub(crate) fn inline_len(&self) -> usize {
        #[cfg(feature = "owner-heaps")]
        return self.entries.exclusive_len();
        #[cfg(not(feature = "owner-heaps"))]
        self.entries.len()
    }
    /// Entry I if a handler's hot path may reach it inline (`inline_len`).
    #[inline(always)]
    pub(crate) fn inline_get(&self, i: usize) -> Option<&T> {
        #[cfg(feature = "owner-heaps")]
        return self.entries.exclusive_get(i);
        #[cfg(not(feature = "owner-heaps"))]
        self.entries.get(i)
    }
    /// `store_flags` for a handler's hot path: nonzero, so the handler
    /// leaves for its flagged path by tail call, unless entry I's colour is
    /// inline.
    #[inline(always)]
    pub(crate) fn store_flags_inline(&self, i: usize) -> u8 {
        #[cfg(feature = "owner-heaps")]
        return self.holder_flags_inline(i);
        #[cfg(not(feature = "owner-heaps"))]
        self.store_flags(i)
    }
    pub(crate) fn store_flags(&self, i: usize) -> u8 {
        #[cfg(feature = "owner-heaps")]
        return self.holder_flags(i);
        #[cfg(not(feature = "owner-heaps"))]
        {
            let _ = i;
            self.flags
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
    /// As `store_at`, with the image's set beside: what a hash table's
    /// stores need.
    #[inline]
    fn store_parts(&mut self, i: usize) -> (&mut T, &mut u8, &mut Barrier, &mut ImageSet) {
        debug_assert!(self.colors.len() >= self.entries.len(), "a colour for every entry");
        debug_assert!(self.cards.len() * CARD >= self.colors.len(), "a card for every colour");
        // `colors` is never the shorter than `entries`, and `cards` covers
        // every colour, at any instruction: `push` and `collector_prepend`
        // lengthen the colours first, `cut` and `collector_compact` shorten
        // the entries first, and `dense` makes them equal; `push`,
        // `collector_prepend` and `dense` lengthen the cards before the
        // colours, and `cut` shortens them after.
        // With owner heaps a shared table's three storages are parked together
        // (`Storage::park`): every element is then reached one at a time, a
        // set card byte only read, and no slice of them is formed. An entry
        // indexed inline means the table is exclusive: beta's path below.
        #[cfg(feature = "owner-heaps")]
        if i >= self.entries.exclusive_len() {
            return self.store_parts_shared(i);
        }
        {
            let entry = &mut self.entries[i];
            #[cfg(feature = "owner-heaps")]
            debug_assert!(self.colors.is_exclusive() && self.cards.is_exclusive(), "a table's storages share together");
            #[cfg(not(feature = "owner-heaps"))]
            let (cards, colors) = (&mut self.cards, &mut self.colors);
            #[cfg(feature = "owner-heaps")]
            let (cards, colors) = (self.cards.exclusive_slice_mut(), self.colors.exclusive_slice_mut());
            // SAFETY: I is within `entries` (just indexed), and `colors` is
            // never the shorter, at any instruction, so that a panic part way
            // leaves it so; `cards` covers every colour the same way (above).
            // With owner heaps, I was indexed inline, so the table is
            // exclusive and none of its storages is parked: CARDS and COLORS
            // are every card and colour.
            // (No bounds check on the card: this is every store's path.)
            // UNSAFE(bounds checks: every store's path, where two more checks measured +0.35% on keys-c; beta's own block, kept, both builds while exclusive, P1 S1b)
            let color = unsafe {
                *cards.get_unchecked_mut(i / CARD) = 1;
                colors.get_unchecked_mut(i)
            };
            (entry, color, &mut self.barrier, &mut self.image)
        }
    }
    /// `store_parts` of a shared table.
    #[cfg(feature = "owner-heaps")]
    #[cold]
    #[inline(never)]
    fn store_parts_shared(&mut self, i: usize) -> (&mut T, &mut u8, &mut Barrier, &mut ImageSet) {
        let entry = self.entries.at_mut(i);
        self.cards.dirty(i / CARD);
        (entry, self.colors.at_mut(i), &mut self.barrier, &mut self.image)
    }
    #[inline]
    pub(crate) fn len(&self) -> usize {
        self.entries.len()
    }
    pub(crate) fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
    #[inline]
    pub(crate) fn get(&self, i: usize) -> Option<&T> {
        #[cfg(feature = "owner-heaps")]
        return match self.entries.exclusive_get(i) { Some(entry) => Some(entry), None => self.get_cold(i) };
        #[cfg(not(feature = "owner-heaps"))]
        self.entries.get(i)
    }
    pub(crate) fn iter(&self) -> std::slice::Iter<'_, T> {
        self.entries.iter()
    }
    /// Every entry, past the barrier: the collector's own writes, which only
    /// `gc*.rs` and this file make (`tests/no_remote_references.rs`).
    pub(crate) fn collector_entries_mut(&mut self) -> &mut [T] {
        &mut self.entries
    }
}

/// Allocation: an owner's turn allocates into its heap (`owner-heaps`).
impl<T: Fill> Table<T> {
    /// A new entry holding VALUE: the lowest free one, else one at the end.
    /// Its index.
    #[inline]
    pub(crate) fn alloc(&mut self, value: T) -> usize {
        if self.flags != 0 {
            // An owner's turn alone (no `L1`) bumps its cursor here; the rest,
            // a new card included, goes out of line.
            #[cfg(feature = "owner-heaps")]
            if self.flags == owner::OWNER && let Some(i) = self.owner_bump() {
                return self.owner_place(i, value);
            }
            return self.alloc_flagged(value);
        }
        self.alloc_stamped(value, false)
    }
    /// `alloc` in a flagged heap, out of line, so the inlined allocation is
    /// beta's behind one test.
    #[inline(never)]
    fn alloc_flagged(&mut self, value: T) -> usize {
        let stamp = self.flags & L1 != 0;
        #[cfg(feature = "owner-heaps")]
        if self.flags & OWNER != 0 {
            return self.owner_alloc(value, stamp);
        }
        self.alloc_stamped(value, stamp)
    }
    /// As `alloc`, for a caller that found this heap's flag byte 0: no stamp.
    #[inline]
    pub(crate) fn alloc_unflagged(&mut self, value: T) -> usize {
        self.alloc_stamped(value, false)
    }
    /// `alloc`, writing `B` to the entry's stamp when STAMP.
    #[inline(always)]
    fn alloc_stamped(&mut self, value: T, stamp: bool) -> usize {
        if self.free == 0 {
            return self.push_stamped(value, stamp);
        }
        #[cfg(feature = "owner-heaps")]
        let Some(i) = self.next_free_world() else { return self.push_stamped(value, stamp) };
        #[cfg(not(feature = "owner-heaps"))]
        let i = self.next_free();
        #[cfg(test)]
        { self.reused += 1; }
        self.free -= 1;
        self.cursor = i + 1;
        // With owner heaps a world allocation runs only on an exclusive table
        // (shared mode allocates into its home heap): its elements are
        // indexed whole, so each store's only call is a bounds panic, which
        // returns to nothing.
        #[cfg(feature = "owner-heaps")]
        {
            self.cards.exclusive_slice_mut()[i / CARD] = 1;
            self.colors.exclusive_slice_mut()[i] = IN_USE;
            if stamp { self.stamps.born_at(i); }
            self.entries.exclusive_slice_mut()[i] = value;
        }
        #[cfg(not(feature = "owner-heaps"))]
        {
            self.cards.dirty(i / CARD);
            self.colors[i] = IN_USE;
            if stamp { self.stamps.born_at(i); }
            self.entries[i] = value;
        }
        i
    }
    /// A new entry at the end, whatever is free below it. Its index.
    #[inline]
    pub(crate) fn push(&mut self, value: T) -> usize {
        if self.flags != 0 {
            return self.push_flagged(value);
        }
        self.push_stamped(value, false)
    }
    /// `push` in a flagged heap, out of line (`alloc_flagged`).
    #[inline(never)]
    fn push_flagged(&mut self, value: T) -> usize {
        // At the end even in an owner's turn: a caller of `push` and `extend`
        // may know the index before it asks (`Vm::thaw`).
        let stamp = self.flags & L1 != 0;
        self.push_stamped(value, stamp)
    }
    /// `push`, writing `B` to the entry's stamp when STAMP.
    #[inline(always)]
    fn push_stamped(&mut self, value: T, stamp: bool) -> usize {
        // A push changes the elements' length: never while shared, refused
        // before the card below is touched.
        #[cfg(feature = "owner-heaps")]
        self.refuse_if_shared(|| "push".to_owned());
        #[cfg(feature = "owner-heaps")]
        assert!(self.is_exclusive(), "a shared table's elements changed length");
        #[cfg(feature = "owner-heaps")]
        return self.push_exclusive(value, stamp);
        #[cfg(not(feature = "owner-heaps"))]
        {
            if self.entries.len() == self.entries.capacity() {
                self.grow();
            }
            // The card and the colour first: no entry is ever without them (`store_at`).
            let i = self.colors.len();
            if i / CARD == self.cards.len() {
                self.cards.push(1);
            } else {
                self.cards[i / CARD] = 1;
            }
            self.colors.push(IN_USE);
            if stamp { self.stamps.pushed(); }
            self.entries.push(value);
            self.entries.len() - 1
        }
    }
    /// `push_stamped` on a table asserted exclusive: its lengths and its card
    /// read inline (`Storage::exclusive_len`, `exclusive_slice_mut`), so the
    /// push makes no cold call that returns.
    #[cfg(feature = "owner-heaps")]
    #[inline(always)]
    fn push_exclusive(&mut self, value: T, stamp: bool) -> usize {
        if self.entries.exclusive_len() == self.entries.capacity() {
            self.grow();
        }
        // The card and the colour first: no entry is ever without them (`store_at`).
        let i = self.colors.exclusive_len();
        if i / CARD == self.cards.exclusive_len() {
            self.cards.push(1);
            self.heaps_follow_cards();
        } else {
            self.cards.exclusive_slice_mut()[i / CARD] = 1;
        }
        self.colors.push(IN_USE);
        if stamp { self.stamps.pushed(); }
        self.entries.push(value);
        self.entries.exclusive_len() - 1
    }
    pub(crate) fn extend(&mut self, values: impl IntoIterator<Item = T>) {
        for value in values {
            self.push(value);
        }
    }
}

impl<T> Table<T> {
    /// The lowest free entry at or above `cursor', there being one: the
    /// first zero colour, found as `memchr` finds a byte, many at a time.
    #[cfg(not(feature = "owner-heaps"))]
    #[inline]
    fn next_free(&self) -> usize {
        let at = self.cursor;
        if self.colors[at] == FREE {
            return at;
        }
        at + memchr::memchr(FREE, &self.colors[at..]).expect("a table's count of free entries")
    }
    /// Room for at least one more: past RESERVE_FROM, where a copy would be
    /// a stall a person can feel, once and for all (`may_reserve').
    #[cold]
    fn grow(&mut self) {
        let size = size_of::<T>().max(1);
        if !self.reserved && self.entries.capacity() * size >= RESERVE_FROM && crate::world::arena::may_reserve() {
            let more = (RESERVE_BYTES / size).saturating_sub(self.entries.len());
            if self.entries.try_reserve_exact(more).is_ok() {
                self.reserved = true;
                let _ = self.colors.try_reserve_exact(more);
                return;
            }
        }
        self.entries.reserve(1);
    }
    pub(crate) fn reserve(&mut self, additional: usize) {
        self.entries.reserve(additional);
        self.colors.reserve(additional);
    }
    /// Entries this table's storage holds, or has touched once it reserved.
    pub(crate) fn capacity(&self) -> usize {
        if self.reserved { self.high.max(self.entries.len()) } else { self.entries.capacity() }
    }
    /// Bytes the table holds for those entries, its colours included.
    pub(crate) fn capacity_bytes(&self) -> usize {
        self.capacity() * (size_of::<T>() + 1)
    }
    /// Entries free to reuse, quarantined ones included.
    #[inline]
    pub(crate) fn unused(&self) -> usize {
        self.free + self.quarantined
    }
    /// Entries in use.
    #[inline]
    pub(crate) fn live(&self) -> usize {
        self.entries.len() - self.unused()
    }
    /// Whether entry I is free or quarantined: a Value naming it is stale.
    pub(crate) fn is_free(&self, i: usize) -> bool {
        self.colors[i] & IN_USE == 0
    }
    /// The table for a mark's threads, what the last mark left if a key press
    /// or a panic ended it gone: it would stop this one at entries it marked.
    /// SAFETY: until the last use of what this returns, the table is not
    /// dropped, and changes only through it; `RawTable::holds' checks that.
    pub(crate) unsafe fn raw(&mut self, minor: bool) -> RawTable<T> {
        if self.marking {
            self.clear_marks();
        }
        self.marking = true;
        self.sticky = if minor { OLD } else { 0 };
        self.image_reached = !minor;
        self.generation += 1;
        RawTable {
            entries: self.entries.as_mut_ptr(), colors: self.colors.as_mut_ptr().cast(), len: self.entries.len(),
            free: self.free, quarantined: self.quarantined, generation: self.generation, sticky: self.sticky,
            image: if minor { ImageSet::default() } else { self.image.clone() },
        }
    }
    /// Mark entry I, as `RawTable::claim'.
    #[cfg(test)]
    pub(crate) fn mark(&mut self, i: usize) -> bool {
        if !unreached(self.colors[i], self.sticky) || self.reached_as_image(i) {
            return false;
        }
        self.colors[i] |= MARK;
        true
    }
    /// Whether entry I counts as reached by a full's mark standing as an
    /// untouched image entry.
    #[inline]
    fn reached_as_image(&self, i: usize) -> bool {
        self.image_reached && self.image.permanent(i)
    }
    /// Whether a mark in progress has reached entry I.
    #[inline(always)]
    pub(crate) fn marked(&self, i: usize) -> bool {
        let color = self.colors[i];
        color & IN_USE != 0 && (color & (MARK | self.sticky) != 0 || self.reached_as_image(i))
    }
    /// Every mark gone, and the free entries counted again: a collection
    /// stopped short. A mark changes neither the generations nor the log, so
    /// one stopped while it marked leaves both as they were. One stopped
    /// part way through its sweep has not: a survivor in a range it swept is
    /// old and clean, and may name a young entry in a range it did not reach.
    /// A VM used again after that promotes everything first
    /// (`Vm::restore_nesting`).
    pub(crate) fn clear_marks(&mut self) {
        let (mut free, mut quarantined) = (0, 0);
        for color in &mut self.colors {
            // Only a mark is written: an image entry's colour page stays the image's.
            if *color & (IN_USE | MARK) == IN_USE | MARK { *color &= !MARK; }
            free += usize::from(*color == FREE);
            quarantined += usize::from(*color == QUARANTINED);
        }
        (self.free, self.quarantined, self.cursor, self.marking, self.sticky, self.image_reached) = (free, quarantined, 0, false, 0, false);
        #[cfg(feature = "owner-heaps")]
        self.owner_cards_swept();
        self.generation += 1;
    }
    /// After a completed mark: every dead entry through DESTROY, which leaves
    /// a tombstone owning nothing, then free (under QUARANTINE, never reused
    /// and never cut), every mark gone, and the dead tail cut. Entries freed.
    #[cfg(test)]
    pub(crate) fn sweep(&mut self, quarantine: bool, destroy: impl FnMut(&mut T)) -> usize {
        let raw = tests::raw_of(self);
        let mut destroy = destroy;
        let swept = tests::sweep_whole(&raw, quarantine, |_, entry| destroy(entry));
        self.swept(swept, quarantine);
        swept.freed
    }
    /// The books of a sweep in ranges (`RawTable::sweep_range'), SWEPT in
    /// all: a full's of every entry, a minor's of the set cards (`touched`).
    pub(crate) fn swept(&mut self, swept: RangeSwept, quarantine: bool) {
        if quarantine { self.quarantined += swept.freed } else { self.free += swept.freed }
        // No free entry lay below the cursor, and the sweep freed none
        // below its lowest: `next_free` starts from there, not from the
        // bottom of an old generation it would cross each minor.
        if !quarantine { self.cursor = self.cursor.min(swept.lowest); }
        // A minor swept the set cards alone: what is in use in the others,
        // old, ends the table where it is above the last it swept.
        let last = if self.sticky == OLD {
            let len = self.colors.len().min(self.entries.len());
            self.colors[swept.last.min(len)..len].iter().rposition(|&color| color != FREE).map_or(swept.last, |i| swept.last + i + 1)
        } else {
            swept.last
        };
        (self.marking, self.sticky, self.image_reached) = (false, 0, false);
        self.generation += 1;
        // Every survivor is old and clean, so nothing logged still stands.
        self.barrier = Barrier::default();
        // An owner's cards stay, free or not: their entries are its heap's.
        #[cfg(feature = "owner-heaps")]
        let last = { self.owner_cards_swept(); last.max(self.heaps.owned_end) };
        self.cut(last);
        self.cards.fill(0);
    }
    /// Drop the entries from LEN on, all free tombstones.
    fn cut(&mut self, len: usize) {
        self.high = self.high.max(self.entries.len());
        self.free -= self.entries.len() - len;
        self.entries.truncate(len);
        self.colors.truncate(len);
        self.stamps.truncate(len);
        self.cards.truncate(len.div_ceil(CARD));
        #[cfg(feature = "owner-heaps")]
        self.heaps_follow_cards();
    }
    /// Give back what the table holds beyond twice its entries, or FLOOR:
    /// a reserved table, past what the next BUDGET allocations will touch.
    pub(crate) fn shrink(&mut self, floor: usize, budget: usize) {
        let len = self.entries.len();
        if !self.reserved {
            let keep = len.saturating_mul(2).max(floor);
            self.entries.shrink_to(keep);
            self.colors.shrink_to(keep);
            self.stamps.shrink_to(keep);
            return;
        }
        let keep = len.saturating_add(budget).saturating_mul(2);
        if self.high > keep {
            let size = size_of::<T>().max(1);
            // SAFETY: past KEEP, which is past the length, both are spare
            // capacity the table owns and nothing reads, within the reservation.
            unsafe {
                crate::world::arena::release_spare(self.entries.as_mut_ptr().cast(), keep * size, self.high * size);
                crate::world::arena::release_spare(self.colors.as_mut_ptr(), keep, self.high.min(self.colors.capacity()));
            }
            self.high = keep;
        }
    }
    /// Whether any entry is of the restored image: one a compaction keeps
    /// where it is.
    fn holds_image(&self) -> bool {
        self.image.len > 0
    }
    /// Where a compaction after the mark standing puts each entry, and how
    /// many of PADS fillers go in front: the live ones in order, each down
    /// past the dead; `usize::MAX` for the dead. The image's entries, dense
    /// and never freed, have no dead below them and stay where they are; no
    /// filler goes in front of them, which would move them, and with nothing
    /// live, none either.
    pub(crate) fn compaction_map(&self, pads: usize) -> (Vec<usize>, usize) {
        let pinned = self.holds_image();
        let (mut map, mut next, mut any) = (Vec::with_capacity(self.entries.len()), if pinned { 0 } else { pads }, false);
        for i in 0..self.entries.len() {
            let live = self.marked(i);
            any |= live;
            map.push(if live { next += 1; next - 1 } else { usize::MAX });
        }
        (map, if any && !pinned { pads } else { 0 })
    }
    /// Compaction, the entries MAP (`compaction_map`) keeps, in order, each
    /// through KEEP but a permanent one, which names only image entries, none
    /// of which moved. The table is left dense.
    pub(crate) fn collector_compact(&mut self, map: &[usize], mut keep: impl FnMut(&mut T)) {
        self.high = self.high.max(self.entries.len());
        assert_eq!(map.len(), self.entries.len(), "a compaction map for every entry");
        let (entries, image) = (&mut self.entries, &self.image);
        let mut i = 0;
        entries.retain_mut(|entry| {
            let live = map[i] != usize::MAX;
            if live && !image.permanent(i) {
                keep(entry);
            }
            i += 1;
            live
        });
        if self.flags & L1 != 0 { self.stamps.compact(map); }
        self.dense();
    }
    /// N fillers in front of every entry, which move up past them.
    pub(crate) fn collector_prepend(&mut self, n: usize, filler: impl FnMut() -> T) {
        if n == 0 {
            return;
        }
        // Cards and colours for them first, whatever FILLER does (`store_at`).
        self.cards.resize((self.entries.len() + n).div_ceil(CARD), 0);
        #[cfg(feature = "owner-heaps")]
        { debug_assert!(!self.has_owned_cards(), "no entry of an owner moves"); self.heaps_follow_cards(); }
        self.colors.resize(self.entries.len() + n, FREE);
        if self.flags & L1 != 0 { self.stamps.prepend(n); }
        self.entries.splice(0..0, std::iter::repeat_with(filler).take(n));
        self.dense();
    }
    /// Every entry in use, and old: what a compaction leaves are survivors.
    fn dense(&mut self) {
        // Never shorter than the entries on the way (`store_parts`), the
        // cards before the colours.
        self.cards.resize(self.entries.len().div_ceil(CARD), 0);
        #[cfg(feature = "owner-heaps")]
        self.heaps_follow_cards();
        self.colors.resize(self.entries.len(), OLD | IN_USE);
        debug_assert!(self.flags & L1 == 0 || self.stamps.len() == self.entries.len(), "a stamp for every entry while L1 is on");
        // The image's colours are written only where a mark is to clear:
        // its pages stay the image's.
        let image = self.image.len.min(self.colors.len());
        for color in &mut self.colors[..image] {
            if *color != OLD | IN_USE { *color = OLD | IN_USE; }
        }
        self.colors[image..].fill(OLD | IN_USE);
        (self.cursor, self.free, self.quarantined, self.marking, self.sticky, self.image_reached) = (self.entries.len(), 0, 0, false, 0, false);
        self.cards.fill(0);
        self.generation += 1;
        self.barrier = Barrier::default();
    }
    /// A minor's start. To its mark every old entry counts as reached
    /// (`raw`), but those it must read again, here the ones stored into
    /// since the last collection (and `read_again_at`'s). Each of those is
    /// made young for this collection and returned, for the mark to claim
    /// and read as it does the young; being roots, all survive, and the
    /// sweep leaves them old again. No other colour is written. A minor that
    /// ends any other way promotes everything (`Vm::promote_all`), which
    /// ages them again. Only the set cards are looked at (`touched`), and in
    /// them a word of eight colours with none dirty is passed at one test.
    pub(crate) fn read_again(&mut self) -> Vec<usize> {
        let mut again = Vec::new();
        let runs = self.touched();
        let image = &mut self.image;
        for run in runs {
            let colors = &mut self.colors[run.clone()];
            for (w, word) in colors.chunks_mut(8).enumerate() {
                if word.iter().all(|&color| color & DIRTY == 0) { continue; }
                for (k, color) in word.iter_mut().enumerate() {
                    if *color & (IN_USE | OLD | DIRTY) == (IN_USE | OLD | DIRTY) {
                        let i = run.start + w * 8 + k;
                        // A store into an image entry, recorded before the
                        // sweep clears its DIRTY.
                        if i < image.len { image.remember(i); }
                        *color &= !OLD;
                        again.push(i);
                    }
                }
            }
        }
        again
    }
    /// The entries of the set cards, in runs of whole cards (the last cut
    /// at the table's end): all of the table a minor reads or sweeps.
    pub(crate) fn touched(&self) -> Vec<std::ops::Range<usize>> {
        let len = self.entries.len();
        let mut runs: Vec<std::ops::Range<usize>> = Vec::new();
        // Eight cards a word: a table's cards are mostly clear.
        for (w, word) in self.cards.chunks(8).enumerate() {
            if word.iter().all(|&set| set == 0) { continue; }
            for (k, _) in word.iter().enumerate().filter(|&(_, &set)| set != 0) {
                let card = w * 8 + k;
                let range = card * CARD..((card + 1) * CARD).min(len);
                if range.is_empty() { return runs; }
                match runs.last_mut() {
                    Some(run) if run.end == range.start => run.end = range.end,
                    _ => runs.push(range),
                }
            }
        }
        runs
    }
    /// Under verify, at a minor's start: every entry in use outside a set
    /// card is exactly old and clean, which is what lets a minor pass the
    /// card unread. A store or an allocation that set no card fails here.
    /// A mark a key press ended leaves its marks, for the next mark to
    /// clear (`raw`).
    pub(crate) fn check_cards(&self, table: &str) {
        let checked = if self.marking { OLD | DIRTY } else { OLD | DIRTY | MARK };
        for (i, &color) in self.colors[..self.entries.len()].iter().enumerate() {
            if self.cards[i / CARD] == 0 && color & IN_USE != 0 {
                assert!(color & checked == OLD, "{table} entry {i} is young or dirty (colour {color:#x}) outside a set card");
            }
        }
    }
    /// The entries in use that the mark standing did not reach and WANTED
    /// accepts: the dead, before their sweep.
    pub(crate) fn unreached(&self, wanted: impl Fn(&T) -> bool) -> Vec<u32> {
        self.colors.iter().zip(&self.entries).enumerate()
            .filter(|&(i, (&color, entry))| unreached(color, self.sticky) && !self.reached_as_image(i) && wanted(entry))
            .map(|(i, _)| i as u32).collect()
    }
    /// As `read_again`, of the entries AT alone: the old ones WHOLE asks for.
    pub(crate) fn read_again_at(&mut self, at: &[u32], whole: &dyn Fn(&T) -> bool) -> Vec<usize> {
        let mut again = Vec::new();
        let (colors, entries) = (&mut self.colors, &self.entries);
        for i in at.iter().map(|&i| i as usize) {
            let (Some(color), Some(entry)) = (colors.get_mut(i), entries.get(i)) else { continue };
            if *color & (IN_USE | OLD) == (IN_USE | OLD) && whole(entry) {
                *color &= !OLD;
                // Young for this collection: its sweep must meet it.
                self.cards[i / CARD] = 1;
                again.push(i);
            }
        }
        again
    }
    /// Every entry in use becomes old, as a sweep would leave it, and the log
    /// is empty: what a world image holds, whose every entry is old to the
    /// process that restores it.
    pub(crate) fn settle_old(&mut self) {
        // What a stopped collection left first: its marks, and free entries
        // its sweep never counted.
        if self.marking {
            self.clear_marks();
        }
        self.remember_dirty();
        for color in &mut self.colors {
            // Written only where it changes: an image entry's colour page
            // stays the image's.
            if *color & IN_USE != 0 && *color != OLD | IN_USE { *color = OLD | IN_USE; }
        }
        self.cards.fill(0);
        (self.sticky, self.image_reached) = (0, false);
        self.barrier = Barrier::default();
    }
    /// Whether every entry in use is exactly old, of the image or not, and
    /// the log is empty: what a completed collection leaves, and what an
    /// image may hold.
    pub(crate) fn settled(&self) -> bool {
        self.barrier.values.is_empty() && !self.barrier.lost && self.colors.iter().all(|&color| matches!(color, FREE | QUARANTINED) || color == (OLD | IN_USE))
    }
    /// Every entry becomes of the image: remembered if REMEMBERED asks for
    /// it, else permanent. A restore's, of a settled and dense table (a world
    /// is captured dense): no colour is written.
    pub(crate) fn make_permanent(&mut self, remembered: impl Fn(&T) -> bool) {
        if self.marking {
            self.clear_marks();
        }
        assert_eq!(self.unused(), 0, "an image's table is dense");
        self.image = ImageSet { len: self.entries.len(), remembered: vec![0; self.entries.len().div_ceil(64)] };
        for (i, entry) in self.entries.iter().enumerate() {
            if remembered(entry) { self.image.remember(i); }
        }
    }
    /// Every image entry stored into since the last collection, remembered.
    /// Every collection runs this, or `read_again`, before a sweep clears
    /// DIRTY. A word of eight colours with none dirty is passed at one test.
    fn remember_dirty(&mut self) {
        let len = self.image.len.min(self.colors.len());
        let (colors, image) = (&self.colors[..len], &mut self.image);
        let dirty = LOW_BITS * u64::from(DIRTY);
        let mut look = |from: usize, chunk: &[u8]| {
            for (k, &color) in chunk.iter().enumerate() {
                if color & (IN_USE | DIRTY) == IN_USE | DIRTY { image.remember(from + k); }
            }
        };
        let words = colors.chunks_exact(8);
        let rest = words.remainder();
        for (w, chunk) in words.enumerate() {
            if u64::from_le_bytes(chunk.try_into().expect("eight colours")) & dirty != 0 { look(w * 8, chunk); }
        }
        look(len - rest.len(), rest);
    }
    /// A full's roots in the image: every remembered entry, those stored
    /// into since the last collection first remembered.
    pub(crate) fn remembered(&mut self) -> Vec<usize> {
        self.remember_dirty();
        let mut found = Vec::new();
        for (w, &word) in self.image.remembered.iter().enumerate() {
            let mut bits = word;
            while bits != 0 {
                found.push(w * 64 + bits.trailing_zeros() as usize);
                bits &= bits - 1;
            }
        }
        found
    }
    /// Entry I, written by the collector past the barrier after its mark:
    /// remembered if it was permanent, and still reached by a full's mark
    /// standing, which counted it reached as permanent and must not sweep it
    /// as an unmarked remembered one. A minor's counts it reached as old: a
    /// mark there would outlive a sweep that passes its clear card.
    pub(crate) fn remember(&mut self, i: usize) {
        if self.image.permanent(i) {
            self.image.remember(i);
            if self.image_reached { self.colors[i] |= MARK; }
        }
    }
    /// Whether entry I is of the image and untouched since the restore.
    pub(crate) fn permanent(&self, i: usize) -> bool {
        self.image.permanent(i) && self.colors[i] & IN_USE != 0
    }
    /// Whether entry I is of the image and read by every full.
    #[cfg(test)]
    pub(crate) fn is_remembered(&self, i: usize) -> bool {
        i < self.image.len && self.image.remembered(i)
    }
    /// Whether the mark standing claimed entry I itself: not counted as
    /// reached for its age or permanence.
    #[cfg(test)]
    pub(crate) fn claimed(&self, i: usize) -> bool {
        self.colors[i] & (IN_USE | MARK) == IN_USE | MARK
    }
    /// The keys and values put into old strong hash tables since the last
    /// collection.
    pub(crate) fn logged(&self) -> &[Value] {
        &self.barrier.values
    }
    /// The old entries stored into since the last collection.
    #[cfg(test)]
    pub(crate) fn dirty_old(&self) -> impl Iterator<Item = usize> + '_ {
        self.colors.iter().enumerate().filter(|&(_, &color)| color & (OLD | DIRTY) == (OLD | DIRTY)).map(|(i, _)| i)
    }
    /// Entry I as if nothing were stored into it since the last collection:
    /// what a store into storage the entry does not colour leaves, for a test.
    #[cfg(test)]
    pub(crate) fn forget_store(&mut self, i: usize) {
        self.colors[i] &= !DIRTY;
    }
    /// The log overflows, as a native loop of puts with no poll makes it.
    #[cfg(test)]
    pub(crate) fn lose_the_log(&mut self) {
        self.barrier.lost = true;
    }
    /// Whether the log overflowed since the last collection, and is void.
    pub(crate) fn log_lost(&self) -> bool {
        self.barrier.lost
    }
    /// Whether entry I survived a collection.
    pub(crate) fn old(&self, i: usize) -> bool {
        self.colors[i] & OLD != 0
    }
    /// Whether entry I was stored into since the last collection.
    pub(crate) fn stored_into(&self, i: usize) -> bool {
        self.colors[i] & DIRTY != 0
    }
    /// Whether each entry is young and unmarked: what a minor's sweep frees.
    pub(crate) fn young_unmarked(&self) -> impl Iterator<Item = bool> + '_ {
        self.colors.iter().map(|&color| color & (IN_USE | OLD | MARK) == IN_USE)
    }
    /// Whether each entry holds an object: in use, whatever else its colour says.
    pub(crate) fn held(&self) -> Vec<bool> {
        self.colors.iter().map(|&color| color & IN_USE != 0).collect()
    }
    /// The colours as they are, for the serial re-mark to compare.
    pub(crate) fn colors(&self) -> Vec<u8> {
        self.colors.to_vec()
    }
    /// Whether a mark in progress reached each entry.
    pub(crate) fn marks(&self) -> impl Iterator<Item = bool> + '_ {
        (0..self.colors.len()).map(|i| self.marked(i))
    }
}

#[cfg(test)]
#[path = "table_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "table_image_tests.rs"]
mod image_tests;

impl<T: HeapEntry> crate::stamps::Heap for Table<T> {
    fn l1_parts(&mut self) -> (&mut u8, &mut Stamps, usize) {
        (&mut self.flags, &mut self.stamps, self.entries.len())
    }
    fn visit_part(&mut self, f: &mut dyn FnMut(&mut Value)) {
        for (i, image) in self.stamps.part_mut() {
            let mut target = T::target(*i);
            f(&mut target);
            *i = T::index(target);
            image.visit_values(&mut |v| f(v));
        }
    }
}
