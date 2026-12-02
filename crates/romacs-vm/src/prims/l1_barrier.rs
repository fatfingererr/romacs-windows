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


// (romacs-turn-log-summary &optional RESET): the write log's boundaries, as a
// plist. :on, whether the barrier is on; :segment, the open segment, S; :start,
// its start record, (:kind KIND), with :name for a wait's, KIND the boundary
// that opened it (dispatch, turn-end, wait-entry, wait-return, collect, or
// none); :boundaries, ((KIND . N)...), the boundaries run. With RESET non-nil,
// the counts start again.
defsubr! { name = "romacs-turn-log-summary", gnu = "romacs:l1", effect = Global,
#[expect(clippy::unnecessary_wraps, reason = "a primitive's body returns Out; the summary cannot fail")]
fn romacs_turn_log_summary(cx; optional reset: Value) {
    Ok(cx.turn_log_summary(reset != Value::NIL))
}}
