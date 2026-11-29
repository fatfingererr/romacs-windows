//! L1b §10.3: commit an issued prefix before returning to Lisp.
#[path = "support/l1b.rs"]
mod l1b;

#[path = "support/l1b_path.rs"]
mod l1b_path;

use l1b::{check, enable};
use l1b_path::PathFixture;
use romacs_vm::Vm;

fn bare() -> Vm {
    let mut vm = Vm::new();
    enable(&mut vm);
    vm
}

#[test]
fn l1b_write_region_drains_before_unlock_file_and_next_lisp() {
    let p = PathFixture::new("write");
    let mut vm = bare();
    check(
        &mut vm,
        &format!(
            r#"
      (let (before unlock)
        (fset 'lock-file (lambda (_) (setq before (l1b-segment))))
        (fset 'unlock-file (lambda (_) (setq unlock (list (l1b-segment) (l1b-start)))))
        (write-region "payload" nil {} nil 'quiet)
        (list (- (car unlock) before) (car (cdr unlock)) (= (car unlock) (l1b-segment))
              (plist-get (romacs-turn-log-summary) :late-escapes)))"#,
            p.lisp()
        ),
        "(1 escape t 0)",
    );
    assert_eq!(std::fs::read(p.path()).unwrap(), b"payload");
}

#[test]
fn l1b_failed_escape_without_progress_does_not_commit() {
    let absent = PathFixture::new("absent");
    let mut vm = bare();
    check(
        &mut vm,
        &format!(
            r#"
      (let (before unlock)
        (fset 'lock-file (lambda (_) (setq before (l1b-segment))))
        (fset 'unlock-file (lambda (_) (setq unlock (l1b-segment))))
        (let ((error (condition-case e (write-region "payload" nil (concat {} "/file"))
                       (file-error (car e)))))
          (list error (- (l1b-segment) before) (equal unlock before)
                (plist-get (romacs-turn-log-summary) :late-escapes))))"#,
            absent.lisp()
        ),
        "(file-missing 0 t 0)",
    );
    assert!(!absent.path().exists());
}

#[test]
fn l1b_collection_does_not_count_worker_spawns_as_escapes() {
    let mut vm = bare();
    vm.set_gc_threads(2);
    let before_collections = vm.heap_stats().collections;
    check(
        &mut vm,
        r"
      (let ((before (l1b-segment)))
        (garbage-collect)
        (let ((after (romacs-turn-log-summary)))
          (list (- (plist-get after :segment) before)
                (or (cdr (assq 'escape (plist-get after :effects))) 0)
                (or (cdr (assq 'acquisition (plist-get after :effects))) 0)
                (plist-get after :late-escapes))))",
        "(1 0 0 0)",
    );
    assert!(vm.heap_stats().collections > before_collections);
}

#[test]
fn l1b_issue_retains_progress_after_error() {
    // An escape that issued part of its work and then failed commits before
    // the error's handler runs, in the failing step itself and in the step
    // that resumes after a call; an issued escape commits before the callee
    // of the call that follows it (`Step::Call`) runs.
    let mut vm = bare();
    check(
        &mut vm,
        r"
      (progn
        (defvar l1b-before nil)
        (let ((seen nil))
          (dolist (first (list nil (lambda () (push (list 'callee (- (l1b-segment) l1b-before) (l1b-start)) seen))))
            (setq l1b-before (l1b-segment))
            (condition-case nil
                (romacs--test-issue-then-fail first)
              (error (push (list (- (l1b-segment) l1b-before) (l1b-start)
                                 (plist-get (romacs-turn-log-summary) :late-escapes))
                           seen))))
          (nreverse seen)))",
        "((1 escape 0) (callee 1 escape) (2 escape 0))",
    );
}

#[test]
fn l1b_a_resumed_call_runs_after_its_issued_escape_commits() {
    // A continuation that issues an escape and returns `Step::Call`: the
    // escape commits before the second callee runs.
    let mut vm = bare();
    check(
        &mut vm,
        r"
      (let (before at-second)
        (romacs--test-issue-then-call
         (lambda () (setq before (l1b-segment)))
         (lambda () (setq at-second (list (- (l1b-segment) before) (l1b-start)))))
        (list at-second (plist-get (romacs-turn-log-summary) :late-escapes)))",
        "((1 escape) 0)",
    );
}

#[test]
fn l1b_clear_string_is_an_issued_escape() {
    check(
        &mut bare(),
        r"
      (let ((secret (make-string 8 ?s)))
        ;; A wait's boundaries make SECRET old.
        (sleep-for 0.001)
        (let* ((before (romacs-turn-log-summary))
               (escapes (cdr (assq 'escape (plist-get before :boundaries)))))
          (aset secret 0 ?x)
          (clear-string secret)
          (let ((after (romacs-turn-log-summary)))
            (list (- (cdr (assq 'escape (plist-get after :boundaries))) escapes)
                  (plist-get (plist-get after :start) :kind)
                  (- (plist-get after :late-escapes) (plist-get before :late-escapes))
                  (append secret nil)))))",
        "(1 escape 0 (0 0 0 0 0 0 0 0))",
    );
}
