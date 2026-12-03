//! Agent harnesses' own logs read a page at a time (the `romacs-agent-log`
//! crate, over `prim/leaf/agent_log.rs`): a transcript open in this VM is a
//! fixnum handle, which also names its one unread part, its hole.
use super::*;

// (romacs--harness-log-open LOGS): open LOGS, a session's logs in order, each
// a file name, or (FILE . END) read to END bytes; a log is read to its size
// now otherwise. Return a handle, a fixnum, naming the transcript and its
// hole, all of it unread; nil when the logs hold no byte. A log that
// cannot be read signals `error'.
defsubr! { name = "romacs--harness-log-open", gnu = "romacs:agent-log", effect = Global,
fn agent_log_open(cx, logs: Value) {
    cx.agent_log_open(logs)
}}

// (romacs--harness-log-fill HANDLE DIRECTION LINES BYTES SCAN): read the hole
// of HANDLE's transcript from its end (DIRECTION `up') or its start
// (`down'), about LINES lines and BYTES bytes shown and SCAN bytes read, no
// fill reading past the crate's cap. Return (:items ITEMS :hole MORE
// :writing W :scanned N :unpaired N :torn N): ITEMS in the file's order,
// each (line SEGMENT OFFSET TEXT), TEXT a log line's JSON; (seam SEGMENT
// OFFSET KIND), KIND `earlier' or `summarized', before the line at OFFSET
// (one a later fill tells may sit below lines an earlier page gave);
// (large SEGMENT OFFSET LENGTH), a record too long to show. MORE is
// non-nil while some of the hole is unread, before ITEMS reading up and
// after them reading down. A handle with nothing unread signals `error'.
defsubr! { name = "romacs--harness-log-fill", gnu = "romacs:agent-log", effect = Global,
fn agent_log_fill(cx, handle: Integer, direction: Value, lines: Integer, bytes: Integer, scan: Integer) {
    cx.agent_log_fill(handle.0, direction, [lines.0, bytes.0, scan.0])
}}

// (romacs--harness-log-close HANDLE): close HANDLE's transcript, its files
// with it. A handle closed already, or never given, is nothing to close.
defsubr! { name = "romacs--harness-log-close", gnu = "romacs:agent-log", effect = Global,
fn agent_log_close(cx, handle: Integer) {
    cx.agent_log_close(handle.0);
    Ok(Value::NIL)
}}
