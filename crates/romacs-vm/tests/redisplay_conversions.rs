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
    let mut vm = gui_probe::gnu_ert_vm::bootstrapped();
    vm.eval_source("(setq noninteractive nil)").unwrap();
    let (line, column) = romacs_layout::frame_metrics(&vm.display_default_face().unwrap()).unwrap();
    let (width, height) = (102 * column, 24 * line);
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
    fn paint(&mut self) {
        let snapshot = self.vm.frame_snapshot(self.width, self.height).unwrap();
        self.presentation += 1;
        let (_, ends) = self.engine.borrow_mut().layout_frame(&snapshot, self.presentation, None).unwrap();
        self.vm.display_apply_layout(&ends).unwrap();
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

fn converts_once(hidden: bool) {
    let mut s = session();
    chat(&mut s, hidden);
    for step in 0..4 {
        stream(&mut s, hidden);
        s.eval("(romacs--display-stats t)");
        s.paint();
        let (texts, bytes) = (s.count("window-texts"), s.count("window-text-bytes"));
        // The rows shown, the row under the mode line a window's height
        // reaches, and the lines the scroll brought in.
        let shown: u64 = s.eval("(- (window-end nil t) (window-start))").parse().unwrap();
        assert_eq!(texts, 1, "step {step}: one conversion of the window, not one per question ({bytes} bytes for {shown} shown)");
        assert!(bytes <= shown + 4 * 64, "step {step}: {bytes} bytes converted for {shown} shown");
        assert_eq!(s.eval("(pos-visible-in-window-p (point-max))"), "t", "step {step}: point stays visible");
    }
}

#[test]
fn streaming_above_point_converts_the_window_once() {
    converts_once(false);
}

#[test]
fn streaming_above_point_over_hidden_delimiters_converts_the_window_once() {
    converts_once(true);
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
