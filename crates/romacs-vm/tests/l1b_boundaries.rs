//! L1b §10.1: the turn pair, command depth and dispatch at waits.
#[path = "support/gnu_lisp.rs"]
mod gnu_lisp;
#[path = "support/l1b.rs"]
mod l1b;

use l1b::{check, enable};
use romacs_vm::Vm;

fn bare() -> Vm {
    let mut vm = Vm::new();
    enable(&mut vm);
    vm
}

fn session() -> Vm {
    let mut vm = gnu_lisp::gnu_lisp(&["lisp/vm/hooks.el", "lisp/vm/keyboard.el"]);
    enable(&mut vm);
    vm
}

#[test]
fn l1b_explicit_collection_advances_but_idle_collection_does_not() {
    check(
        &mut bare(),
        r"
      (let* ((before (l1b-segment))
             (_ (garbage-collect))
             (explicit (l1b-segment))
             (kind (l1b-start)))
        (list (- explicit before) kind (romacs--collect-idle) (- (l1b-segment) explicit)))",
        "(1 collect t 0)",
    );
}

#[test]
fn l1b_summary_reads_p0as_segment_without_advancing_it() {
    check(
        &mut bare(),
        r"
        (let ((s (romacs--segment-boundary)))
          (list (= s (l1b-segment)) (= s (l1b-segment))))",
        "(t t)",
    );
}
