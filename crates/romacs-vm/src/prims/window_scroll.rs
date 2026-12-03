//! GNU window.c `recenter', `scroll-up', `scroll-down' and
//! `move-to-window-line'. They move by screen lines and set the window's
//! start, calling `vertical-motion' and Lisp hooks at every step, so they
//! are Lisp here (lisp/vm/window-scroll.el), installed with the VM's
//! prelude, or else by one `Step::Call' of `eval' the first time one runs,
//! as message.rs installs its half.
use super::*;
use crate::known::Known;

/// Call HELPER of the Lisp half with ARGS, installing the half first;
/// then, when FOLLOW is a window, move its old point to its point
/// (`finish').
fn enter(cx: &mut Leaf<'_>, helper: &str, args: Vec<Value>, follow: Value) -> Next {
    let f = cx.intern(helper);
    if cx.symbol_function(f)? != Value::NIL {
        return Ok(Step::Call { f, args, then: finish, saved: vec![follow] });
    }
    let form = super::lisp_half(cx, "vm/window-scroll.el")?;
    let saved = [follow, f].into_iter().chain(args).collect();
    Ok(Step::Call { f: cx.intern("eval"), args: vec![form, Value::TRUE], then: installed, saved })
}

fn installed(_: &mut Leaf<'_>, _: Value, saved: &[Value]) -> Next {
    Ok(Step::Call { f: saved[1], args: saved[2..].to_vec(), then: finish, saved: vec![saved[0]] })
}

/// GNU window_scroll (window.c:6324, :6806): a window whose point was its
/// old point before the scroll has its old point follow point, so that
/// scrolling does not end an explicit hscroll's hold. SAVED holds that
/// window, or nil.
fn finish(cx: &mut Leaf<'_>, value: Value, saved: &[Value]) -> Next {
    if saved[0] != Value::NIL { cx.windows().old_point_to_point(saved[0])?; }
    Ok(Step::Done(value))
}

/// The selected window when its point is its old point, else nil.
fn following(cx: &mut Leaf<'_>) -> std::result::Result<Value, Fault> {
    let window = cx.windows().selected_window()?;
    Ok(if cx.windows().old_point_is_point(window)? { window } else { Value::NIL })
}

defsubr! { name = "recenter", gnu = "window.c:7219", effect = Global,
fn recenter(cx; optional arg: Value, redisplay: Value) -> Step {
    enter(cx, "romacs--recenter", vec![arg, redisplay], Value::NIL)
}}

// The display branches of Frecenter and window_scroll_pixel_based, over
// rows a host lays out: nil where the Lisp half's lines serve; for
// `romacs--recenter-start' t where the start stays.
defsubr! { name = "romacs--recenter-start", gnu = "romacs:display", effect = Reads,
fn recenter_start(cx, arg: Value, margin: Value, height: Value) {
    let window = cx.vm_selected_window()?;
    let lines = |v: Value| v.integer_value().ok_or_else(|| Fault::Wrong("fixnump", v));
    cx.window_recenter_start(window, arg.integer_value(), (lines(margin)?, lines(height)?))
}}

// The new window start for scrolling the selected window a whole screen from position
// START, toward the end of the buffer when FORWARD is non-nil, else toward its start, by
// the screen's whole lines less CONTEXT, at least one, in the frame's line height, over the
// rows a host lays out, as `scroll-up' and `scroll-down' do.  nil without a layout,
// while the window is scrolled vertically, or in a unibyte buffer.
defsubr! { name = "romacs--scroll-start", gnu = "romacs:display", effect = Reads,
fn scroll_start(cx, start: Value, forward: Value, context: Value) {
    let window = cx.vm_selected_window()?;
    let number = |v: Value| v.integer_value().ok_or_else(|| Fault::Wrong("fixnump", v));
    cx.window_scroll_start(window, number(start)?, forward != Value::NIL, number(context)?)
}}

// How many whole rows the selected window's text area shows from position START; nil
// without a layout, or in a unibyte buffer.  A START that is no fixnum signals
// `wrong-type-argument'.
defsubr! { name = "romacs--rows-shown-from", gnu = "romacs:display", effect = Reads,
fn rows_shown_from(cx, start: Value) {
    let window = cx.vm_selected_window()?;
    cx.window_rows_shown_from(window, start.integer_value().ok_or_else(|| Fault::Wrong("fixnump", start))?)
}}

defsubr! { name = "scroll-up", gnu = "window.c:7026", effect = Global,
fn scroll_up(cx; optional arg: Value) -> Step { scroll(cx, arg, 1) }}

defsubr! { name = "scroll-down", gnu = "window.c:7039", effect = Global,
fn scroll_down(cx; optional arg: Value) -> Step { scroll(cx, arg, -1) }}

/// window.c scroll_command on the selected window by ARG in DIRECTION (1
/// up, -1 down): natively in the common case (`scroll_lines'), else by
/// the Lisp half's `romacs--scroll-command'.
pub(super) fn scroll(cx: &mut Leaf<'_>, arg: Value, direction: i64) -> Next {
    let follow = following(cx)?;
    if let Some(plan) = plan(cx, arg, direction)? {
        scroll_lines(cx, plan)?;
        return finish(cx, Value::NIL, &[follow]);
    }
    enter(cx, "romacs--scroll-command", vec![Value::NIL, arg, Value::integer(direction).expect("fixnum")], follow)
}

/// A scroll `scroll_lines' makes: the window, the lines (screen-fulls when
/// WHOLE), its text lines, the margin and the context lines.
struct Scroll { window: Value, n: i64, whole: bool, height: i64, margin: i64, context: i64, visible: bool }

