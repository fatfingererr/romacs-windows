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
