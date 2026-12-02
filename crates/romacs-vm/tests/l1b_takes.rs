//! L1b §10.4: consumed input commits before its Lisp callbacks.
#[path = "support/gnu_lisp.rs"]
mod gnu_lisp;
#[path = "support/l1b.rs"]
mod l1b;

use l1b::{check, enable};
use romacs_vm::Vm;

fn session() -> Vm {
    let mut vm = gnu_lisp::gnu_lisp(&["lisp/vm/process.el"]);
    enable(&mut vm);
    vm
}

#[test]
fn l1b_filterless_read_settles_once_at_read_completion() {
    check(
        &mut session(),
        r#"
      (let* ((process-connection-type nil)
             (p (make-process :name "l1b-unfiltered" :command '("/bin/cat") :noquery t)))
        (unwind-protect
            (progn
              (process-send-string p "ping")
              (let* ((ready (romacs--proc-select p t 2 nil)) (before (l1b-segment)))
                (let ((got (romacs--proc-read p)))
                  (list (eq ready p) (car got) (cdr got) (- (l1b-segment) before)
                        (l1b-start) (plist-get (romacs-turn-log-summary) :late-takes)))))
          (delete-process p)))"#,
        "(t 4 \"ping\" 1 take 0)",
    );
}

fn isolate_delivery(driver: &str) {
    let mut vm = session();
    check(
        &mut vm,
        &format!(
            r"
      (progn
        (require 'isolate)
        (setq isolate-worker-program {:?})
        (let* ((worker (isolate-create))
               (future nil) (remaining 100) (seen nil) (wait-return nil) mark-takes)
          (unwind-protect
              (progn
                (isolate-await (isolate-spawn 'identity 'warm :isolate worker) 10)
                (advice-add 'romacs--isolate-dispatch :before
                  (lambda () (setq wait-return (list (l1b-segment) (l1b-start)))))
                (setq future (isolate-spawn 'identity 'payload :isolate worker))
                (advice-add 'romacs--isolate-mark-resolved :before
                  (lambda (f &rest _)
                    (when (eq f future)
                      (setq mark-takes
                            (or (cdr (assq 'take (plist-get (romacs-turn-log-summary) :boundaries))) 0)))))
                (isolate-on-done future
                  (lambda (f)
                    (let ((summary (romacs-turn-log-summary)))
                      (setq seen (list (isolate-await f) (cadr wait-return)
                                       (> (plist-get summary :segment) (car wait-return))
                                       (- (cdr (assq 'take (plist-get summary :boundaries))) mark-takes)
                                       (plist-get summary :late-takes))))))
                (while (and (null seen) (> remaining 0))
                  (setq remaining (1- remaining))
                  {driver})
                seen)
            (isolate-kill worker))))",
            env!("CARGO_BIN_EXE_romacs-vm-isolate")
        ),
        "(payload wait-return t 1 0)",
    );
}

#[test]
fn l1b_isolate_pump_settles_take_after_wait_and_before_callback() {
    isolate_delivery("(romacs--isolate-pump 0.05)");
}

#[test]
fn l1b_isolate_idle_settles_take_after_wait_and_before_callback() {
    isolate_delivery("(romacs--isolate-wait 0.05) (romacs--isolate-idle)");
}

#[test]
fn l1b_an_isolate_message_settles_before_a_hook_that_exits() {
    // The message is recorded (its take settled) before its hooks run, so a
    // hook that throws leaves nothing pending to settle late.
    let mut vm = session();
    check(
        &mut vm,
        &format!(
            r"
      (progn
        (require 'isolate)
        (setq isolate-worker-program {:?})
        (let* ((worker (isolate-create)) (seen nil) (remaining 100) takes)
          (unwind-protect
              (progn
                (isolate-await (isolate-spawn 'identity 'warm :isolate worker) 10)
                (add-hook 'isolate-message-functions
                  (lambda (_isolate message)
                    (setq seen (list message (l1b-start)
                                     (or (cdr (assq 'take (plist-get (romacs-turn-log-summary) :boundaries))) 0)))
                    (throw 'l1b-hook-exit nil)))
                (setq takes (or (cdr (assq 'take (plist-get (romacs-turn-log-summary) :boundaries))) 0))
                (isolate-spawn '(lambda () (isolate-send 'parent 'hello) 'sent) :isolate worker)
                (while (and (null seen) (> remaining 0))
                  (setq remaining (1- remaining))
                  (catch 'l1b-hook-exit (romacs--isolate-pump 0.05)))
                (list (car seen) (cadr seen) (> (nth 2 seen) takes)
                      (plist-get (romacs-turn-log-summary) :late-takes)))
            (setq isolate-message-functions nil)
            (isolate-kill worker))))",
            env!("CARGO_BIN_EXE_romacs-vm-isolate")
        ),
        "(hello take t 0)",
    );
}
