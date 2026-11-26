//! The write log's barrier switch from Lisp (`crate::stamps`).
use super::Leaf;

impl Leaf<'_> {
    /// `Vm::l1`.
    pub(crate) fn l1(&self) -> bool {
        self.vm.l1()
    }
    /// `Vm::set_l1`.
    pub(crate) fn set_l1(&mut self, on: bool) {
        self.vm.set_l1(on);
    }
    /// `Vm::segment_boundary`: the new segment, `S` (`romacs--segment-boundary`,
    /// a test hook).
    #[cfg(feature = "test-hooks")]
    pub(crate) fn segment_boundary(&mut self) -> u64 {
        self.vm.segment_boundary();
        self.vm.segment
    }
}
