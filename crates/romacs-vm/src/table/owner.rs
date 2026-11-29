//! Owner heaps over a table (`owner-heaps`, P2-BUILD-PLAN §3 P0b): every
//! `CARD` entries belong to one heap, the world (0), a buffer handle's
//! (`H_BUF`) or an owner's. A turn of an owner allocates into that owner's
//! cards by a bump cursor, and its stores into a world holder take the slow
//! path: the holder test reads the flag byte of the heap the entry's card
//! belongs to, beside the colour's `FROZEN`, in one branch (§7).
//!
//! An entry's heap is its card's for life: no compaction once an owner heap
//! exists (`Vm::will_compact`), and a sweep's cut stops at the last owner
//! card, so the world never allocates into a card an owner had.
use super::{CARD, FREE, IN_USE, Table};
use crate::Value;
use crate::data::Object;

/// The world's heap id.
pub(crate) const WORLD_HEAP: u8 = 0;
/// Buffer handles' heap id (§7): a store classification only, so a buffer
/// handout passes the holder test while the world's take the slow path.
pub(crate) const H_BUF: u8 = u8::MAX;
/// A table's flag byte: an owner's turn is open, so allocation goes to its
/// heap (`Table::owner_alloc`). Allocation reads the table's byte, a store
/// the heap's (`Heaps::flags`).
pub(crate) const OWNER: u8 = 0x04;
/// A heap's flag byte: the world heap while an owner's turn is open. A store
/// into a world holder takes the slow path.
pub(crate) const WORLD: u8 = 0x08;
/// A heap's flag byte in shared mode (`owner_thread.rs`): the heap is not
/// this mutator's home, so a store into one of its holders takes the slow
/// path, which refuses it. `H_BUF` has it too: every buffer's handle is
/// there, and only the home buffer's is this mutator's (`Storage::view`'s
/// handle owner), so its stores pass the slow path and no other's do.
pub(crate) const FOREIGN: u8 = 0x10;

/// What a free entry of a new card holds: an entry kind owner heaps
/// allocate (with the feature off, every type, and nothing asked).
pub(crate) trait Fill {
    fn fill() -> Self;
    /// Whether this entry is a buffer (a handle `H_BUF` holds).
    fn buffer(&self) -> bool {
        false
    }
}
impl Fill for (Value, Value) {
    fn fill() -> Self {
        (Value::NIL, Value::NIL)
    }
}
impl Fill for Value {
    fn fill() -> Self {
        Value::NIL
    }
}
impl Fill for crate::Closure {
    fn fill() -> Self {
        crate::Closure { function: 0, captures: Vec::new(), metadata: Vec::new(), document: Value::NIL }
    }
}
impl Fill for Object {
    fn fill() -> Self {
        Object::Free
    }
    fn buffer(&self) -> bool {
        matches!(self, Object::Buffer(_) | Object::ByteBuffer(_))
    }
}
#[cfg(test)]
impl Fill for u64 {
    fn fill() -> Self {
        0
    }
}

