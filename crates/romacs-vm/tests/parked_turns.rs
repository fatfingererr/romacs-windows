//! Turns parked at a wait off the native stack (`park.rs`): resumed in any
//! order, a collection between each step, quit and error at a resume, and a
//! wait in a nested engine still made in place.
#[path = "support/gnu_lisp.rs"]
mod gnu_lisp;
#[path = "support/own_test.rs"]
mod own_test;

use romacs_core::{Step, TurnId, Wait, Woke};
use romacs_vm::Vm;
use std::time::Instant;

fn text(vm: &mut Vm, form: &str) -> String {
    vm.eval_source(form).and_then(romacs_vm::Local::display).unwrap()
}

fn bootstrap(moving: bool, verify: bool, stress: u32) -> Vm {
    let mut vm = gnu_lisp::gnu_lisp(&[]);
    vm.set_gc_threads(1);
    vm.set_gc_moving(moving);
    vm.set_gc_verify(verify);
    vm.set_gc_stress(stress);
    text(&mut vm, "(progn (defvar s1-special 'outer) (defvar t-unwound nil))");
    vm
}

/// The host's side of a parked turn's wait: these sleeps watch no
/// descriptor that becomes ready, so it waits out the deadline.
fn host_wait(step: &Step) -> Woke {
    let Step::Waiting(Wait::Poll { fds, deadline }) = step else { panic!("a turn waits on a poll: {step:?}") };
    let end = deadline.expect("a sleep has a deadline");
    std::thread::sleep(end.saturating_duration_since(Instant::now()));
    Woke::Polled(vec![0; fds.len()])
}

/// Resume ID until it ends, a collection before each resume.
fn finish(vm: &mut Vm, id: TurnId, mut step: Step) {
    while step != Step::Done {
        text(vm, "(garbage-collect)");
        step = vm.resume_turn(id, host_wait(&step)).unwrap();
    }
}

#[test]
fn turns_park_at_their_waits_and_resume_in_any_order() {
    for (moving, verify, stress) in [(false, false, 0), (true, true, 0), (true, true, 3), (true, true, 1)] {
        let mut vm = bootstrap(moving, verify, stress);
        let (a, b) = (TurnId(1), TurnId(2));
        let parked_a = vm.run_turn(a, r#"(setq t-a (let ((s1-special 'a) (cell (list 'kept)))
                                                    (sleep-for 0.02)
                                                    (garbage-collect)
                                                    (sleep-for 0.02)
                                                    (list s1-special cell)))"#).unwrap();
        assert!(matches!(parked_a, Step::Waiting(_)), "{parked_a:?}");
        assert_eq!(text(&mut vm, "(progn (garbage-collect) s1-special)"), "outer", "A's binding left with it");
        let parked_b = vm.run_turn(b, "(setq t-b (let ((s1-special 'b)) (sleep-for 0.01) s1-special))").unwrap();
        assert!(matches!(parked_b, Step::Waiting(_)), "{parked_b:?}");
        text(&mut vm, "(garbage-collect)");
        // A first: a lend's stack would have to finish B before A.
        let parked_a = vm.resume_turn(a, host_wait(&parked_a)).unwrap();
        finish(&mut vm, b, parked_b);
        finish(&mut vm, a, parked_a);
        assert_eq!(text(&mut vm, "(list t-a t-b s1-special)"), "((a (kept)) b outer)", "{moving} {verify} {stress}");
        let ended = vm.resume_turn(a, Woke::Polled(Vec::new())).unwrap_err();
        assert!(ended.to_string().contains("no turn waits"), "{ended}");
    }
}

#[test]
fn a_turn_woken_early_parks_again_from_its_continuation() {
    let mut vm = bootstrap(true, true, 0);
    let id = TurnId(5);
    let mut step = vm.run_turn(id, "(setq t-e (progn (sleep-for 2) 'slept))").unwrap();
    // Woken with nothing ready long before its deadline: the wait's next
    // round parks again from the continuation's own activation.
    for _ in 0..3 {
        text(&mut vm, "(garbage-collect)");
        let Step::Waiting(Wait::Poll { fds, .. }) = &step else { panic!("{step:?}") };
        step = vm.resume_turn(id, Woke::Polled(vec![0; fds.len()])).unwrap();
        assert!(matches!(step, Step::Waiting(_)), "{step:?}");
    }
    finish(&mut vm, id, step);
    assert_eq!(text(&mut vm, "t-e"), "slept");
}

