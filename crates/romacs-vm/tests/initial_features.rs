//! `fns.c:6827`: `features` starts as `(emacs)`, so a fresh VM already has
//! the editor's own feature, as `(use-package emacs ...)` requires.
use romacs_vm::Vm;

#[test]
fn a_fresh_vm_provides_emacs() {
    let mut vm = Vm::new();
    let source = "(list features (featurep 'emacs) (require 'emacs nil t))";
    assert_eq!(vm.eval_source(source).and_then(romacs_vm::Local::display).as_deref(), Ok("((emacs) t emacs)"));
}
