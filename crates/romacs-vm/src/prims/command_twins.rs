//! Native twins of commands GNU writes in Lisp: subrs under the commands'
//! names that the command loop calls in place of their Lisp while that
//! Lisp is the world's own (command_loop/dispatch.rs `native').
use super::*;

// The native twin the command loop would call for COMMAND now in place of
// its Lisp (command_loop/dispatch.rs `native'), or nil: for tests and for
// telling which commands run natively.
defsubr! { name = "romacs--native-command", gnu = "romacs:command-loop", effect = Reads,
fn native_command(cx, command: Value) {
    Ok(cx.native_command(command))
}}
