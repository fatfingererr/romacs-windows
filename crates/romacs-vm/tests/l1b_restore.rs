//! Opus 1: a VM restored from a world commits what its mutator issues. Its
//! tally's scope is this process's to make: in the `gnu` target, where each
//! test process restores GNU's boot from a world built by another process
//! (`support/gnu_lisp.rs`, under nextest), a file write commits its open's
//! and its write's escape boundaries and a process send its one, as a boot
//! from source does, and none comes late.
#[path = "support/gnu_lisp.rs"]
mod gnu_lisp;

#[test]
fn l1b_a_restored_world_commits_its_escapes() {
    let mut vm = gnu_lisp::gnu_lisp(&["lisp/vm/process.el"]);
    // Only a restored VM tests the restore: a process that boots from source
    // (not one test a process, `support/gnu_lisp.rs`) proves nothing here.
    assert!(!romacs_vm::world::arena::serves_heap() || romacs_vm::world::arena::mapped_image().is_some(), "restored from a world");
    let file = std::env::temp_dir().join(format!("l1b-restore-{}.txt", std::process::id()));
    let form = format!(r#"(let* ((escapes (lambda () (cdr (assq 'escape (plist-get (romacs-turn-log-summary) :boundaries)))))
             (late (lambda () (plist-get (romacs-turn-log-summary) :late-escapes)))
             (late0 (funcall late)) (e0 (funcall escapes)) e1 e2 e3 proc)
        (write-region "x" nil {file:?} nil 'silent)
        (setq e1 (funcall escapes))
        (setq proc (make-process :name "l1b-restore" :command '("/bin/cat") :connection-type 'pipe :noquery t))
        (setq e2 (funcall escapes))
        (process-send-string proc "hi\n")
        (setq e3 (funcall escapes))
        (delete-process proc)
        (list (- e1 e0) (- e3 e2) (- (funcall late) late0)))"#);
    let value = vm.eval_source(&form).and_then(romacs_vm::Local::display);
    let _ = std::fs::remove_file(&file);
    assert_eq!(value.as_deref(), Ok("(2 1 0)"));
}
