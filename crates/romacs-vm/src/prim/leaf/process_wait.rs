//! What prims/process_wait.rs reads of the VM by slot: the variables and
//! symbols of `Vm::wait_slots', and a process's bytes read.
use super::*;

impl Leaf<'_> {
    /// The value of the wait's variable I (prims/process_wait.rs), nil
    /// while void.
    pub(crate) fn wait_value(&mut self, i: usize) -> std::result::Result<Value, Fault> {
        let value = self.vm.variable_value(self.vm.wait_slots[i]).map_err(Fault::Error)?;
        Ok(if value == Value::UNBOUND { Value::NIL } else { value })
    }
    /// The wait's symbol I (prims/process_wait.rs).
    pub(crate) fn wait_symbol(&self, i: usize) -> Value {
        Value::reference(self.vm.wait_slots[i] + 1, 7)
    }
    /// PROC's `nbytes-read'.
    pub(crate) fn process_nbytes(&self, proc: Value) -> std::result::Result<i64, Fault> {
        Ok(i64::try_from(self.process(proc)?.nbytes_read).unwrap_or(i64::MAX))
    }
}