/// A table's owner heaps.
#[derive(romacs_snapshot::Snapshot)]
pub(crate) struct Heaps {
    /// The heap of each card, as long as `Table::cards`.
    pub(super) card: Vec<u8>,
    /// Each heap's flag byte: the table's `L1` and `REPLAYING`, and the
    /// world's `WORLD`.
    pub(super) flags: [u8; 256],
    /// The open turn's owner, while the table's `OWNER` bit is set.
    pub(super) owner: u8,
    /// The open owner's bump cursor: the next entry of its current card, and
    /// the card's end. Its own field, so an owner's allocation inlines one
    /// load of it (`Table::alloc`); `cursors` keeps it between turns.
    pub(super) bump: (usize, usize),
    /// Each heap's bump cursor while no turn of it is open: as `bump`. One
    /// for every heap id, so a turn's open and close are a load and a store.
    cursors: Box<[(usize, usize); 256]>,
    /// Each heap's cards, and where the search for one with a free entry
    /// starts again.
    cards: Vec<(Vec<usize>, usize)>,
    /// The end of the highest card not the world's.
    pub(super) owned_end: usize,
    /// A world allocation found no free entry in a world card: until a sweep
    /// frees some, or a new card's padding adds some, none is searched for
    /// again (each search would cross the owners' free entries anew).
    world_full: bool,
    /// Shared mode is on (`owner_thread.rs`): every heap but the open
    /// owner's is `FOREIGN`, and growth is refused.
    shared: bool,
    /// In shared mode, the home buffer's entry (the objects table's), whose
    /// stores pass in whatever card it sits; else `usize::MAX`.
    home_buffer: usize,
    /// In shared mode, the entries of the buffers in world cards, sorted
    /// (`note_world_buffers`): no side, refused their reads.
    world_buffers: Vec<usize>,
    pub(super) stats: Stats,
    /// Cards a world allocation's searches entered, for tests.
    #[cfg(test)]
    pub(crate) searched: u64,
}

/// What the owner paths did, for the rig's Z line.
#[derive(Clone, Copy, Default, romacs_snapshot::Snapshot)]
pub(crate) struct Stats {
    /// Entries an owner allocated.
    pub(crate) owner_allocs: u64,
    /// Cards claimed for a heap, new or reused.
    pub(crate) cards: u64,
    /// Stores into a world holder in an owner's turn.
    pub(crate) world_stores: u64,
    /// Stores into a frozen holder.
    pub(crate) frozen_stores: u64,
    /// Handles allocated in an owner's turn, into the world or `H_BUF`.
    pub(crate) handles: u64,
    /// Of `world_stores`, those into a buffer in a world card.
    pub(crate) world_buffers: u64,
}

impl Default for Heaps {
    fn default() -> Self {
        Self { card: Vec::new(), flags: [0; 256], owner: WORLD_HEAP, bump: (0, 0), cursors: Box::new([(0, 0); 256]), cards: Vec::new(),
            owned_end: 0, world_full: false, shared: false, home_buffer: usize::MAX, world_buffers: Vec::new(), stats: Stats::default(),
            #[cfg(test)]
            searched: 0 }
    }
}

