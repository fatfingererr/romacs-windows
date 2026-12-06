//! `romacs--line-move`, the motion of C-n and C-p, over the host's layout:
//! visual rows to a kept goal x, logical lines to a goal column, folds,
//! fields, the buffer's ends and rows taller than the window.
use super::*;

/// A hosted window showing TEXT (which may set the window's start), with
/// point at POINT and every option `line-move` reads at GNU's default, as
/// an interactive session has them; a display host decodes images.
fn with_text(text: &str, point: u32) -> Hosted {
    let mut h = hosted();
    h.vm.set_display_host(Some(Box::new(crate::fonts::Display::new().unwrap())));
    assert!(h.vm.open_display());
    h.eval(&format!(r"(progn (erase-buffer) (kill-all-local-variables) (delete-all-overlays)
      (setq noninteractive nil truncate-lines nil truncate-partial-width-windows nil word-wrap nil
            line-move-visual t goal-column nil track-eol nil line-move-ignore-invisible t auto-window-vscroll t
            temporary-goal-column 0 last-command nil this-command 'next-line scroll-conservatively 0
            defining-kbd-macro nil executing-kbd-macro nil inhibit-field-text-motion nil)
      (set-window-vscroll nil 0 t) (set-window-start nil 1) {text} (goto-char {point}))"));
    h.paint();
    h
}

/// `romacs--line-move` ARG lines after LAST-COMMAND (a symbol or nil): what
/// it answered and where point went.
fn line_move(h: &mut Hosted, arg: i64, last: &str, vscroll: bool) -> String {
    h.eval(&format!("(progn (setq last-command '{last}) (list (romacs--line-move {arg} {}) (point)))", if vscroll { "t" } else { "nil" }))
}

/// Visual motion keeps the x a run of line motion started from, as
/// `temporary-goal-column` (COL . 0), across a shorter line; a run that
/// starts anew takes point's x again.
#[test]
fn visual_rows_keep_the_runs_goal_x() {
    let mut h = with_text(r#"(insert "abcdefghij\nab\nabcdefghijkl\n")"#, 9);
    assert_eq!(line_move(&mut h, 1, "nil", false), "(t 14)", "the short line's end");
    assert_eq!(h.eval("temporary-goal-column"), "(8.0 . 0)");
    assert_eq!(line_move(&mut h, 1, "next-line", false), "(t 23)", "column 8 again");
    h.eval("(goto-char 14)");
    assert_eq!(line_move(&mut h, 1, "forward-char", false), "(t 17)", "a new run starts at column 2");
    assert_eq!(line_move(&mut h, -2, "next-line", false), "(t 3)");
}

/// Over a continued line visual motion steps its screen rows, as
/// `(vertical-motion (cons COL ARG))` does, and batch steps buffer lines.
#[test]
fn visual_motion_steps_screen_rows_and_batch_lines() {
    let text = r#"(insert "abcd\n" (make-string 150 ?x) "\nlast\n")"#;
    let mut h = with_text(text, 3);
    let rows = h.eval("(save-excursion (goto-char 3) (vertical-motion '(2.0 . 2)) (point))");
    assert_eq!(line_move(&mut h, 2, "nil", false), format!("(t {rows})"));
    let mut h = with_text(text, 3);
    h.eval("(setq noninteractive t)");
    assert_eq!(line_move(&mut h, 2, "nil", false), "(t 159)", "batch moves by buffer lines");
}

/// Logical motion: `goal-column`, `track-eol` from an end of line (not
/// from an empty line's start), and `line-move-visual` nil.
#[test]
fn logical_lines_to_the_goal_column() {
    let text = r#"(insert "abcdefghij\nab\nabcdefghijkl\n\nxyz")"#;
    let mut h = with_text(text, 2);
    h.eval("(setq goal-column 5)");
    assert_eq!(line_move(&mut h, 1, "nil", false), "(t 14)");
    assert_eq!(line_move(&mut h, 1, "next-line", false), "(t 20)");
    let mut h = with_text(text, 11);
    h.eval("(setq line-move-visual nil track-eol t)");
    assert_eq!(line_move(&mut h, 1, "nil", false), "(t 14)");
    assert_eq!(h.eval("(eq temporary-goal-column most-positive-fixnum)"), "t");
    assert_eq!(line_move(&mut h, 1, "next-line", false), "(t 27)");
    h.eval("(goto-char 28)");
    assert_eq!(line_move(&mut h, 1, "nil", false), "(t 29)", "an empty line's start is no end of line");
}

/// Folded text: both kinds of motion step over hidden lines;
/// `line-move-ignore-invisible` nil counts them in logical motion, and
/// `move-to-column` on the hidden line then skips its hidden text to the
/// newline that shows, as pinned GNU lands (19).
#[test]
fn folded_lines_are_skipped() {
    let text = r#"(insert "a1" (propertize "\nhidden1\nhidden2" 'invisible t) "\nb1\n")"#;
    let mut h = with_text(text, 2);
    assert_eq!(line_move(&mut h, 1, "nil", false), "(t 21)", "visual");
    assert_eq!(line_move(&mut h, -1, "next-line", false), "(t 2)", "visual, up");
    h.eval("(setq line-move-visual nil)");
    assert_eq!(line_move(&mut h, 1, "nil", false), "(t 21)", "logical");
    assert_eq!(line_move(&mut h, -1, "next-line", false), "(t 2)", "logical, up");
    h.eval("(setq line-move-ignore-invisible nil)");
    assert_eq!(line_move(&mut h, 1, "nil", false), "(t 19)", "hidden lines counted");
}

/// Logical motion into another field is held at its edge, as
/// `constrain-to-field` holds it, unless the old position has
/// `inhibit-line-move-field-capture` or field motion is off.
#[test]
fn logical_motion_keeps_to_its_field() {
    let prompt = |capture: &str| format!(r#"(progn (insert (propertize "Prompt: " 'field 'prompt 'rear-nonsticky t) (propertize "first\nsecond" {capture})) (setq line-move-visual nil))"#);
    let mut h = with_text(&prompt("'input t"), 16);
    assert_eq!(line_move(&mut h, -1, "nil", false), "(t 9)", "held at the input's start");
    let mut h = with_text(&prompt("'inhibit-line-move-field-capture t"), 16);
    assert_eq!(line_move(&mut h, -1, "nil", false), "(t 2)", "the old position captures nothing");
    let mut h = with_text(&prompt("'input t"), 16);
    h.eval("(setq inhibit-field-text-motion t)");
    assert_eq!(line_move(&mut h, -1, "nil", false), "(t 2)", "field motion off");
}

/// At the buffer's ends: visual motion goes where `vertical-motion` does,
/// logical motion to the line's end (going down) or start (up); both
/// answer nil.
#[test]
fn short_moves_answer_nil() {
    let mut h = with_text(r#"(insert "abc\ndefgh")"#, 3);
    assert_eq!(line_move(&mut h, 1, "nil", false), "(t 7)");
    assert_eq!(line_move(&mut h, 1, "next-line", false), "(nil 10)", "visual: to the end, where vertical-motion goes");
    h.eval("(setq line-move-visual nil)");
    assert_eq!(line_move(&mut h, 1, "nil", false), "(nil 10)", "logical, down");
    h.eval("(goto-char 2)");
    assert_eq!(line_move(&mut h, -1, "nil", false), "(nil 1)", "logical, up");
}

/// A row taller than the window: C-n scrolls through it a row height at a
/// time, point staying, then moves on; C-p scrolls back; C-p from below
/// starts the window at it, showing its last row height. Rows shorter than
/// the window, keyboard macros and TRY-VSCROLL nil never scroll.
#[test]
fn tall_rows_step_through_vscroll() {
    let image = r#"(let ((h (* 3 (window-body-height nil t))))
      (insert "top\n" (propertize "pic" 'display `(image :type svg :data ,(format "<svg xmlns='http://www.w3.org/2000/svg' width='40' height='%d'><rect width='40' height='%d'/></svg>" h h))) "\nafter\n")
      (set-window-start nil 5))"#;
    let mut h = with_text(image, 5);
    assert_eq!(line_move(&mut h, 1, "next-line", true), "(t 5)");
    let step: u32 = h.eval("(window-vscroll nil t)").parse().unwrap();
    assert!(step > 0);
    assert_eq!(line_move(&mut h, 1, "next-line", true), "(t 5)");
    assert_eq!(h.eval("(window-vscroll nil t)"), (2 * step).to_string());
    assert_eq!(line_move(&mut h, -1, "next-line", true), "(t 5)");
    assert_eq!(h.eval("(window-vscroll nil t)"), step.to_string(), "C-p scrolls back");
    h.eval("(setq scroll-conservatively 101)");
    assert_eq!(line_move(&mut h, 1, "next-line", true), "(t 5)", "at any scroll-conservatively");
    h.eval("(set-window-vscroll nil 0 t)");
    for (setup, what) in [("(setq executing-kbd-macro \"x\")", "a keyboard macro"), ("(setq auto-window-vscroll nil)", "auto-window-vscroll nil")] {
        let mut h = with_text(image, 5);
        h.eval(setup);
        assert_eq!(line_move(&mut h, 1, "next-line", true), "(t 9)", "{what}");
    }
    let mut h = with_text(image, 9);
    h.eval("(progn (set-window-start nil 9) (goto-char 9))");
    assert_eq!(line_move(&mut h, -1, "next-line", true), "(t 5)");
    assert_eq!(h.eval("(window-start)"), "5");
    let height: u32 = h.eval("(* 3 (window-body-height nil t))").parse().unwrap();
    let vscroll: u32 = h.eval("(window-vscroll nil t)").parse().unwrap();
    assert!(vscroll > 0 && vscroll < height, "{vscroll} of {height}");
    let mut h = with_text(r#"(insert "a\n" (propertize "BIG" 'face 'hosted-big) "\nb\n")"#, 1);
    assert_eq!(line_move(&mut h, 1, "next-line", true), "(t 3)", "a tall heading is just a row");
    assert_eq!(h.eval("(window-vscroll nil t)"), "0");
}

/// A unibyte buffer, painted or just edited, moves as a multibyte one.
#[test]
fn unibyte_buffers_move() {
    for visual in ["t", "nil"] {
        let mut h = with_text(r#"(insert "abc\ndefgh\nij")"#, 2);
        h.eval(&format!("(setq line-move-visual {visual})"));
        h.eval("(set-buffer-multibyte nil)");
        assert_eq!(line_move(&mut h, 1, "nil", false), "(t 6)", "visual {visual}");
        h.eval("(progn (goto-char 1) (insert \"xy\") (goto-char 2))");
        assert_eq!(line_move(&mut h, 1, "nil", false), "(t 8)", "visual {visual}, after an edit");
        assert_eq!(line_move(&mut h, -1, "next-line", false), "(t 2)", "visual {visual}, back up");
    }
}

/// Moving in a buffer the selected window does not show leaves that
/// window's start and vscroll alone, over a tall row too.
#[test]
fn another_buffer_leaves_the_window_alone() {
    let image = r#"(let ((h (* 3 (window-body-height nil t))))
      (insert "top\n" (propertize "pic" 'display `(image :type svg :data ,(format "<svg xmlns='http://www.w3.org/2000/svg' width='40' height='%d'><rect width='40' height='%d'/></svg>" h h))) "\nafter\n")
      (set-window-start nil 5))"#;
    let mut h = with_text(image, 5);
    assert_eq!(h.eval(r#"(with-temp-buffer (insert "a\nb\n") (goto-char 3) (list (romacs--line-move -1 nil) (point)))"#), "(t 1)");
    assert_eq!(h.eval("(list (window-start) (window-vscroll nil t))"), "(5 0)");
}
