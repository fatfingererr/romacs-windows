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
// clears `saved-region-selection' and signals `quit', and so does this;
// else it is the Lisp.
defsubr! { name = "keyboard-quit", gnu = "simple.el:9826", effect = Global,
fn keyboard_quit(cx) -> Step {
    let kmacro = cx.known_symbol(Known::KmacroKeyboardQuit);
    // Loaded, it does nothing while no macro is defined; an autoload would
    // load kmacro.el first.
    let function = if cx.fboundp(kmacro) { Some(cx.symbol_function(kmacro)?) } else { None };
    let autoload = cx.known_symbol(Known::Autoload);
    let kmacro_quiet = match function {
        None => true,
        Some(f) => cx.function_own(Known::KmacroKeyboardQuit) && cx.pair(f).is_none_or(|(head, _)| head != autoload),
    };
    let quiet = kmacro_quiet && nil(cx, Known::MarkActive)? && nil(cx, Known::DefiningKbdMacro)?
        && nil(cx, Known::CompletionInRegionMode)? && nil(cx, Known::DebugOnQuit)?
        && cx.known_unwatched(Known::SavedRegionSelection);
    if !quiet { return lisp_body(cx, Known::KeyboardQuit, vec![]); }
    cx.assign_unwatched(Known::SavedRegionSelection, Value::NIL)?;
    Err(Fault::Signal(cx.known_symbol(Known::Quit), Value::NIL))
}}
