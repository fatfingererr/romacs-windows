//! `save-match-data' on match data no search set: a fresh VM's, which
//! GNU's batch session never shows, so no oracle can answer for it. The
//! form, compiled natively, restores what the macro's expansion does
//! (crates/romacs-vm-gui/tests/save_match_data.rs compares the rest with
//! pinned GNU). The prelude has no subr.el: the macro is defined here as
//! subr.el defines and marks it, and `smd-macro' is the same macro
//! unmarked, compiled as its expansion. The native form must also be
//! what the marked macro compiles to.
use romacs_vm::Vm;

const PRELUDE: &str = r###"(progn
(defmacro save-match-data (&rest body)
  (list 'let (list (list 'smd-saved '(match-data)))
        (list 'unwind-protect (cons 'progn body) (list 'set-match-data 'smd-saved t))))
(put 'save-match-data 'romacs-native-form (cdr (symbol-function 'save-match-data)))
(defmacro smd-macro (&rest body)
  (list 'let (list (list 'smd-saved '(match-data)))
        (list 'unwind-protect (cons 'progn body) (list 'set-match-data 'smd-saved t)))))"###;

fn after_unset(form: &str) -> String {
    let mut vm = Vm::new();
    vm.install_lisp_prelude().unwrap();
    vm.eval_source(PRELUDE).unwrap();
    let probe = format!("(list ({form} (string-match \"q\" \"q\")) (match-data) (match-beginning 0) (match-data t))");
    vm.eval_source(&probe).and_then(|v| v.display()).unwrap()
}

/// Instructions for 500 uses of FORM around a body that does nothing,
/// a buffer match's two registers saved.
fn cost(form: &str) -> i64 {
    let mut vm = Vm::new();
    vm.install_lisp_prelude().unwrap();
    vm.eval_source(PRELUDE).unwrap();
    let probe = format!("(with-temp-buffer (insert \"hello world\") (goto-char 1) (re-search-forward \"wor\\\\(ld\\\\)\") \
        (let ((f (lambda () ({form} (+ 1 1))))) (funcall f) \
          (let ((a (romacs-instructions))) (let ((i 0)) (while (< i 500) (funcall f) (setq i (1+ i)))) (- (romacs-instructions) a))))");
    vm.eval_source(&probe).and_then(|v| v.display()).unwrap().parse().unwrap()
}

/// The marked macro compiles as the native form, which makes no marker:
/// a use costs well under half what its expansion does.
#[test]
fn save_match_data_compiles_natively() {
    let (native, expanded) = (cost("save-match-data"), cost("smd-macro"));
    assert!(native * 2 < expanded, "native {native}, expanded {expanded}");
}

#[test]
fn save_match_data_restores_unset_match_data_as_its_expansion() {
    assert_eq!(after_unset("save-match-data"), after_unset("smd-macro"));
}
