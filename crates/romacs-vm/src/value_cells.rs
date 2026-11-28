//! Per-mutator value cells (`owner-heaps`, MT-DESIGN §4.2, slice 12): a
//! special a `let` binds gets a cell index, and the binding is the running
//! mutator's cell, not the world's value; a read checks the mutator's cell,
//! then the world's (SBCL's tls-index). Two are permanent, never off: the
//! current buffer (D5) and the match data's buffer (row 2), each mutator's
//! own from the start.
//!
//! A cell holds `NO_CELL` while off: the funnel (`slots.rs`) reads and writes
//! the world's value then. The `let` that turns a cell on records it
//! (`Let::Cell`), and its unbind turns it off again, writing the world only
//! if the world's value is not the one it saved (`set-default-toplevel-value`
//! changed it). Cells are collector roots of the running mutator (`gc.rs`).
use crate::{Value, Vm};

/// What an off cell holds: a primitive index no table has, never a heap
/// reference, never a value Lisp sees.
pub(crate) const NO_CELL: Value = Value(((u32::MAX as u64 - 1) << 3) | 6);

/// The current buffer's cell (D5).
pub(crate) const BUFFER_CELL: u32 = 1;
/// The match data's buffer's cell (`#:vm2-match-buffer`, row 2).
pub(crate) const MATCH_BUFFER_CELL: u32 = 2;

/// A new mutator's cells: index 0 is none, the permanent ones hold nil.
pub(crate) fn new_cells() -> Vec<Value> {
    vec![NO_CELL, Value::NIL, Value::NIL]
}

impl Vm {
    /// Give the current buffer's and the match buffer's slots their
    /// permanent cells, seeded with the slots' values (`Vm::new`).
    pub(crate) fn make_permanent_cells(&mut self) {
        let buffer = self.buffer_slot;
        let matched = self.slot("#:vm2-match-buffer");
        for (slot, cell) in [(buffer, BUFFER_CELL), (matched, MATCH_BUFFER_CELL)] {
            self.mutator.value_cells[cell as usize] = self.slots[slot].raw_value();
            self.slots.set_cell(slot, cell);
        }
    }
    /// Whether SLOT's binding by a `let` should turn its cell on: it has no
    /// cell yet, or its cell is off. A new index is taken for a slot with none.
    pub(crate) fn cell_to_turn_on(&mut self, slot: usize) -> Option<u32> {
        let cell = match self.slots[slot].cell() {
            0 => {
                let cell = u32::try_from(self.mutator.value_cells.len()).ok()?;
                self.mutator.value_cells.push(NO_CELL);
                self.slots.set_cell(slot, cell);
                cell
            }
            cell => cell,
        };
        (self.mutator.value_cells[cell as usize] == NO_CELL).then_some(cell)
    }
    /// Turn SLOT's cell CELL on, holding the value the world has now. The
    /// slot counts as written since the restore, as a `let` of it did
    /// without cells (O7m §2.6: a seed then crosses it by value), though its
    /// value is not written.
    pub(crate) fn turn_cell_on(&mut self, slot: usize, cell: u32) {
        self.mutator.value_cells[cell as usize] = self.slots[slot].raw_value();
        self.slots.mark_written_since_restore(slot);
    }
    /// End the `let` that turned SLOT's cell on: the cell goes off, and the
    /// world's value becomes SAVED, written only if it is not that already.
    pub(crate) fn turn_cell_off(&mut self, slot: usize, saved: Value) {
        let cell = self.slots[slot].cell();
        self.mutator.value_cells[cell as usize] = NO_CELL;
        if self.slots[slot].raw_value() != saved {
            self.set_var(slot, saved);
        }
    }
    /// End the `let` that turned SLOT's cell on, its `unlet` watchers told
    /// (NOTIFIED): the cell goes off and the world takes SAVED; when a
    /// watcher signalled, the binding's value survives instead, as the slot
    /// keeps it without cells, and the error is returned.
    pub(crate) fn end_cell_binding(&mut self, slot: usize, saved: Value, notified: crate::Result<()>) -> crate::Result<()> {
        let kept = if notified.is_ok() { saved } else { self.var(slot) };
        self.turn_cell_off(slot, kept);
        notified
    }
    /// Whether SLOT's cell is on in the running mutator.
    pub(crate) fn cell_is_on(&self, slot: usize) -> bool {
        let cell = self.slots[slot].cell() as usize;
        cell != 0 && self.mutator.value_cells[cell] != NO_CELL
    }
    /// `backtrace-eval`'s swap back into a `let` whose cell its swap out
    /// turned off (`Vm::backtrace_swap_binding`): the watchers told, as a
    /// restore tells them, and the cell on again holding VALUE, the
    /// binding's; the world is not written. A watcher's error leaves the
    /// cell off, as it leaves the slot without cells.
    pub(crate) fn rebind_cell(&mut self, slot: usize, base: Option<usize>, value: Value) -> crate::Result<()> {
        let (value, notified) = self.unlet_watchers(base, value);
        notified?;
        let cell = self.slots[slot].cell();
        self.mutator.value_cells[cell as usize] = value;
        Ok(())
    }
    /// Write the permanent cells' values to their slots: an exporter's
    /// image holds the slots (`publish_code_image`, `image::capture`).
    pub(crate) fn write_back_permanent_cells(&mut self) {
        let matched = self.slot("#:vm2-match-buffer");
        for (slot, cell) in [(self.buffer_slot, BUFFER_CELL), (matched, MATCH_BUFFER_CELL)] {
            *self.slots[slot].raw_value_mut() = self.mutator.value_cells[cell as usize];
        }
    }
    /// Every cell, to mark or rewrite: collector roots.
    pub(crate) fn visit_cells(&mut self, f: &mut impl FnMut(&mut Value)) {
        for v in &mut self.mutator.value_cells {
            if *v != NO_CELL {
                f(v);
            }
        }
    }
}

#[cfg(test)]
#[path = "value_cells_tests.rs"]
mod tests;
