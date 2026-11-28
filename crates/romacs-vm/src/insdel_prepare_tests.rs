//! How many times an insertion prepares its change (`insdel::prepares`):
//! once, whichever path takes it.
use crate::Vm;

fn prepares_of(setup: &str, edit: &str) -> usize {
    let mut vm = Vm::new();
    vm.install_lisp_prelude().unwrap();
    vm.eval_source(&format!("(progn (set-buffer (get-buffer-create \"prep\")) {setup})")).unwrap();
    vm.eval_source(edit).unwrap();
    let before = crate::insdel::prepares();
    vm.eval_source(edit).unwrap();
    crate::insdel::prepares() - before
}

#[test]
fn an_interior_insertion_prepares_once() {
    let setup = r#"(setq buffer-undo-list t) (insert "abcdef") (goto-char 3)"#;
    assert_eq!(prepares_of(setup, r#"(insert "x")"#), 1);
}

#[test]
fn an_insertion_at_the_end_with_nothing_to_run_prepares_once() {
    let setup = r#"(setq buffer-undo-list t) (insert "abcdef")"#;
    assert_eq!(prepares_of(setup, r#"(insert "x")"#), 1);
}

fn quiet_interiors() -> usize {
    crate::annotations::QUIET_INTERIOR.with(std::cell::Cell::get)
}

/// The quiet interior insertion leaves what the general call leaves: text,
/// point, markers of both insertion types around and at point, the modified
/// flag. `insert-and-inherit` takes the general call, and with no
/// properties anywhere inherits nothing.
#[test]
fn a_quiet_interior_insertion_equals_the_general_call() {
    let state = r#"(list (buffer-string) (point) (marker-position m-before) (marker-position m-at)
                         (marker-position m-at-t) (marker-position m-after) (buffer-modified-p))"#;
    let setup = r#"(setq buffer-undo-list t) (insert "aé€bcd") (set-buffer-modified-p nil) (goto-char 4)
                   (setq m-before (copy-marker 2) m-at (copy-marker 4) m-at-t (copy-marker 4 t) m-after (copy-marker 6))"#;
    let run = |edit: &str| {
        let mut vm = Vm::new();
        vm.install_lisp_prelude().unwrap();
        vm.eval_source(&format!("(progn (set-buffer (get-buffer-create \"q\")) {setup})")).unwrap();
        let before = quiet_interiors();
        vm.eval_source(edit).unwrap();
        let quiet = quiet_interiors() - before;
        (vm.eval_source(state).unwrap().display().unwrap(), quiet)
    };
    let (quiet, taken) = run(r#"(insert "xy")"#);
    let (general, untaken) = run(r#"(insert-and-inherit "xy")"#);
    assert_eq!((taken, untaken), (1, 0), "the quiet path took the first and not the second");
    assert_eq!(quiet, general);
}

#[test]
fn an_interior_insertion_with_undo_on_takes_the_general_call() {
    let mut vm = Vm::new();
    vm.install_lisp_prelude().unwrap();
    vm.eval_source(r#"(progn (set-buffer (get-buffer-create "q")) (setq buffer-undo-list nil) (insert "abcd") (goto-char 2))"#).unwrap();
    let before = quiet_interiors();
    vm.eval_source(r#"(insert "x")"#).unwrap();
    assert_eq!(quiet_interiors() - before, 0);
    assert_eq!(vm.eval_source("(buffer-string)").unwrap().display().unwrap(), "\"axbcd\"");
}

#[test]
fn a_read_only_buffer_refuses_an_interior_insertion() {
    let mut vm = Vm::new();
    vm.install_lisp_prelude().unwrap();
    vm.eval_source(r#"(progn (set-buffer (get-buffer-create "q")) (setq buffer-undo-list t) (insert "abcd") (goto-char 2) (setq buffer-read-only t))"#).unwrap();
    let refused = vm.eval_source(r#"(condition-case e (progn (insert "x") 'inserted) (buffer-read-only 'refused))"#).unwrap();
    assert_eq!(refused.display().unwrap(), "refused");
}
