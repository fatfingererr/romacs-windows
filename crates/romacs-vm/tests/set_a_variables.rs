//! Set A's variables as built-in input-stream cells (command-loop DESIGN
//! §2.1, slice C1b): none can be aliased, made void or buffer-local. GNU
//! refuses each for its DEFVAR_KBOARD five; for the five DEFVAR_LISP globals
//! it refuses aliasing and making void but allows buffer-local values
//! (divergence D007), and its Lisp `undo-auto--this-command-amalgamating'
//! allows all three (divergence D008). Each test has a VM of its own, as a
//! refusal that fails would change the variable for the rest of a process.
use romacs_vm::Vm;
#[path = "support/gnu_lisp.rs"]
mod gnu_lisp;

const KBOARD: [&str; 5] = ["last-command", "real-last-command", "last-repeatable-command", "prefix-arg", "last-prefix-arg"];
const GLOBAL: [&str; 5] = ["this-command", "real-this-command", "this-original-command", "current-prefix-arg", "last-command-event"];
const AMALGAMATING: &str = "undo-auto--this-command-amalgamating";

fn eval(vm: &mut Vm, source: &str) -> String {
    vm.eval_source(source).and_then(romacs_vm::Local::display).unwrap_or_else(|e| format!("VM-ERROR {e}"))
}

/// The error SOURCE signals, as `(error MESSAGE)`, or `none`.
fn refusal(vm: &mut Vm, source: &str) -> String {
    eval(vm, &format!("(condition-case err (progn {source} 'none) (error err))"))
}

#[test]
fn set_a_refuses_aliasing() {
    for name in KBOARD.iter().chain(&GLOBAL).chain(&[AMALGAMATING]) {
        let mut vm = gnu_lisp::gnu_lisp(&[]);
        assert_eq!(refusal(&mut vm, &format!("(defvaralias '{name} 'set-a-target)")),
                   format!("(error \"Cannot make a built-in variable an alias: {name}\")"));
    }
}

#[test]
fn kboard_cells_refuse_buffer_local_values() {
    for name in KBOARD {
        let mut vm = gnu_lisp::gnu_lisp(&[]);
        let refused = format!("(error \"Symbol {name} may not be buffer-local\")");
        assert_eq!(refusal(&mut vm, &format!("(with-temp-buffer (make-local-variable '{name}))")), refused);
        assert_eq!(refusal(&mut vm, &format!("(make-variable-buffer-local '{name})")), refused);
    }
}

/// D007: GNU gives each of these a buffer-local value (`(loc t b)`, pinned
/// probe `class.el`); the stream cell refuses.
#[test]
fn global_cells_refuse_buffer_local_values() {
    for name in GLOBAL {
        let mut vm = gnu_lisp::gnu_lisp(&[]);
        assert_eq!(refusal(&mut vm, &format!("(with-temp-buffer (make-local-variable '{name}))")),
                   format!("(error \"Symbol {name} may not be buffer-local\")"));
    }
}

/// D008: GNU's Lisp `defvar' can be made void and buffer-local (pinned probe
/// `class2.el`: `nil aliased t`); the stream cell refuses as a built-in does.
#[test]
fn the_amalgamating_cell_is_a_builtin() {
    let mut vm = gnu_lisp::gnu_lisp(&[]);
    assert_eq!(refusal(&mut vm, &format!("(with-temp-buffer (setq-local {AMALGAMATING} 'local))")),
               format!("(error \"Symbol {AMALGAMATING} may not be buffer-local\")"));
    assert_ne!(refusal(&mut vm, &format!("(let (({AMALGAMATING} 'bound)) (makunbound '{AMALGAMATING}))")), "none");
}