impl<T> Table<T> {
    /// The flag byte a store into entry I tests: its card's heap's, and the
    /// colour's `FROZEN`. One branch decides the slow path.
    #[inline(always)]
    /// `holder_flags` while entry I's colour is inline, else every bit (the
    /// caller's slow path then decides): no cold call.
    #[inline(always)]
    pub(super) fn holder_flags_inline(&self, i: usize) -> u8 {
        match self.colors.exclusive_get(i) {
            Some(&color) => self.heaps.flags[usize::from(self.heaps.card[i / CARD])] | (color & super::FROZEN),
            None => u8::MAX,
        }
    }
    pub(super) fn holder_flags(&self, i: usize) -> u8 {
        // The heap first, from this table's own card map: an entry of no side
        // (`Storage::view`) gives its flags with no borrow of its colour, and
        // its store takes the slow path, which refuses it.
        let flags = self.heaps.flags[usize::from(self.heaps.card[i / CARD])];
        if self.foreign(flags, i) {
            return flags;
        }
        flags | (self.colors[i] & super::FROZEN)
    }
    /// Whether entry I, its heap's flags FLAGS, is another side's in shared
    /// mode: a `FOREIGN` heap's, but for the home buffer's handle.
    #[inline(always)]
    fn foreign(&self, flags: u8, i: usize) -> bool {
        flags & FOREIGN != 0 && i != self.heaps.home_buffer
    }
    /// The card map follows the cards (`push`, `cut`, `collector_prepend`,
    /// `dense`): a new card is the world's.
    pub(super) fn heaps_follow_cards(&mut self) {
        self.heaps.card.resize(self.cards.len(), WORLD_HEAP);
    }
    /// Every heap's flag byte from the table's: `L1` and `REPLAYING` on
    /// each, `WORLD` on the world's while an owner's turn is open.
    pub(crate) fn sync_heap_flags(&mut self) {
        let common = self.flags & !OWNER;
        self.heaps.flags = [common; 256];
        if self.flags & OWNER != 0 {
            self.heaps.flags[usize::from(WORLD_HEAP)] |= WORLD;
        }
        if self.heaps.shared {
            let home = (self.flags & OWNER != 0).then_some(usize::from(self.heaps.owner));
            for (heap, flags) in self.heaps.flags.iter_mut().enumerate() {
                if Some(heap) != home {
                    *flags |= FOREIGN;
                }
            }
        }
    }
    /// Turn shared mode on or off for this table (`owner_thread.rs`), the
    /// open owner's heap its home, HOME_BUFFER the home buffer's entry when
    /// this is the objects table (else `usize::MAX`).
    pub(crate) fn set_shared(&mut self, on: bool, home_buffer: usize) {
        self.heaps.shared = on;
        // Shared, the master's own elements are parked too: every access, its
        // own, takes the storage's cold path, where the reader rule runs. The
        // entries park first and come back last, so they are never inline
        // while the colours or cards are parked: `store_parts`' unchecked
        // block indexes those whenever an entry is inline.
        if on {
            self.entries.park();
            self.assert_parked_in_order();
            self.colors.park();
            self.assert_parked_in_order();
            self.cards.park();
        } else {
            self.cards.unshare();
            self.assert_parked_in_order();
            self.colors.unshare();
            self.assert_parked_in_order();
            self.entries.unshare();
        }
        self.assert_parked_in_order();
        self.heaps.home_buffer = if on { home_buffer } else { usize::MAX };
        self.sync_heap_flags();
    }
    /// Inline entries mean inline colours and cards (`set_shared`'s order).
    fn assert_parked_in_order(&self) {
        assert!(
            !self.entries.is_exclusive() || (self.colors.is_exclusive() && self.cards.is_exclusive()),
            "a table's entries are inline only while its colours and cards are"
        );
    }
    /// The reader rule (owner-heaps P1 rule 4), in shared mode, before entry I
    /// is reached: the world's entries and the home heap's may be read, and of
    /// `H_BUF`'s the home buffer's alone; any other is refused, before a
    /// reference to it is formed. Every shared-mode read comes here: the
    /// elements are parked, so none is indexed inline.
    #[cold]
    #[inline(never)]
    fn reader_check(&self, i: usize) {
        if !self.heaps.shared {
            return;
        }
        let Some(&heap) = self.heaps.card.get(i / CARD) else { return };
        let home = (self.flags & OWNER != 0).then_some(self.heaps.owner);
        let readable = heap == WORLD_HEAP || Some(heap) == home || (heap == H_BUF && i == self.heaps.home_buffer);
        if !readable {
            crate::owner_thread::refuse_with(crate::owner_thread::Kind::Owner, || format!("read heap {heap} entry {i}"));
        }
        // A buffer is read by its owner, not its card: one in a world card
        // (made before any owner's heap) is no side for either mutator.
        if heap == WORLD_HEAP && self.heaps.world_buffers.binary_search(&i).is_ok() {
            crate::owner_thread::refuse_with(crate::owner_thread::Kind::Owner, || format!("read world buffer {i}"));
        }
    }
    /// `Index` past the inline elements: the reader rule, then the element.
    #[cold]
    #[inline(never)]
    #[track_caller]
    pub(super) fn index_cold(&self, i: usize) -> &T {
        self.reader_check(i);
        self.entries.at(i)
    }
    /// `get` past the inline elements: the reader rule, then the element.
    #[cold]
    #[inline(never)]
    pub(super) fn get_cold(&self, i: usize) -> Option<&T> {
        if i >= self.entries.len() {
            return None;
        }
        self.reader_check(i);
        Some(self.entries.at(i))
    }
    /// In shared mode, refuse WHAT: growth of this table's storage, a world
    /// allocation. WHAT's name is made out of line: a `String` in an
    /// allocating handler's frame would keep its dispatch from being a jump,
    /// so WHAT captures by value.
    #[inline]
    #[track_caller]
    pub(super) fn refuse_if_shared(&self, what: impl FnOnce() -> String) {
        if self.heaps.shared {
            crate::owner_thread::refuse_with(crate::owner_thread::Kind::Owner, what);
        }
    }
    /// Open OWNER's turn: allocation goes to its heap, and the world's
    /// holders take the slow path.
    pub(crate) fn open_owner(&mut self, owner: u8) {
        debug_assert!(owner != WORLD_HEAP && owner != H_BUF, "an owner's heap");
        self.heaps.owner = owner;
        self.heaps.bump = self.heaps.cursors[usize::from(owner)];
        self.flags |= OWNER;
        // Only the world's byte changes (`sync_heap_flags` says what each holds).
        self.heaps.flags[usize::from(WORLD_HEAP)] |= WORLD;
    }
    /// Close the open owner's turn.
    pub(crate) fn close_owner(&mut self) {
        if self.flags & OWNER != 0 {
            self.heaps.cursors[usize::from(self.heaps.owner)] = self.heaps.bump;
        }
        self.flags &= !OWNER;
        self.heaps.owner = WORLD_HEAP;
        self.heaps.flags[usize::from(WORLD_HEAP)] &= !WORLD;
    }
    /// The open owner's next entry by its bump cursor, if its card has one.
    #[inline(always)]
    pub(super) fn owner_bump(&self) -> Option<usize> {
        let (next, end) = self.heaps.bump;
        (next < end && self.colors.get(next) == Some(&FREE)).then_some(next)
    }
    /// Whether any card is an owner's or `H_BUF`'s: entries may not move.
    pub(crate) fn has_owned_cards(&self) -> bool {
        self.heaps.owned_end > 0
    }
    /// Cards a world allocation's searches entered (`next_free_world`).
    #[cfg(test)]
    pub(crate) fn heaps_searched(&self) -> u64 {
        self.heaps.searched
    }
    /// What the owner paths did.
    pub(crate) fn owner_stats(&self) -> Stats {
        self.heaps.stats
    }
    /// The heap entry I's card belongs to.
    pub(crate) fn heap_of(&self, i: usize) -> u8 {
        self.heaps.card[i / CARD]
    }
    /// A world allocation's free entry at or above `cursor`, in a world card.
    #[inline]
    pub(super) fn next_free_world(&mut self) -> Option<usize> {
        if self.heaps.world_full {
            return None;
        }
        let mut at = self.cursor;
        loop {
            #[cfg(test)]
            { self.heaps.searched += 1; }
            let Some(found) = self.colors.as_slice().get(at..).and_then(|rest| memchr::memchr(FREE, rest)) else {
                self.heaps.world_full = true;
                return None;
            };
            at += found;
            if self.heaps.card[at / CARD] == WORLD_HEAP {
                return Some(at);
            }
            at = (at / CARD + 1) * CARD;
        }
    }
    /// Free entries were counted again (a sweep, a stopped collection): every
    /// search for one, the world's and each owner's, starts again.
    pub(super) fn owner_cards_swept(&mut self) {
        self.heaps.world_full = false;
        for (_, from) in &mut self.heaps.cards {
            *from = 0;
        }
    }
}

