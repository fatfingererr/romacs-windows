//! The step path's one test (`Vm::attention`) with two reasons at once.
use crate::Vm;

fn eval(vm: &mut Vm, source: &str) -> String {
    let value = vm.eval_source_raw(source).unwrap();
    vm.display(value).unwrap()
}

#[test]
fn a_region_collection_and_an_escape_in_one_step_both_run() {
    let mut vm = Vm::new();
    let escapes = "(cdr (assq 'escape (plist-get (romacs-turn-log-summary) :boundaries)))";
    let before = eval(&mut vm, escapes).parse::<u64>().unwrap();
    let collections = vm.gc_stats.collections;
    // One primitive step asks for a region collection and issues an escape,
    // so the generated call's one exit test finds both bits.
    eval(&mut vm, "(let ((s (make-string 3 ?x))) (romacs--test-attend-both) (dotimes (i 1000) (list i)) s)");
    let after = eval(&mut vm, escapes).parse::<u64>().unwrap();
    assert_eq!(after - before, 1, "the escape committed once");
    assert!(vm.gc_stats.collections > collections, "the region collection ran");
    assert_eq!(vm.attention, 0, "each reason cleared its own bit");
}

#[test]
fn a_crossing_counts_only_for_the_mutator_in_scope() {
    use crate::host::{self, Class, Span};
    let (first, second) = (Vm::new(), Vm::new());
    let late = |vm: &Vm| vm.mutator.boundaries.tally.crossings().late_escapes;
    let (a, b) = (late(&first), late(&second));
    // With no mutator in scope (startup, another thread), a crossing
    // changes and counts nothing: no later VM inherits it.
    host::crossing(Class::Escape);
    assert_eq!((late(&first), late(&second)), (a, b));
    // Interleaved on one thread: each crossing is the mutator's in scope,
    // and the outer scope comes back after the inner.
    let (outer, inner) = (first.mutator.boundaries.tally.clone(), second.mutator.boundaries.tally.clone());
    host::scoped(&outer, || {
        host::scoped(&inner, || host::crossing(Class::Escape));
        host::crossing(Class::Escape);
    });
    assert_eq!((late(&first), late(&second)), (a + 1, b + 1));
    // A crossing that found no armed span is late and leaves it Idle.
    assert_eq!(first.mutator.boundaries.tally.span(), Span::Idle);
    assert_eq!(first.attention & crate::ATTEND_ESCAPE, 0);
}

#[test]
fn an_issuance_proves_progress_by_its_marks_alone() {
    use crate::host::{self, Class, Span};
    let mut vm = Vm::new();
    let span = |vm: &Vm| (vm.mutator.boundaries.tally.span(), vm.attention & crate::ATTEND_ESCAPE != 0);
    // A nonblocking send that took nothing succeeds with nothing out.
    let _ = vm.issue_marked(Class::Escape, || Ok::<(), ()>(()));
    assert_eq!(span(&vm), (Span::Idle, false));
    // A writer that wrote a prefix and then failed has the prefix out.
    let _ = vm.issue_marked(Class::Escape, || {
        host::crossing(Class::Escape);
        Err::<(), ()>(())
    });
    assert_eq!(span(&vm), (Span::Out, true));
}

#[test]
fn a_qualified_site_on_a_mutator_trips_its_runtime_check() {
    use crate::host::{self, Class};
    use std::panic::{AssertUnwindSafe, catch_unwind};
    let mut vm = Vm::new();
    let tally = vm.mutator.boundaries.tally.clone();
    // Off any mutator, both checks hold.
    assert!(catch_unwind(host::assert_off_mutator).is_ok());
    assert!(catch_unwind(|| host::assert_wrapped(Class::Escape)).is_ok());
    // A `thread` site reached on a mutator, and a `via` escape outside an
    // issuance, each fail.
    assert!(catch_unwind(AssertUnwindSafe(|| host::scoped(&tally, host::assert_off_mutator))).is_err());
    assert!(catch_unwind(AssertUnwindSafe(|| host::scoped(&tally, || host::assert_wrapped(Class::Escape)))).is_err());
    assert!(catch_unwind(AssertUnwindSafe(|| host::scoped(&tally, || host::assert_wrapped(Class::Block)))).is_err());
    // Inside an issuance and a wait, the `via` check holds.
    let issued = vm.issue(Class::Escape, || Ok::<_, ()>(catch_unwind(|| host::assert_wrapped(Class::Escape)).is_ok()));
    assert_eq!(issued, Ok(true));
    assert!(vm.wait("test", || catch_unwind(|| host::assert_wrapped(Class::Block)).is_ok()));
}

