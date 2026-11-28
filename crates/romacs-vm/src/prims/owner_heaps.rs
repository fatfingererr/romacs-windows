//! Owner turns on one mutator (`owner_heaps.rs`), in a build with the
//! `owner-heaps` feature alone (build.rs `source_gate`). Not in GNU.
use super::*;

// (romacs--owner-boundary OPEN): the command loop's boundary for a unit no
// command step brackets (a rig's chunk or form), until `romacs--turn' lands:
// with OPEN non-nil a turn of the current buffer's owner begins, with nil
// the open turn commits. The open turn's heap after it, or nil.
defsubr! { name = "romacs--owner-boundary", gnu = "romacs:owner-heaps", effect = Global,
fn romacs_owner_boundary(cx, open: Value) {
    cx.owner_boundary(if open == Value::NIL { crate::command_loop::Edge::Close } else { crate::command_loop::Edge::Open })
}}

// (romacs--owner-heaps-totals): (TURNS OWNERS OWNER-ALLOCS CARDS
// WORLD-STORES FROZEN-STORES HANDLES WORLD-BUFFER-STORES), what the owner
// paths did; the last are the world stores into an image's buffer.
defsubr! { name = "romacs--owner-heaps-totals", gnu = "romacs:owner-heaps", effect = Reads,
fn romacs_owner_heaps_totals(cx) {
    cx.owner_heaps_totals()
}}

// (romacs--owner-heap-of OBJECT): (HEAP . INDEX), the heap OBJECT's card
// belongs to (0 the world's, 255 a buffer handle's, else an owner's) and its
// index in the objects table, or nil for anything else.
defsubr! { name = "romacs--owner-heap-of", gnu = "romacs:owner-heaps", effect = Reads,
fn romacs_owner_heap_of(cx, object: Value) {
    cx.owner_heap_of(object)
}}
