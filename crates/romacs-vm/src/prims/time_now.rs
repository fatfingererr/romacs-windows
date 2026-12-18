//! The time now as a Lisp timestamp, for the VM's own records (a buffer's
//! `buffer-display-time`): the value `current-time` gives (prims/time.rs).
use crate::Value;
use crate::prim::Fault;
use super::time::{list_fields, now_nanos, ticks_value};

impl crate::Vm {
    /// `current-time`'s value now: `(TICKS . HZ)`, or GNU's four-integer
    /// list while `current-time-list` is non-nil.
    pub(crate) fn lisp_time_now(&mut self) -> crate::Result<Value> {
        let nanos = now_nanos();
        let message = |fault: Fault| match fault { Fault::Error(message) => message, _ => "time out of range".to_owned() };
        let format = self.slot("current-time-list");
        if self.variable_value(format)? == Value::NIL {
            let ticks = ticks_value(nanos).map_err(message)?;
            return Ok(self.alloc_cons(ticks, Value::integer(1_000_000_000)?));
        }
        let fields = list_fields(nanos).map_err(message)?;
        Ok(self.list_value(&fields.map(|n| Value::integer(n).unwrap_or(Value::NIL))))
    }
}
