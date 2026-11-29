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

// (romacs--owner-shared-begin RECORD CARDS &optional THREAD-OWNER DIAGNOSTIC):
// shared mode on this mutator, its home the open turn's heap and buffer
// (`romacs--owner-boundary' opens it), with CARDS cards claimed for the home
// in every table first, and the implicit debugger and signal hook off until
// it ends. The failure path is armed first: the panic hook that ends the
// process during the phase must be installed (the embedder's start,
// `romacs_vm::process_start'), and DIAGNOSTIC, a file name, is the file a
// refusal's or a panic's one line goes to: a refusing phase (no RECORD)
// needs one, and the process has one, so a later phase naming another is
// refused before it begins. With RECORD a file name, the
// refusals are recorded there instead of made, and the unit runs on (the
// finding-by-running pass: one mutator, no other thread). With THREAD-OWNER,
// this thread runs as a thread owner until the mode ends, as the twin's does:
// its host calls are refused too. Nil.
defsubr! { name = "romacs--owner-shared-begin", gnu = "romacs:owner-heaps", effect = Global,
fn romacs_owner_shared_begin(cx, record: Value, cards: Value; optional thread_owner: Value, diagnostic: Value) {
    cx.owner_shared_begin(record, cards, thread_owner != Value::NIL, diagnostic)
}}

// (romacs--owner-shared-end): shared mode off on this mutator, and any
// recording stopped, its counts written: how many refusals it saw, or nil.
defsubr! { name = "romacs--owner-shared-end", gnu = "romacs:owner-heaps", effect = Global,
fn romacs_owner_shared_end(cx) {
    cx.owner_shared_end()
}}
