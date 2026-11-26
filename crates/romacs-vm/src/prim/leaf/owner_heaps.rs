//! Owner turns from Lisp (`crate::owner_heaps`).
use super::{Fault, Leaf};
use crate::Value;

type Out = std::result::Result<Value, Fault>;

impl Leaf<'_> {
    /// `Vm::owner_turn_open`: the turn's heap.
    pub(crate) fn owner_turn_open(&mut self) -> Out {
        let heap = self.vm.owner_turn_open().map_err(Fault::Error)?;
        Value::integer(i64::from(heap)).map_err(Fault::Error)
    }
    /// `Vm::owner_turn_close`.
    pub(crate) fn owner_turn_close(&mut self) -> Out {
        self.vm.owner_turn_close().map_err(Fault::Error)?;
        Ok(Value::NIL)
    }
    /// `Vm::owner_heaps_totals`, as a list.
    pub(crate) fn owner_heaps_totals(&mut self) -> Out {
        let mut list = Value::NIL;
        for n in self.vm.owner_heaps_totals().into_iter().rev() {
            let n = Value::integer(i64::try_from(n).unwrap_or(i64::MAX)).map_err(Fault::Error)?;
            list = self.vm.alloc_cons(n, list);
        }
        Ok(list)
    }
}
