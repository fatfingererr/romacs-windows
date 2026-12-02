//! Primitives called from compiled call sites against pinned GNU, once the
//! sites have cached their primitive (each function runs warm first): a
//! signaling `gethash', `puthash', `remhash', `intern' or `float-time' shows its frame to
//! `backtrace-frames' from `handler-bind' and from the debugger;
//! `apply' of one; and redefining one under a warm site (`advice-add',
//! `fset', a `defalias' chain, `fmakunbound', `debug-on-entry') takes effect
//! at once. Both sessions print one line a case; the test compares them.
#[path = "support/installed.rs"]
mod installed;
use std::process::Command;

const PRELUDE: &str = r###";;; -*- lexical-binding: t -*-
(defvar pcs-h (make-hash-table))
(puthash 'a 1 pcs-h)
(defun pcs-framed (name) (and (memq name (mapcar #'cadr (backtrace-frames))) t))
(defun pcs-get (h) (gethash 'a h))
(defun pcs-put (h) (puthash 'b 2 h))
(defun pcs-rem (h) (remhash 'b h))
(defun pcs-intern (s) (intern s))
(defun pcs-float (time) (float-time time))
(defun pcs-warm () (dotimes (_ 3) (pcs-get pcs-h) (pcs-put pcs-h) (pcs-rem pcs-h) (pcs-intern "pcs-sym") (pcs-float 0)))
(pcs-warm)
(defmacro pcs-handled (name form)
  `(catch 'pcs (handler-bind ((error (lambda (e) (throw 'pcs (list (car e) (pcs-framed ,name)))))) ,form)))
(defmacro pcs-debugged (name form)
  `(catch 'pcs (let ((debug-on-error t) (debug-on-signal t) (debugger (lambda (&rest _) (throw 'pcs (list 'debugger (pcs-framed ,name)))))) ,form)))
"###;

/// One expression per line.
const CASES: &str = r###"
(pcs-get pcs-h)
(pcs-handled 'gethash (pcs-get 'not-a-table))
(pcs-handled 'puthash (pcs-put 'not-a-table))
(pcs-handled 'remhash (pcs-rem 'not-a-table))
(pcs-handled 'intern (pcs-intern 123))
(pcs-handled 'float-time (pcs-float t))
(pcs-debugged 'gethash (pcs-get 'not-a-table))
(pcs-debugged 'puthash (pcs-put 'not-a-table))
(pcs-debugged 'intern (pcs-intern 123))
(pcs-debugged 'float-time (pcs-float t))
(let ((h (make-hash-table))) (apply #'puthash '(k v)) 'unreached)
(let ((h (make-hash-table))) (apply #'puthash (list 'k 'v h)) (gethash 'k h))
(pcs-handled 'puthash (apply #'puthash '(k v not-a-table)))
(let ((f (lambda (g k h) (list 'advised (funcall g k h))))) (advice-add 'gethash :around f) (prog1 (pcs-get pcs-h) (advice-remove 'gethash f)))
(pcs-get pcs-h)
(let ((old (symbol-function 'puthash))) (fset 'puthash (lambda (k v h) (list 'fset k v))) (prog1 (pcs-put pcs-h) (fset 'puthash old)))
(pcs-put pcs-h)
(progn (defalias 'pcs-alias 'gethash) (defun pcs-via (h) (gethash 'a h) (pcs-alias 'a h)) (dotimes (_ 3) (pcs-via pcs-h)) (let ((f (lambda (g k h) (list 'advised (funcall g k h))))) (advice-add 'gethash :around f) (prog1 (pcs-via pcs-h) (advice-remove 'gethash f))))
(progn (defalias 'pcs-my-intern 'intern) (defun pcs-mine () (pcs-my-intern "pcs-sym")) (dotimes (_ 3) (pcs-mine)) (fmakunbound 'pcs-my-intern) (condition-case e (pcs-mine) (void-function (car e))))
(catch 'pcs (let ((debugger (lambda (&rest _) (throw 'pcs 'entered)))) (debug-on-entry 'gethash) (unwind-protect (pcs-get pcs-h) (cancel-debug-on-entry 'gethash))))
(pcs-get pcs-h)
(list (eq (pcs-intern "pcs-sym") 'pcs-sym) (let ((obarray (obarray-make))) (eq (pcs-intern "pcs-sym") 'pcs-sym)))
(let ((u (string-to-unibyte "\303\251")) (m (string 233))) (eq (pcs-intern u) (pcs-intern m)))
"###;

fn probe() -> String {
    let mut text = PRELUDE.to_owned();
    for case in CASES.lines().filter(|line| !line.is_empty()) {
        text.push_str(&format!("(prin1 (condition-case e {case} (error (list 'signal e))))\n(terpri)\n"));
    }
    text
}

fn run(binary: &str, dir: &std::path::Path) -> (Option<i32>, String, String) {
    std::fs::create_dir_all(dir).unwrap();
    std::fs::write(dir.join("probe.el"), probe()).unwrap();
    let output = Command::new(binary).args(["-Q", "--batch", "-l", "probe.el"]).current_dir(dir)
        .env("HOME", dir).env("XDG_CONFIG_HOME", dir.join("config")).env("XDG_CACHE_HOME", dir.join("cache"))
        .env("XDG_DATA_HOME", dir.join("data")).env("XDG_STATE_HOME", dir.join("state"))
        .output().unwrap();
    let text = |bytes: Vec<u8>| String::from_utf8_lossy(&bytes).into_owned();
    (output.status.code(), text(output.stdout), text(output.stderr))
}

#[test]
fn primitive_call_sites_match_pinned_gnu() {
    let gnu = std::env::var("ROMACS_GNU_ORACLE").expect("pinned GNU oracle");
    let root = std::env::temp_dir().join(format!("romacs-primitive-call-sites-{}", std::process::id()));
    let expected = run(&gnu, &root.join("gnu"));
    let actual = run(installed::romacs(), &root.join("romacs"));
    let _ = std::fs::remove_dir_all(&root);
    assert_eq!(expected.0, Some(0), "GNU: {}", expected.2);
    assert_eq!(actual.0, Some(0), "Romacs: {}", actual.2);
    let cases: Vec<&str> = CASES.lines().filter(|line| !line.is_empty()).collect();
    let failures: Vec<String> = cases.iter().zip(expected.1.lines().zip(actual.1.lines()))
        .filter(|(_, (gnu, romacs))| gnu != romacs)
        .map(|(case, (gnu, romacs))| format!("{case}\n  GNU    {gnu}\n  Romacs {romacs}")).collect();
    assert_eq!(expected.1.lines().count(), cases.len(), "GNU output: {}", expected.1);
    assert!(failures.is_empty() && actual.1.lines().count() == cases.len(), "{}\nRomacs output: {}", failures.join("\n"), actual.1);
}
