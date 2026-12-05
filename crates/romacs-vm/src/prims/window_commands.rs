//! window.el's window commands, natively: what the command loop calls in
//! place of their Lisp while that Lisp is the world's own
//! (command_loop/dispatch.rs `native'). Each does what its Lisp does,
//! through the window primitives the Lisp calls.
use super::*;
use crate::known::Known;

/// Whether `ignore-window-parameters' is nil.
fn parameters_heard(cx: &mut Leaf<'_>) -> std::result::Result<bool, Fault> {
    Ok(cx.known_value(Known::IgnoreWindowParameters)?.is_none_or(|v| v == Value::NIL))
}

// window.el `other-window': select the COUNTth window on from the selected
// one in `next-window' order (backward when negative), skipping those
// `window-no-other-p' refuses, unless the selected window's `other-window'
// parameter is a function, which then does it.
defsubr! { name = "other-window", gnu = "window.el:4023", effect = Global,
fn other_window(cx, count: Value; optional all_frames: Value, interactive: Value) -> Step {
    let original = cx.windows().selected_window()?;
    let heard = parameters_heard(cx)?;
    if heard {
        let key = cx.known_symbol(Known::OtherWindow);
        let function = cx.windows().parameter(original, key)?;
        if super::vars::function_p(cx, function)? {
            return Ok(Step::Call { f: function, args: vec![count, all_frames], then: answered, saved: vec![] });
        }
    }
    let mut count = count.integer_value().ok_or_else(|| Fault::Wrong("fixnump", count))?;
    let no_other = cx.known_symbol(Known::NoOtherWindow);
    let mut window = original;
    // A window met again with COUNT unchanged since: every window left is
    // one not to select, so stop there selecting none (the Lisp's throw).
    let mut first_refused: Option<(Value, i64)> = None;
    while count != 0 {
        window = cx.windows().next_window(window, Value::NIL, all_frames, count > 0)?;
        if let Some((refused, at)) = first_refused && refused == window {
            if count == at { return Ok(Step::Done(Value::NIL)); }
        } else if heard && cx.windows().parameter(window, no_other)? != Value::NIL {
            first_refused.get_or_insert((window, count));
        } else {
            count -= count.signum();
        }
    }
    let quiet = cx.known_value(Known::ExecutingKbdMacro)?.is_some_and(|v| v != Value::NIL)
        || cx.known_value(Known::Noninteractive)?.is_some_and(|v| v != Value::NIL);
    if window == original && interactive != Value::NIL && !quiet {
        let message = cx.string("No other window to select");
        return Ok(Step::Call { f: cx.known_symbol(Known::Message), args: vec![message], then: messaged, saved: vec![window] });
    }
    super::window::select(cx, window, false, Some(Value::NIL))
}}

fn answered(_: &mut Leaf<'_>, value: Value, _: &[Value]) -> Next { Ok(Step::Done(value)) }

fn messaged(cx: &mut Leaf<'_>, _: Value, saved: &[Value]) -> Next {
    super::window::select(cx, saved[0], false, Some(Value::NIL))
}
