//! The edit funnel's undo-auto notice (`Vm::undo_auto_quiet`, insdel.rs):
//! skipped exactly while `undo-auto--undoable-change` would change nothing.
use crate::Vm;

/// A VM with simple.el's undo-auto bookkeeping, its notice counting the
/// calls it receives in `n1-calls`, and the record the funnel checks; a
/// buffer with undo on, current.
fn vm() -> Vm {
    let mut vm = Vm::new();
    vm.install_lisp_prelude().unwrap();
    vm.eval_source(
        r#"(progn
             (defvar n1-calls 0)
             (defvar undo-auto-current-boundary-timer nil)
             (defvar undo-auto--undoably-changed-buffers nil)
             (defun undo-auto--boundary-ensure-timer ()
               (unless undo-auto-current-boundary-timer
                 (setq undo-auto-current-boundary-timer 'timer)))
             (defun undo-auto--undoable-change ()
               (setq n1-calls (1+ n1-calls))
               (unless (memq (current-buffer) undo-auto--undoably-changed-buffers)
                 (push (current-buffer) undo-auto--undoably-changed-buffers))
               (undo-auto--boundary-ensure-timer))
             (put 'undo-auto--undoable-change 'romacs--undo-auto-definition
                  (symbol-function 'undo-auto--undoable-change))
             (put 'undo-auto--boundary-ensure-timer 'romacs--undo-auto-definition
                  (symbol-function 'undo-auto--boundary-ensure-timer))
             (set-buffer (get-buffer-create "n1"))
             (setq buffer-undo-list nil))"#,
    )
    .unwrap();
    vm
}

fn calls(vm: &mut Vm, source: &str) -> i64 {
    vm.eval_source(source).unwrap();
    vm.eval_source("n1-calls").unwrap().as_integer().unwrap()
}

#[test]
fn the_notice_is_made_until_it_would_change_nothing() {
    let mut vm = vm();
    assert_eq!(calls(&mut vm, r#"(insert "a")"#), 1, "the first change lists the buffer and sets the timer");
    assert_eq!(calls(&mut vm, r#"(insert "b") (delete-region 1 2)"#), 1, "listed, timer set: nothing to change");
}

#[test]
fn a_missing_timer_or_listing_makes_the_notice() {
    let mut vm = vm();
    calls(&mut vm, r#"(insert "a")"#);
    assert_eq!(calls(&mut vm, r#"(setq undo-auto-current-boundary-timer nil) (insert "b")"#), 2);
    assert_eq!(calls(&mut vm, r#"(setq undo-auto--undoably-changed-buffers nil) (insert "c")"#), 3);
    assert_eq!(calls(&mut vm, r#"(let ((undo-auto--undoably-changed-buffers nil)) (insert "d"))"#), 4, "a dynamic binding is what the notice sees");
}

#[test]
fn a_changed_definition_makes_the_notice() {
    let mut vm = vm();
    calls(&mut vm, r#"(insert "a")"#);
    // A redefinition (as advice, tracing and debug-on-entry make) of either.
    assert_eq!(calls(&mut vm, r#"(defalias 'undo-auto--boundary-ensure-timer (lambda () nil)) (insert "b")"#), 2);
    let mut vm = self::vm();
    calls(&mut vm, r#"(insert "a")"#);
    assert_eq!(
        calls(&mut vm, r#"(let ((old (symbol-function 'undo-auto--undoable-change)))
                            (defalias 'undo-auto--undoable-change (lambda () (funcall old))))
                          (insert "b")"#),
        2
    );
}

#[test]
fn no_undo_makes_no_notice() {
    let mut vm = vm();
    assert_eq!(calls(&mut vm, r#"(setq buffer-undo-list t) (insert "a") (insert "b")"#), 0);
}

/// owner-heaps' condition (m-3cac849b): in the quiet state an edit hands out
/// no world slot for writing, by the count arm's census.
#[cfg(feature = "owner-heaps-count")]
#[test]
fn a_quiet_notice_writes_no_world_slot() {
    let mut vm = vm();
    vm.eval_source(r#"(insert "warm")"#).unwrap();
    crate::owner_census::take();
    crate::command_loop::boundary(&mut vm, crate::command_loop::Edge::Open);
    vm.eval_source_raw(r#"(insert "x")"#).unwrap();
    crate::command_loop::boundary(&mut vm, crate::command_loop::Edge::Close);
    let (slots, _) = crate::owner_census::take();
    let names: Vec<&str> = slots.keys().map(|&i| vm.symbol_names[i].as_str()).collect();
    let undo_auto: Vec<&&str> = names.iter().filter(|n| n.starts_with("undo-auto") || n.starts_with("n1-")).collect();
    assert!(undo_auto.is_empty(), "undo-auto slots written: {undo_auto:?} (all written: {names:?})");
}
