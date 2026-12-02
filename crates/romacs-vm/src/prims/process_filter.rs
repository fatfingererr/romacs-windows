//! GNU process.c Finternal_default_process_filter, native: output goes in
//! at the process mark with no Lisp around it. The insert itself is
//! `insert-before-markers', called once, so change hooks, undo, text
//! properties and markers are the insert's, as for any other insert.
use super::*;
use crate::Primitive;
use crate::subprocess::Slot;

/// The continuation's saved values: the process, its mark, then point,
/// `buffer-read-only', BEGV and ZV as they were, and where the text went in.
const PROC: usize = 0;
const MARK: usize = 1;
const OPOINT: usize = 2;
const READ_ONLY: usize = 3;
const BEGV: usize = 4;
const ZV: usize = 5;
const BEFORE: usize = 6;

defsubr! { name = "internal-default-process-filter", gnu = "process.c:6417", effect = Global,
fn internal_default_process_filter(cx, proc: Value, text: Value) -> Step {
    if !cx.processp(proc) { return Err(Fault::Wrong("processp", proc)); }
    if !matches!(cx.kind(text), Kind::String | Kind::Bytes) { return Err(Fault::Wrong("stringp", text)); }
    let buffer = cx.process_slot(proc, Slot::Buffer)?;
    if !cx.buffer_state(buffer).is_some_and(|b| b.live) { return Ok(Step::Done(Value::NIL)); }
    cx.enter_live_buffer(buffer);
    let multibyte = cx.kind(buffer) == Kind::Buffer;
    if multibyte == cx.multibyte_text(text) {
        return insert_output(cx, proc, text, multibyte);
    }
    // The buffer's kind wins: `string-as-unibyte' or `string-to-multibyte'.
    let convert = if multibyte { "string-to-multibyte" } else { "string-as-unibyte" };
    let args = cx.step_vec(&[text]);
    let saved = cx.step_vec(&[proc]);
    Ok(Step::Call { f: cx.intern(convert), args, then: converted, saved })
}}

fn converted(cx: &mut Leaf<'_>, text: Value, saved: &[Value]) -> Next {
    let current = cx.current_buffer()?;
    let multibyte = cx.kind(current) == Kind::Buffer;
    insert_output(cx, saved[PROC], text, multibyte)
}

/// TEXT, of the buffer's kind, at PROC's mark (the end without one), with
/// the buffer writable; `inserted' puts the rest back.
fn insert_output(cx: &mut Leaf<'_>, proc: Value, text: Value, multibyte: bool) -> Next {
    let mark = cx.process_slot(proc, Slot::Mark)?;
    let (point, begv, zv) = cx.point_extent()?;
    let at = match cx.marker_position(mark) { Some(Some(at)) => at.clamp(begv, zv), _ => zv };
    if multibyte {
        refuse_unheld(cx, proc, text, at)?;
    }
    let read_only = cx.intern("buffer-read-only");
    let current = cx.current_buffer()?;
    let was_read_only = cx.buffer_local_read(read_only, current)?;
    if was_read_only != Value::NIL {
        cx.buffer_kernel(Primitive::Set, &[read_only, Value::NIL])?;
    }
    cx.goto_char_position(at)?;
    let fixnum = |n: i64| Value::integer(n).map_err(Fault::Error);
    let saved = cx.step_vec(&[proc, mark, fixnum(point)?, was_read_only, fixnum(begv)?, fixnum(zv)?, fixnum(at)?]);
    let args = cx.step_vec(&[text]);
    Ok(Step::Call { f: cx.intern("insert-before-markers"), args, then: inserted, saved })
}

/// A multibyte buffer refuses a five-byte character, which GNU holds:
/// checked before anything changes, the error naming the output's coding
/// system.
fn refuse_unheld(cx: &mut Leaf<'_>, proc: Value, text: Value, at: i64) -> std::result::Result<(), Fault> {
    let Some(unheld) = cx.unheld_text(text, usize::try_from(at).unwrap_or(0))? else { return Ok(()) };
    let coding = cx.process_slot(proc, Slot::Decode)?;
    let coding = if coding == Value::NIL { "nil".to_owned() } else { cx.symbol_name(coding)? };
    let message = cx.make_string(format!("{coding} output: {unheld}").into_bytes(), true);
    let data = cx.cons(message, Value::NIL);
    Err(Fault::Signal(cx.intern("error"), data))
}

/// read_process_output_after_insert: the mark after the text, then point,
/// the narrowing and `buffer-read-only' as they were, moved past the text
/// where they stood at or after it.
fn inserted(cx: &mut Leaf<'_>, _: Value, saved: &[Value]) -> Next {
    let int = |v: Value| v.integer_value().unwrap_or(0);
    let before = int(saved[BEFORE]);
    place_mark(cx, saved[PROC], saved[MARK])?;
    let (end, begv_now, zv_now) = cx.point_extent()?;
    let delta = end - before;
    let moved = |at: Value, past: fn(i64, i64) -> bool| if past(int(at), before) { int(at) + delta } else { int(at) };
    let opoint = moved(saved[OPOINT], |at, before| at >= before);
    let (begv, zv) = (moved(saved[BEGV], |at, before| at > before), moved(saved[ZV], |at, before| at >= before));
    let fixnum = |n: i64| Value::integer(n).map_err(Fault::Error);
    let (begv, zv) = if (begv, zv) == (begv_now, zv_now) { (begv, zv) } else {
        cx.buffer_kernel(Primitive::Narrow, &[fixnum(begv)?, fixnum(zv)?])?;
        let (_, begv, zv) = cx.point_extent()?;
        (begv, zv)
    };
    if saved[READ_ONLY] != Value::NIL {
        let read_only = cx.intern("buffer-read-only");
        cx.buffer_kernel(Primitive::Set, &[read_only, saved[READ_ONLY]])?;
    }
    cx.goto_char_position(opoint.clamp(begv, zv))?;
    Ok(Step::Done(Value::NIL))
}

/// The mark to the process buffer's point, read in that buffer when a
/// change hook made another current.
fn place_mark(cx: &mut Leaf<'_>, proc: Value, mark: Value) -> std::result::Result<(), Fault> {
    let buffer = cx.process_slot(proc, Slot::Buffer)?;
    let current = cx.current_buffer()?;
    let end = if buffer != current && cx.buffer_state(buffer).is_some_and(|b| b.live) {
        cx.enter_live_buffer(buffer);
        let end = cx.point_char();
        cx.enter_live_buffer(current);
        end?
    } else {
        cx.point_char()?
    };
    cx.place_marker(mark, end, buffer)
}