#[test]
fn a_take_commits_a_pending_escape_before_it() {
    // S26: a take's boundary never erases an issued escape; the escape
    // commits in its own boundary first.
    use super::Kind;
    use crate::host::{self, Class, Span};
    let mut vm = Vm::new();
    let at = |kind: Kind| Kind::ALL.iter().position(|&k| k == kind).unwrap();
    let counts = |vm: &Vm| (vm.mutator.boundaries.counts[at(Kind::Escape)], vm.mutator.boundaries.counts[at(Kind::Take)]);
    let (escapes, takes) = counts(&vm);
    let late = vm.mutator.boundaries.late_takes;
    let _ = vm.issue_marked(Class::Escape, || {
        host::crossing(Class::Escape);
        Ok::<(), ()>(())
    });
    assert_eq!(vm.mutator.boundaries.tally.span(), Span::Out);
    vm.take_settled();
    assert_eq!(counts(&vm), (escapes + 1, takes + 1), "the escape's boundary, then the take's");
    assert_eq!(vm.mutator.boundaries.late_takes, late, "the take settled at its own point, not late");
    assert_eq!(vm.mutator.boundaries.start, Kind::Take);
    assert_eq!(vm.mutator.boundaries.tally.span(), Span::Idle);
    assert_eq!(vm.attention & crate::ATTEND_ESCAPE, 0);
}

#[test]
fn a_panic_caught_by_the_vm_puts_its_entries_back() {
    use crate::host;
    let mut vm = Vm::new();
    // An entry the evaluator begins has no guard: a panic out of it leaves
    // its count for `Vm::catching` to put back, as `eval_depth` is.
    let caught = vm.catching(|vm| {
        let _entry = host::begin(&vm.mutator.boundaries.tally);
        assert!(host::in_scope());
        panic!("caught");
    });
    assert!(caught.is_err());
    assert!(!host::in_scope(), "the caught entry is not in scope");
    // The next entry counts and ends as before.
    vm.eval_source("(+ 1 2)").unwrap();
    assert!(!host::in_scope());
}

#[test]
fn a_panic_caught_under_an_entry_leaves_the_vm_issuing() {
    use crate::host::{self, Class, Span};
    use std::panic::{AssertUnwindSafe, catch_unwind};
    let mut vm = Vm::new();
    let tally = vm.mutator.boundaries.tally.clone();
    // A panic inside a kept disposition inside an issuance inside an
    // entry, caught outside all three: each flag goes back.
    let caught = catch_unwind(AssertUnwindSafe(|| crate::boundary::in_scope_of(&mut vm, |vm| vm, |vm| {
        vm.issue(Class::Escape, || host::kept(Class::Cache, || -> Result<(), ()> { panic!("caught") }))
    })));
    assert!(caught.is_err());
    assert!(!crate::host::in_scope() && !tally.kept(), "the entry and kept flags went back");
    assert_eq!(tally.span(), Span::Idle, "the armed span went back");
    // The same VM's next issued write commits, and its crossing counts.
    let escapes = "(cdr (assq 'escape (plist-get (romacs-turn-log-summary) :boundaries)))";
    let before = eval(&mut vm, escapes).parse::<u64>().unwrap();
    eval(&mut vm, "(romacs--test-issue-then-call (lambda () nil) (lambda () nil))");
    assert_eq!(eval(&mut vm, escapes).parse::<u64>().unwrap() - before, 1, "the escape committed");
    // A crossing counts in the segment it falls in, under its armed span.
    let escape = Class::ALL.iter().position(|c| *c == Class::Escape).unwrap();
    let late = tally.crossings().late_escapes;
    let counted = crate::boundary::in_scope_of(&mut vm, |vm| vm, |vm| vm.issue_marked(Class::Escape, || {
        let before = tally.crossings().effects[escape];
        host::crossing(Class::Escape);
        Ok::<_, ()>(tally.crossings().effects[escape] - before)
    }));
    assert_eq!(counted, Ok(1), "its crossing counted");
    assert_eq!(tally.crossings().late_escapes, late, "under its armed span");
}

#[test]
fn native_reentry_commits_an_issued_escape_before_its_lisp() {
    // SPEC §3.2: an escape issued from Rust (a compile's report in a load)
    // commits before Lisp entered from Rust runs, not at that Lisp's first
    // primitive exit.
    use crate::host::Class;
    let mut vm = Vm::new();
    let escapes = "(cdr (assq 'escape (plist-get (romacs-turn-log-summary) :boundaries)))";
    let before = eval(&mut vm, escapes).parse::<u64>().unwrap();
    assert_eq!(vm.issue(Class::Escape, || Ok::<_, ()>(())), Ok(()));
    // The form's own read of the count already sees the escape committed.
    assert_eq!(eval(&mut vm, escapes).parse::<u64>().unwrap(), before + 1);
}

