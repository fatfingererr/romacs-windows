//! Owner heaps' count arm (`owner_census.rs`), in a build with the
//! `owner-heaps-count` feature alone (build.rs `source_gate`). Not in GNU.
use super::*;

// (romacs--owner-census): what owners' turns wrote outside their heaps since
// the last call: (SLOTS . WORLD), SLOTS as (NAME . WRITES), WORLD as (KIND
// HOLDERS STORES).
defsubr! { name = "romacs--owner-census", gnu = "romacs:owner-heaps", effect = Global,
fn romacs_owner_census(cx) {
    cx.owner_census()
}}

// (romacs--owner-holders): the holder tests owners' turns made since the
// last call, as (KIND CLASS BUFFER SLOW COUNT): KIND the table's ("cons",
// "cell", "closure", "object"), CLASS the card's heap ("world", "h-buf",
// "own" or "other"), BUFFER whether the entry is a buffer, SLOW whether the
// store took the slow path.
defsubr! { name = "romacs--owner-holders", gnu = "romacs:owner-heaps", effect = Global,
fn romacs_owner_holders(cx) {
    cx.owner_holders()
}}