#[test]
fn a_turn_parks_through_the_calls_commands_wait_under() {
    let mut vm = bootstrap(true, true, 3);
    text(&mut vm, "(progn (defvar t-hook nil) (add-hook 't-hook (lambda () (sleep-for 0.01))))");
    let id = TurnId(6);
    let step = vm.run_turn(id, r#"(setq t-w (with-timeout (5 'timed-out)
                                  (run-hooks 't-hook)
                                  (mapc (lambda (s) (apply #'sleep-for (list s))) '(0.01 0.01))
                                  (funcall (lambda () (accept-process-output nil 0.01)))
                                  'done))"#).unwrap();
    assert!(matches!(step, Step::Waiting(_)), "{step:?}");
    finish(&mut vm, id, step);
    assert_eq!(text(&mut vm, "t-w"), "done");
}

#[test]
fn a_quit_at_a_parked_wait_unwinds_the_turn() {
    let mut vm = bootstrap(true, true, 0);
    let id = TurnId(7);
    let parked = vm.run_turn(id, r#"(setq t-q (condition-case nil
                                               (unwind-protect (sleep-for 30) (setq t-unwound t))
                                             (quit 'quit)))"#).unwrap();
    assert!(matches!(parked, Step::Waiting(_)), "{parked:?}");
    assert_eq!(vm.resume_turn(id, Woke::Quit).unwrap(), Step::Done);
    assert_eq!(text(&mut vm, "(list t-q t-unwound quit-flag)"), "(quit t nil)");
}

#[test]
fn an_error_after_a_resume_ends_the_turn_with_it() {
    let mut vm = bootstrap(false, false, 0);
    let id = TurnId(3);
    let parked = vm.run_turn(id, r#"(let ((s1-special 'e)) (sleep-for 0.01) (error "After the wait"))"#).unwrap();
    let mut step = parked;
    let error = loop {
        match vm.resume_turn(id, host_wait(&step)) {
            Ok(next) => step = next,
            Err(error) => break error,
        }
    };
    assert!(error.to_string().contains("After the wait"), "{error}");
    assert!(vm.resume_turn(id, Woke::Claimed(romacs_core::BufferId(1))).is_err(), "no claims yet");
    assert_eq!(text(&mut vm, "s1-special"), "outer");
    assert!(matches!(vm.run_turn(id, "(sleep-for 0.01)").unwrap(), Step::Waiting(_)), "its id is free again");
}

/// A wait under a nested engine (here a macro's expansion) blocks in place.
#[test]
fn a_wait_in_a_nested_engine_is_made_in_place() {
    let mut vm = bootstrap(false, false, 0);
    text(&mut vm, "(defmacro t-slow-macro () (sleep-for 0.01) ''expanded)");
    let step = vm.run_turn(TurnId(4), "(setq t-n (list (macroexpand '(t-slow-macro)) 'waited))").unwrap();
    assert_eq!(step, Step::Done);
    assert_eq!(text(&mut vm, "t-n"), "((quote expanded) waited)");
}

/// `eval' runs its form as a call of the turn's engine, so a wait in
/// evaluated code parks the turn, its lexical environment and dynamic
/// bindings kept across.
#[test]
fn a_wait_under_eval_parks_the_turn() {
    let mut vm = bootstrap(true, false, 0);
    let id = TurnId(6);
    let step = vm.run_turn(id, "(setq t-v (let ((s1-special 'evaluated)) (eval '(progn (sleep-for 0.01) (list x s1-special)) '((x . 7)))))").unwrap();
    assert!(matches!(step, Step::Waiting(_)), "the wait under eval parked: {step:?}");
    assert_eq!(text(&mut vm, "s1-special"), "outer");
    finish(&mut vm, id, step);
    assert_eq!(text(&mut vm, "t-v"), "(7 evaluated)");
}

/// A turn parked under nested `eval's resumes with their levels as they
/// were: the depth a recursion reaches after the wait is the one it reaches
/// with no wait before it.
#[test]
fn a_resumed_eval_keeps_its_eval_levels() {
    let mut vm = bootstrap(true, false, 0);
    text(&mut vm, "(progn (defun t-deeper (n) (setq t-n n) (t-deeper (1+ n)))
                     (defun t-reach (wait) (when wait (sleep-for 0.01))
                       (let ((max-lisp-eval-depth 200)) (condition-case nil (t-deeper 0) (excessive-lisp-nesting t-n)))))");
    let unparked = text(&mut vm, "(eval '(eval '(t-reach nil) t) t)");
    let id = TurnId(7);
    let step = vm.run_turn(id, "(setq t-r (eval '(eval '(t-reach t) t) t))").unwrap();
    assert!(matches!(step, Step::Waiting(_)), "the wait under eval parked: {step:?}");
    finish(&mut vm, id, step);
    assert_eq!(text(&mut vm, "t-r"), unparked);
}

/// A command's wait parks the command loop's step with it: the step, the
/// command's turn and its hooks are continuations, so the turn resumes into
/// the command and closes after it, `post-command-hook` and all.
#[test]
fn a_command_wait_parks_the_command_loop_step() {
    let mut vm = bootstrap(true, false, 0);
    text(&mut vm, "(progn (defun t-wait () (interactive) (sleep-for 0.01) (setq t-ran 'ran))
                     (global-set-key [f12] 't-wait)
                     (add-hook 'post-command-hook (lambda () (setq t-post this-command)))
                     (setq t-ran nil t-post nil unread-command-events (list 'f12)))");
    let id = TurnId(5);
    let step = vm.run_turn(id, "(setq t-k (romacs--command-loop-step))").unwrap();
    assert!(matches!(step, Step::Waiting(_)), "the command's wait parked the step: {step:?}");
    assert_eq!(text(&mut vm, "(list t-ran t-post)"), "(nil nil)");
    finish(&mut vm, id, step);
    assert_eq!(text(&mut vm, "(list t-ran t-post t-k)"), "(ran t-wait [f12])");
}
