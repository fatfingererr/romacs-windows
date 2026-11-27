//! The serial two-stream fixture (command-loop DESIGN §2.1, owner-heaps
//! P2-BUILD-PLAN D4): one thread, two input streams whose command steps
//! alternate, each step's command a turn of the turn pair. Each stream keeps
//! its own command context (P17), a heap-valued event in a stream's keys
//! survives a moving collection into that stream's next turn (P18), session
//! services stay shared (P19's serial form), and no context cell leaks
//! across a switch. Streams are switched through `Vm::input_stream_select`,
//! and from Lisp (`romacs--input-stream-select`) only where a `let` must
//! span the switch.
use romacs_vm::Vm;
#[path = "support/gnu_lisp.rs"]
mod gnu_lisp;

/// Stream A is the first stream; B is opened by `session`.
const A: usize = 0;

/// Turn hooks that log, the commands each step runs, and the context cells
/// as one list.
const SETUP: &str = r#"(progn
  (defvar sc-log nil)
  (defvar sc-ring nil)
  (defvar sc-ev nil)
  (defun sc-start (kind object) (push (list 'start kind object) sc-log))
  (defun sc-end (kind outcome) (push (list 'end kind outcome) sc-log))
  (defun sc-cells ()
    (list this-command real-this-command this-original-command last-command real-last-command
          last-repeatable-command prefix-arg current-prefix-arg last-prefix-arg last-command-event
          (and (boundp 'undo-auto--this-command-amalgamating) undo-auto--this-command-amalgamating)))
  (defun sc-a () (interactive) (push (list 'a last-command) sc-log))
  (defun sc-b () (interactive) (push (list 'b last-command) sc-log))
  (defun sc-c () (interactive) (push (list 'c last-command current-prefix-arg) sc-log))
  (defun sc-arg () (interactive) (setq prefix-arg '(4)))
  (defun sc-gc () (interactive) (garbage-collect) (push (make-list 3 'sc-garbage) sc-log) (garbage-collect))
  (defun sc-keys () (interactive)
    (let ((event (aref (this-command-keys-vector) 0)))
      (push (list 'keys (eq event sc-ev) (equal event (list 'mouse-9 (list (selected-window) 1 '(0 . 0) 0)))) sc-log)))
  (defun sc-kill () (interactive) (kill-new "sc") (setq sc-ring kill-ring) (push (list 'kill num-input-keys) sc-log))
  (defun sc-yank () (interactive) (push (list 'yank (current-kill 0) (eq kill-ring sc-ring) num-input-keys) sc-log))
  (defun sc-tag () (interactive)
    (setq this-command 'sc-tag real-this-command 'sc-tag this-original-command 'sc-tag last-command 'sc-tag
          real-last-command 'sc-tag last-repeatable-command 'sc-tag current-prefix-arg 'sc-tag
          last-prefix-arg 'sc-tag last-command-event 'sc-tag undo-auto--this-command-amalgamating 'sc-tag))
  (defun sc-look () (interactive) (push (list 'command (memq 'sc-tag (sc-cells))) sc-log))
  (defun sc-switch () (interactive)
    (push (condition-case err (list 'switched (romacs--input-stream-select 1)) (error (list 'refused (cadr err)))) sc-log))
  (global-set-key [f1] 'sc-a)
  (global-set-key [f2] 'sc-b)
  (global-set-key [f3] 'sc-c)
  (global-set-key [f4] 'sc-arg)
  (global-set-key [f5] 'sc-gc)
  (global-set-key [f6] 'sc-keys)
  (global-set-key [f7] 'sc-kill)
  (global-set-key [f8] 'sc-yank)
  (global-set-key [f9] 'sc-tag)
  (global-set-key [f10] 'sc-look)
  (global-set-key [f11] 'sc-switch)
  (global-set-key [mouse-9] 'sc-a)
  (fset 'owner--turn-start #'sc-start)
  (fset 'romacs-turn-end #'sc-end))"#;

/// A session with streams A and B, every collection moving: B's number.
fn session(vm: &mut Vm) -> usize {
    eval(vm, SETUP);
    vm.set_gc_moving(true);
    let b = vm.input_stream_open();
    assert_ne!(b, A);
    b
}

fn eval(vm: &mut Vm, source: &str) -> String {
    vm.eval_source(source).and_then(romacs_vm::Local::display).unwrap_or_else(|e| format!("VM-ERROR {e}"))
}

fn select(vm: &mut Vm, stream: usize) {
    vm.input_stream_select(stream).expect("no read or step runs between steps");
}

/// One command step on STREAM reading KEY, as the P1 rig runs one: its log.
fn step(vm: &mut Vm, stream: usize, key: &str) -> String {
    select(vm, stream);
    eval(vm, &format!("(progn (setq sc-log nil unread-command-events '({key})) (romacs--command-loop-step) (reverse sc-log))"))
}

/// The context cells as Lisp on STREAM reads them, outside any turn.
fn cells(vm: &mut Vm, stream: usize) -> String {
    select(vm, stream);
    eval(vm, "(sc-cells)")
}

/// Requirement 1: one thread, two streams alternating, each step's command
/// a turn of the turn pair opened and closed on its own stream.
#[test]
fn streams_alternate_turns_through_the_turn_pair() {
    let mut vm = gnu_lisp::gnu_lisp(&[]);
    let b = session(&mut vm);
    assert_eq!(step(&mut vm, A, "f1"), "((start command [f1]) (a nil) (end command (normal nil)))");
    assert_eq!(step(&mut vm, b, "f2"), "((start command [f2]) (b nil) (end command (normal nil)))");
    assert_eq!(step(&mut vm, A, "f1"), "((start command [f1]) (a sc-a) (end command (normal nil)))");
    assert_eq!(step(&mut vm, b, "f2"), "((start command [f2]) (b sc-b) (end command (normal nil)))");
}

/// Requirement 2, P17: each stream's `last-command` and the rest of its
/// context are its own, and so is where its single command's keys start
/// (`InputStream::single_key_start`, D4's twelfth cell).
#[test]
fn each_streams_context_cells_are_its_own() {
    let mut vm = gnu_lisp::gnu_lisp(&[]);
    let b = session(&mut vm);
    step(&mut vm, A, "f1");
    let a_cells = cells(&mut vm, A);
    step(&mut vm, b, "f2");
    assert_eq!(cells(&mut vm, A), a_cells, "B's step left A's cells as they were");
    assert_eq!(step(&mut vm, A, "f3"), "((start command [f3]) (c sc-a nil) (end command (normal nil)))");
    assert_eq!(step(&mut vm, b, "f3"), "((start command [f3]) (c sc-b nil) (end command (normal nil)))");
    // A prefix argument set on A is A's next command's, not B's.
    step(&mut vm, A, "f4");
    assert_eq!(step(&mut vm, b, "f3"), "((start command [f3]) (c sc-c nil) (end command (normal nil)))");
    assert_eq!(step(&mut vm, A, "f3"), "((start command [f3]) (c sc-arg (4)) (end command (normal nil)))");
    select(&mut vm, A);
    assert_eq!(eval(&mut vm, "last-prefix-arg"), "(4)");
    select(&mut vm, b);
    assert_eq!(eval(&mut vm, "last-prefix-arg"), "nil");
    // A's single command starts after its first key; B's at its start.
    select(&mut vm, A);
    eval(&mut vm, "(progn (setq unread-command-events '(f1)) (read-key-sequence nil)
        (setq unread-command-events '((t . f2))) (read-key-sequence nil nil t))");
    assert_eq!((vm.input_stream_single_key_start(A), vm.input_stream_single_key_start(b)), (Some(1), Some(0)));
    step(&mut vm, b, "f2");
    assert_eq!(vm.input_stream_single_key_start(A), Some(1), "B's step left A's start");
}

/// Requirement 3, P18: a cons event in B's keys survives A's turn and two
/// moving collections in it, and is `eq` in B's next turn, its nested
/// payload intact.
#[test]
fn a_cons_event_in_a_streams_keys_survives_a_collection() {
    let mut vm = gnu_lisp::gnu_lisp(&[]);
    let b = session(&mut vm);
    select(&mut vm, b);
    assert_eq!(eval(&mut vm, "(progn (setq sc-ev (list 'mouse-9 (list (selected-window) 1 '(0 . 0) 0))
        unread-command-events (list sc-ev))
        (eq (aref (read-key-sequence nil) 0) sc-ev))"), "t");
    assert_eq!(step(&mut vm, A, "f5"), "((start command [f5]) (sc-garbage sc-garbage sc-garbage) (end command (normal nil)))");
    assert_eq!(step(&mut vm, b, "f6"), "((start command [f6]) (keys t t) (end command (normal nil)))");
}

/// Requirement 4, P19's serial form: a service is one for every stream.
/// `kill-new` on A is what `current-kill` gives on B, the same ring, and
/// `num-input-keys` counts both streams' keys.
#[test]
fn shared_services_stay_shared_across_streams() {
    let mut vm = gnu_lisp::gnu_lisp(&[]);
    let b = session(&mut vm);
    assert_eq!(eval(&mut vm, "(progn (fmakunbound 'menu-bar-update-yank-menu) (setq kill-ring nil kill-ring-yank-pointer nil)
        (fboundp 'menu-bar-update-yank-menu))"), "nil");
    let killed = step(&mut vm, A, "f7");
    let count: i64 = killed.split("(kill ").nth(1).and_then(|rest| rest.split(')').next()).and_then(|n| n.parse().ok()).expect("count");
    assert_eq!(step(&mut vm, b, "f8"), format!("((start command [f8]) (yank \"sc\" t {}) (end command (normal nil)))", count + 1));
}

/// Requirement 5: no context cell leaks across a switch. A's command sets
/// every cell; B sees none of it in its pre-command hook, its command, after
/// its turn closed (its `boundary()` run), or from Lisp outside a turn; and
/// A's values are intact when it is current again.
#[test]
fn no_cell_leaks_across_a_switch() {
    let mut vm = gnu_lisp::gnu_lisp(&[]);
    let b = session(&mut vm);
    step(&mut vm, A, "f9");
    let a_cells = cells(&mut vm, A);
    assert!(a_cells.contains("sc-tag"), "{a_cells}");
    eval(&mut vm, "(setq pre-command-hook (list (lambda () (push (list 'pre (memq 'sc-tag (sc-cells))) sc-log))))");
    assert_eq!(step(&mut vm, b, "f10"), "((start command [f10]) (pre nil) (command nil) (end command (normal nil)))");
    eval(&mut vm, "(setq pre-command-hook nil)");
    assert_eq!(eval(&mut vm, "(memq 'sc-tag (sc-cells))"), "nil");
    assert_eq!(cells(&mut vm, A), a_cells);
}

/// Switching is refused while a command step runs, whose later writes would
/// go to the other stream, and while a read is in progress; the stream stays.
#[test]
fn switching_is_refused_while_a_step_runs_or_a_read_is_live() {
    let mut vm = gnu_lisp::gnu_lisp(&[]);
    session(&mut vm);
    assert_eq!(step(&mut vm, A, "f11"), "((start command [f11]) (refused \"Cannot switch input streams while a command is being read or run\") \
        (end command (normal nil)))");
    assert_eq!(vm.input_stream_select(A), Ok(A), "A stayed current");
    assert_eq!(eval(&mut vm, "(progn (setq sc-log nil unread-command-events '(?x))
        (let ((input-method-function (lambda (key)
                (push (condition-case nil (romacs--input-stream-select 1) (error 'refused)) sc-log)
                (list key))))
          (read-event nil t))
        sc-log)"), "(refused)");
    assert_eq!(vm.input_stream_select(A), Ok(A), "A stayed current");
}

/// A `let` of a context cell restores the stream it was made on, even when
/// another stream is current at its end, by a throw or normally, and its
/// watchers see one `set` for the restore (GNU's `let.where.kbd`).
#[test]
fn a_let_restores_the_stream_it_was_made_on() {
    let mut vm = gnu_lisp::gnu_lisp(&[]);
    let b = session(&mut vm);
    select(&mut vm, A);
    eval(&mut vm, "(progn (defvar sc-watched nil) (setq last-command 'sc-a-old)
        (add-variable-watcher 'last-command (lambda (_s value op where) (push (list value op where) sc-watched))))");
    assert_eq!(eval(&mut vm, "sc-watched"), "nil");
    eval(&mut vm, "(catch 'out (let ((last-command 'sc-bound)) (romacs--input-stream-select 1)
        (setq unread-command-events '(f1)) (romacs--command-loop-step) (throw 'out nil)))");
    assert_eq!(eval(&mut vm, "last-command"), "sc-a", "B's own, as its step rotated it");
    assert_eq!(eval(&mut vm, "(reverse sc-watched)"), "((sc-bound let nil) (sc-a-old set nil))");
    select(&mut vm, A);
    assert_eq!(eval(&mut vm, "last-command"), "sc-a-old");
    // A normal unbind, made on B and ended on A.
    select(&mut vm, b);
    eval(&mut vm, "(setq sc-watched nil)");
    eval(&mut vm, "(let ((last-command 'sc-bound-b)) (romacs--input-stream-select 0)
        (setq unread-command-events '(f2)) (romacs--command-loop-step))");
    assert_eq!(eval(&mut vm, "last-command"), "sc-b", "A's own, as its step rotated it");
    assert_eq!(eval(&mut vm, "(reverse sc-watched)"), "((sc-bound-b let nil) (sc-a set nil))");
    select(&mut vm, b);
    assert_eq!(eval(&mut vm, "last-command"), "sc-a");
}
