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

// (romacs--segment-boundary): end the write log's open segment and open the
// next (`Vm::segment_boundary`, which L1's own boundaries call from Rust):
// every heap's first-store images are dropped, and what was stored into or
// born so far reads old. The new segment's number.
defsubr! { name = "romacs--segment-boundary", gnu = "romacs:l1", effect = Global,
fn romacs_segment_boundary(cx) {
    Ok(Value::integer(i64::try_from(cx.segment_boundary()).unwrap_or(i64::MAX)).unwrap_or(Value::NIL))
}}
