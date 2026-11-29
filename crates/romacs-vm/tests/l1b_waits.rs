//! L1b §10.2: full boundaries around blocking host work.
#[path = "support/l1b.rs"]
mod l1b;

use l1b::{check, enable};
use romacs_vm::Vm;

fn bare() -> Vm {
    let mut vm = Vm::new();
    enable(&mut vm);
    vm
}

#[test]
fn l1b_sleep_wait_closes_a_segment_on_each_side() {
    check(
        &mut bare(),
        r"
      (let ((before (l1b-segment)))
        (sleep-for 0.001)
        (let* ((summary (romacs-turn-log-summary)) (boundaries (plist-get summary :boundaries)))
          (list (- (l1b-segment) before) (l1b-start)
                (cdr (assq 'wait-entry boundaries)) (cdr (assq 'wait-return boundaries))
                (plist-get summary :unpaired-waits))))",
        "(2 wait-return 1 1 0)",
    );
}

#[test]
fn l1b_wait_pairs_entry_and_error_return() {
    let mut vm = bare();
    let before = vm
        .eval_source("(l1b-segment)")
        .unwrap()
        .as_integer()
        .unwrap();
    let failed = vm.wait("fixture", || {
        Err::<(), _>(std::io::Error::other("wait failed"))
    });
    assert_eq!(failed.unwrap_err().to_string(), "wait failed");
    check(
        &mut vm,
        &format!("(list (- (l1b-segment) {before}) (l1b-start))"),
        "(2 wait-return)",
    );
}

#[test]
fn l1b_user_database_and_zone_reads_are_waits() {
    // NSS can ask a remote directory and TZ can name a FIFO: each lookup
    // is a wait, so none is unpaired. The waits are there: the owner's and
    // group's names, a group's, and the zone's file are three at least.
    check(
        &mut bare(),
        r#"
      (let* ((entries (lambda () (cdr (assq 'wait-entry (plist-get (romacs-turn-log-summary) :boundaries)))))
             (before (plist-get (romacs-turn-log-summary) :unpaired-waits))
             (waits (funcall entries)))
        (file-attributes "/etc/passwd" 'string)
        (group-name 0)
        (format-time-string "%Z" nil "Europe/Athens")
        (list (- (plist-get (romacs-turn-log-summary) :unpaired-waits) before)
              (>= (- (funcall entries) waits) 3)))"#,
        "(0 t)",
    );
}