#[test]
fn a_take_an_unrelated_boundary_finds_is_late_once() {
    // S26's control: with an issued escape out, a wait's boundary that
    // finds a take pending counts it late, once, and the escape commits
    // first in its own boundary.
    use crate::host::{self, Class};
    let mut vm = Vm::new();
    let late = vm.mutator.boundaries.late_takes;
    let _ = vm.issue_marked(Class::Escape, || {
        host::crossing(Class::Escape);
        Ok::<(), ()>(())
    });
    vm.note_take();
    vm.wait("test", || ());
    assert_eq!(vm.mutator.boundaries.late_takes, late + 1);
    assert!(!vm.mutator.boundaries.take_pending);
}

#[test]
fn a_panic_out_of_a_wait_ends_its_pair_when_caught() {
    // Sol S35: a host closure that panics inside `Vm::wait` leaves its
    // return boundary to `Vm::catching`, which runs it before the entries
    // go back; the VM then waits and evaluates as before.
    use super::Kind;
    use crate::host;
    let mut vm = Vm::new();
    let at = |kind: Kind| Kind::ALL.iter().position(|&k| k == kind).unwrap();
    let returns = |vm: &Vm| vm.mutator.boundaries.counts[at(Kind::WaitReturn)];
    let before = returns(&vm);
    let caught = vm.catching(|vm| vm.wait("test", || panic!("caught")));
    assert!(caught.is_err());
    assert_eq!(returns(&vm), before + 1, "the caught wait's return boundary ran");
    assert_eq!(vm.mutator.boundaries.start, Kind::WaitReturn);
    assert!(!vm.mutator.boundaries.tally.waiting() && !host::in_scope());
    vm.wait("again", || ());
    assert_eq!(returns(&vm), before + 2);
    assert_eq!(eval(&mut vm, "(+ 1 2)"), "3");
}

#[test]
fn a_poll_outside_a_wait_is_an_unpaired_wait() {
    // S34: the shared poll marks its block crossing, so a caller that runs
    // it in `Vm::wait` pairs it and one that does not shows, at run time.
    use crate::host;
    let mut vm = Vm::new();
    let tally = vm.mutator.boundaries.tally.clone();
    let unpaired = || tally.crossings().unpaired_waits;
    let tick = Some(std::time::Duration::from_millis(1));
    let before = unpaired();
    vm.wait("test", || crate::subprocess::poll(&[], tick)).unwrap();
    assert_eq!(unpaired(), before, "paired by its wait");
    host::scoped(&tally, || crate::subprocess::poll(&[], tick)).unwrap();
    assert_eq!(unpaired(), before + 1, "on a mutator outside any wait: unpaired");
}

#[test]
fn a_collection_on_workers_counts_no_escape() {
    // Opus 5: the collection the escapes fixture runs does run on a worker
    // (`gc_mark::threads`), and its spawn counts no escape or acquisition.
    let mut vm = Vm::new();
    vm.set_gc_threads(2);
    assert_eq!(crate::gc_mark::threads(2), 2, "the mark runs on a worker as well");
    let counted = eval(&mut vm, "(progn (garbage-collect) (let ((e (plist-get (romacs-turn-log-summary) :effects))) (list (cdr (assq 'escape e)) (cdr (assq 'acquisition e)))))");
    assert_eq!(counted, "(0 0)");
}

#[test]
fn a_legacy_primitive_that_issues_drains_before_the_next_step() {
    // Sol S36: the legacy `process-lines` issues its child's spawn; its
    // escape commits as it returns, on success and on a failed child, so
    // the site leaf after it (`symbol-name`) finds none pending.
    let mut vm = Vm::new();
    assert_eq!(eval(&mut vm, r#"(progn (process-lines "/bin/true") (symbol-name 'ok))"#), r#""ok""#);
    assert_eq!(eval(&mut vm, r#"(progn (condition-case nil (process-lines "/bin/false") (error nil)) (symbol-name 'ok))"#), r#""ok""#);
    assert_eq!(vm.attention & crate::ATTEND_ESCAPE, 0);
}

#[test]
fn a_site_leaf_that_finds_an_escape_undrained_counts_it_late() {
    // Opus R5-1: as the legacy primitive's (threaded.rs `control_tests`).
    use crate::{Value, host::Class};
    let mut vm = Vm::new();
    let late = |vm: &Vm| vm.mutator.boundaries.tally.crossings().late_escapes;
    let run = |vm: &mut Vm| {
        let mut fault = None;
        // UNSAFE(`Vm::leaf_value` is the unsafe entry under test)
        // SAFETY: a leaf of no arguments reads none.
        let value = unsafe { vm.leaf_value(|_, _| Ok(Value::NIL), std::ptr::NonNull::dangling().as_ptr(), 0, &mut fault) };
        assert!(value == Value::NIL && fault.is_none());
    };
    let before = late(&vm);
    run(&mut vm);
    assert_eq!(late(&vm), before);
    assert_eq!(vm.issue(Class::Escape, || Ok::<_, ()>(())), Ok(()));
    run(&mut vm);
    assert_eq!(late(&vm), before + 1);
    vm.drain_escape();
    run(&mut vm);
    assert_eq!(late(&vm), before + 1);
}
