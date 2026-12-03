//! Native twins of commands GNU writes in Lisp: subrs under the commands'
//! names that the command loop calls in place of their Lisp while that
//! Lisp is the world's own (command_loop/dispatch.rs `native'). A twin
//! does the common case itself and hands any other to the command's own
//! Lisp (`lisp_body'), so each case does what the Lisp does.
use super::*;
use crate::known::Known;

/// COMMAND's own Lisp called on ARGS, its answer the twin's: for a case the
/// twin leaves to it. A world with no Lisp for it has only the twin, which
/// then signals as calling a void function would.
pub(super) fn lisp_body(cx: &mut Leaf<'_>, command: Known, args: Vec<Value>) -> Next {
    let symbol = cx.known_symbol(command);
    let function = cx.symbol_function(symbol)?;
    if function == Value::NIL || crate::prim::name(function).is_some() {
        return Err(Fault::Signal(cx.intern("void-function"), cx.cons(symbol, Value::NIL)));
    }
    Ok(Step::Call { f: function, args, then: answered, saved: vec![] })
}

pub(super) fn answered(_: &mut Leaf<'_>, value: Value, _: &[Value]) -> Next { Ok(Step::Done(value)) }

/// Whether variable K is nil or void.
pub(super) fn nil(cx: &mut Leaf<'_>, k: Known) -> std::result::Result<bool, Fault> {
    Ok(cx.known_value(k)?.is_none_or(|v| v == Value::NIL))
}

// The native twin the command loop would call for COMMAND now in place of
// its Lisp (command_loop/dispatch.rs `native'), or nil: for tests and for
// telling which commands run natively.
defsubr! { name = "romacs--native-command", gnu = "romacs:command-loop", effect = Reads,
fn native_command(cx, command: Value) {
    Ok(cx.native_command(command))
}}

// simple.el `keyboard-quit': with no active mark, no keyboard macro being
// defined, no completion in a region and `debug-on-quit' nil, its Lisp
// clears `saved-region-selection', calls `deactivate-mark' and, when
// fbound, `kmacro-keyboard-quit' (which then do nothing unless redefined
// or advised) and signals `quit', and so does this, calling those two by
// name; else it is the Lisp.
defsubr! { name = "keyboard-quit", gnu = "simple.el:9826", effect = Global,
fn keyboard_quit(cx) -> Step {
    let quiet = nil(cx, Known::MarkActive)? && nil(cx, Known::DefiningKbdMacro)?
        && nil(cx, Known::CompletionInRegionMode)? && nil(cx, Known::DebugOnQuit)?
        && cx.known_unwatched(Known::SavedRegionSelection);
    if !quiet { return lisp_body(cx, Known::KeyboardQuit, vec![]); }
    cx.assign_unwatched(Known::SavedRegionSelection, Value::NIL)?;
    Ok(Step::Call { f: cx.known_symbol(Known::DeactivateMark), args: vec![], then: deactivated, saved: vec![] })
}}

fn deactivated(cx: &mut Leaf<'_>, _: Value, _: &[Value]) -> Next {
    let kmacro = cx.known_symbol(Known::KmacroKeyboardQuit);
    if !cx.fboundp(kmacro) { return quit(cx, Value::NIL, &[]); }
    Ok(Step::Call { f: kmacro, args: vec![], then: quit, saved: vec![] })
}

fn quit(cx: &mut Leaf<'_>, _: Value, _: &[Value]) -> Next {
    Err(Fault::Signal(cx.known_symbol(Known::Quit), Value::NIL))
}

/// window.el `scroll-up-command' and `scroll-down-command' in DIRECTION:
/// with `scroll-error-top-bottom' and `goal-column' nil they are
/// `scroll-up' and `scroll-down', and so is this; else COMMAND's Lisp.
fn scroll_command(cx: &mut Leaf<'_>, command: Known, arg: Value, direction: i64) -> Next {
    if !(nil(cx, Known::ScrollErrorTopBottom)? && nil(cx, Known::GoalColumn)?) {
        return lisp_body(cx, command, vec![arg]);
    }
    super::window_scroll::scroll(cx, arg, direction)
}

// window.el `scroll-up-command': see `scroll_command'.
defsubr! { name = "scroll-up-command", gnu = "window.el:10999", effect = Global,
fn scroll_up_command(cx; optional arg: Value) -> Step { scroll_command(cx, Known::ScrollUpCommand, arg, 1) }}

// window.el `scroll-down-command': see `scroll_command'.
defsubr! { name = "scroll-down-command", gnu = "window.el:11053", effect = Global,
fn scroll_down_command(cx; optional arg: Value) -> Step { scroll_command(cx, Known::ScrollDownCommand, arg, -1) }}
