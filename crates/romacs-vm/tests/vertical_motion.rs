//! `vertical-motion' (indent.c Fvertical_motion) against pinned GNU in
//! batch, on its initial 80-column frame: continued lines, short, empty
//! and non-ASCII lines, truncation (in a narrowing, and where invisible
//! text hides a newline), counts that run past either end or over more
//! rows than a motion goes between its polls, the argument
//! checks, and `line-pixel-height`. Batch moves by lines only, as GNU's
//! vmotion does, over paint's layout in the frame's cells; where that
//! shows a display string's newline, as GNU's vmotion does not, its rows
//! count (ledger/divergences VM2-VMOTION1).
use romacs_vm::Vm;
#[path = "support/cells.rs"]
mod cells;

/// One expression per line, each in a fresh buffer.
const CASES: &str = r###"
(progn (insert "short\n" (make-string 25 ?x) "\nab\n\nlast") (goto-char 3) (list (vertical-motion 1) (point) (vertical-motion 1) (point) (vertical-motion '(2 . 1)) (point) (vertical-motion -2) (point) (vertical-motion '(1.6 . 3)) (point) (vertical-motion 10) (point) (vertical-motion -20) (point)))
(progn (insert "a\n" (make-string 200 ?y) "\nλόγος é ü\n" (make-string 79 ?z) "\n" (make-string 80 ?w) "\nend") (goto-char 1) (let (out) (dotimes (_ 9) (push (list (vertical-motion 1) (point)) out)) (dotimes (_ 9) (push (list (vertical-motion -1) (point)) out)) (nreverse out)))
(progn (insert (make-string 200 ?y) "\nb") (goto-char 120) (list (vertical-motion 0) (point) (progn (goto-char 120) (vertical-motion 1)) (point) (progn (goto-char 120) (vertical-motion -1)) (point) (progn (goto-char 170) (vertical-motion -2)) (point)))
(progn (insert (make-string 200 ?y) "\nb\n" (make-string 100 ?q)) (setq truncate-lines t) (goto-char 150) (list (vertical-motion 1) (point) (vertical-motion 1) (point) (vertical-motion -2) (point)))
(progn (insert "x") (list (condition-case e (vertical-motion 'a) (error e)) (condition-case e (vertical-motion '(a . 1)) (error e)) (condition-case e (vertical-motion 1 'w) (error e)) (condition-case e (vertical-motion 1 nil 'c) (error e)) (vertical-motion 0) (vertical-motion 1) (vertical-motion -1)))
(progn (insert "ab\n" (make-string 200 ?y)) (list (line-pixel-height) (progn (goto-char 150) (line-pixel-height)) (progn (goto-char (point-max)) (line-pixel-height))))
(progn (insert "aa\n" (make-string 300 ?x) "\nbb\ncc") (setq truncate-lines t) (narrow-to-region 5 (point-max)) (goto-char 100) (list (vertical-motion -1) (point) (vertical-motion 2) (point) (vertical-motion 5) (point) (vertical-motion -9) (point)))
(progn (insert "a\nb\nc\nd\n") (setq truncate-lines t) (put-text-property 2 3 'invisible t) (goto-char 1) (list (vertical-motion 1) (point) (vertical-motion 1) (point) (vertical-motion -1) (point) (vertical-motion -1) (point)))
(progn (insert "\n\n\n") (goto-char (point-max)) (list (vertical-motion -1) (point) (vertical-motion -5) (point) (vertical-motion 5) (point)))
(progn (dotimes (i 1500) (insert (make-string (% (* i 37) 250) ?a) "\n")) (goto-char 1) (list (vertical-motion 2600) (point) (vertical-motion -2000) (point) (vertical-motion 9000) (point) (vertical-motion -9000) (point)))
"###;

/// A VM as GNU's batch shows text: the initial 80-column terminal frame,
/// laid out in its cells unless BARE.
fn batch_vm(bare: bool) -> Vm {
    let mut vm = Vm::new();
    vm.eval_source("(setq noninteractive t)").unwrap();
    vm.set_frame_geometry(80, 25, 1, 1).unwrap();
    if !bare { cells::attach(&mut vm); }
    vm.install_lisp_prelude().unwrap();
    vm
}

/// Each of CASES, in a new buffer the selected window shows, as VM
/// answers it, where pinned GNU answers otherwise.
fn differ_from_gnu(vm: &mut Vm, cases: &[String]) -> Vec<String> {
    let binary = std::env::var("ROMACS_GNU_ORACLE").expect("pinned GNU oracle");
    let mut failures = Vec::new();
    for case in cases {
        let source = format!("(progn (when (get-buffer \"vm\") (kill-buffer \"vm\")) (set-buffer (get-buffer-create \"vm\")) (set-window-buffer nil (current-buffer)) {case})");
        let output = std::process::Command::new(&binary).args(["-Q", "--batch", "--eval", &format!("(prin1 {source})")]).output().unwrap();
        assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
        let expected = String::from_utf8(output.stdout).unwrap();
        let actual = vm.eval_source(&source).and_then(|v| v.display());
        if actual.as_deref() != Ok(expected.as_str()) {
            failures.push(format!("{case}\n  GNU    {expected}\n  Romacs {actual:?}"));
        }
    }
    failures
}

#[test]
fn vertical_motion_matches_pinned_gnu_in_batch() {
    let mut vm = batch_vm(false);
    let cases: Vec<String> = CASES.lines().filter(|line| !line.is_empty()).map(str::to_owned).collect();
    let failures = differ_from_gnu(&mut vm, &cases);
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// Motion from points along SETUP's text by counts small and large, each
/// answer (POINT COUNT MOVED REACHED).
fn motions(setup: &str) -> String {
    let points = "(list (point-min) (+ (point-min) 7) (/ (+ (point-min) (point-max)) 2) (- (point-max) 3) (point-max))";
    format!("(progn {setup} (set-window-start nil (point-min)) (let (out) (dolist (at {points}) (dolist (n '(0 1 3 -1 -4 200 -200 1000 -1000)) \
      (goto-char at) (push (list at n (vertical-motion n) (point)) out))) (nreverse out)))")
}

/// Lines longer than a row question first reads of them, continued and
/// truncated, with TABs and wide characters, and in a narrowing, as
/// pinned GNU's batch moves over them.
#[test]
fn vertical_motion_over_long_lines_matches_pinned_gnu() {
    let setups = [
        "(insert \"a\\n\" (make-string 40000 ?y) \"\\nb\\n\")",
        "(setq truncate-lines t) (insert (make-string 40000 ?t) \"\\nmid\\n\" (make-string 30000 ?u)) (put-text-property 5 6 'face 'bold)",
        "(dotimes (i 300) (insert (format \"%d\\t中文字\\tx%s\\n\" i (make-string (% (* i 13) 200) ?z))))",
        "(insert (make-string 30000 ?n) \"\\nmid\\n\" (make-string 30000 ?m)) (narrow-to-region 200 50000)",
    ];
    let cases: Vec<String> = setups.iter().map(|setup| motions(setup)).collect();
    let failures = differ_from_gnu(&mut batch_vm(false), &cases);
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// Text hidden at a line's start, continued and truncated, and newlines
/// hidden there, which start no line: motion stands where pinned GNU's
/// batch stands (the iterator port answers where text is hidden,
/// VM2-VMOTION1).
#[test]
fn vertical_motion_over_hidden_starts_matches_pinned_gnu() {
    let setups = [
        "(insert \"hidden \" (make-string 200 ?s) \"\\nb\\nc\\n\") (put-text-property 1 5 'invisible t)",
        "(setq truncate-lines t) (insert \"hidden \" (make-string 200 ?s) \"\\nb\\nc\\n\") (put-text-property 1 5 'invisible t)",
        "(insert \"\\n\\nx\\ny\") (put-text-property 1 3 'invisible t)",
    ];
    let cases: Vec<String> = setups.iter().map(|setup| motions(setup)).collect();
    let failures = differ_from_gnu(&mut batch_vm(false), &cases);
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// The rows a display string's newline makes count (VM2-VMOTION1): GNU's
/// batch vmotion moves over buffer lines, giving (1 3 1 5 1 7 -3 1).
#[test]
fn vertical_motion_counts_a_display_strings_rows_in_batch() {
    let mut vm = batch_vm(false);
    let source = r#"(progn (set-buffer (get-buffer-create "vm")) (set-window-buffer nil (current-buffer))
      (insert "a\nb\nc\nd") (setq truncate-lines t) (put-text-property 3 4 'display "X\nY") (goto-char 1)
      (list (vertical-motion 1) (point) (vertical-motion 1) (point) (vertical-motion 1) (point) (vertical-motion -3) (point)))"#;
    // Up three rows from d: c's, then Y's and X's, which both start at b.
    assert_eq!(vm.eval_source(source).unwrap().display().unwrap(), "(1 3 1 5 1 7 -3 3)");
}

/// A word-wrapped line longer than a row question first reads of it
/// moves over paint's rows (a cell host attached) as the iterator port
/// moves in the frame's characters (no host): GNU's batch vmotion wraps
/// no words.
#[test]
fn vertical_motion_over_a_long_word_wrapped_line_matches_the_port() {
    let setup = "(setq word-wrap t) (dotimes (i 6000) (insert (format \"w%d \" (% (* i 7) 1000)))) (insert \"\\nend\")";
    let source = format!("(progn (set-buffer (get-buffer-create \"vm\")) (set-window-buffer nil (current-buffer)) {})", motions(setup));
    let rows = batch_vm(false).eval_source(&source).unwrap().display().unwrap();
    let port = batch_vm(true).eval_source(&source).unwrap().display().unwrap();
    assert_eq!(rows, port);
}

/// A motion longer than a step that stands among a display string's rows,
/// each starting at the string's position, between its steps moves on
/// from the row it reached, down and up (VM2-VMOTION1): x lines, then a
/// line Z whose string shows rows R0..., then A. GNU's batch vmotion
/// counts no string rows, so paint's rows are the answer.
#[test]
fn vertical_motion_steps_through_a_display_strings_rows() {
    let mut vm = batch_vm(false);
    let setup = |xs: usize, rows: usize| format!(
        "(set-buffer (get-buffer-create \"vm\")) (erase-buffer) (set-window-buffer nil (current-buffer)) \
         (dotimes (_ {xs}) (insert \"x\\n\")) (setq z (point)) (insert \"Z\\nA\\n\") \
         (let (rows) (dotimes (i {rows}) (push (format \"R%d\" i) rows)) (put-text-property z (1+ z) 'display (mapconcat #'identity (nreverse rows) \"\\n\")))");
    let ask = |vm: &mut Vm, setup: &str, motions: &str| vm.eval_source(&format!("(progn {setup} (list {motions}))")).unwrap().display().unwrap();
    let from = |at: &str, n: i64| format!("(progn (goto-char {at}) (list (vertical-motion {n}) (point)))");
    // 1023 x rows, R0..R3 at 2047 (rows 1023-1026), A at 2049.
    let neon = setup(1023, 4);
    let motions = [from("1", 1025), from("1", 1027), from("2049", -1028), from("2049", -2)].join(" ");
    assert_eq!(ask(&mut vm, &neon, &motions), "((1025 2047) (1027 2049) (-1027 1) (-2 2047))");
    // 1100 x rows, R0..R1499 at 2201 (rows 1100-2599), A at 2203 (row
    // 2600), the empty last line at 2205 (row 2601).
    let long = setup(1100, 1500);
    let motions = [from("1", 2000), from("1", 2600), from("1", 3000), from("2205", -2000), from("2205", -1000), from("2205", -3000)].join(" ");
    assert_eq!(ask(&mut vm, &long, &motions), "((2000 2201) (2600 2203) (2601 2205) (-2000 1203) (-1000 2201) (-2601 1))");
}

/// A newline that ends no row starts no line: one a display string
/// replaces, and one the display table shows as glyphs holding no
/// newline, so text on either side of it shares a row.
#[test]
fn a_newline_that_ends_no_row_starts_no_line() {
    let mut vm = batch_vm(false);
    let ask = |vm: &mut Vm, case: &str| vm.eval_source(&format!(
        "(progn (set-buffer (get-buffer-create \"vm\")) (erase-buffer) (set-window-buffer nil (current-buffer)) {case})")).unwrap().display().unwrap();
    assert_eq!(ask(&mut vm, "(insert \"a\\nB\") (put-text-property 2 3 'display \"\") (goto-char 3) (list (vertical-motion 0) (point))"), "(0 1)");
    assert_eq!(ask(&mut vm, "(insert \"a\\nB\\nc\") (put 'display-table 'char-table-extra-slots 18) (setq buffer-display-table (make-char-table 'display-table)) (aset buffer-display-table ?\\n [?$]) (goto-char 4) (list (vertical-motion 0) (point) (vertical-motion 1) (point))"), "(0 1 0 6)");
}

/// What shows between a line's start and point counts with no motion: a
/// display string's newline there makes point's row start at the string,
/// in a window that truncates its lines.
#[test]
fn vertical_motion_by_no_rows_reads_the_text_before_point() {
    let mut vm = batch_vm(false);
    let source = "(progn (set-buffer (get-buffer-create \"vm\")) (set-window-buffer nil (current-buffer)) \
      (insert \"aaXbb\\n\") (setq truncate-lines t) (put-text-property 3 4 'display \"1\\n2\") (goto-char 5) (list (vertical-motion 0) (point)))";
    assert_eq!(vm.eval_source(source).unwrap().display().unwrap(), "(0 3)");
}
