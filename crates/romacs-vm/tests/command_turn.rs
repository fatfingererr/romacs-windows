//! The turn pair (`command_loop/turn.rs`, command-loop DESIGN §2.3.1): every
//! command a step runs, and every loop entry's prologue, is a turn opened
//! by `owner--turn-start` and closed by `romacs-turn-end` on every exit,
//! with the outcome it left by.
use romacs_vm::Vm;
#[path = "support/gnu_lisp.rs"]
mod gnu_lisp;

/// Owner hooks that log, and commands for each way out of a turn.
const SETUP: &str = r#"(progn
  (defvar ct-log nil)
  (defun ct-start (kind object) (push (list 'start kind object) ct-log))
  (defun ct-end (kind outcome) (push (list 'end kind outcome) ct-log))
  (defun ct-ok () (interactive) (push 'ok ct-log))
  (defun ct-bad () (interactive) (push 'bad ct-log) (error "boom"))
  (defun ct-quit () (interactive) (signal 'quit nil))
  (defun ct-nocatch () (interactive) (throw 'ct-nowhere 1))
  (defun ct-top () (interactive) (top-level))
  (defun ct-gc () (interactive) (garbage-collect) (push (make-list 3 'x) ct-log) (garbage-collect))
  (global-set-key [f5] 'ct-ok)
  (global-set-key [f6] 'ct-bad)
  (global-set-key [f7] 'ct-quit)
  (global-set-key [f8] 'ct-nocatch)
  (global-set-key [f9] 'ct-top)
  (global-set-key [f10] 'ct-gc)
  (global-set-key [f12] 'exit-recursive-edit)
  (setq command-error-function (lambda (data _context _signal) (push (list 'report (car data)) ct-log))))"#;

fn session() -> Vm {
    let mut vm = gnu_lisp::gnu_lisp(&[]);
    eval(&mut vm, SETUP);
    vm
}

/// A session whose owner hooks log each turn.
fn logged() -> Vm {
    let mut vm = session();
    eval(&mut vm, "(progn (fset 'owner--turn-start #'ct-start) (fset 'romacs-turn-end #'ct-end))");
    vm
}

fn eval(vm: &mut Vm, source: &str) -> String {
    vm.eval_source(source).and_then(romacs_vm::Local::display).unwrap_or_else(|e| format!("VM-ERROR {e}"))
}

/// The log after a recursive edit reads KEYS.
fn edit(vm: &mut Vm, keys: &str) -> String {
    eval(vm, &format!("(progn (setq ct-log nil unread-command-events '({keys})) (recursive-edit) (reverse ct-log))"))
}

/// Every turn is closed on every exit, its outcome named: a normal end, an
/// error, a quit and a throw with no catch (each reported by the prologue
/// turn the loop re-enters by), and a throw to `exit`. The prologue's KIND
/// is `command`, its object nil; a command's object is its keys.
#[test]
fn every_open_turn_is_closed_on_every_exit() {
    let mut vm = logged();
    assert_eq!(edit(&mut vm, "f5 f6 f7 f8 f12"), "((start command nil) (end command (normal nil)) \
        (start command [f5]) ok (end command (normal nil)) \
        (start command [f6]) bad (end command (error (error \"boom\"))) \
        (start command nil) (report error) (end command (normal nil)) \
        (start command [f7]) (end command (quit)) \
        (start command nil) (report quit) (end command (normal nil)) \
        (start command [f8]) (end command (error (no-catch ct-nowhere 1))) \
        (start command nil) (report no-catch) (end command (normal nil)) \
        (start command [f12]) (end command (throw exit nil)))");
}

/// A host command thrown to `top-level`: its turn closes with the throw,
/// and the prologue turn evaluates `top-level' inside it.
#[test]
fn a_throw_to_top_level_reenters_by_the_prologue_turn() {
    let mut vm = logged();
    let ran = eval(&mut vm, "(progn (setq ct-log nil top-level '(push 'top-level-form ct-log) unread-command-events '(f9))
        (list (romacs--run-host-command) (reverse ct-log)))");
    assert_eq!(ran, "((ct-top) ((start command [f9]) (end command (throw top-level nil)) \
        (start command nil) top-level-form (end command (normal nil))))");
}

/// A keyboard macro's command that signals: its turn closes, and the error
/// leaves the macro with no prologue turn after it.
#[test]
fn a_macro_error_closes_its_turn_and_leaves() {
    let mut vm = logged();
    let ran = eval(&mut vm, "(progn (setq ct-log nil)
        (condition-case err (execute-kbd-macro [f6]) (error (push (list 'caller (car err)) ct-log)))
        (reverse ct-log))");
    assert_eq!(ran, "((start command nil) (end command (normal nil)) \
        (start command [f6]) bad (end command (error (error \"boom\"))) (caller error))");
}

/// An `owner--turn-start` that signals: the turn's function does not run
/// and `romacs-turn-end` is not called for it; the error is reported as
/// any command's.
#[test]
fn a_failed_turn_start_leaves_the_end_unrun() {
    let mut vm = logged();
    eval(&mut vm, "(defun ct-start (kind object) (when (equal object [f5]) (error \"no start\")) (push (list 'start kind object) ct-log))");
    assert_eq!(edit(&mut vm, "f5 f12"), "((start command nil) (end command (normal nil)) \
        (start command nil) (report error) (end command (normal nil)) \
        (start command [f12]) (end command (throw exit nil)))");
}

/// The shipped hooks are `ignore`, which the turn need not call; an advice
/// or a definition replaces them and runs. A shipped start counts as
/// started: an end redefined alone runs for every turn.
#[test]
fn shipped_hooks_are_skipped_until_replaced() {
    let mut vm = session();
    assert_eq!(eval(&mut vm, "(list (eq (symbol-function 'owner--turn-start) #'ignore) (eq (symbol-function 'romacs-turn-end) #'ignore))"), "(t t)");
    assert_eq!(edit(&mut vm, "f5 f12"), "(ok)");
    eval(&mut vm, "(progn (defun ct-advised (kind object) (push (list 'advised kind object) ct-log)) (advice-add 'owner--turn-start :before #'ct-advised))");
    assert_eq!(edit(&mut vm, "f5 f12"), "((advised command nil) (advised command [f5]) ok (advised command [f12]))");
    eval(&mut vm, "(progn (advice-remove 'owner--turn-start #'ct-advised) (fset 'romacs-turn-end #'ct-end))");
    assert_eq!(edit(&mut vm, "f5 f12"), "((end command (normal nil)) ok (end command (normal nil)) (end command (throw exit nil)))");
}

/// `romacs--turn` from Lisp: FUNCTION's value, the kind and object given,
/// a throw closing it, and an end hook's own throw replacing the one it
/// closed on, as an `unwind-protect` cleanup's does.
#[test]
fn romacs_turn_from_lisp() {
    let mut vm = logged();
    let ran = eval(&mut vm, "(progn (setq ct-log nil)
        (list (romacs--turn 'timer 'obj nil #'list 1 2)
              (catch 'x (romacs--turn 'filter nil t (lambda () (throw 'x 5))))
              (reverse ct-log)))");
    assert_eq!(ran, "((1 2) 5 ((start timer obj) (end timer (normal (1 2))) (start filter nil) (end filter (throw x 5))))");
    eval(&mut vm, "(defun ct-end (kind outcome) (push (list 'end kind outcome) ct-log) (when (eq kind 'replacing) (throw 'replaced 'r)))");
    let replaced = eval(&mut vm, "(catch 'replaced (catch 'outer (romacs--turn 'replacing nil t (lambda () (throw 'outer 'body)))))");
    assert_eq!(replaced, "r");
}

/// Collections inside a command and inside the prologue's hook move
/// nothing the step holds: the rotation sees the command, and the keys
/// are cleared after it.
#[test]
fn a_collection_inside_the_command_and_the_prologue() {
    let mut vm = session();
    let ran = eval(&mut vm, "(progn (setq ct-log nil unread-command-events '(f10 f5 f12)
          post-command-hook (list (lambda () (garbage-collect) (push (list 'post this-command (this-command-keys-vector)) ct-log))))
        (recursive-edit)
        (list (reverse ct-log) last-command real-last-command))");
    assert_eq!(ran, "(((post nil []) (x x x) (post ct-gc [f10]) ok (post ct-ok [f5])) ct-ok ct-ok)");
}

/// A keyboard macro that runs itself ends in an error, not a native stack
/// overflow, each level a step inside a request.
#[test]
fn a_self_running_macro_ends_in_an_error() {
    let mut vm = session();
    let ran = eval(&mut vm, "(progn (fset 'ct-self [f11]) (global-set-key [f11] 'ct-self)
        (condition-case err (progn (execute-kbd-macro [f11]) 'returned) (error (car err))))");
    assert!(!ran.starts_with("VM-ERROR") && ran != "returned", "a self-running macro: {ran}");
}
