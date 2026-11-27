//! The count arm of owner heaps (`owner-heaps-count`, never timed): what an
//! owner's turns write outside their own heap. Each slot handed out to write
//! (`Slots::index_mut`), and each store into a world holder (the holder
//! test's slow path), while a turn is open: P0b's census for the first
//! workload (FIRST-BUILD.md §2), whose owner side must write neither.
use std::cell::{Cell, RefCell};
use std::collections::HashMap;

thread_local! {
    static ON: Cell<bool> = const { Cell::new(false) };
    static SLOTS: RefCell<HashMap<usize, u64>> = RefCell::new(HashMap::new());
    static WORLD: RefCell<HashMap<(&'static str, usize), u64>> = RefCell::new(HashMap::new());
}

/// An owner's turn opened, or closed.
pub(crate) fn turn(open: bool) {
    ON.set(open);
}
/// Slot I is handed out to write.
pub(crate) fn slot(i: usize) {
    if ON.get() {
        SLOTS.with_borrow_mut(|slots| *slots.entry(i).or_default() += 1);
    }
}
/// Entry I of the table of KIND, a world holder, is stored into.
pub(crate) fn world(kind: &'static str, i: usize) {
    if ON.get() {
        WORLD.with_borrow_mut(|world| *world.entry((kind, i)).or_default() += 1);
    }
}
/// What was counted since the last take, and nothing from then on: the slots
/// written, by index, and the world holders stored into, by table and index.
pub(crate) fn take() -> (HashMap<usize, u64>, HashMap<(&'static str, usize), u64>) {
    (SLOTS.take(), WORLD.take())
}
