//! A redisplay converts a window's text from its buffer once: point
//! visibility, the scroll it chooses and the publication read the same
//! converted rows (`window-texts' and `window-text-bytes' in
//! `romacs--display-stats'). The window streams lines in above point, as
//! an agent chat does, plain and with hidden delimiters, over the layout
//! that paints.
use std::{cell::RefCell, rc::Rc};
#[path = "support/gui_probe.rs"]
mod gui_probe;

struct Engine(Rc<RefCell<romacs_layout::LayoutEngine>>);
impl romacs_vm::LayoutHost for Engine {
    fn measure(&mut self, input: &romacs_layout_input::MeasureInput) -> Result<romacs_layout_input::Measured, String> {
        self.0.borrow_mut().measure(input)
    }
    fn lay_out(&mut self, frame: &romacs_layout_input::FrameSnapshot) -> Result<Vec<romacs_vm::WindowEnd>, String> {
        self.0.borrow_mut().lay_out(frame)
    }
}

struct Session { vm: romacs_vm::Vm, engine: Rc<RefCell<romacs_layout::LayoutEngine>>, width: u32, height: u32, presentation: u64 }

/// A frame 100 columns by 24 lines of its real font, laid out as the GUI lays it out.
fn session() -> Session {
    session_of(24)
}
fn session_of(lines: u32) -> Session {
    let mut vm = gui_probe::gnu_ert_vm::bootstrapped();
    vm.eval_source("(setq noninteractive nil)").unwrap();
    let (line, column) = romacs_layout::frame_metrics(&vm.display_default_face().unwrap()).unwrap();
    let (width, height) = (102 * column, lines * line);
    vm.set_frame_geometry(width, height, line, column).unwrap();
    vm.set_display_host(Some(Box::new(gui_probe::Pgtk)));
    assert!(vm.open_display());
    let engine = Rc::new(RefCell::new(romacs_layout::LayoutEngine::new().unwrap()));
    vm.set_layout_host(Some(Box::new(Engine(engine.clone()))));
    Session { vm, engine, width, height, presentation: 0 }
}

impl Session {
    fn eval(&mut self, form: &str) -> String { gui_probe::printed(&mut self.vm, form) }
    /// Paint the frame as the GUI does.
    fn paint(&mut self) { self.paint_text(); }
    /// Paint, and the text the first window published.
    fn paint_text(&mut self) -> String {
        let snapshot = self.vm.frame_snapshot(self.width, self.height).unwrap();
        self.presentation += 1;
        let (_, ends) = self.engine.borrow_mut().layout_frame(&snapshot, self.presentation, None).unwrap();
        self.vm.display_apply_layout(&ends).unwrap();
        snapshot.windows[0].snapshot.text.utf8.clone()
    }
    fn count(&mut self, name: &str) -> u64 {
        self.eval(&format!("(cdr (assq '{name} (romacs--display-stats)))")).parse().unwrap()
    }
}

