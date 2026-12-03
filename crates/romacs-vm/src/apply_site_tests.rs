//! `apply` at a direct site: while the symbol's cell holds the primitive, the
//! call goes straight to the spread (`direct`), and the spread is written
//! into the register file (`Vm::prepare_apply`).
use super::*;

fn text(vm: &mut Vm, source: &str) -> String {
    let value = vm.eval_source_raw(source).unwrap();
    vm.display(value).unwrap()
}

const RUN: &str = "(defun apply-run (f l) (apply f 1 2 l))";

#[test]
fn a_direct_apply_spreads_its_arguments_and_its_list() {
    let mut vm = Vm::new();
    text(&mut vm, RUN);
    let result = text(
        &mut vm,
        "(let ((f (lambda (&rest xs) xs)) (n 7))
           (list (apply-run f '(3 4 5)) (apply-run f nil)
                 (apply-run (lambda (a b c) (list n a b c)) '(3))))",
    );
    assert_eq!(result, "((1 2 3 4 5) (1 2) (7 1 2 3))");
}

#[test]
fn a_direct_apply_skips_the_generic_path() {
    let mut vm = Vm::new();
    text(&mut vm, RUN);
    let result = text(
        &mut vm,
        "(let ((i 0) (v nil) (f (lambda (a b c d e) (+ a b c d e))))
           (while (< i 1000) (setq v (apply-run f (list i 0 0))) (setq i (1+ i))) v)",
    );
    assert_eq!(result, "1002");
    assert!(vm.apply_hits >= 1000, "only {} applies skipped the generic path", vm.apply_hits);
}

#[test]
fn a_single_argument_apply_calls_the_lists_head() {
    let mut vm = Vm::new();
    let result = text(&mut vm, "(defun apply-one (x) (apply x)) (list (apply-one '(+ 1 2)) (apply-one '(list)))");
    assert_eq!(result, "(3 nil)");
}

#[test]
fn a_spread_that_is_no_list_signals() {
    let mut vm = Vm::new();
    text(&mut vm, RUN);
    let result = text(&mut vm, "(condition-case nil (apply-run (lambda (&rest xs) xs) 5) (error 'signalled))");
    assert_eq!(result, "signalled");
}

/// A spread that fails part way (a quit in its poll, or a list that ends
/// in a non-list) has written above its run's extent: it leaves those slots
/// NIL, as every register above a run is, so the next collection finds none
/// (`Program::clear_registers`).
#[test]
fn a_spread_that_fails_leaves_no_register_above_its_run() {
    let mut vm = Vm::new();
    text(&mut vm, RUN);
    for spread in ["5", "'(3 4 . 5)", "'(3 4 5 6 7 8 . 9)"] {
        let result = text(&mut vm, &format!("(condition-case nil (apply-run (lambda (&rest xs) xs) {spread}) (error 'signalled))"));
        assert_eq!(result, "signalled", "{spread}");
        vm.collect(&mut []);
    }
}

#[test]
fn a_spread_longer_than_the_register_file_grows_it() {
    let mut vm = Vm::new();
    text(&mut vm, RUN);
    let result = text(
        &mut vm,
        "(let ((l nil) (i 0)) (while (< i 5000) (setq l (cons i l)) (setq i (1+ i)))
           (let ((all (apply-run (lambda (&rest xs) xs) l)))
             (list (length all) (car all) (nth 2 all) (nth 5001 all))))",
    );
    assert_eq!(result, "(5002 1 4999 0)");
}

#[test]
fn a_redefined_apply_is_called_on_the_next_call() {
    let mut vm = Vm::new();
    text(&mut vm, RUN);
    let result = text(
        &mut vm,
        "(let ((f (lambda (&rest xs) xs)) (original (symbol-function 'apply)))
           (list (apply-run f '(3))
                 (progn (fset 'apply (lambda (&rest _) 'redefined))
                        (prog1 (apply-run f '(3)) (fset 'apply original)))
                 (apply-run f '(3))))",
    );
    assert_eq!(result, "((1 2 3) redefined (1 2 3))");
}

#[test]
fn a_direct_apply_survives_moving_collections() {
    let mut vm = Vm::new();
    vm.set_collection_floor(1);
    text(&mut vm, RUN);
    let before = vm.heap_stats().collections;
    let result = text(
        &mut vm,
        "(let ((i 0) (v nil) (f (lambda (&rest xs) xs)))
           (while (< i 20050) (setq v (apply-run f (list (list i) \"s\"))) (setq i (1+ i))) v)",
    );
    assert_eq!(result, "(1 2 (20049) \"s\")");
    assert!(vm.heap_stats().collections > before, "moving collector was not exercised");
}
