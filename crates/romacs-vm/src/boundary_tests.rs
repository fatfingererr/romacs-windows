//! The step path's attention, and panics out of entries and waits.
use crate::Vm;

fn eval(vm: &mut Vm, source: &str) -> String {
    let value = vm.eval_source_raw(source).unwrap();
    vm.display(value).unwrap()
}

#[test]
fn a_region_collection_asked_for_in_a_step_runs() {
    let mut vm = Vm::new();
    let collections = vm.gc_stats.collections;
    eval(&mut vm, "(let ((s (make-string 3 ?x))) (romacs--test-request-collection) (dotimes (i 1000) (list i)) s)");
    assert!(vm.gc_stats.collections > collections, "the region collection ran");
    assert_eq!(vm.attention, 0, "it cleared its bit");
}

#[test]
fn a_panic_caught_by_the_vm_puts_its_entries_back() {
    let mut vm = Vm::new();
    // An entry the evaluator begins has no guard: a panic out of it leaves
    // its count for `Vm::catching` to put back, as `eval_depth` is.
    let caught = vm.catching(|vm| {
        vm.mutator.boundaries.entries += 1;
        assert!(!vm.boundaries_at_rest());
        panic!("caught");
    });
    assert!(caught.is_err());
    assert!(vm.boundaries_at_rest(), "the caught entry is put back");
    // The next entry counts and ends as before.
    vm.eval_source("(+ 1 2)").unwrap();
    assert!(vm.boundaries_at_rest());
}

#[test]
fn a_panic_out_of_a_wait_ends_its_pair_when_caught() {
    // A host closure that panics inside `Vm::wait` leaves its
    // return boundary to `Vm::catching`, which runs it before the entries
    // go back; the VM then waits and evaluates as before.
    use super::Kind;
    let mut vm = Vm::new();
    let at = |kind: Kind| Kind::ALL.iter().position(|&k| k == kind).unwrap();
    let returns = |vm: &Vm| vm.mutator.boundaries.counts[at(Kind::WaitReturn)];
    let before = returns(&vm);
    let caught = vm.catching(|vm| vm.wait("test", || panic!("caught")));
    assert!(caught.is_err());
    assert_eq!(returns(&vm), before + 1, "the caught wait's return boundary ran");
    assert_eq!(vm.mutator.boundaries.start, Kind::WaitReturn);
    assert!(!vm.mutator.boundaries.waiting && vm.boundaries_at_rest());
    vm.wait("again", || ());
    assert_eq!(returns(&vm), before + 2);
    assert_eq!(eval(&mut vm, "(+ 1 2)"), "3");
}