/// A buffer of 300 lines and a composer line, point at its end and the
/// window showing it, each line's `**' delimiters hidden when HIDDEN.
fn chat(s: &mut Session, hidden: bool) {
    s.eval(r#"(progn (switch-to-buffer (get-buffer-create "chat")) (setq-local scroll-conservatively 101)
                (dotimes (i 300) (insert (format "line %03d with some **bold** words of a reply to read\n" i)))
                (insert "composer> a draft") (goto-char (point-max)))"#);
    if hidden { s.eval(r#"(save-excursion (goto-char 1) (while (search-forward "**" nil t) (put-text-property (- (point) 2) (point) 'invisible t)))"#); }
    for _ in 0..3 { s.paint(); }
}

/// One line streamed in above the composer, as a reply grows.
fn stream(s: &mut Session, hidden: bool) {
    s.eval(r#"(save-excursion (goto-char (line-beginning-position)) (insert "a streamed line of the reply with **more** words\n"))"#);
    if hidden { s.eval(r#"(save-excursion (forward-line -1) (while (search-forward "**" (line-end-position) t) (put-text-property (- (point) 2) (point) 'invisible t)))"#); }
}

/// Streams into a window whose mode line is BAND: the conversions each
/// redisplay makes.
fn converts(hidden: bool, band: &str, conversions: u64) {
    let mut s = session();
    s.eval(&format!("(setq-default mode-line-format {band})"));
    chat(&mut s, hidden);
    for step in 0..4 {
        stream(&mut s, hidden);
        s.eval("(romacs--display-stats t)");
        s.paint();
        let (texts, bytes) = (s.count("window-texts"), s.count("window-text-bytes"));
        // The rows shown, the row under the mode line a window's height
        // reaches, and the lines the scroll brought in.
        let shown: u64 = s.eval("(- (window-end nil t) (window-start))").parse().unwrap();
        assert_eq!(s.count("band-evals") > 0, conversions > 1, "step {step}: the band's Lisp is what costs the second");
        assert_eq!(texts, conversions, "step {step}: one conversion of the window, not one per question ({bytes} bytes for {shown} shown)");
        assert!(bytes <= conversions * (shown + 4 * 64), "step {step}: {bytes} bytes converted for {shown} shown");
        assert_eq!(s.eval("(pos-visible-in-window-p (point-max))"), "t", "step {step}: point stays visible");
    }
}

#[test]
fn streaming_above_point_converts_the_window_once() {
    converts(false, "\"band\"", 1);
}

#[test]
fn streaming_above_point_over_hidden_delimiters_converts_the_window_once() {
    converts(true, "\"band\"", 1);
}

/// A band's Lisp runs between point's visibility and the publication, and
/// may change what conversion reads: the publication converts again.
#[test]
fn a_band_running_lisp_converts_the_window_again() {
    converts(true, "'(:eval (format \"%d\" (point)))", 2);
}

/// What the rows a redisplay reuses publish is what converting the window
/// afresh publishes (`romacs-display-check' builds both and counts any
/// difference).
#[test]
fn reused_rows_publish_what_a_fresh_conversion_does() {
    for hidden in [false, true] {
        let mut s = session();
        s.eval("(setq romacs-display-check t)");
        chat(&mut s, hidden);
        for _ in 0..4 {
            stream(&mut s, hidden);
            s.paint();
        }
        s.eval("(goto-char 2000)");
        s.paint();
        s.eval("(goto-char (point-max))");
        s.paint();
        assert_eq!(s.count("check-mismatches"), 0, "hidden {hidden}: {:?}", s.vm.take_display_diagnostics());
    }
}

/// A redisplay after edits early in a large buffer, which leave its flat
/// copy behind, reads the rows it shows where they lie: point visibility,
/// the window's text and its mode line copy what the window shows, not
/// the buffer.
#[test]
fn a_redisplay_after_early_edits_copies_no_whole_text() {
    let mut s = session();
    s.eval(r#"(progn (switch-to-buffer (get-buffer-create "large"))
                (dotimes (i 20000) (insert (format "line %05d of a large buffer with **some** words\n" i)))
                (goto-char (point-max)))"#);
    for _ in 0..2 { s.paint(); }
    for step in 0..3 {
        s.eval("(save-excursion (goto-char 100) (delete-char 4) (insert \"edit\") (goto-char 200) (insert \"more\"))");
        let before = romacs_vm::text::copied_bytes();
        s.paint();
        let copied = romacs_vm::text::copied_bytes() - before;
        assert!(copied < 64 * 1024, "step {step}: a redisplay copied {copied} bytes of a {} byte buffer", s.eval("(buffer-size)"));
    }
}

/// Rows are kept for one redisplay: what conversion reads that no key
/// holds (here `ctl-arrow') shows at the next one, which scrolls and so
/// asks for rows the last converted.
#[test]
fn a_scroll_after_a_display_variable_changes_shows_the_change() {
    let mut s = session();
    s.eval(r#"(progn (switch-to-buffer (get-buffer-create "control")) (setq romacs-display-check t)
                (dotimes (i 200) (insert (format "line %03d with a %c control character\n" i 1))) (goto-char 1))"#);
    for _ in 0..2 { s.paint(); }
    s.eval("(setq ctl-arrow nil)");
    s.eval("(progn (set-window-start nil (progn (goto-char 1) (forward-line 5) (point))) (forward-line 3))");
    let text = s.paint_text();
    assert!(text.contains("\\001") && !text.contains("^A"), "the escapes follow `ctl-arrow': {:?}", &text[..text.len().min(80)]);
    assert_eq!(s.count("check-mismatches"), 0, "{:?}", s.vm.take_display_diagnostics());
}

/// Scrolling far converts what each window shows: no redisplay reads
/// rows the last one kept, however far it came.
#[test]
fn scrolling_far_converts_a_window_a_redisplay() {
    let mut s = session();
    chat(&mut s, true);
    s.eval("(goto-char 1)");
    s.paint();
    for page in 0..8 {
        s.eval("(romacs--display-stats t)");
        s.eval("(forward-line 30)");
        s.paint();
        let (texts, bytes) = (s.count("window-texts"), s.count("window-text-bytes"));
        assert!(texts >= 1 && bytes <= 4 * 24 * 64, "page {page}: {texts} conversions of {bytes} bytes");
    }
}

/// A buffer of 200 lines holding a z, its display table showing z as Q once
/// TABLE runs: a char-table changed in place moves no tick and no variable.
fn tabled(s: &mut Session, table: &str) {
    s.eval(r#"(progn (switch-to-buffer (get-buffer-create "table")) (setq romacs-display-check t)
                (setq-local buffer-display-table (make-display-table)) (aset buffer-display-table ?w [?W])
                (dotimes (i 200) (insert (format "line %03d: zzz www\n" i))) (goto-char 1))"#);
    for _ in 0..2 { s.paint(); }
    s.eval(table);
}

/// Changed in place between redisplays, a display table shows at the next,
/// which only scrolls.
#[test]
fn a_scroll_after_a_display_table_changes_in_place_shows_the_change() {
    let mut s = session();
    tabled(&mut s, "(aset buffer-display-table ?z [?Q])");
    s.eval("(progn (set-window-start nil (progn (goto-char 1) (forward-line 5) (point))) (forward-line 3))");
    let text = s.paint_text();
    assert!(text.contains("QQQ") && !text.contains("zzz"), "{:?}", &text[..text.len().min(80)]);
    assert_eq!(s.count("check-mismatches"), 0, "{:?}", s.vm.take_display_diagnostics());
}

/// The same from a band's Lisp.
#[test]
fn a_band_changing_a_display_table_in_place_shows_in_its_redisplay() {
    let mut s = session();
    s.eval("(setq-default mode-line-format '(:eval (progn (when (bound-and-true-p table-on) (aset buffer-display-table ?z [?Q])) \"band\")))");
    tabled(&mut s, "(setq table-on t)");
    s.eval("(progn (goto-char (point-min)) (insert \"new \"))");
    let text = s.paint_text();
    assert!(text.contains("QQQ") && !text.contains("zzz"), "{:?}", &text[..text.len().min(80)]);
    assert_eq!(s.count("check-mismatches"), 0, "{:?}", s.vm.take_display_diagnostics());
}

/// Changed in place by the redisplay's own fontification, after point's
/// visibility converted the rows and with no property put, a display table
/// shows in that redisplay's publication.
#[test]
fn fontification_changing_a_display_table_in_place_shows_in_its_redisplay() {
    let mut s = session();
    tabled(&mut s, "(setq-local fontification-functions (list (lambda (_) (aset buffer-display-table ?z [?Q]))))");
    s.eval("(progn (goto-char (point-min)) (insert \"new \"))");
    let text = s.paint_text();
    assert!(text.contains("QQQ") && !text.contains("zzz"), "{:?}", &text[..text.len().min(80)]);
    assert_eq!(s.count("check-mismatches"), 0, "{:?}", s.vm.take_display_diagnostics());
}

/// `glyphless-char-display' changed in place, as the display table is.
#[test]
fn a_scroll_after_glyphless_display_changes_in_place_shows_the_change() {
    let mut s = session();
    tabled(&mut s, "(aset glyphless-char-display ?z 'zero-width)");
    s.eval("(progn (set-window-start nil (progn (goto-char 1) (forward-line 5) (point))) (forward-line 3))");
    let text = s.paint_text();
    s.eval("(aset glyphless-char-display ?z nil)");
    assert!(!text.contains("zzz") && text.contains("WWW"), "{:?}", &text[..text.len().min(80)]);
    assert_eq!(s.count("check-mismatches"), 0, "{:?}", s.vm.take_display_diagnostics());
}

/// A redisplay after an edit converts the text of a window showing FACES
/// distinct faces once, REMAPPED or not.
fn faces_convert_once(faces: usize, remapped: bool) {
    let mut s = session();
    s.eval("(setq-default mode-line-format \"band\")");
    s.eval(&format!(r##"(progn (switch-to-buffer (get-buffer-create "faces"))
                (dotimes (i 5000) (insert (propertize "x" 'face (list :foreground (format "#%06x" (* 3 (1+ (% i {faces}))))))))
                (goto-char (point-min)))"##));
    if remapped { s.eval("(setq-local face-remapping-alist '((default :height 1.5)))"); }
    for _ in 0..3 { s.paint(); }
    for step in 1..4 {
        s.eval("(save-excursion (goto-char (point-max)) (insert \"x\"))");
        s.eval("(romacs--display-stats t)");
        s.paint();
        // In bytes: the empty mini-window is converted too where it shows
        // in the table this one filled.
        assert_eq!(s.count("window-text-bytes"), 5000 + step, "{faces} faces, remapped {remapped}, step {step}");
    }
}

/// A window showing more faces than a table is kept to (4096) converts as
/// one showing a few does: the table its rows filled serves the redisplay
/// under way.
#[test]
fn a_window_that_fills_its_face_table_converts_once() {
    faces_convert_once(100, false);
    faces_convert_once(5000, false);
}

#[test]
fn a_remapped_window_that_fills_its_face_table_converts_once() {
    faces_convert_once(100, true);
    faces_convert_once(5000, true);
}

/// A folded outline of 120 headings, the body under each hidden.
fn folded(s: &mut Session) {
    s.eval(r#"(progn (switch-to-buffer (get-buffer-create "folded"))
                (setq-local buffer-invisibility-spec '((outline . t)))
                (dotimes (i 120)
                  (insert (format "* Heading %03d of the outline\n" i))
                  (let ((start (point)))
                    (dotimes (_ 6) (insert "body text under the heading\n"))
                    (put-text-property (1- start) (1- (point)) 'invisible 'outline)))
                (goto-char (point-min)))"#);
    for _ in 0..3 { s.paint(); }
}
/// A chat with hidden delimiters, its window from the buffer's start.
fn read_chat(s: &mut Session) {
    chat(s, true);
    s.eval("(progn (goto-char 1) (set-window-start nil 1))");
    for _ in 0..3 { s.paint(); }
}

/// Line motion that scrolls no window reuses what it shows, converting
/// nothing, where the window shows display elements.
#[test]
fn line_motion_over_hidden_text_converts_nothing() {
    for (name, make) in [("chat", read_chat as fn(&mut Session)), ("folded", folded)] {
        for lines in [39, 95] {
            let mut s = session_of(lines);
            s.eval("(setq-default mode-line-format \"band\")");
            make(&mut s);
            s.eval("(goto-char (window-start))");
            for _ in 0..2 { s.paint(); }
            for step in 0..6 {
                let point = s.eval("(point)");
                s.eval("(let ((last-command 'next-line)) (call-interactively 'next-line))");
                assert_ne!(s.eval("(point)"), point, "{name} {lines}: step {step} moved");
                let start = s.eval("(window-start)");
                s.eval("(romacs--display-stats t)");
                s.paint();
                assert_eq!(s.eval("(window-start)"), start, "{name} {lines}: step {step} did not scroll");
                assert_eq!(s.count("window-text-bytes"), 0, "{name} {lines}: step {step}");
            }
        }
    }
}

/// Where the window's elements show point is where a fresh conversion shows
/// it, hidden text and all (`romacs-display-check' builds both).
#[test]
fn a_reused_window_shows_point_where_a_conversion_does() {
    for make in [read_chat as fn(&mut Session), folded] {
        let mut s = session();
        s.eval("(setq romacs-display-check t)");
        make(&mut s);
        for at in 0..60 {
            s.eval(&format!("(goto-char (+ (window-start) (* 7 {at})))"));
            s.paint();
            s.eval("(goto-char (window-start))");
            s.paint();
        }
        assert_eq!(s.count("check-mismatches"), 0, "{:?}", s.vm.take_display_diagnostics());
    }
}
