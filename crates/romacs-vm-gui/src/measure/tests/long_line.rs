//! One long word-wrapped line, shown deep inside: the engine that kept
//! the line's earlier versions and found rows by searching them lays the
//! window out as an engine that never saw the line does, as text streams
//! onto its end, is edited in its middle and gains faces and overlays.
use super::*;

/// A hosted window on a line of WORDS words, word-wrapped, with point at
/// the line's end.
fn long_line(words: usize) -> Hosted {
    let mut h = hosted();
    h.eval(&format!(r#"(progn (erase-buffer) (delete-all-overlays)
      (setq noninteractive nil truncate-partial-width-windows nil)
      (set (make-local-variable 'truncate-lines) nil) (set (make-local-variable 'word-wrap) t)
      (dotimes (i {words}) (insert (format "word%d " i))) (insert "\n") (goto-char (1- (point-max))))"#));
    h.paint();
    h
}

/// Run EDIT, then lay the frame out with the hosted engine (whose
/// `romacs-display-check` finds no window shown stale) and with a fresh
/// one, and expect the same glyphs and window ends.
fn agrees(h: &mut Hosted, edit: &str) {
    h.eval(edit);
    h.paint();
    let snapshot = h.vm.frame_snapshot(h.width, h.height).unwrap();
    let id = snapshot.windows[0].snapshot.id;
    let color = romacs_display_protocol::Color::from_pixel(0x00ff_ffff);
    let (warm, warm_ends) = h.engine.borrow_mut().layout_frame(&std::rc::Rc::new(snapshot.clone()), 1, Some((id, color))).unwrap();
    let (fresh, fresh_ends) = romacs_layout::LayoutEngine::new().unwrap().layout_frame(&std::rc::Rc::new(snapshot.clone()), 1, Some((id, color))).unwrap();
    assert_eq!(warm_ends, fresh_ends, "{edit}");
    assert!(warm.rows == fresh.rows, "{edit}: the kept engine's glyphs differ from a fresh one's");
}

/// Text appended a few words at a time, with the window shown far into
/// the line.
#[test]
fn streamed_appends_lay_out_as_a_fresh_engine_does() {
    let mut h = long_line(800);
    assert_ne!(h.eval("(window-start)"), "1", "the window shows the line's tail");
    for _ in 0..6 {
        agrees(&mut h, r#"(progn (goto-char (1- (point-max))) (insert "streamed words more "))"#);
    }
}

/// Edits before the window's start, in the middle of the line, change
/// the rows the window shows.
#[test]
fn middle_of_line_edits_lay_out_as_a_fresh_engine_does() {
    let mut h = long_line(800);
    agrees(&mut h, r#"(save-excursion (goto-char 40) (insert "early "))"#);
    agrees(&mut h, r#"(save-excursion (goto-char 3000) (insert "a much longer middle insertion "))"#);
    agrees(&mut h, r"(save-excursion (goto-char 3000) (delete-char 12))");
    agrees(&mut h, r#"(progn (goto-char 2500) (insert "x"))"#);
    agrees(&mut h, r"(goto-char (1- (point-max)))");
}

/// Faces, overlays and characters the ASCII set does not cover, at the
/// line's start, middle and tail.
#[test]
fn faces_overlays_and_odd_characters_lay_out_as_a_fresh_engine_does() {
    let mut h = long_line(800);
    let tail = "(- (point-max) 200)";
    agrees(&mut h, &format!("(put-text-property {tail} (- (point-max) 150) 'face 'hosted-big)"));
    agrees(&mut h, "(put-text-property 100 3000 'face 'bold)");
    agrees(&mut h, &format!("(overlay-put (make-overlay {tail} (- (point-max) 100)) 'face 'hosted-sans)"));
    agrees(&mut h, "(delete-all-overlays)");
    agrees(&mut h, &format!("(save-excursion (goto-char {tail}) (insert \"\\C-a\"))"));
    agrees(&mut h, &format!("(save-excursion (goto-char {tail}) (insert (string-to-multibyte \"\\310\")))"));
    agrees(&mut h, &format!("(save-excursion (goto-char {tail}) (insert \"é e\\u0301 漢字 \"))"));
    agrees(&mut h, r#"(progn (goto-char (1- (point-max))) (insert "streamed tail "))"#);
}
