//! The count arm of owner heaps (`owner-heaps-count`, never timed): what an
//! owner's turns write outside their own heap. Each slot handed out to write
//! (`Slots::index_mut`), and each store into a world holder (the holder
//! test's slow path), while a turn is open: P0b's census for the first
//! workload (FIRST-BUILD.md §2), whose owner side must write neither.
//! Beside them, every holder test a turn makes (`Table::census_holder`):
//! what the timed build's stores and handouts pay for.
use std::cell::{Cell, RefCell};
use std::collections::HashMap;

thread_local! {
    static ON: Cell<bool> = const { Cell::new(false) };
    static SLOTS: RefCell<HashMap<usize, u64>> = RefCell::new(HashMap::new());
    static WORLD: RefCell<HashMap<(&'static str, usize), u64>> = RefCell::new(HashMap::new());
    static HOLDERS: RefCell<HashMap<Holder, u64>> = RefCell::new(HashMap::new());
}

/// One kind of holder test: the table's entry type, the heap class of the
/// entry's card, whether the entry is a buffer, and whether the test sent
/// the store to the slow path.
pub(crate) type Holder = (&'static str, Class, bool, bool);

/// The heap class of a card, against the open turn's owner.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) enum Class {
    World,
    Buffers,
    Own,
    Other,
}

impl Class {
    pub(crate) fn name(self) -> &'static str {
        match self {
            Class::World => "world",
            Class::Buffers => "h-buf",
            Class::Own => "own",
            Class::Other => "other",
        }
    }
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
/// A holder test of KEY's kind.
pub(crate) fn holder(key: Holder) {
    if ON.get() {
        HOLDERS.with_borrow_mut(|holders| *holders.entry(key).or_default() += 1);
    }
}
/// The holder tests counted since the last take, and none from then on.
pub(crate) fn take_holders() -> HashMap<Holder, u64> {
    HOLDERS.take()
}
/// What was counted since the last take, and nothing from then on: the slots
/// written, by index, and the world holders stored into, by table and index.
pub(crate) fn take() -> (HashMap<usize, u64>, HashMap<(&'static str, usize), u64>) {
    (SLOTS.take(), WORLD.take())
}
