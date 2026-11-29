//! Owner heaps on one mutator (`owner-heaps`, P2-BUILD-PLAN §3 P0b): a
//! turn of an owner, a buffer, allocates into the owner's heap, and its
//! stores into the world's holders take the slow path (`table::owner`).
//!
//! An owner's turn begins and commits at the command loop's boundary
//! (`command_loop::boundary`, its P2 commit and freeze point): nothing else
//! opens or closes one.
//!
//! Who owns a turn: the buffer current at its begin. Its heap is made at its
//! first turn and kept for life; past `H_BUF - 1` owners, a turn allocates in
//! the world. Buffer handles live in `H_BUF` cards (§7), so a handout of a
//! buffer passes the holder test; windows, frames, terminals and window
//! configurations stay the world's. Handles take those cards from the first
//! owner's heap on, or from a world's restore on: a restored VM is never a
//! world build's, which compacts and captures the VM it builds. The image's
//! own buffers stay in the world's cards.
use crate::data::Object;
use crate::table::{H_BUF, WORLD_HEAP};
use crate::{Result, Vm};

/// A VM's owner turns.
#[derive(Default)]
pub(crate) struct Turns {
    /// Each owner buffer's heap, by its object index.
    by_buffer: rustc_hash::FxHashMap<usize, u8>,
    /// The last turn's owner buffer and its heap: a buffer's turns come in
    /// runs (a key's, a job's).
    last: Option<(usize, u8)>,
    /// The heap the next new owner takes.
    next: u8,
    /// The open turn's owner, or None.
    open: Option<u8>,
    /// The owner each open edge found open, innermost last: its close
    /// reopens it, so a nested pair (a recursive edit's prologue and steps)
    /// leaves the outer turn's owner standing (P0B-5).
    outer: Vec<Option<u8>>,
    /// Turns closed.
    turns: u64,
    /// Whether a handle takes its kind's cards (`Vm::allocate_handle`): once
    /// an owner's heap is made, or the VM is restored from an image.
    handles: bool,
    /// Shared mode, while a twin mutator runs (`owner_thread.rs`).
    pub(crate) shared: crate::owner_thread::SharedMode,
    /// The implicit debugger and signal hook are off (`owner_thread.rs`,
    /// rule 3): set by the rig for both concurrent mutators, the serial
    /// baselines and the replay alike.
    pub(crate) implicit_debug_off: bool,
}

impl Turns {
    /// How many open edges wait for their close, for tests.
    #[cfg(test)]
    pub(crate) fn outer_depth(&self) -> usize {
        self.outer.len()
    }
    /// BUFFER's heap, made at its first turn: past `H_BUF - 1` owners, none
    /// is made and the turn allocates in the world.
    fn heap_of(&mut self, buffer: usize) -> u8 {
        if let Some(&heap) = self.by_buffer.get(&buffer) {
            return heap;
        }
        // Shared mode's owners are fixed before it begins: two mutators'
        // copies of `next` would hand out one heap twice.
        if self.shared.on() {
            crate::owner_thread::refuse_with(crate::owner_thread::Kind::Owner, || format!("buffer {buffer}"));
        }
        if self.next >= H_BUF - 1 {
            return WORLD_HEAP;
        }
        self.next += 1;
        self.handles = true;
        self.by_buffer.insert(buffer, self.next);
        self.next
    }
    /// A compaction moved the objects by MAP (`Table::compaction_map`): each
    /// owner buffer's index follows its buffer, a dead one's goes. It runs
    /// only while no owner has a card (`Vm::will_compact`).
    pub(crate) fn compacted(&mut self, map: &[usize]) {
        let moved = |i: usize| map.get(i).copied().filter(|&to| to != usize::MAX);
        self.by_buffer = std::mem::take(&mut self.by_buffer).into_iter().filter_map(|(i, heap)| Some((moved(i)?, heap))).collect();
        self.last = self.last.and_then(|(i, heap)| Some((moved(i)?, heap)));
    }
}