/// The scroll of the selected window by ARG in DIRECTION, when it is the
/// common case: the window shows the current buffer,
/// `scroll-preserve-screen-position' is nil, the options are numbers and
/// the layout can tell whether point shows. None otherwise, nothing yet
/// changed, for the Lisp half to do it.
fn plan(cx: &mut Leaf<'_>, arg: Value, direction: i64) -> std::result::Result<Option<Scroll>, Fault> {
    let window = cx.windows().selected_window()?;
    let buffer = cx.windows().buffer(window)?;
    if buffer != cx.current_buffer()? { return Ok(None); }
    if cx.known_value(Known::ScrollPreserveScreenPosition)?.is_some_and(|v| v != Value::NIL) { return Ok(None); }
    let (n, whole) = if arg == Value::NIL {
        (direction, true)
    } else if arg == cx.intern("-") {
        (-direction, true)
    } else {
        let Some(n) = arg.integer_value() else { return Ok(None) };
        (n * direction, false)
    };
    let fixnum = |cx: &mut Leaf<'_>, k: Known| -> std::result::Result<Option<i64>, Fault> {
        Ok(cx.known_value(k)?.and_then(Value::integer_value))
    };
    let (Some(context), Some(scroll_margin)) = (fixnum(cx, Known::NextScreenContextLines)?, fixnum(cx, Known::ScrollMargin)?)
        else { return Ok(None) };
    let height = cx.windows().window_body_size(window, Value::NIL, false)?;
    let Some(height) = height.integer_value() else { return Ok(None) };
    // window_scroll_margin: within a quarter of the lines, or
    // `maximum-scroll-margin' of them.
    let margin = if scroll_margin > 0 {
        let ratio = match cx.known_value(Known::MaximumScrollMargin)? {
            Some(v) => cx.float_value(v).map_or(0.25, |f| f.clamp(0.0, 0.5)),
            None => 0.25,
        };
        let most = ((height - 1) / 2).min((height as f64 * ratio) as i64);
        scroll_margin.min(most).max(0)
    } else { 0 };
    // An error telling point's visibility is the Lisp half's to handle.
    let point = Value::integer(cx.point_positions()?[0]).map_err(Fault::Error)?;
    let Ok(visible) = cx.pos_visible_in_window_p(point, window, Value::NIL) else { return Ok(None) };
    Ok(Some(Scroll { window, n, whole, height, margin, context, visible: visible != Value::NIL }))
}

/// window.c window_scroll_line_based as the Lisp half's
/// `romacs--window-scroll' does it, without
/// `scroll-preserve-screen-position': the start moves N lines (screen-fulls
/// less the context lines when WHOLE) and point stays, or moves just into
/// view.
fn scroll_lines(cx: &mut Leaf<'_>, s: Scroll) -> std::result::Result<(), Fault> {
    let Scroll { window, mut n, whole, height, margin, context, visible } = s;
    let int = |n: i64| Value::integer(n).expect("fixnum");
    let point = |cx: &mut Leaf<'_>| -> std::result::Result<[i64; 3], Fault> { cx.point_positions() };
    let motion = |cx: &mut Leaf<'_>, lines: i64| -> std::result::Result<i64, Fault> {
        let moved = cx.quittable(|cx| cx.vertical_motion(int(lines), window, Value::NIL))?;
        Ok(moved.integer_value().unwrap_or(0))
    };
    let [opoint, ..] = point(cx)?;
    let mut start = cx.windows().start_position(window)?;
    if whole { n *= (height - context).max(1); }
    if !visible {
        motion(cx, -(height / 2))?;
        start = point(cx)?[0];
    }
    cx.goto_char_position(start)?;
    let lose = n < 0 && start == point(cx)?[1];
    let pixels = if whole { cx.window_scroll_start(window, start, n > 0, context)? } else { Value::NIL };
    match pixels.integer_value() {
        Some(pos) => cx.goto_char_position(pos)?,
        None => { motion(cx, n)?; }
    }
    let [pos, _, zv] = point(cx)?;
    cx.goto_char_position(opoint)?;
    if lose { return Err(Fault::Signal(cx.known_symbol(Known::BeginningOfBuffer), Value::NIL)); }
    if pos >= zv { return Err(Fault::Signal(cx.known_symbol(Known::EndOfBuffer), Value::NIL)); }
    cx.windows().set_start(window, pos)?;
    if n > 0 {
        // Point enough lines down to clear the margin.
        let top = if margin > 0 {
            cx.goto_char_position(pos)?;
            motion(cx, margin)?;
            point(cx)?[0]
        } else { pos };
        cx.goto_char_position(if top <= opoint { opoint } else { top })?;
    } else if n < 0 {
        // Point near the end of the window, clear of the margin.
        cx.goto_char_position(pos)?;
        let shown = cx.window_rows_shown_from(window, pos)?.integer_value().unwrap_or(height);
        let moved = motion(cx, shown - margin)?;
        let here = point(cx)?[0];
        let bottom = if moved == shown - margin { here } else { here + 1 };
        if bottom > opoint { cx.goto_char_position(opoint)?; } else { motion(cx, -1)?; }
    }
    Ok(())
}

defsubr! { name = "move-to-window-line", gnu = "window.c:7502", effect = Global,
fn move_to_window_line(cx, arg: Value) -> Step {
    enter(cx, "romacs--move-to-window-line", vec![arg], Value::NIL)
}}