impl<T: Fill> Table<T> {
    /// Note, before shared mode parks the elements, the entries of the
    /// buffers in world cards (`Heaps::world_buffers`), or (OFF) forget them.
    pub(crate) fn note_world_buffers(&mut self, on: bool) {
        self.heaps.world_buffers = if on {
            (0..self.entries.len()).filter(|&i| self.heaps.card.get(i / CARD) == Some(&WORLD_HEAP) && self.entries[i].buffer()).collect()
        } else {
            Vec::new()
        };
    }
    /// Count the holder test of a store or handout into entry I (the count
    /// arm's, `owner_census::holder`), at the test, before any slow path.
    #[cfg(feature = "owner-heaps-count")]
    pub(crate) fn census_holder(&self, i: usize) {
        use crate::owner_census::Class;
        // Another side's entry is not borrowed: its store is refused next.
        if let Some(&heap) = self.heaps.card.get(i / CARD)
            && self.foreign(self.heaps.flags[usize::from(heap)], i)
        {
            return;
        }
        let Some(entry) = self.entries.get(i) else { return };
        let class = match self.heaps.card[i / CARD] {
            WORLD_HEAP => Class::World,
            H_BUF => Class::Buffers,
            heap if heap == self.heaps.owner => Class::Own,
            _ => Class::Other,
        };
        crate::owner_census::holder((std::any::type_name::<T>(), class, entry.buffer(), self.holder_flags(i) != 0));
    }
    /// The slow path's own part for entry I: what made the store slow. On
    /// one mutator the store then goes ahead, a world holder's too.
    #[cold]
    pub(super) fn owner_slow_store(&mut self, i: usize) {
        let flags = self.holder_flags(i);
        if self.heaps.shared {
            if flags & FOREIGN != 0 && i != self.heaps.home_buffer {
                crate::owner_thread::refuse_with(crate::owner_thread::Kind::Owner, || format!("store heap {} entry {i}", self.heaps.card[i / CARD]));
            }
            if flags & super::FROZEN != 0 {
                crate::owner_thread::refuse_with(crate::owner_thread::Kind::Owner, || format!("store frozen entry {i}"));
            }
        }
        if flags & WORLD != 0 {
            #[cfg(feature = "owner-heaps-count")]
            crate::owner_census::world(std::any::type_name::<T>(), i);
            self.heaps.stats.world_stores += 1;
            if self.entries[i].buffer() {
                self.heaps.stats.world_buffers += 1;
            }
        }
        if flags & super::FROZEN != 0 {
            self.heaps.stats.frozen_stores += 1;
        }
    }
    /// VALUE in entry I, the open owner's bump cursor's next (`owner_bump`),
    /// unstamped: the whole of an owner's allocation in the common case,
    /// inline at the allocation site (`Table::alloc`). Its index.
    #[inline(always)]
    pub(super) fn owner_place(&mut self, i: usize, value: T) -> usize {
        self.heaps.stats.owner_allocs += 1;
        self.heaps.bump.0 = i + 1;
        self.place(i, value, false)
    }
    /// VALUE in a new entry of the open owner's heap, out of line
    /// (`alloc_flagged`): the bump cursor's next entry, else one of a card
    /// claimed for it. Its index.
    pub(super) fn owner_alloc(&mut self, value: T, stamp: bool) -> usize {
        self.heaps.stats.owner_allocs += 1;
        let i = match self.owner_bump() {
            Some(i) => i,
            None => {
                let (i, end) = self.claim_entry(self.heaps.owner, self.heaps.bump);
                self.heaps.bump.1 = end;
                i
            }
        };
        self.heaps.bump.0 = i + 1;
        self.place(i, value, stamp)
    }
    /// VALUE, a handle, in a new entry of HEAP: `H_BUF`, or the world's
    /// past an open owner's turn (`Vm::allocate_handle`). Its index.
    pub(crate) fn alloc_handle(&mut self, heap: u8, value: T, stamp: bool) -> usize {
        if self.flags & OWNER != 0 {
            self.heaps.stats.handles += 1;
        }
        if heap == WORLD_HEAP {
            self.refuse_if_shared(|| "world handle".to_owned());
            return self.alloc_stamped(value, stamp);
        }
        debug_assert!(heap == H_BUF, "a handle's heap is no owner's");
        let cursor = self.heaps.cursors[usize::from(heap)];
        let (i, end) = match cursor {
            (next, end) if next < end && self.colors[next] == FREE => (next, end),
            _ => self.claim_entry(heap, cursor),
        };
        self.heaps.cursors[usize::from(heap)] = (i + 1, end);
        self.place(i, value, stamp)
    }
    /// VALUE in free entry I, of a card not the world's. Its index.
    #[inline(always)]
    fn place(&mut self, i: usize, value: T, stamp: bool) -> usize {
        self.free -= 1;
        self.cards.dirty(i / CARD);
        self.colors[i] = IN_USE;
        if stamp { self.stamps.born_at(i); }
        self.entries[i] = value;
        i
    }
    /// A free entry of HEAP past its CURSOR, and the end of the card that
    /// holds it, the cursor's new end: the rest of the current card, then a
    /// card of HEAP with one, then a new card at the table's end.
    #[cold]
    #[inline(never)]
    fn claim_entry(&mut self, heap: u8, (next, end): (usize, usize)) -> (usize, usize) {
        let h = usize::from(heap);
        if self.heaps.cards.len() <= h {
            self.heaps.cards.resize_with(h + 1, || (Vec::new(), 0));
        }
        if let Some(k) = (next..end).find(|&k| self.colors[k] == FREE) {
            return (k, end);
        }
        let (cards, from) = &mut self.heaps.cards[h];
        for (n, &card) in cards.iter().enumerate().skip(*from) {
            let start = card * CARD;
            if let Some(k) = (start..start + CARD).find(|&k| self.colors[k] == FREE) {
                *from = n;
                self.heaps.stats.cards += 1;
                return (k, start + CARD);
            }
        }
        *from = cards.len();
        let start = self.new_card(heap);
        (start, start + CARD)
    }
    /// A new card of HEAP at the table's end, every entry free; its first.
    /// What the last card left short of a whole card is padded free.
    fn new_card(&mut self, heap: u8) -> usize {
        // The table's storage grows: shared mode's heaps use cards claimed
        // before it (`preclaim`).
        self.refuse_if_shared(move || format!("card-claim {heap}"));
        let start = self.entries.len().next_multiple_of(CARD);
        let added = start + CARD - self.entries.len();
        // The cards and the colours before the entries (`store_parts`).
        self.cards.resize(start / CARD + 1, 0);
        self.heaps_follow_cards();
        self.colors.resize(start + CARD, FREE);
        if self.flags & super::L1 != 0 { self.stamps.extend_to(start + CARD); }
        self.entries.extend(std::iter::repeat_with(T::fill).take(added));
        self.free += added;
        // The padding is the world's last card's.
        if added > CARD {
            self.heaps.world_full = false;
        }
        let card = start / CARD;
        self.heaps.card[card] = heap;
        let h = usize::from(heap);
        self.heaps.cards[h].0.push(card);
        self.heaps.cards[h].1 = self.heaps.cards[h].0.len() - 1;
        self.heaps.owned_end = start + CARD;
        self.heaps.stats.cards += 1;
        start
    }
    /// Claim CARDS new cards for the open owner's heap, every entry free,
    /// before shared mode: its allocations then fill them by the bump cursor
    /// and the claim of a card already the heap's, growing nothing.
    pub(crate) fn preclaim(&mut self, cards: usize) {
        if self.flags & OWNER == 0 {
            return;
        }
        let (heap, h) = (self.heaps.owner, usize::from(self.heaps.owner));
        if self.heaps.cards.len() <= h {
            self.heaps.cards.resize_with(h + 1, || (Vec::new(), 0));
        }
        let from = self.heaps.cards[h].1;
        for _ in 0..cards {
            self.new_card(heap);
        }
        // The search for a free entry starts where it did, so the first new
        // card is found first.
        self.heaps.cards[h].1 = from;
    }
}