impl Vm {
    /// The command loop's boundary (`command_loop::boundary`), P2's commit
    /// and freeze point: the open turn, if any, commits; at an `Open` a turn
    /// of the current buffer's owner begins, and at its `Close` the owner
    /// the `Open` found open reopens. No Lisp runs and no Lisp object is
    /// allocated: with no current buffer yet the segment is the world's.
    pub(crate) fn owner_boundary(&mut self, edge: crate::command_loop::Edge) {
        // Shared mode's home turn stands until the mode ends: a commit would
        // close it, and an open would make or reopen another.
        self.refuse_if_shared(crate::owner_thread::Kind::Owner, || "boundary".to_owned());
        let open = self.owner_turns.open;
        if open.is_some() {
            self.owner_commit();
        }
        match edge {
            crate::command_loop::Edge::Open => {
                // The begin first: a shared mode's refusal of a new owner
                // (`Turns::heap_of`) then leaves no outer entry behind.
                self.owner_begin();
                self.owner_turns.outer.push(open);
            }
            crate::command_loop::Edge::Close => {
                if let Some(Some(heap)) = self.owner_turns.outer.pop() {
                    self.owner_open(heap);
                }
            }
        }
    }
    /// Begin a turn of the current buffer: every allocation goes to its
    /// heap until the turn commits. The buffer is resolved, never made.
    fn owner_begin(&mut self) {
        if self.var(self.buffer_slot) == crate::Value::NIL {
            return;
        }
        let Ok(buffer) = self.buffer_index() else { return };
        let turns = &mut self.owner_turns;
        let heap = match turns.last {
            Some((last, heap)) if last == buffer => heap,
            _ => turns.heap_of(buffer),
        };
        turns.last = Some((buffer, heap));
        self.owner_open(heap);
    }
    /// HEAP's turn opens: every allocation goes to it until the turn commits.
    fn owner_open(&mut self, heap: u8) {
        self.owner_turns.open = Some(heap);
        #[cfg(feature = "owner-heaps-count")]
        crate::owner_census::turn(true);
        if heap != WORLD_HEAP {
            self.conses.open_owner(heap);
            self.cells.open_owner(heap);
            self.closures.open_owner(heap);
            self.objects.open_owner(heap);
        }
    }
    /// Commit the open turn: allocation goes to the world again.
    fn owner_commit(&mut self) {
        self.owner_turns.open = None;
        self.owner_turns.turns += 1;
        #[cfg(feature = "owner-heaps-count")]
        crate::owner_census::turn(false);
        self.conses.close_owner();
        self.cells.close_owner();
        self.closures.close_owner();
        self.objects.close_owner();
    }
    /// The open turn's heap, if a turn is open.
    pub(crate) fn owner_open_heap(&self) -> Option<u8> {
        self.owner_turns.open
    }
    /// The open turn's buffer, if a turn of an owner's heap is open: shared
    /// mode's home.
    pub(crate) fn home_buffer(&self) -> Option<usize> {
        match (self.owner_turns.open, self.owner_turns.last) {
            (Some(heap), Some((buffer, last))) if heap != WORLD_HEAP && heap == last => Some(buffer),
            _ => None,
        }
    }
    /// Turn shared mode on or off for every table, HOME_BUFFER the home
    /// buffer's entry (`Table::set_shared`).
    pub(crate) fn set_tables_shared(&mut self, on: bool, home_buffer: usize) {
        self.conses.set_shared(on, usize::MAX);
        self.cells.set_shared(on, usize::MAX);
        self.closures.set_shared(on, usize::MAX);
        self.objects.note_world_buffers(on);
        self.objects.set_shared(on, home_buffer);
    }
    /// Claim CARDS new cards in every table for the open turn's heap, before
    /// shared mode (`Table::preclaim`).
    pub(crate) fn preclaim_home(&mut self, cards: usize) {
        self.conses.preclaim(cards);
        self.cells.preclaim(cards);
        self.closures.preclaim(cards);
        self.objects.preclaim(cards);
    }
    /// Every table's heap flags again from its flag byte (after `Vm::set_l1`
    /// and `Vm::set_replaying` write it).
    pub(crate) fn sync_owner_heap_flags(&mut self) {
        self.conses.sync_heap_flags();
        self.cells.sync_heap_flags();
        self.closures.sync_heap_flags();
        self.objects.sync_heap_flags();
    }
    /// Refuse an image of owner state no restore remakes: an open turn, or
    /// entries in an owner's or `H_BUF`'s cards (`world::image::capture`).
    pub(crate) fn require_no_owner_heaps(&self) -> Result<()> {
        if self.owner_turns.open.is_some() || self.owner_turns.outer.iter().any(Option::is_some) || self.has_owned_cards() {
            return Err("no image captured: owner heaps hold state (an open turn, or owners' cards)".into());
        }
        Ok(())
    }
    /// Whether any entry lives in an owner's or `H_BUF`'s card: no
    /// compaction may move it.
    pub(crate) fn has_owned_cards(&self) -> bool {
        self.conses.has_owned_cards() || self.cells.has_owned_cards() || self.closures.has_owned_cards()
            || self.objects.has_owned_cards()
    }
    /// A world's image is restored into this VM (`world::image::restore`):
    /// from now on a buffer takes an `H_BUF` card, in a turn or not. No world
    /// build compacts or captures a restored VM.
    pub(crate) fn owner_heaps_restored(&mut self) {
        self.owner_turns.handles = true;
    }
    /// OBJECT in a new entry: a buffer in an `H_BUF` card, another handle in
    /// the world's, or None for the ordinary path (`allocate_object`). Only
    /// once an owner's heap is made or the VM restored (`Turns::handles`):
    /// until then the VM may be a world build's, which compacts and captures
    /// it (the image's buffers stay in the world's cards).
    pub(crate) fn allocate_handle(&mut self, object: Object) -> std::result::Result<usize, Object> {
        if !self.owner_turns.handles {
            return Err(object);
        }
        let stamp = self.objects.flags() & crate::table::L1 != 0;
        match object {
            Object::Buffer(_) | Object::ByteBuffer(_) => Ok(self.objects.alloc_handle(H_BUF, object, stamp)),
            Object::Window(_) | Object::Frame(_) | Object::Terminal(_) | Object::WindowConfiguration(_)
                if self.owner_turns.open.is_some() =>
            {
                Ok(self.objects.alloc_handle(WORLD_HEAP, object, stamp))
            }
            object => Err(object),
        }
    }
    /// The owner paths' totals, for the rig's Z line: turns, owners, entries
    /// owners allocated, cards claimed, world and frozen holders' slow
    /// stores, handles allocated in a turn, and of the world's slow stores
    /// those into a buffer the world's cards hold (the image's).
    pub(crate) fn owner_heaps_totals(&self) -> [u64; 8] {
        let mut out = [self.owner_turns.turns, u64::from(self.owner_turns.next), 0, 0, 0, 0, 0, 0];
        for s in [self.conses.owner_stats(), self.cells.owner_stats(), self.closures.owner_stats(), self.objects.owner_stats()] {
            out[2] += s.owner_allocs;
            out[3] += s.cards;
            out[4] += s.world_stores;
            out[5] += s.frozen_stores;
            out[6] += s.handles;
            out[7] += s.world_buffers;
        }
        out
    }
}

#[cfg(test)]
#[path = "owner_heaps_tests.rs"]
mod tests;
