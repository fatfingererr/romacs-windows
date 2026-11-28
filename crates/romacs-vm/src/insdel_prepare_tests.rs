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
