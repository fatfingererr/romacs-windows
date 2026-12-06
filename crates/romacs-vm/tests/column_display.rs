//! `current-column` and `move-to-column` against pinned GNU (indent.c
//! `scan_for_column`) over text the display changes: `invisible` text
//! properties and overlays under each `buffer-invisibility-spec` shape,
//! ellipsis text, hidden newlines, `display` strings and `(space ...)`
//! specs from text and overlays, tabs after them, FORCE, narrowing and
//! unibyte buffers. One divergence is deliberate: where a `display`
//! stretch runs past a narrowing, GNU's `move-to-column` leaves point past
//! `point-max`; Romacs stops at it, so that case compares columns only.
use romacs_vm::Vm;

/// One expression per line.
const CASES: &str = r#"
(with-temp-buffer (insert "abcdef") (current-column))
(with-temp-buffer (insert "ab" (propertize "XYZ" 'invisible t) "cd") (current-column))
(with-temp-buffer (setq buffer-invisibility-spec t) (insert "ab" (propertize "XYZ" 'invisible 'foo) "cd") (current-column))
(with-temp-buffer (insert "ab" (propertize "XYZ" 'invisible 'foo) "cd") (current-column))
(with-temp-buffer (setq buffer-invisibility-spec nil) (insert "ab" (propertize "XYZ" 'invisible t) "cd") (current-column))
(with-temp-buffer (setq buffer-invisibility-spec '((foo . t))) (insert "ab" (propertize "XYZ" 'invisible 'foo) "cd") (current-column))
(with-temp-buffer (setq buffer-invisibility-spec '((foo))) (insert "ab" (propertize "XYZ" 'invisible 'foo) "cd") (current-column))
(with-temp-buffer (setq buffer-invisibility-spec '(bar foo)) (insert "ab" (propertize "XYZ" 'invisible '(baz foo)) "cd") (current-column))
(with-temp-buffer (insert "abXYZcd") (overlay-put (make-overlay 3 6) 'invisible t) (current-column))
(with-temp-buffer (insert "abXYZcd") (let ((o (make-overlay 3 6))) (overlay-put o 'invisible t) (overlay-put o 'window (selected-window))) (current-column))
(with-temp-buffer (put 'column-display-category 'invisible t) (insert "ab" (propertize "XYZ" 'category 'column-display-category) "cd") (current-column))
(with-temp-buffer (insert "ab" (propertize "XYZ" 'invisible t) "cd") (goto-char 4) (current-column))
(with-temp-buffer (setq buffer-invisibility-spec '((foo . t))) (insert "ab" (propertize "XYZ" 'invisible 'foo) "cd") (goto-char 4) (current-column))
(with-temp-buffer (insert "ab" (propertize "XYZWV" 'invisible t) "\tc") (current-column))
(with-temp-buffer (insert "abcdefghij\tx") (overlay-put (make-overlay 2 8) 'invisible t) (list (current-column) (progn (goto-char 1) (list (move-to-column 5) (point)))))
(with-temp-buffer (insert "ab" (propertize "XYZ" 'display "Q") "cd") (current-column))
(with-temp-buffer (insert "ab" (propertize "XYZ" 'display "QQQQQ") "cd") (list (current-column) (progn (goto-char 4) (current-column))))
(with-temp-buffer (insert "abXYZcd") (overlay-put (make-overlay 3 6) 'display "Q") (list (current-column) (progn (goto-char 4) (current-column))))
(with-temp-buffer (insert "ab" (propertize "XYZ" 'display "日本") "cd") (current-column))
(with-temp-buffer (insert "ab" (propertize "XYZ" 'display "a\t") "cd") (current-column))
(with-temp-buffer (insert "ab" (propertize "XYZ" 'display "") "cd") (current-column))
(with-temp-buffer (insert "ab" (propertize "XYZ" 'display '(raise 0.5)) "cd") (current-column))
(with-temp-buffer (insert "ab" (propertize "XYZ" 'display "Q" 'invisible t) "cd") (current-column))
(with-temp-buffer (let ((s "QQ")) (insert "ab" (propertize "X" 'display s) (propertize "Y" 'display s) "cd")) (current-column))
(with-temp-buffer (insert "ab" (propertize "X" 'display (copy-sequence "QQ")) (propertize "Y" 'display (copy-sequence "QQ")) "cd") (current-column))
(with-temp-buffer (insert "ab" (propertize "XYZ" 'display "QQQQ") "cd") (overlay-put (make-overlay 4 5) 'face 'bold) (current-column))
(with-temp-buffer (insert "abcd") (overlay-put (make-overlay 3 3) 'display "QQQ") (overlay-put (make-overlay 2 3) 'before-string "QQQ") (current-column))
(with-temp-buffer (insert "ab" (propertize "XYZ" 'display '(space :width 7)) "cd") (current-column))
(with-temp-buffer (insert "ab" (propertize "XYZ" 'display '(space :width 3.0)) "cd") (current-column))
(with-temp-buffer (insert "ab" (propertize "XYZ" 'display '(space :align-to 10)) "cd") (current-column))
(with-temp-buffer (insert "ab" (propertize "XYZ" 'display '(space :align-to 9.6)) "cd") (current-column))
(with-temp-buffer (insert "abcdef" (propertize "XYZ" 'display '(space :align-to 2)) "cd") (current-column))
(with-temp-buffer (insert "ab" (propertize "XYZ" 'display '(space :width (20))) "cd") (current-column))
(with-temp-buffer (insert "ab" (propertize "日" 'display '(space :relative-width 2)) "cd") (current-column))
(with-temp-buffer (insert "ab" (propertize "日" 'display '(space :relative-width 1.6)) "cd") (current-column))
(with-temp-buffer (insert "ab" (propertize "日" 'display '(space :width 3 :relative-width 1)) "cd") (current-column))
(with-temp-buffer (insert "ab" (propertize "XYZ" 'invisible t) "cdef") (goto-char 1) (list (move-to-column 2) (point) (progn (goto-char 1) (list (move-to-column 3) (point)))))
(with-temp-buffer (setq buffer-invisibility-spec '((foo . t))) (insert "ab" (propertize "XYZ" 'invisible 'foo) "cdef") (goto-char 1) (list (move-to-column 3) (point)))
(with-temp-buffer (insert "ab" (propertize "XYZ" 'display "QQQQQ") "cdef") (goto-char 1) (list (move-to-column 3) (point) (progn (goto-char 1) (list (move-to-column 7) (point)))))
(with-temp-buffer (insert "ab" (propertize "X\nY" 'invisible t) "cdef\nzz") (goto-char 1) (list (move-to-column 4) (point)))
(with-temp-buffer (insert "ab" (propertize "X\nY" 'display "Q") "cdef\nzz") (goto-char 1) (list (move-to-column 4) (point)))
(with-temp-buffer (insert "ab" (propertize "XYZ" 'invisible t) "\nzz") (goto-char 1) (list (move-to-column 9) (point)))
(with-temp-buffer (setq buffer-invisibility-spec '(t (outline . t))) (insert "abXYZ\ncd") (overlay-put (make-overlay 3 6) 'invisible 'outline) (goto-char 1) (list (move-to-column 10) (point)))
(with-temp-buffer (insert "ab" (propertize "XYZ" 'invisible t) "\nzz") (goto-char 1) (list (move-to-column 6 t) (point) (buffer-substring-no-properties 1 (point-max))))
(with-temp-buffer (setq indent-tabs-mode nil) (insert "a" (propertize "XYZ" 'invisible t) "\tb") (goto-char 1) (list (move-to-column 4 t) (point) (buffer-substring-no-properties 1 (point-max))))
(with-temp-buffer (insert "a" (propertize "\t" 'display "QQQQQQ") "b") (goto-char 1) (list (move-to-column 3 t) (point) (buffer-substring-no-properties 1 (point-max))))
(with-temp-buffer (insert "abc" (propertize "XYZ" 'invisible t) "def") (narrow-to-region 3 9) (list (current-column) (progn (goto-char 3) (list (move-to-column 2) (point)))))
(with-temp-buffer (insert "ab" (propertize "XYZ" 'display "QQQQ") "cd") (narrow-to-region 1 5) (list (progn (goto-char 1) (move-to-column 9)) (point-max) (progn (goto-char (point-max)) (current-column))))
(with-temp-buffer (set-buffer-multibyte nil) (insert "ab" (propertize "XYZ" 'invisible t) "c\377") (list (current-column) (progn (goto-char 1) (list (move-to-column 3) (point)))))
(with-temp-buffer (set-buffer-multibyte nil) (insert "ab" (propertize "XYZ" 'display "Q") "cd") (current-column))
(with-temp-buffer (set-buffer-multibyte nil) (insert "abXYZcd") (overlay-put (make-overlay 3 6) 'invisible t) (current-column))
"#;

#[test]
fn columns_over_displayed_text_match_pinned_gnu() {
    let binary = std::env::var("ROMACS_GNU_ORACLE").expect("pinned GNU oracle");
    let mut failures = Vec::new();
    for expression in CASES.lines().filter(|line| !line.is_empty()) {
        // As character codes, as tests/json.rs compares.
        let source = format!("(append (prin1-to-string (condition-case e {expression} (error (list 'signal e)))) nil)");
        let output = std::process::Command::new(&binary).args(["-Q", "--batch", "--eval", &format!("(prin1 {source})")]).output().unwrap();
        assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
        let expected = String::from_utf8(output.stdout).unwrap();
        let mut vm = Vm::new();
        vm.install_lisp_prelude().unwrap();
        let actual = vm.eval_source(&source).and_then(romacs_vm::Local::display);
        if actual.as_deref() != Ok(expected.as_str()) {
            let text = |codes: &str| codes.trim_matches(|c| c == '(' || c == ')').split_whitespace()
                .filter_map(|n| n.parse::<u32>().ok().and_then(char::from_u32)).collect::<String>();
            failures.push(format!("{expression}\n  GNU    {}\n  Romacs {:?}", text(&expected), actual.as_deref().map(text)));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
