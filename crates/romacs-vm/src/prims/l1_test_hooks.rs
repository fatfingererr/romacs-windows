//! Test-only, compiled under the `test-hooks` feature alone (build.rs
//! `source_gate`) and never shipped: the write log's boundary from Lisp, for
//! tests and P0a's measuring rig. Not in GNU.
use super::*;

// (romacs--segment-boundary): end the write log's open segment and open the
// next (`Vm::segment_boundary`, which L1's own boundaries call from Rust):
// every heap's first-store images are dropped, and what was stored into or
// born so far reads old. The new segment's number.
defsubr! { name = "romacs--segment-boundary", gnu = "romacs:l1", effect = Global,
fn romacs_segment_boundary(cx) {
    Ok(Value::integer(i64::try_from(cx.segment_boundary()).unwrap_or(i64::MAX)).unwrap_or(Value::NIL))
}}
