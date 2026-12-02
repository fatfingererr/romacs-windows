//! Observe the current segment without advancing P0a's test boundary.
use romacs_vm::Vm;

pub fn check(vm: &mut Vm, form: &str, expected: &str) {
    let result = vm.eval_source(form).and_then(romacs_vm::Local::display);
    assert_eq!(result.as_deref(), Ok(expected), "{form}");
}

pub fn enable(vm: &mut Vm) {
    check(vm, "(romacs--l1 t t)", "t");
    check(
        vm,
        "(defalias 'l1b-segment (lambda () (plist-get (romacs-turn-log-summary) :segment)))",
        "l1b-segment",
    );
    check(
        vm,
        "(defalias 'l1b-start (lambda () (plist-get (plist-get (romacs-turn-log-summary) :start) :kind)))",
        "l1b-start",
    );
}
