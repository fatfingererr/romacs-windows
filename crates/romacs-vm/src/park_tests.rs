//! A parked turn's waits as the host sees them (`park.rs`): a synchronous
//! child's, and the process's signals left with the state that runs.
use super::*;
use crate::quit::QuitSignal;
use romacs_core::{Step, TurnId, Wait, Woke};
use std::sync::Arc;

fn show(vm: &mut Vm, src: &str) -> String {
    match vm.eval_source_raw(src) {
        Ok(v) => vm.display(v).unwrap_or_else(|e| format!("DISPLAY-ERROR {e}")),
        Err(e) => format!("ERROR {e}"),
    }
}

/// The host's side of STEP's wait: its descriptors polled until its deadline.
fn host_wait(step: &Step) -> Woke {
    let Step::Waiting(Wait::Poll { fds, deadline }) = step else { panic!("a turn waits on a poll: {step:?}") };
    let left = deadline.map(|end| end.saturating_duration_since(std::time::Instant::now()));
    Woke::Polled(crate::subprocess::poll(fds, left).expect("the host's poll"))
}

#[test]
fn call_process_parks_its_turn_until_the_child_ends() {
    let mut vm = Vm::new();
    let id = TurnId(1);
    let mut step = vm.run_turn(id, r#"(setq t-c (romacs--call-process-run '("sh" "-c" "sleep 0.1; printf hi") nil "/" "/dev/null" t nil t (cons nil nil)))"#).unwrap();
    let mut parks = 0;
    while step != Step::Done {
        parks += 1;
        assert!(!vm.subprocesses.is_empty(), "a world save refuses while the child is waited for");
        show(&mut vm, "(garbage-collect)");
        step = vm.resume_turn(id, host_wait(&step)).unwrap();
    }
    assert!(parks >= 2, "the output and the child's end each woke the turn: {parks}");
    assert_eq!(show(&mut vm, "t-c"), "(0 . \"hi\")");
    assert!(vm.subprocesses.is_empty(), "the child was reaped and its wait taken");
}

#[test]
fn the_state_beside_a_parked_turn_takes_the_process_signals() {
    let mut vm = Vm::new();
    let id = TurnId(2);
    let step = vm.run_turn(id, "(accept-process-output nil 0.02)").unwrap();
    assert!(matches!(step, Step::Waiting(_)), "{step:?}");
    assert!(vm.mutator.process_signals, "the main state takes SIGINT, the call deadline and debug events");
    let mut step = step;
    while step != Step::Done { step = vm.resume_turn(id, host_wait(&step)).unwrap(); }
    assert!(vm.mutator.process_signals);
}

/// A turn runs in the busy state it parked in, whatever the host's own
/// was between, which it gets back as each run settles.
#[test]
fn a_parked_turn_resumes_in_its_own_busy_state() {
    use crate::quit::BusyState;
    let mut vm = Vm::new();
    vm.share_quit_signal(Arc::new(QuitSignal::new()));
    vm.enter_busy();
    let id = TurnId(4);
    let step = vm.run_turn(id, "(condition-case nil (accept-process-output nil 5) (quit nil))").unwrap();
    let Step::Waiting(Wait::Poll { fds, .. }) = step else { panic!("{step:?}") };
    assert_eq!(vm.owner_turns.waiting[&id].busy, Some(BusyState::Command));
    vm.leave_busy();
    // Woken early, it parks again from its continuation, which ran busy.
    let step = vm.resume_turn(id, Woke::Polled(vec![0; fds.len()])).unwrap();
    assert!(matches!(step, Step::Waiting(_)), "{step:?}");
    assert_eq!(vm.owner_turns.waiting[&id].busy, Some(BusyState::Command), "the turn ran in its own state");
    assert_eq!(vm.mutator.quit.busy_state(), BusyState::Idle, "the host's state is back");
    assert_eq!(vm.resume_turn(id, Woke::Quit).unwrap(), Step::Done);
    assert_eq!(vm.mutator.quit.busy_state(), BusyState::Idle);
}

#[test]
fn a_parked_turn_leaves_one_holder_of_the_quit_signal() {
    let mut vm = Vm::new();
    let signal = Arc::new(QuitSignal::new());
    vm.share_quit_signal(signal.clone());
    vm.enter_busy();
    let held = Arc::strong_count(&signal);
    let id = TurnId(3);
    let step = vm.run_turn(id, "(setq t-q (condition-case nil (accept-process-output nil 5) (quit 'quit)))").unwrap();
    assert!(matches!(step, Step::Waiting(_)), "{step:?}");
    assert_eq!(Arc::strong_count(&signal), held, "a parked turn holds no second reference, which `Vm::block` reads as a host sharing it");
    assert!(Arc::ptr_eq(&vm.mutator.quit, &signal), "the running state holds the host's signal");
    // A C-g while the turn waits reaches it at its resume, on the same signal.
    assert!(signal.interrupt());
    let started = std::time::Instant::now();
    let mut step = step;
    while step != Step::Done {
        let Step::Waiting(Wait::Poll { fds, .. }) = &step else { panic!("{step:?}") };
        step = vm.resume_turn(id, Woke::Polled(vec![0; fds.len()])).unwrap();
        assert!(started.elapsed() < std::time::Duration::from_secs(2), "the press never reached the resumed turn");
    }
    assert_eq!(show(&mut vm, "t-q"), "quit");
    assert_eq!(Arc::strong_count(&signal), held);
}
