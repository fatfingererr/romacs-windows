//! L1's store-barrier substrate (P2-BUILD-PLAN §7): each heap's flag byte,
//! which the store path's one branch reads, and the switch that sets it.
//! With the `L1` bit clear a store takes beta's path.
use crate::Vm;
use crate::table::L1;

impl Vm {
    /// Whether the write log's barrier is on.
    pub(crate) fn l1(&self) -> bool {
        self.conses.flags() & L1 != 0
    }
    /// Turn the write log's barrier ON or off, in every heap.
    pub(crate) fn set_l1(&mut self, on: bool) {
        let flags = if on { L1 } else { 0 };
        self.conses.set_flags(flags);
        self.cells.set_flags(flags);
        self.closures.set_flags(flags);
        self.objects.set_flags(flags);
        self.slots.set_flags(flags);
        self.functions.set_flags(flags);
    }
}
