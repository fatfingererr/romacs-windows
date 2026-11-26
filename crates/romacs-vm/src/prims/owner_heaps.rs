//! Owner turns on one mutator (`owner_heaps.rs`), in a build with the
//! `owner-heaps` feature alone (build.rs `source_gate`). Not in GNU.
use super::*;

// (romacs--owner-turn-open): begin a turn of the owner current now, the
// current buffer: allocation goes to its heap, and stores into the world's
// holders take the slow path, until `romacs--owner-turn-close'. The heap.
defsubr! { name = "romacs--owner-turn-open", gnu = "romacs:owner-heaps", effect = Global,
fn romacs_owner_turn_open(cx) {
    cx.owner_turn_open()
}}

// (romacs--owner-turn-close): commit the open owner's turn.
defsubr! { name = "romacs--owner-turn-close", gnu = "romacs:owner-heaps", effect = Global,
fn romacs_owner_turn_close(cx) {
    cx.owner_turn_close()
}}

// (romacs--owner-heaps-totals): (TURNS OWNERS OWNER-ALLOCS CARDS
// WORLD-STORES FROZEN-STORES HANDLES WORLD-BUFFER-STORES), what the owner
// paths did; the last are the world stores into an image's buffer.
defsubr! { name = "romacs--owner-heaps-totals", gnu = "romacs:owner-heaps", effect = Reads,
fn romacs_owner_heaps_totals(cx) {
    cx.owner_heaps_totals()
}}
