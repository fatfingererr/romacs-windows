//! The write log's barrier switch (`stamps.rs`). Not in GNU.
use super::*;

// (romacs--l1 &optional SET ON): whether the write log's barrier is on; with
// SET non-nil, first turn it ON or off in every heap.
defsubr! { name = "romacs--l1", gnu = "romacs:l1", effect = Global,
fn romacs_l1(cx; optional set: Value, on: Value) {
    if set != Value::NIL {
        cx.set_l1(on != Value::NIL);
    }
    Ok(if cx.l1() { Value::TRUE } else { Value::NIL })
}}

