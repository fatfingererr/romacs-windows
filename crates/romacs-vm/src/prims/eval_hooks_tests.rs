//! The hook walk and `functionp` find no symbol by name: `lambda' and
//! `autoload', the heads they compare with, are resolved once per VM.
use crate::Vm;

fn eval(vm: &mut Vm, source: &str) -> Result<String, String> {
    vm.eval_source_raw(source).and_then(|v| vm.display(v))
}

#[test]
fn a_hook_walk_and_functionp_find_no_symbol_by_name() {
    let mut vm = Vm::new();
    let setup = "(defvar walk-hook nil)
                 (setq walk-hook (list (lambda (&rest _) nil) (lambda (&rest _) nil)))
                 (fset 'walk-auto '(autoload \"walk-file\" nil nil nil))
                 (run-hook-with-args 'walk-hook 1) (run-hooks 'walk-hook)
                 (list (functionp '(lambda ())) (functionp 'walk-auto))";
    eval(&mut vm, setup).unwrap();
    let before = crate::prim::name_lookups();
    let answer = eval(&mut vm, "(list (run-hook-with-args 'walk-hook 1) (run-hooks 'walk-hook)
                                      (functionp '(lambda ())) (functionp 'walk-auto) (functionp walk-hook))");
    assert_eq!(answer, Ok("(nil nil t t nil)".into()));
    assert_eq!(crate::prim::name_lookups(), before, "a symbol was found by name");
}
