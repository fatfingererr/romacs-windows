//! The root frame's status bar (VM2-STATUS-BAR) on a window-system frame
//! of 1216x876 pixels and 10x25 cells with GNU's Lisp: the band it
//! reserves above the mini-window, the window it shows, what it shows,
//! the pane labels of the windows' own bands and the height the host
//! measures for it.
#[path = "support/tree_lisp.rs"]
mod tree_lisp;
use romacs_vm::Vm;
#[path = "support/gui_probe.rs"]
mod gui_probe;
use gui_probe::gnu_session;

fn eval(vm: &mut Vm, form: &str) -> String {
    vm.eval_source(form).unwrap_or_else(|e| panic!("{form}: {e}")).display().unwrap()
}

/// A session whose root frame shows the bar, its windows' mode line.
fn session() -> Vm {
    let mut vm = gnu_session();
    eval(&mut vm, "(modify-frame-parameters nil '((romacs-status-bar-lines . 1)))");
    vm
}

fn snapshot(vm: &mut Vm) -> romacs_layout_input::FrameSnapshot {
    vm.frame_snapshot(1216, 876).unwrap()
}

fn bar(vm: &mut Vm) -> romacs_layout_input::StatusBarSnapshot {
    snapshot(vm).status_bar.expect("a status bar")
}

/// The id the frame's snapshot gives the window FORM names, found by its
/// edges (no border on these frames).
fn window_id(vm: &mut Vm, form: &str) -> u64 {
    let edges = eval(vm, &format!("(list (window-pixel-left {form}) (window-pixel-top {form}))"));
    let frame = snapshot(vm);
    frame.windows.iter().find(|w| format!("({} {})", w.x - w.snapshot.chrome.insets().0, w.y) == edges)
        .unwrap_or_else(|| panic!("no window at {edges}")).snapshot.id
}

/// The band of the window FORM names in the last frame: its text, and
/// its face's background.
fn band(vm: &mut Vm, form: &str) -> Option<(String, [u8; 3])> {
    let id = window_id(vm, form);
    let frame = snapshot(vm);
    let w = &frame.windows.iter().find(|w| w.snapshot.id == id).unwrap().snapshot;
    w.mode_line.as_ref().map(|band| (band.utf8.clone(), w.faces[w.mode_line_face.0 as usize].background))
}

#[test]
fn the_bar_takes_a_band_above_the_mini_window() {
    let mut vm = gnu_session();
    let probe = "(list (window-pixel-height (frame-root-window)) (frame-height) (frame-text-height) (window-pixel-top (minibuffer-window)) (window-body-height))";
    assert_eq!(eval(&mut vm, probe), "(851 35 876 851 33)");
    assert!(snapshot(&mut vm).status_bar.is_none());
    eval(&mut vm, "(modify-frame-parameters nil '((romacs-status-bar-lines . 1)))");
    // The bar is the window's mode line: no band of its own, a body line more.
    assert_eq!(eval(&mut vm, probe), "(826 35 876 851 33)");
    assert_eq!(eval(&mut vm, "(window-mode-line-height)"), "0");
    let bar = bar(&mut vm);
    assert_eq!((bar.x, bar.y, bar.width, bar.height), (0, 826, 1216, 25));
    // Inside the internal border, as the windows are (frame.h:1796).
    eval(&mut vm, "(modify-frame-parameters nil '((internal-border-width . 6)))");
    let bar = self::bar(&mut vm);
    assert_eq!((bar.x, bar.y, bar.width, bar.height), (6, 6 + 864 - 25 - 25, 1204, 25));
    eval(&mut vm, "(modify-frame-parameters nil '((romacs-status-bar-lines . 0) (internal-border-width . 0)))");
    assert_eq!(eval(&mut vm, probe), "(851 35 876 851 33)");
}

/// `romacs-status-bar-position' `top' puts the bar under the tab bar and
/// the root window under it, the same sizes as at the bottom; switching
/// moves it at once. Layers anchored at the top start below it
/// (`romacs-chrome-top').
#[test]
fn the_bar_moves_to_the_top() {
    let mut vm = session();
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../lisp/ui");
    for file in ["romacs-layer.el", "romacs-chrome.el"] { vm.load_file(&root.join(file)).unwrap(); }
    let probe = "(list (window-pixel-top (frame-root-window)) (window-pixel-height (frame-root-window)) (window-body-height) (window-pixel-top (minibuffer-window)) (romacs-chrome-top) (romacs-chrome-bottom))";
    assert_eq!(eval(&mut vm, probe), "(0 826 33 851 0 826)");
    eval(&mut vm, "(modify-frame-parameters nil '((romacs-status-bar-position . top)))");
    assert_eq!(eval(&mut vm, probe), "(25 826 33 851 25 851)");
    let shown = bar(&mut vm);
    assert_eq!((shown.x, shown.y, shown.width, shown.height), (0, 0, 1216, 25));
    // Under the tab bar.
    eval(&mut vm, "(modify-frame-parameters nil '((tab-bar-lines . 1)))");
    assert_eq!(eval(&mut vm, probe), "(50 801 32 851 50 851)");
    assert_eq!(bar(&mut vm).y, 25);
    eval(&mut vm, "(modify-frame-parameters nil '((tab-bar-lines . 0) (romacs-status-bar-position . bottom)))");
    assert_eq!(eval(&mut vm, probe), "(0 826 33 851 0 826)");
    assert_eq!(bar(&mut vm).y, 826);
}

#[test]
fn the_bar_drops_when_the_frame_is_too_short() {
    let mut vm = session();
    vm.set_frame_geometry(1216, 100, 25, 10).unwrap();
    // 100 pixels: a mini-window, the bar and two lines would need 100.
    assert_eq!(eval(&mut vm, "(window-pixel-height (frame-root-window))"), "50");
    vm.set_frame_geometry(1216, 99, 25, 10).unwrap();
    assert_eq!(eval(&mut vm, "(window-pixel-height (frame-root-window))"), "74");
    assert!(vm.frame_snapshot(1216, 99).unwrap().status_bar.is_none());
    // The tab bar's line counts too.
    vm.set_frame_geometry(1216, 100, 25, 10).unwrap();
    eval(&mut vm, "(modify-frame-parameters nil '((tab-bar-lines . 1)))");
    assert_eq!(eval(&mut vm, "(list (window-pixel-top (frame-root-window)) (window-pixel-height (frame-root-window)))"), "(25 50)");
    assert!(vm.frame_snapshot(1216, 100).unwrap().status_bar.is_none());
}

#[test]
fn the_bar_shows_the_selected_window_and_a_prompt_its_origin() {
    let mut vm = session();
    eval(&mut vm, "(set-face-attribute 'mode-line-active nil :background \"#101112\")");
    eval(&mut vm, "(set-face-attribute 'mode-line-inactive nil :background \"#202122\")");
    eval(&mut vm, "(setq w1 (selected-window) w2 (split-window-right))");
    let (w1, w2) = (window_id(&mut vm, "w1"), window_id(&mut vm, "w2"));
    let shown = bar(&mut vm);
    assert_eq!((shown.window, shown.focused), (w1, true));
    assert_eq!(shown.faces[shown.face.0 as usize].background, [0x10, 0x11, 0x12], "in mode-line-active");
    assert_eq!((band(&mut vm, "w1"), band(&mut vm, "w2")), (None, None), "no window draws a band");
    // A minibuffer entered from W1: W1 keeps the bar.
    eval(&mut vm, "(progn (setq romacs--minibuf-level 1 romacs--minibuf-selected-window w1) (select-window (minibuffer-window)))");
    assert_eq!(eval(&mut vm, "(eq (romacs-status-bar-window) w1)"), "t");
    let shown = bar(&mut vm);
    assert_eq!((shown.window, shown.focused), (w1, true));
    // Another window selected during the prompt owns it.
    eval(&mut vm, "(select-window w2)");
    assert_eq!(bar(&mut vm).window, w2);
    eval(&mut vm, "(setq romacs--minibuf-level 0)");
    // A child frame's window selected: the host frame's selected window
    // keeps the bar, unfocused.
    eval(&mut vm, "(setq c (romacs--create-frame `((parent-frame . ,(selected-frame)) (width . 30) (height . 8) (left . 10) (top . 300))))");
    eval(&mut vm, "(select-frame c)");
    let shown = bar(&mut vm);
    assert_eq!((shown.window, shown.focused), (w2, false));
    assert_eq!(eval(&mut vm, "(eq (romacs-status-bar-window) w2)"), "t");
}

#[test]
fn the_bar_expands_the_mode_line_at_its_own_columns() {
    let mut vm = session();
    // `%-' shows nothing in the bar (its dashes would fill it); a
    // string's `--', as GNU's. The painter clips
    // what the bar shows (`romacs-status-bar-string').
    let shows = |vm: &mut Vm| { bar(vm); eval(vm, "(romacs--status-bar-text)").trim_matches('"').to_owned() };
    eval(&mut vm, "(setq mode-line-format \"%b %-\")");
    assert_eq!(bar(&mut vm).text.utf8, "*scratch* ");
    assert_eq!(eval(&mut vm, "(let ((noninteractive nil)) (format-mode-line mode-line-format))"), "\"*scratch* --\"");
    // A longer format is clipped at them.
    eval(&mut vm, "(setq mode-line-format (make-string 300 ?x))");
    assert_eq!(shows(&mut vm), "x".repeat(119));
    // A window's `mode-line-format' parameter is its effective format.
    eval(&mut vm, "(set-window-parameter nil 'mode-line-format \"param %l\")");
    assert_eq!(bar(&mut vm).text.utf8, "param 1");
    // In `mode-line-active'.
    eval(&mut vm, "(set-face-attribute 'mode-line-active nil :background \"#123456\")");
    let shown = bar(&mut vm);
    assert_eq!(shown.faces[shown.face.0 as usize].background, [0x12, 0x34, 0x56]);
}

/// The bar is every window's mode line (VM2-STATUS-BAR): no window of
/// the root frame draws a band, whatever its format, so
/// `window-mode-line-height' is 0 and its body takes that line; header
/// lines stay. Without the bar (a batch frame) GNU's bands and geometry
/// return.
/// A face that sets nothing merges nothing (xfaces.c merge_named_face):
/// text in one keeps the bar's colours, and a coloured face makes a run.
#[test]
fn a_face_that_sets_nothing_leaves_the_bars_colours() {
    let mut vm = session();
    eval(&mut vm, r##"(progn (defface blank-face '((t)) "b")
                             (defface coloured-face '((t :foreground "#0000ff")) "c")
                             (setq mode-line-format (list (propertize "x" 'face 'blank-face)
                                                          (propertize "y" 'face 'coloured-face))))"##);
    let shown = bar(&mut vm);
    let at = |c: char| shown.text.utf8.find(c).unwrap_or_else(|| panic!("{c} in {:?}", shown.text.utf8));
    let run_at = |byte: usize| shown.text.face_runs.iter().find(|run| run.bytes.contains(&byte));
    assert!(run_at(at('x')).is_none(), "the bar's own face shows");
    let run = run_at(at('y')).expect("a run for the face with colours");
    assert_eq!(shown.faces[run.face.0 as usize].foreground, [0, 0, 255]);
}

/// The tab bar publishes each distinct face once, however many runs use it.
#[test]
fn each_distinct_face_in_the_tab_bar_is_published_once() {
    let mut vm = session();
    eval(&mut vm, r##"(progn (defface tab-one '((t :foreground "#010101")) "1") (defface tab-two '((t :foreground "#020202")) "2")
                             (setq row (concat (propertize "a" 'face 'tab-one) (propertize "b" 'face 'tab-two) (propertize "c" 'face 'tab-one)))
                             (defalias 'romacs--tab-bar-string (lambda () row))
                             (modify-frame-parameters nil '((tab-bar-lines . 1))))"##);
    let tabs = snapshot(&mut vm).tab_bar.expect("a tab bar");
    assert_eq!((tabs.text.face_runs.len(), tabs.faces.len()), (3, 3), "the bar's face and the two");
}

/// A face over the bar takes what it leaves unset from the bar, not from
/// `default' (xdisp.c face_at_string_position's base face): bold text on a
/// light bar over a dark frame stays dark.
#[test]
fn a_face_over_the_bar_takes_what_it_leaves_from_the_bar() {
    let mut vm = session();
    eval(&mut vm, r##"(progn (set-face-attribute 'default nil :foreground "#eeeeee" :background "#111111")
                             (set-face-attribute 'mode-line nil :foreground "#222222" :background "#dddddd")
                             (set-face-attribute 'mode-line-active nil :foreground "#222222" :background "#dddddd")
                             (defface weight-face '((t :weight bold)) "w")
                             (setq mode-line-format (list (propertize "x" 'face 'weight-face))))"##);
    let shown = bar(&mut vm);
    let at = shown.text.utf8.find('x').unwrap_or_else(|| panic!("x in {:?}", shown.text.utf8));
    let run = shown.text.face_runs.iter().find(|run| run.bytes.contains(&at)).expect("a run for the bold text");
    let face = &shown.faces[run.face.0 as usize];
    assert_eq!((face.foreground, face.background), ([0x22, 0x22, 0x22], [0xdd, 0xdd, 0xdd]));
}

#[test]
fn no_window_draws_a_band_of_its_own() {
    let mut vm = session();
    eval(&mut vm, "(setq w1 (selected-window) w2 (split-window-below) w3 (split-window-right))");
    eval(&mut vm, "(set-window-parameter w2 'mode-line-format 'none)");
    eval(&mut vm, "(setq header-line-format \"head\")");
    for window in ["w1", "w2", "w3"] { assert_eq!(band(&mut vm, window), None, "{window}"); }
    let id = window_id(&mut vm, "w1");
    let frame = snapshot(&mut vm);
    let header = &frame.windows.iter().find(|w| w.snapshot.id == id).unwrap().snapshot.header_line;
    assert_eq!(header.as_ref().map(|h| h.utf8.as_str()), Some("head"));
    let heights = "(list (window-mode-line-height w1) (window-body-height w1 t))";
    assert_eq!(eval(&mut vm, heights), "(0 376)");
    eval(&mut vm, "(modify-frame-parameters nil '((romacs-status-bar-lines . 0)))");
    assert_eq!(eval(&mut vm, heights), "(25 363)");
    assert_eq!(band(&mut vm, "w1").map(|b| b.0.starts_with("-")), Some(true), "GNU's band again");
}

/// A session whose bar shows Romacs's mode line.
fn romacs_lines() -> Vm {
    let mut vm = session();
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../lisp/ui");
    for file in ["romacs-layer.el", "romacs-chrome.el", "romacs-icons.el", "romacs-mode-line.el"] {
        vm.load_file(&root.join(file)).unwrap();
    }
    eval(&mut vm, "(progn (setq romacs-icons--font t) (romacs-mode-line-mode 1))");
    vm
}

/// The bar describes the selected window's buffer only: another window
/// whose buffer sets its own format (a terminal's, a popup's) shows none
/// of it there, and changes in that buffer leave the bar's expansion
/// alone. A click maps the bar's column to the selected window and its
/// column (`romacs--status-bar-target'); past the line, to nothing.
#[test]
fn another_windows_own_line_stays_out_of_the_bar() {
    let mut vm = session();
    eval(&mut vm, "(setq mode-line-format '(\"main %b\"))");
    eval(&mut vm, "(setq w1 (selected-window) w2 (split-window-below))");
    eval(&mut vm, "(with-current-buffer (get-buffer-create \"pop\") (setq-local mode-line-format '(\"POP \" (:eval (progn (setq pop-ran (1+ pop-ran)) \"\")))))");
    eval(&mut vm, "(setq pop-ran 0)");
    eval(&mut vm, "(set-window-buffer w2 \"pop\")");
    assert_eq!(bar(&mut vm).text.utf8, "main *scratch*");
    eval(&mut vm, "(with-current-buffer \"pop\" (insert \"output\"))");
    assert_eq!(bar(&mut vm).text.utf8, "main *scratch*");
    assert_eq!(eval(&mut vm, "pop-ran"), "0", "the other window's line never runs");
    assert_eq!(eval(&mut vm, "(let ((target (romacs--status-bar-target 5))) (list (eq (nth 0 target) w1) (= (aref (nth 1 target) (nth 2 target)) ?*)))"), "(t t)");
    assert_eq!(eval(&mut vm, "(romacs--status-bar-target 40)"), "nil");
    // Selected, its line is the bar.
    eval(&mut vm, "(select-window w2)");
    assert_eq!(bar(&mut vm).text.utf8, "POP ");
}

/// A pill reads `romacs-pill-modified' from the owner's buffer as it was
/// before the line's Lisp ran, which may collect: a collecting line still
/// recolours it.
#[test]
fn the_owners_pill_reads_its_modified_state() {
    let mut vm = romacs_lines();
    eval(&mut vm, "(set-face-attribute 'romacs-mode-line-modified nil :foreground \"#ff0000\")");
    vm.set_gc_stress(1);
    eval(&mut vm, "(insert \"x\")");
    let shown = bar(&mut vm);
    let buffer = shown.marks.segments.iter().find(|s| s.name == "buffer").expect("the owner's pill");
    assert_eq!(buffer.pill.and_then(|p| p.foreground), Some([0xff, 0, 0]));
}

/// A projected property's value is the data its format spells, as
/// `quote' gives it: an uninterned symbol stays one, a nested string keeps
/// its multibyteness, and pieces of one `:propertize' share one value.
#[test]
fn projected_values_are_the_formats_data() {
    let mut vm = session();
    let line = |vm: &mut Vm, form: &str| eval(vm, &format!("(let* ((noninteractive nil) (s (format-mode-line {form}))) (list {}))",
        "(let ((v (get-text-property 0 'help-echo s))) (and (symbolp v) (not (eq v (intern-soft (symbol-name v)))) (equal (symbol-name v) \"tag\")))"));
    assert_eq!(line(&mut vm, "(list :propertize \"x\" 'help-echo (make-symbol \"tag\"))"), "(t)");
    assert_eq!(eval(&mut vm, "(let* ((noninteractive nil) (s (format-mode-line (list :propertize \"x\" 'help-echo (vector (string-to-multibyte \"ascii\")))))) (multibyte-string-p (aref (get-text-property 0 'help-echo s) 0)))"), "t");
    assert_eq!(eval(&mut vm, "(let* ((noninteractive nil) (s (format-mode-line '(:propertize (\"a\" \"b\") local-map (keymap (1 . ignore)))))) (eq (get-text-property 0 'local-map s) (get-text-property 1 'local-map s)))"), "t");
    assert_eq!(eval(&mut vm, "(let* ((noninteractive nil) (s (format-mode-line (list :propertize (list (propertize \"a\" 'help-echo \"x\") (propertize \"b\" 'help-echo \"y\")) 'local-map '(keymap (1 . ignore)))))) (list (and (get-text-property 0 'local-map s) (eq (get-text-property 0 'local-map s) (get-text-property 1 'local-map s))) (equal (get-text-property 0 'help-echo s) \"x\") (equal (get-text-property 1 'help-echo s) \"y\")))"), "(t t t)");
}

/// A line's `:eval' that collects moves windows: the bar keeps its
/// window by id, so a click still finds it, with split windows.
#[test]
fn a_collecting_line_keeps_its_window() {
    let mut vm = session();
    vm.set_gc_stress(1);
    eval(&mut vm, "(setq-default mode-line-format '(:eval (progn (garbage-collect) \"MAIN\")))");
    eval(&mut vm, "(setq w1 (selected-window) w2 (split-window-below) w3 (split-window-right))");
    eval(&mut vm, "(with-current-buffer (get-buffer-create \"pop\") (setq-local mode-line-format '(:eval (progn (garbage-collect) \"POP\"))))");
    eval(&mut vm, "(set-window-buffer w2 \"pop\")");
    assert_eq!(bar(&mut vm).text.utf8, "MAIN");
    eval(&mut vm, "(force-mode-line-update)");
    assert_eq!(bar(&mut vm).text.utf8, "MAIN");
    assert_eq!(eval(&mut vm, "(eq (car (romacs--status-bar-target 1)) w1)"), "t");
    eval(&mut vm, "(select-window w2)");
    assert_eq!(bar(&mut vm).text.utf8, "POP");
    assert_eq!(eval(&mut vm, "(eq (car (romacs--status-bar-target 1)) w2)"), "t");
}

/// The bar shows what GNU's redisplay updates a mode line for, without a
/// `force-mode-line-update': a renamed buffer.
#[test]
fn a_rename_shows_at_once() {
    let mut vm = session();
    eval(&mut vm, "(setq-default mode-line-format '(\"%b\"))");
    assert_eq!(bar(&mut vm).text.utf8, "*scratch*");
    eval(&mut vm, "(rename-buffer \"renamed\")");
    assert_eq!(bar(&mut vm).text.utf8, "renamed");
}

/// A click after a `%-' reaches what the bar shows there: the bar's own
/// expansion, where `%-' shows nothing, not `format-mode-line''s `--'.
#[test]
fn a_click_after_dashes_reaches_the_shown_element() {
    let mut vm = session();
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../lisp/ui/romacs-chrome.el");
    vm.load_file(&root).unwrap();
    eval(&mut vm, "(progn (setq noninteractive nil clicked nil)
        (defvar x-map (let ((m (make-sparse-keymap))) (define-key m [mode-line mouse-1] (lambda () (interactive) (setq clicked 'x))) m))
        (setq-default mode-line-format (list \"%-\" (propertize \"X\" 'local-map x-map))))");
    assert_eq!(bar(&mut vm).text.utf8, "X");
    eval(&mut vm, "(romacs--status-bar-click 0 'mouse-1)");
    assert_eq!(eval(&mut vm, "clicked"), "x");
}

/// Romacs's own bar draws its native parts from the window and its
/// buffer: the position (a percentage only between the buffer's ends),
/// the region's lines and characters, narrowing and the modified state;
/// the selected window's of a split.
#[test]
fn the_native_parts_read_the_window_and_its_buffer() {
    let mut vm = romacs_lines();
    eval(&mut vm, "(progn (switch-to-buffer (get-buffer-create \"natives\")) (dotimes (n 200) (insert (format \"line %d\\n\" n)))
                     (set-buffer-modified-p nil) (goto-char 1) (forward-line 2) (forward-char 3))");
    let text = |vm: &mut Vm| bar(vm).text.utf8;
    let shown = text(&mut vm);
    assert!(shown.contains("3:3 ") && !shown.contains('%') && !shown.contains("Top"), "{shown:?}");
    assert!(!shown.contains(['\u{F0CFB}', '\u{F054E}']), "{shown:?}");
    eval(&mut vm, "(progn (transient-mark-mode 1) (push-mark (point) t t) (forward-line 2))");
    assert!(text(&mut vm).contains(" 2×11"), "{:?}", text(&mut vm));
    eval(&mut vm, "(progn (deactivate-mark) (narrow-to-region 1 50) (insert \"x\"))");
    let shown = text(&mut vm);
    assert!(shown.contains(" \u{F054E}") && shown.contains(" \u{F0CFB}") && !shown.contains('×'), "{shown:?}");
    eval(&mut vm, "(progn (widen) (goto-char (point-min)) (forward-line 100) (set-window-start nil (point)))");
    let shown = text(&mut vm);
    assert!(shown.contains("101:0 ") && shown.contains('%'), "{shown:?}");
    eval(&mut vm, "(progn (split-window-below) (other-window 1) (switch-to-buffer \"*scratch*\"))");
    let shown = text(&mut vm);
    assert!(shown.contains("*scratch*") && !shown.contains("101:0"), "{shown:?}");
}

/// A bar wider than the frame drops segments by priority, the lowest
/// first, until it fits; the buffer stays. A click's column, counted in
/// what shows, reaches the expanded text's.
#[test]
fn a_full_bar_drops_segments_by_priority() {
    let mut vm = romacs_lines();
    // A name the bar does not cut in its middle.
    eval(&mut vm, "(setq romacs-status-bar-name-width 200)");
    eval(&mut vm, &format!("(rename-buffer \"{}\")", "n".repeat(100)));
    let shown = bar(&mut vm);
    let names: Vec<&str> = shown.marks.segments.iter().map(|s| s.name.as_str()).collect();
    // The mode name has no priority: the position goes, it stays.
    assert!(names.contains(&"buffer") && names.contains(&"major-mode") && !names.contains(&"position"), "{names:?}");
    assert!(shown.text.utf8.chars().count() <= 119, "{:?}", shown.text.utf8);
    // A click reads the bar's text as it shows, segments dropped.
    let length = shown.text.utf8.chars().count();
    assert_eq!(eval(&mut vm, &format!("(length (nth 1 (romacs--status-bar-target {})))", length - 1)), length.to_string());
}

/// A layout host whose rows are 25 pixels, or 5/3 of a face's pixel size
/// past 20.
struct Rows;
impl romacs_vm::LayoutHost for Rows {
    fn measure(&mut self, input: &romacs_layout_input::MeasureInput, _: &dyn romacs_layout_input::Columns) -> Result<romacs_layout_input::Measured, String> {
        let heights: Vec<u32> = input.faces.iter().map(|f| if f.pixel_size <= 20.0 { 25 } else { (f.pixel_size * 5.0 / 3.0).round() as u32 }).collect();
        Ok(romacs_layout_input::Measured { glyphs: input.text.utf8.chars().map(|_| (10, heights[0])).collect(), ascents: input.text.utf8.chars().map(|_| heights[0] * 4 / 5).collect(), face_ascents: heights.iter().map(|h| h * 4 / 5).collect(), face_heights: heights, fallback: input.text.utf8.chars().map(|_| false).collect() })
    }
    fn lay_out(&mut self, frame: &romacs_layout_input::FrameSnapshot, _: &dyn romacs_layout_input::Columns) -> Result<Vec<romacs_vm::WindowEnd>, String> {
        let w = &frame.windows[0].snapshot;
        let len = w.text.utf8.len();
        Ok(vec![romacs_vm::WindowEnd { id: w.id, end: len, visible_end: len, body_height: w.height as f32, rows: vec![], origin_y: 0.0, point: None }])
    }
    fn query(&mut self, view: &dyn romacs_layout_input::TextView, ctx: &romacs_layout_input::WindowCtx<'_>, columns: &dyn romacs_layout_input::Columns, query: romacs_layout_input::Query) -> Result<romacs_layout_input::Reply, String> {
        romacs_layout::LayoutEngine::cells(25, 10).query(view, ctx, columns, query)
    }
}

#[test]
fn a_taller_bar_face_lays_the_frame_out_again_once() {
    let mut vm = session();
    vm.eval_source(&tree_lisp::text("vm/window-change.el")).unwrap();
    vm.set_layout_host(Some(Box::new(Rows)));
    snapshot(&mut vm);
    vm.display_apply_layout(&[]).unwrap();
    eval(&mut vm, "(setq changes 0)");
    eval(&mut vm, "(add-hook 'window-size-change-functions (lambda (_) (setq changes (1+ changes))))");
    assert_eq!(bar(&mut vm).height, 25);
    eval(&mut vm, "(set-face-attribute 'mode-line-active nil :height 300)");
    let shown = bar(&mut vm);
    assert!(shown.height > 25, "{}", shown.height);
    assert_eq!(shown.y, 851 - shown.height);
    assert_eq!(eval(&mut vm, "(window-pixel-height (frame-root-window))"), (851 - shown.height).to_string());
    snapshot(&mut vm);
    snapshot(&mut vm);
    assert_eq!(eval(&mut vm, "changes"), "1");
    // Too tall for a short frame it drops, and back to a line it returns.
    vm.set_frame_geometry(1216, 125, 25, 10).unwrap();
    assert!(vm.frame_snapshot(1216, 125).unwrap().status_bar.is_none());
    eval(&mut vm, "(set-face-attribute 'mode-line-active nil :height 'unspecified)");
    vm.frame_snapshot(1216, 125).unwrap();
    let shown = vm.frame_snapshot(1216, 125).unwrap().status_bar.expect("the bar again");
    assert_eq!((shown.y, shown.height), (125 - 25 - 25, 25));
}

/// `romacs-chrome-bottom' (lisp/ui/romacs-chrome.el): where a layer anchored
/// at the frame's bottom ends, in native pixels: the bar's top, else the
/// mini-window's (grown too), inside the internal border; with a hosted
/// minibuffer the frame's bottom, or the top of its layer while that is
/// shown and reaches below, unless it is the layer being placed.
#[test]
fn layers_end_above_the_bar_and_the_minibuffer() {
    let mut vm = gnu_session();
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../lisp/ui/romacs-chrome.el");
    vm.load_file(&root).unwrap();
    let bottom = |vm: &mut Vm, form: &str| eval(vm, form);
    eval(&mut vm, "(modify-frame-parameters nil '((internal-border-width . 6)))");
    assert_eq!(bottom(&mut vm, "(romacs-chrome-bottom)"), (6 + 864 - 25).to_string());
    eval(&mut vm, "(modify-frame-parameters nil '((romacs-status-bar-lines . 1)))");
    assert_eq!(bottom(&mut vm, "(romacs-chrome-bottom)"), (6 + 864 - 25 - 25).to_string());
    // A mini-window grown to three lines.
    eval(&mut vm, "(setq resize-mini-windows t)");
    eval(&mut vm, "(with-current-buffer (window-buffer (minibuffer-window)) (insert \"a\\nb\\nc\"))");
    vm.frame_snapshot(1216, 876).unwrap();
    assert_eq!(eval(&mut vm, "(window-pixel-height (minibuffer-window))"), "75");
    assert_eq!(bottom(&mut vm, "(romacs-chrome-bottom)"), (6 + 864 - 75 - 25).to_string());
    eval(&mut vm, "(with-current-buffer (window-buffer (minibuffer-window)) (erase-buffer))");
    vm.frame_snapshot(1216, 876).unwrap();
    // A layer hosts the minibuffer: the bar sits at the frame's bottom.
    eval(&mut vm, "(setq c (romacs--create-frame `((parent-frame . ,(selected-frame)) (minibuffer . ,(minibuffer-window)) \
                   (width . (text-pixels . 600)) (height . (text-pixels . 100)) (child-frame-border-width . 1) (left . 100) (top . 780))))");
    eval(&mut vm, "(romacs--host-minibuffer c)");
    eval(&mut vm, "(make-frame-invisible c)");
    assert_eq!(bottom(&mut vm, "(romacs-chrome-bottom)"), (6 + 864 - 25).to_string());
    eval(&mut vm, "(make-frame-visible c)");
    assert_eq!(bottom(&mut vm, "(romacs-chrome-bottom)"), "780");
    assert_eq!(bottom(&mut vm, "(romacs-chrome-bottom nil c)"), (6 + 864 - 25).to_string());
    // Above the bar's top it ends nothing.
    eval(&mut vm, "(set-frame-position c 100 100)");
    assert_eq!(bottom(&mut vm, "(romacs-chrome-bottom)"), (6 + 864 - 25).to_string());
    eval(&mut vm, "(modify-frame-parameters nil '((romacs-status-bar-lines . 0)))");
    assert_eq!(bottom(&mut vm, "(romacs-chrome-bottom)"), (6 + 864).to_string());
}

/// A click on the bar (`romacs--status-bar-click', the column vm-gui maps
/// the pointer to) runs the binding at that column of the shown window's
/// mode line: `%b''s `mode-line-buffer-identification-keymap', a format
/// element's own `local-map', and after another window is selected, that
/// window's.
#[test]
fn a_click_on_the_bar_runs_the_shown_mode_lines_binding() {
    let mut vm = session();
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../lisp/ui/romacs-chrome.el");
    vm.load_file(&root).unwrap();
    eval(&mut vm, "(setq noninteractive nil)");
    eval(&mut vm, "(progn (switch-to-buffer \"other\") (switch-to-buffer \"*scratch*\"))");
    let column = eval(&mut vm, "(string-search \"*scratch*\" (format-mode-line mode-line-format))");
    bar(&mut vm);
    eval(&mut vm, &format!("(romacs--status-bar-click {column} 'mouse-1)"));
    assert_eq!(eval(&mut vm, "(buffer-name (window-buffer))"), "\"other\"");
    eval(&mut vm, "(defvar clicked nil)");
    eval(&mut vm, "(defun bar-map (tag) (let ((m (make-sparse-keymap))) (define-key m [mode-line mouse-1] (lambda () (interactive) (push (list tag (selected-window)) clicked))) m))");
    eval(&mut vm, "(setq-default mode-line-format nil)");
    eval(&mut vm, "(with-current-buffer \"other\" (setq mode-line-format (list \"x\" (propertize \"ab\" 'local-map (bar-map 'one)))))");
    eval(&mut vm, "(setq w1 (selected-window) w2 (split-window-right))");
    eval(&mut vm, "(set-window-buffer w2 (get-buffer-create \"third\"))");
    eval(&mut vm, "(with-current-buffer \"third\" (setq mode-line-format (list (propertize \"cd\" 'keymap (bar-map 'two)))))");
    bar(&mut vm);
    eval(&mut vm, "(romacs--status-bar-click 2 'mouse-1)");
    assert_eq!(eval(&mut vm, "(equal clicked (list (list 'one w1)))"), "t");
    // Column 0 is no element with a map: nothing of ours runs.
    eval(&mut vm, "(romacs--status-bar-click 0 'mouse-1)");
    assert_eq!(eval(&mut vm, "(length clicked)"), "1");
    eval(&mut vm, "(select-window w2)");
    bar(&mut vm);
    eval(&mut vm, "(romacs--status-bar-click 0 'mouse-1)");
    assert_eq!(eval(&mut vm, "(equal (car clicked) (list 'two w2))"), "t");
}

/// The bar's marks under Romacs's mode line (VM2-STATUS-BAR): its
/// segments, the `centre-align' and `right-align' markers, the buffer's
/// pill on `romacs-mode-line-pill''s background, its text in
/// `romacs-mode-line-modified' while the buffer is modified, `%*' drawn
/// as an icon while Romacs Icons is there; `romacs-status-bar-string' is
/// what the bar shows, the right side flush with its right edge.
/// The buffer's pill names the pill's foreground for its text, and the mark
/// stays in its own face for the layout to keep.
#[test]
fn the_buffer_pill_names_its_text_and_leaves_the_mark_its_face() {
    let mut vm = session();
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../lisp/ui");
    for file in ["romacs-layer.el", "romacs-chrome.el", "romacs-icons.el", "romacs-mode-line.el"] {
        vm.load_file(&root.join(file)).unwrap();
    }
    eval(&mut vm, "(progn (setq romacs-icons--font t) (romacs-mode-line-mode 1)
                     (set-face-attribute 'romacs-mode-line-pill nil :background \"#5a1414\" :foreground \"#d4c5a0\")
                     (set-face-attribute 'romacs-mode-line-mark nil :foreground \"#e06c75\")
                     (fundamental-mode))");
    let shown = bar(&mut vm);
    let foreground = |byte: usize| {
        let run = shown.text.face_runs.iter().find(|run| run.bytes.contains(&byte)).expect("a face");
        shown.faces[run.face.0 as usize].foreground
    };
    let buffer = shown.marks.segments.iter().find(|s| s.name == "buffer").unwrap();
    assert_eq!(buffer.pill.and_then(|p| p.foreground), Some([0xd4, 0xc5, 0xa0]), "the text");
    let (mark, _) = shown.text.utf8.char_indices().find(|(_, c)| *c == '\u{FE038}').expect("the mark");
    assert_eq!(foreground(mark), [0xe0, 0x6c, 0x75], "the mark");
}

#[test]
fn the_bar_marks_its_segments_pills_and_icons() {
    let mut vm = session();
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../lisp/ui");
    for file in ["romacs-layer.el", "romacs-chrome.el", "romacs-icons.el", "romacs-mode-line.el"] {
        vm.load_file(&root.join(file)).unwrap();
    }
    eval(&mut vm, "(progn (setq romacs-icons--font t) (romacs-mode-line-mode 1))");
    eval(&mut vm, "(set-face-attribute 'romacs-mode-line-pill nil :background \"#5a1414\" :foreground \"#d4c5a0\")");
    let shown = bar(&mut vm);
    let names: Vec<&str> = shown.marks.segments.iter().map(|s| s.name.as_str()).collect();
    for name in ["buffer", "position", "centre-align", "right-align", "major-mode"] {
        assert!(names.contains(&name), "{name} in {names:?}");
    }
    // The default coding says nothing.
    assert!(!names.contains(&"encoding"), "{names:?}");
    // The buffer's identity on its pill, in the pill's text while unmodified.
    eval(&mut vm, "(set-face-attribute 'romacs-mode-line-modified nil :foreground \"#e0a030\")");
    let buffer = shown.marks.segments.iter().find(|s| s.name == "buffer").unwrap();
    assert_eq!(buffer.pill.map(|p| (p.background, p.foreground)), Some(([0x5a, 0x14, 0x14], Some([0xd4, 0xc5, 0xa0]))));
    assert!(shown.text.utf8[buffer.bytes.clone()].contains("*scratch*"));
    // The unmodified *scratch* shows no modified icon.
    assert!(!shown.text.utf8[buffer.bytes.clone()].contains(['-', '\u{F0CFB}']), "{:?}", shown.text.utf8);
    eval(&mut vm, "(insert \"x\")");
    let shown = bar(&mut vm);
    let buffer = shown.marks.segments.iter().find(|s| s.name == "buffer").unwrap();
    assert_eq!(buffer.pill.and_then(|p| p.foreground), Some([0xe0, 0xa0, 0x30]), "modified");
    assert!(shown.text.utf8[buffer.bytes.clone()].ends_with(" \u{F0CFB}"), "{:?}", shown.text.utf8);
    // The drawn text: the bar's 119 columns, each marker's room in whole
    // cells, the right side at the end.
    let drawn = eval(&mut vm, "(romacs-status-bar-string)");
    let drawn = drawn.trim_matches('"');
    assert_eq!(drawn.chars().count(), 118, "{drawn}");
    let marker = shown.marks.right_align().unwrap();
    let right = shown.text.utf8[marker.end..].to_owned();
    assert!(drawn.ends_with(&right), "{drawn:?} ends with {right:?}");
    // A click right of the marker reaches that element's map: the click's
    // column is the expanded text's index, as the bar's extents give it.
    eval(&mut vm, "(progn (setq noninteractive nil clicked nil)
                     (defvar right-map (let ((m (make-sparse-keymap))) (define-key m [mode-line mouse-1] (lambda () (interactive) (setq clicked 'right))) m))
                     (defvar right-probe (propertize \"RIGHT\" 'local-map right-map))
                     (setopt romacs-status-bar-segments (append romacs-status-bar-segments '((right-probe :var right-probe)))))");
    // The column the GUI maps the pointer to counts what the bar shows.
    let shown = bar(&mut vm);
    let at = shown.text.utf8.find("RIGHT").expect("shown");
    let column = shown.text.utf8[..at].chars().count();
    assert!(shown.marks.right_align().is_some_and(|m| m.end <= at));
    eval(&mut vm, &format!("(romacs--status-bar-click {column} 'mouse-1)"));
    assert_eq!(eval(&mut vm, "clicked"), "right");
    eval(&mut vm, "(setq noninteractive t)");
    // Icons only while wanted: not with `romacs-icons-ascii' or the `text'
    // source, though the font is there, where the modified state shows `*'.
    // An option's change shows when the mode line is updated, as GNU's.
    let modified = |vm: &mut Vm| bar(vm).text.utf8.contains('\u{F0CFB}');
    eval(&mut vm, "(setq romacs-icons-ascii t)");
    assert!(!modified(&mut vm) && bar(&mut vm).text.utf8.contains(" *"));
    eval(&mut vm, "(setq romacs-icons-ascii nil romacs-icons-source 'text)");
    assert!(!modified(&mut vm));
    eval(&mut vm, "(setq romacs-icons-source 'romacs)");
    assert!(modified(&mut vm));
    // Flymake's counts, each after its glyph (error 1, warning 1, note 0),
    // refreshed when flymake reports.
    eval(&mut vm, "(progn (require 'flymake) (setq trusted-content :all)
        (defun mle-backend (report &rest _)
          (funcall report (list (flymake-make-diagnostic (current-buffer) 1 2 :error \"e\")
                                (flymake-make-diagnostic (current-buffer) 1 2 :warning \"w\"))))
        (setq-local flymake-diagnostic-functions '(mle-backend)) (flymake-mode 1) (flymake-start))");
    let shown = bar(&mut vm);
    let diagnostics = shown.marks.segments.iter().find(|s| s.name == "diagnostics").expect("a diagnostics segment");
    let counters = &shown.text.utf8[diagnostics.bytes.clone()];
    assert!(counters.contains('1') && counters.matches('1').count() >= 2, "{counters:?}");
    eval(&mut vm, "(flymake-mode -1)");
    // The state reads in the accent on a band; its pill inverts it.
    eval(&mut vm, "(set-face-attribute 'romacs-pane-focus nil :foreground \"#d48a20\")");
    eval(&mut vm, "(progn (put 'romacs-mode-line-state 'theme-face nil) (romacs-mode-line-pill-faces))");
    assert_eq!(eval(&mut vm, "(face-foreground 'romacs-mode-line-state)"), "\"#d48a20\"");
    eval(&mut vm, "(start-kbd-macro nil)");
    let state = bar(&mut vm).marks.segments.iter().find(|s| s.name == "state").cloned().expect("a state segment");
    eval(&mut vm, "(end-kbd-macro)");
    assert!(state.pill.is_some_and(|p| p.foreground.is_some()), "{state:?}");
}

/// `romacs-status-bar-string' is what the painter places: the host's
/// advances inside the bar's padding, a long text clipped where the bar
/// ends, a right side wider than the bar from its start; a centred zone
/// on the bar's middle, after the left zone where the room is short.
#[test]
fn the_bar_string_follows_the_painter() {
    let mut vm = session();
    vm.set_layout_host(Some(Box::new(Rows)));
    vm.set_frame_geometry(120, 876, 25, 10).unwrap();
    vm.frame_snapshot(120, 876).unwrap();
    vm.display_apply_layout(&[]).unwrap();
    let shows = |vm: &mut Vm| { vm.frame_snapshot(120, 876).unwrap(); eval(vm, "(romacs-status-bar-string)") };
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../lisp/ui/romacs-chrome.el");
    vm.load_file(&root).unwrap();
    // 120 pixels less 12 of padding at either end: 9 cells of 10.
    eval(&mut vm, "(setq mode-line-format (make-string 300 ?x))");
    assert_eq!(shows(&mut vm), format!("{:?}", "x".repeat(9)));
    // The zones of Romacs's own line: each list's elements, a marker's
    // space before the centre and the right.
    for file in ["romacs-layer.el", "romacs-icons.el", "romacs-mode-line.el"] {
        vm.load_file(&root.with_file_name(file)).unwrap();
    }
    eval(&mut vm, "(progn (kill-local-variable 'mode-line-format) (romacs-mode-line-mode 1))");
    let zoned = |l: &str, c: &str, r: &str| format!("(setopt romacs-status-bar-segments (list {l:?} 'centre-align {c:?} 'right-align {r:?}))");
    eval(&mut vm, &zoned("L", "", &"R".repeat(30)));
    assert_eq!(shows(&mut vm), format!("{:?}", "R".repeat(9)));
    eval(&mut vm, &zoned("LL", "", "RRR"));
    assert_eq!(shows(&mut vm), format!("{:?}", format!("LL{}RRR", " ".repeat(4))));
    // A left side longer than the expansion keeps of it leaves the right
    // side whole.
    eval(&mut vm, &zoned(&"L".repeat(60), "", "RRR"));
    assert_eq!(shows(&mut vm), format!("{:?}", format!("{}RRR", "L".repeat(6))));
    // The centre on the bar's middle; with no room for the gaps either
    // side of it, after the left.
    eval(&mut vm, &zoned("L", "C", "R"));
    assert_eq!(shows(&mut vm), format!("{:?}", "L   C   R"));
    eval(&mut vm, &zoned("LLL", "CC", "RRR"));
    assert_eq!(shows(&mut vm), format!("{:?}", "LLLCC RRR"));
    // An empty centre: its room is counted once.
    eval(&mut vm, &zoned("LL", "", "RR"));
    assert_eq!(shows(&mut vm), format!("{:?}", "LL     RR"));
    // A left side clipped: the centre shows nothing, no room past the bar.
    eval(&mut vm, &zoned(&"L".repeat(60), "C", "R"));
    assert_eq!(shows(&mut vm), format!("{:?}", format!("{}R", "L".repeat(8))));
}

/// A buffer's `face-remapping-alist' remaps its bands' faces: the bar's
/// base face while the bar shows that buffer's line (its last expansion
/// is not reused), and its window's header line.
#[test]
fn a_buffers_face_remapping_reaches_its_bands() {
    let mut vm = session();
    let base = |b: &romacs_layout_input::StatusBarSnapshot| b.faces[b.face.0 as usize].background;
    let plain = base(&bar(&mut vm));
    eval(&mut vm, "(progn (setq header-line-format \"head\")
                     (setq-local face-remapping-alist
                       (list '(mode-line-active (:background \"#123456\"))
                             (list (if (facep 'header-line-active) 'header-line-active 'header-line) '(:background \"#654321\")))))");
    let remapped = base(&bar(&mut vm));
    assert_ne!(plain, [0x12, 0x34, 0x56]);
    assert_eq!(remapped, [0x12, 0x34, 0x56], "the bar's face follows the buffer's remapping");
    let id = window_id(&mut vm, "(selected-window)");
    let frame = snapshot(&mut vm);
    let w = &frame.windows.iter().find(|w| w.snapshot.id == id).unwrap().snapshot;
    assert_eq!(w.header_line.as_ref().map(|h| h.utf8.as_str()), Some("head"));
    assert_eq!(w.faces[w.header_line_face.0 as usize].background, [0x65, 0x43, 0x21], "the header line's face follows it too");
    // Undone, the bar's face is the theme's again.
    eval(&mut vm, "(kill-local-variable 'face-remapping-alist)");
    assert_eq!(base(&bar(&mut vm)), plain);
    // A remapping of the parent faces alone reaches the faces that inherit
    // them, as pinned GNU's (merge_named_face reads the remapping: there,
    // `mode-line' and `header-line' at :height 2.0 grow both bands from 20
    // to 38 pixels, as their `-active' faces would). The default theme's
    // `-active' faces only inherit, so a package's remapping of `mode-line'
    // (`face-remap-add-relative') reaches the bar.
    eval(&mut vm, "(progn (face-remap-add-relative 'mode-line :background \"#123456\")
                     (face-remap-add-relative 'header-line :background \"#654321\"))");
    let faces = eval(&mut vm, "(list (face-attribute 'mode-line-active :inherit) (face-attribute 'mode-line-active :background))");
    assert_eq!(base(&bar(&mut vm)), [0x12, 0x34, 0x56], "`mode-line' reaches `mode-line-active' {faces}");
    let frame = snapshot(&mut vm);
    let w = &frame.windows.iter().find(|w| w.snapshot.id == id).unwrap().snapshot;
    assert_eq!(w.faces[w.header_line_face.0 as usize].background, [0x65, 0x43, 0x21], "`header-line' reaches `header-line-active'");
}

/// A window system that answers nothing: enough to attach one.
struct NoDisplay;
impl romacs_vm::DisplayHost for NoDisplay {
    fn window_system(&self) -> &str { "pgtk" }
    fn display_name(&self) -> String { String::new() }
    fn list_fonts(&mut self, _: &romacs_vm::FontQuery) -> Vec<romacs_vm::FontEntity> { vec![] }
    fn font_families(&mut self) -> Vec<String> { vec![] }
    fn open_font(&mut self, _: &romacs_vm::FontEntity, _: i64) -> Option<romacs_vm::OpenedFont> { None }
    fn char_font(&mut self, _: &romacs_vm::FaceFont, _: char) -> Option<(romacs_vm::OpenedFont, u32)> { None }
}

/// The bar's click target survives a collection, and a display detached or
/// replaced forgets it with the band and the bar's expansion: a click finds
/// nothing until the bar is painted again.
#[test]
fn a_display_change_forgets_the_bars_click_target() {
    let mut vm = session();
    eval(&mut vm, "(setq mode-line-format '(\"main %b\"))");
    let target = "(let ((target (romacs--status-bar-target 5))) (and target (windowp (nth 0 target)) (= (aref (nth 1 target) (nth 2 target)) ?*)))";
    bar(&mut vm);
    eval(&mut vm, "(garbage-collect)");
    assert_eq!(eval(&mut vm, target), "t", "painted, a click finds its window");
    vm.set_display_host(None);
    assert_eq!(eval(&mut vm, "(romacs--status-bar-target 5)"), "nil", "detached, nothing");
    vm.set_display_host(Some(Box::new(NoDisplay)));
    assert_eq!(eval(&mut vm, "(romacs--status-bar-target 5)"), "nil", "attached, not yet painted");
    assert!(vm.open_display(), "the new display opens");
    bar(&mut vm);
    assert_eq!(eval(&mut vm, target), "t", "painted again, found again");
}

/// A face the bar's own Lisp changes (a mode-line `:eval') lets the face
/// tables go while the bar still uses the one it selected before that Lisp
/// ran: that frame keeps the table's faces, the next shows the change. So
/// does the tab bar's Lisp, even when it builds the status bar's line
/// inside it, which selects a table of its own (lanes/s2-send S8d).
#[test]
fn a_face_the_bars_own_lisp_changes_paints_once_it_ran() {
    let mut vm = session();
    let z_face = |shown: &romacs_layout_input::StatusBarSnapshot| {
        let at = shown.text.utf8.find('z').expect("z shown");
        let run = shown.text.face_runs.iter().find(|run| run.bytes.contains(&at)).expect("a run for the coloured face");
        shown.faces[run.face.0 as usize].foreground
    };
    eval(&mut vm, r##"(progn (defface coloured-face '((t :foreground "#0000ff")) "c")
                             (set-face-attribute 'mode-line-active nil :background "#111111")
                             (setq mode-line-format (list (propertize "z" 'face 'coloured-face))))"##);
    // The table the bar selects has both faces realized.
    bar(&mut vm);
    eval(&mut vm, r##"(setq mode-line-format
                            '(:eval (progn (set-face-attribute 'mode-line-active nil :background "#abcdef")
                                           (propertize "z" 'face 'coloured-face))))"##);
    let changing = bar(&mut vm);
    assert_eq!(changing.faces[changing.face.0 as usize].background, [0x11, 0x11, 0x11], "the frame whose Lisp changed it");
    assert_eq!(z_face(&changing), [0, 0, 255]);
    let next = bar(&mut vm);
    assert_eq!(next.faces[next.face.0 as usize].background, [0xab, 0xcd, 0xef], "the next frame");
    assert_eq!(z_face(&next), [0, 0, 255]);

    eval(&mut vm, r##"(progn (setq mode-line-format "x")
                             (defface tab-face '((t :foreground "#010101")) "t")
                             (setq tab-row (propertize "tab" 'face 'tab-face))
                             (defalias 'romacs--tab-bar-string (lambda () tab-row))
                             (modify-frame-parameters nil '((tab-bar-lines . 1))))"##);
    let tab_face = |vm: &mut Vm| {
        let tabs = snapshot(vm).tab_bar.expect("a tab bar");
        let run = tabs.text.face_runs.first().expect("a run for the tab's face");
        tabs.faces[run.face.0 as usize].foreground
    };
    assert_eq!(tab_face(&mut vm), [1, 1, 1]);
    eval(&mut vm, r##"(defalias 'romacs--tab-bar-string
                        (lambda () (set-face-attribute 'tab-face nil :foreground "#030303")
                                   (romacs--status-bar-text)
                                   tab-row))"##);
    assert_eq!(tab_face(&mut vm), [1, 1, 1], "the frame whose Lisp changed it");
    assert_eq!(tab_face(&mut vm), [3, 3, 3], "the next frame");
}

/// `force-mode-line-update' without ALL updates the current buffer's mode
/// line only, as GNU's: in a buffer no window shows (eldoc's documentation
/// buffer, from its idle timer) the bar's key stays and the frame on screen
/// stays current, with no expansion. In the bar owner's buffer, or with
/// ALL, the bar is stale and the next frame shows what changed; so does a
/// new `mode-line-format'. A window's header line is its own band: stale.
#[test]
fn a_mode_line_update_for_a_hidden_buffer_leaves_the_frame_current() {
    let mut vm = session();
    eval(&mut vm, "(setq mode-line-format '(\"line \" (:eval (or bar-word \"one\")))) (defvar bar-word nil)");
    let publish = |vm: &mut Vm| {
        let shown = snapshot(vm);
        let accepted = vm.display_acceptance(Some(&shown)).unwrap();
        (shown, accepted)
    };
    let stale = |vm: &mut Vm, form: &str, shown: &romacs_layout_input::FrameSnapshot, accepted: &romacs_vm::DisplayAcceptance| {
        eval(vm, form);
        vm.display_stale(shown, accepted).unwrap()
    };
    let (shown, accepted) = publish(&mut vm);
    assert_eq!(vm.display_stale(&shown, &accepted).unwrap(), romacs_vm::Staleness::Current);
    let evals = vm.mode_line_evals();
    let hidden = "(with-current-buffer (get-buffer-create \" *doc*\") (setq bar-word \"hidden\") (force-mode-line-update))";
    assert_eq!(stale(&mut vm, hidden, &shown, &accepted), romacs_vm::Staleness::Current);
    assert_eq!(vm.mode_line_evals(), evals, "no expansion");
    for form in ["(setq bar-word \"two\") (force-mode-line-update)", "(with-current-buffer \" *doc*\" (force-mode-line-update t))"] {
        let (shown, accepted) = publish(&mut vm);
        assert_eq!(stale(&mut vm, form, &shown, &accepted), romacs_vm::Staleness::Outdated("status bar"), "{form}");
    }
    assert!(bar(&mut vm).text.utf8.contains("line two"), "the next frame shows it");
    let (shown, accepted) = publish(&mut vm);
    // A new format is stale by its watcher's invalidation first.
    assert!(stale(&mut vm, "(setq mode-line-format \"other\")", &shown, &accepted).is_stale());
    assert!(bar(&mut vm).text.utf8.contains("other"));
    let (shown, accepted) = publish(&mut vm);
    assert!(stale(&mut vm, "(setq header-line-format \"head\") (force-mode-line-update)", &shown, &accepted).is_stale());
}

/// V21R Rust status bar contracts: zero Lisp evaluation per cursor move,
/// buffer-local `mode-line-format' nil hides the bar, custom buffer-local
/// format caches across cursor moves, `:var' and `:function :on' segments
/// invalidate only on their triggers, and `global-mode-string' `:eval'
/// (jabber-modeline pattern) updates on `force-mode-line-update' only.
#[test]
fn v21r_bar_contracts_and_zero_eval_on_motion() {
    let mut vm = romacs_lines();
    eval(&mut vm, "(progn (switch-to-buffer (get-buffer-create \"v21r\")) (insert \"one two\\nthree four\\nfive\\n\") (goto-char 1))");
    bar(&mut vm);
    // 1. Zero mode-line evals across C-f motion with full bar + jabber-style global-mode-string.
    eval(&mut vm, "(progn (defvar j-status \"Online\") (defvar j-runs 0)
                     (setq global-mode-string '(\"\" (:eval (progn (setq j-runs (1+ j-runs)) (concat \" [\" j-status \"]\"))))))");
    assert!(bar(&mut vm).text.utf8.contains("[Online]"));
    let runs_before: i64 = eval(&mut vm, "j-runs").parse().unwrap();
    let evals_before = vm.mode_line_evals();
    for _ in 0..5 {
        eval(&mut vm, "(forward-char 1)");
        bar(&mut vm);
    }
    assert_eq!(eval(&mut vm, "j-runs").parse::<i64>().unwrap(), runs_before, "jabber :eval must not run on C-f");
    assert_eq!(vm.mode_line_evals(), evals_before, "zero mode_line_evals on C-f");
    eval(&mut vm, "(progn (setq j-status \"Away\") (force-mode-line-update t))");
    assert!(bar(&mut vm).text.utf8.contains("[Away]"));
    eval(&mut vm, "(setq global-mode-string nil)");
    // 2. Buffer-local mode-line-format nil hides the bar.
    eval(&mut vm, "(setq-local mode-line-format nil)");
    assert!(snapshot(&mut vm).status_bar.is_none(), "nil hides the bar");
    // 3. Buffer-local custom mode-line-format formats fresh on each redisplay (tracks point/%l/%c/:eval).
    eval(&mut vm, "(progn (defvar c-runs 0) (setq-local mode-line-format '(\"CUST:%l:%c \" (:eval (progn (setq c-runs (1+ c-runs)) (format \"p%d\" (point)))))))");
    assert_eq!(bar(&mut vm).text.utf8, "CUST:1:5 p6");
    let c0: i64 = eval(&mut vm, "c-runs").parse().unwrap();
    eval(&mut vm, "(forward-char 2)");
    assert_eq!(bar(&mut vm).text.utf8, "CUST:1:7 p8", "custom format updates %l:%c and :eval on motion");
    assert!(eval(&mut vm, "c-runs").parse::<i64>().unwrap() > c0);
    eval(&mut vm, "(kill-local-variable 'mode-line-format)");
    // 4. User :var and :function :on segments invalidate on their variable/hook only.
    eval(&mut vm, "(progn (defvar u-var \"V1\") (defvar u-src \"S1\") (defvar u-calls 0)
                     (defun u-fn () (setq u-calls (1+ u-calls)) (concat \" F:\" u-src))
                     (setopt romacs-status-bar-segments (append romacs-status-bar-segments '((uv :var u-var) (uf :function u-fn :on (u-src))))))");
    let shown = bar(&mut vm).text.utf8;
    assert!(shown.contains("V1") && shown.contains(" F:S1"), "{shown:?}");
    let u0: i64 = eval(&mut vm, "u-calls").parse().unwrap();
    eval(&mut vm, "(forward-char 1)");
    bar(&mut vm);
    assert_eq!(eval(&mut vm, "u-calls").parse::<i64>().unwrap(), u0, ":function does not run on C-f");
    eval(&mut vm, "(setq u-var \"V2\" u-src \"S2\")");
    let shown = bar(&mut vm).text.utf8;
    assert!(shown.contains("V2") && shown.contains(" F:S2"), "{shown:?}");
    // 5. VC, mode-line-process, and minor-modes segment.
    eval(&mut vm, "(progn (setq vc-mode \" Git-main\" mode-line-process \":run\" minor-mode-alist '((t \" Min\")))
                     (setopt romacs-status-bar-segments (append romacs-status-bar-segments '(minor-modes))))");
    let shown = bar(&mut vm).text.utf8;
    assert!(shown.contains("main") && !shown.contains("Git-") && shown.contains(":run") && shown.contains(" Min"), "{shown:?}");
}

/// S1: Ediff wraps `mode-line-format' around `romacs-mode-line-format';
/// expanding the marker must format the active window without re-entering
/// `status_bar_snapshot' or clobbering outer root slots (also under GC).
#[test]
fn s1_ediff_wrapped_marker_does_not_reenter_or_clobber_selection() {
    let mut vm = romacs_lines();
    eval(&mut vm, "(progn (switch-to-buffer (get-buffer-create \"ediff-a\")) (insert \"alpha\\n\")
                     (let ((w2 (split-window-right))) (with-selected-window w2 (switch-to-buffer (get-buffer-create \"ediff-b\")) (insert \"beta\\n\")))
                     (setq-local mode-line-format (list \"Ediff \" romacs-mode-line-format)))");
    vm.set_gc_stress(1);
    let shown = bar(&mut vm).text.utf8;
    vm.set_gc_stress(0);
    assert!(shown.starts_with("Ediff ") && shown.contains("ediff-a"), "{shown:?}");
    assert_eq!(eval(&mut vm, "(buffer-name (window-buffer (selected-window)))"), "\"ediff-a\"");
    // Direct format-mode-line on another window formats that window's buffer.
    let other = eval(&mut vm, "(let ((noninteractive nil)) (format-mode-line romacs-mode-line-format nil (next-window)))");
    assert!(other.contains("ediff-b") && !other.contains("ediff-a"), "{other:?}");
}

/// S2: Compatibility cache keys on window identity (which-func across two
/// splits of the same buffer) and custom-format key includes owner geometry
/// so a height-only resize refreshes `%p'.
#[test]
fn s2_compat_cache_tracks_window_and_custom_format_tracks_height() {
    let mut vm = romacs_lines();
    eval(&mut vm, "(progn (switch-to-buffer (get-buffer-create \"wf\"))
                     (dotimes (i 30) (insert (format \"line %d\\n\" i))) (goto-char 1)
                     (defvar wf-w1 (selected-window))
                     (defvar wf-w2 (split-window-right))
                     (setq mode-line-misc-info '((:eval (if (eq (selected-window) wf-w1) \" FN-A\" \" FN-B\")))))");
    assert!(bar(&mut vm).text.utf8.contains("FN-A"));
    eval(&mut vm, "(select-window wf-w2)");
    assert!(bar(&mut vm).text.utf8.contains("FN-B"), "split switch must not reuse other window's compat band");
    eval(&mut vm, "(progn (delete-other-windows) (setq-local mode-line-format \"POS:%p\"))");
    let tall = vm.frame_snapshot(1216, 1200).unwrap().status_bar.unwrap().text.utf8;
    let short = vm.frame_snapshot(1216, 300).unwrap().status_bar.unwrap().text.utf8;
    assert_ne!(tall, short, "height-only resize must refresh custom %p: tall={tall:?} short={short:?}");
}

/// S3: Process status transitions invalidate both `LineKey' and the cached
/// `mode-line-process' band (Comint `:%s'), and native fallback matches `process-status'.
#[test]
fn s3_process_status_transitions_invalidate_bar() {
    let mut vm = romacs_lines();
    eval(&mut vm, "(progn (setq delete-exited-processes nil)
                     (switch-to-buffer (get-buffer-create \"comint-b\"))
                     (setq-local mode-line-process (list (propertize \":%s\" 'help-echo \"Process status\")))
                     (defvar s3-p (start-process \"s3\" (current-buffer) \"sh\" \"-c\" \"sleep 0.15\"))
                     (set-process-sentinel s3-p #'ignore))");
    let running = bar(&mut vm).text.utf8;
    assert!(running.contains(":run"), "expected :run while live, got {running:?}");
    eval(&mut vm, "(while (eq (process-status s3-p) 'run) (accept-process-output s3-p 0.05))");
    let exited = bar(&mut vm).text.utf8;
    assert!(exited.contains(":exit"), "expected :exit after process exits without force-mode-line-update, got {exited:?}");
    // Native fallback (mode-line-process nil) also uses process-status semantics.
    eval(&mut vm, "(setq-local mode-line-process nil)");
    let fallback = bar(&mut vm).text.utf8;
    assert!(fallback.contains(":exit"), "native fallback should show :exit, got {fallback:?}");
    eval(&mut vm, "(delete-process s3-p)");
    let gone = bar(&mut vm).text.utf8;
    assert!(!gone.contains(":exit"), "deleted process should disappear from native fallback: {gone:?}");
}

/// S4: Flymake foreign diagnostics published into another open buffer (header)
/// refresh that buffer's status bar on publish and clear.
#[test]
fn s4_flymake_foreign_diagnostics_refresh_header_buffer() {
    let mut vm = romacs_lines();
    let dir = std::env::temp_dir().join(format!("romacs-s4-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let (c_file, h_file) = (dir.join("a.c"), dir.join("a.h"));
    std::fs::write(&c_file, "#include \"a.h\"\nint x;\n").unwrap();
    std::fs::write(&h_file, "int bad;\n").unwrap();
    eval(&mut vm, &format!("(progn (require 'flymake) (setq trusted-content :all)
        (defvar s4-h (find-file-noselect {:?}))
        (defvar s4-c (find-file-noselect {:?}))
        (defvar s4-emit t)
        (defun s4-backend (report &rest _)
          (funcall report (when s4-emit (list (flymake-make-diagnostic s4-h 1 4 :error \"hdr err\")))))
        (with-current-buffer s4-h (flymake-mode 1))
        (switch-to-buffer s4-c)
        (setq-local flymake-diagnostic-functions '(s4-backend))
        (flymake-mode 1) (flymake-start))",
        h_file.to_str().unwrap(), c_file.to_str().unwrap()));
    eval(&mut vm, "(switch-to-buffer s4-h)");
    let with_err = bar(&mut vm).text.utf8;
    assert!(with_err.contains("1") && with_err.contains("a.h"), "header should show foreign error count: {with_err:?}");
    eval(&mut vm, "(with-current-buffer s4-c (setq s4-emit nil) (flymake-start))");
    let cleared = bar(&mut vm).text.utf8;
    assert!(!cleared.contains("100") && cleared.matches('0').count() >= 3, "header should clear foreign error count: {cleared:?}");
    eval(&mut vm, "(progn (with-current-buffer s4-c (flymake-mode -1) (kill-buffer)) (with-current-buffer s4-h (flymake-mode -1) (kill-buffer)))");
    std::fs::remove_dir_all(&dir).ok();
}

/// S5: `jabber-mode-line-presence-update' requests a global mode-line update
/// so `global-mode-string' refreshes when presence changes.
#[test]
fn s5_jabber_presence_update_invalidates_bar() {
    let mut vm = romacs_lines();
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    eval(&mut vm, &format!("(add-to-list 'load-path {:?})", root.join("lisp/packages/jabber").to_str().unwrap()));
    eval(&mut vm, "(progn
        (defvar jabber-connections '(conn))
        (defvar jabber-disconnecting nil)
        (defvar jabber-current-show \"\")
        (defvar jabber-presence-strings '((\"\" . \"Online\") (\"away\" . \"Away\")))
        (defvar jabber-activity-mode-string \"\")
        (defvar jabber-modeline-mode t)
        (require 'jabber-modeline)
        (setq jabber-modeline-sections '(presence))
        (setq global-mode-string (list jabber-modeline--eval-form))
        (jabber-mode-line-presence-update))");
    assert!(bar(&mut vm).text.utf8.contains("Online"));
    eval(&mut vm, "(progn (setq jabber-current-show \"away\") (jabber-mode-line-presence-update))");
    let after = bar(&mut vm).text.utf8;
    assert!(after.contains("Away"), "presence change must invalidate global-mode cache: {after:?}");
}

/// S6: Plural `-hooks' trigger names wire as hooks, and `:local nil` segments
/// invalidate globally when fired from a hidden buffer.
#[test]
fn s6_plural_hooks_and_global_segment_invalidation() {
    let mut vm = romacs_lines();
    eval(&mut vm, "(progn (defvar s6-hooks nil) (defvar s6-state \"init\")
        (switch-to-buffer (get-buffer-create \"s6-vis\"))
        (setopt romacs-status-bar-segments
                (append romacs-status-bar-segments
                        '((s6g :function (lambda () (concat \" G:\" s6-state)) :on (s6-hooks) :local nil)))))");
    assert!(bar(&mut vm).text.utf8.contains("G:init"));
    eval(&mut vm, "(with-current-buffer (get-buffer-create \" *s6-hidden*\") (setq s6-state \"done\") (run-hooks 's6-hooks))");
    let after = bar(&mut vm).text.utf8;
    assert!(after.contains("G:done"), "global segment fired in hidden buffer must refresh visible bar: {after:?}");
}

/// S7 & GC-safe click: non-ASCII/tab column uses owner's `tab-width' while
/// minibuffer is active, `find-file-literally' (unibyte) shows modified pill,
/// and clicking after compacting GC uses the live window buffer.
#[test]
fn s7_owner_width_rule_unibyte_modified_and_gc_safe_click() {
    let mut vm = romacs_lines();
    let dir = std::env::temp_dir().join(format!("romacs-s7-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let lit = dir.join("lit.bin");
    std::fs::write(&lit, "hello\n").unwrap();
    // 1. Owner buffer tab-width 4 while minibuffer (tab-width 8) is current.
    eval(&mut vm, "(progn (switch-to-buffer (get-buffer-create \"tw4\"))
                     (setq-local tab-width 4) (insert \"\\tx\") (goto-char 2)
                     (defvar s7-owner (selected-window))
                     (setq romacs--minibuf-level 1 romacs--minibuf-selected-window s7-owner)
                     (select-window (minibuffer-window)) (setq-local tab-width 8))");
    let shown = bar(&mut vm).text.utf8;
    assert!(shown.contains("1:4 "), "expected owner tab-width 4 column, got {shown:?}");
    eval(&mut vm, "(progn (setq romacs--minibuf-level 0) (select-window s7-owner))");
    // 2. find-file-literally (ByteBuffer) shows modified pill on edit.
    eval(&mut vm, &format!("(switch-to-buffer (find-file-literally {:?}))", lit.to_str().unwrap()));
    let clean_pill = bar(&mut vm).marks.segments.into_iter().find(|s| s.name == "buffer").and_then(|s| s.pill).unwrap();
    eval(&mut vm, "(insert \"!\")");
    let mod_pill = bar(&mut vm).marks.segments.into_iter().find(|s| s.name == "buffer").and_then(|s| s.pill).unwrap();
    assert_ne!(clean_pill.foreground, mod_pill.foreground, "find-file-literally edit must mark buffer pill modified");
    // 3. Click after compacting GC resolves live buffer safely.
    eval(&mut vm, "(garbage-collect)");
    let click = eval(&mut vm, "(let* ((t0 (romacs--status-bar-target 1)) (s (cadr t0)) (pos (string-search \"lit.bin\" s)))
                                 (and (consp t0) (window-live-p (car t0)) pos (not (null (get-text-property pos 'local-map s)))))");
    assert_eq!(click, "t");
    eval(&mut vm, "(progn (set-buffer-modified-p nil) (kill-buffer))");
    std::fs::remove_dir_all(&dir).ok();
}

/// R2-1: Ediff wrapping `romacs-mode-line-format' splices rendered pieces directly
/// without reparsing `%` (so `NN%` is preserved) and keeps click properties
/// (such as `which-func''s `local-map' and `help-echo').
#[test]
fn r2_1_ediff_marker_splices_without_reparse_and_keeps_clicks() {
    let mut vm = romacs_lines();
    eval(&mut vm, "(progn (switch-to-buffer (get-buffer-create \"ed-pct\"))
        (dotimes (i 120) (insert (format \"line %d\\n\" i)))
        (goto-char (point-min)) (forward-line 40) (set-window-start (selected-window) (point))
        (defvar ed-wf-map (let ((m (make-sparse-keymap))) (define-key m [mode-line mouse-1] #'ignore) m))
        (setq mode-line-misc-info (list (propertize \"[my-fn]\" 'face 'bold 'local-map ed-wf-map 'help-echo \"fn tip\")))
        (setq-local mode-line-format (list \" A: \" romacs-mode-line-format)))");
    let shown = bar(&mut vm).text.utf8;
    assert!(shown.starts_with(" A: "), "{shown:?}");
    assert!(shown.contains('%') && shown.contains("[my-fn]"), "percent and which-func must survive splice: {shown:?}");
    let click = eval(&mut vm, "(let* ((t0 (romacs--status-bar-target 1)) (s (cadr t0)) (pos (string-search \"[my-fn]\" s)))
        (list (not (null (string-search \"%\" s))) (and pos (eq (get-text-property pos 'local-map s) ed-wf-map))
              (and pos (equal (get-text-property pos 'help-echo s) \"fn tip\"))))");
    assert_eq!(click, "(t t t)");
    let fml = eval(&mut vm, "(let* ((noninteractive nil) (s (format-mode-line mode-line-format)) (pos (string-search \"[my-fn]\" s)))
        (list (not (null (string-search \"%\" s))) (and pos (eq (get-text-property pos 'local-map s) ed-wf-map))))");
    assert_eq!(fml, "(t t)");
}

/// R2-2: `window_line' captures the non-selected owner window's point BEFORE
/// switching `frame.selected', uses it for the entire nested expansion, and
/// restores the selected window's buffer point afterwards.
#[test]
fn r2_2_temporary_selection_preserves_owner_window_point() {
    let mut vm = romacs_lines();
    eval(&mut vm, "(progn (switch-to-buffer (get-buffer-create \"same-buf\"))
        (dotimes (i 40) (insert (format \"row %d\\n\" i)))
        (defvar r2-w1 (selected-window))
        (defvar r2-w2 (split-window-right))
        (set-window-buffer r2-w2 (current-buffer))
        (goto-char (point-min)) (forward-line 24)
        (set-window-point r2-w1 (point))
        (select-window r2-w2) (goto-char (point-min))
        (setq-local mode-line-format (list \"L%l:\" '(:eval (format \"P%d \" (line-number-at-pos))) romacs-mode-line-format))
        ;; Minibuffer active with owner = r2-w1 (line 25) while buffer point is at r2-w2 (line 1).
        (setq romacs--minibuf-level 1 romacs--minibuf-selected-window r2-w1)
        (select-window (minibuffer-window)))");
    let shown = bar(&mut vm).text.utf8;
    assert!(shown.starts_with("L25:P25 "), "owner window point (line 25) must govern %l and :eval: {shown:?}");
    assert!(shown.contains("25:0 "), "nested native bar must also see line 25: {shown:?}");
    eval(&mut vm, "(progn (setq romacs--minibuf-level 0) (select-window r2-w2))");
    assert_eq!(eval(&mut vm, "(line-number-at-pos)"), "1", "selected window's buffer point must be restored");
}

/// R2-3: Disabling `flymake-mode' in a C buffer clears foreign diagnostics in an
/// open header via `flymake--clear-foreign-diags' and updates the exact count to 0.
#[test]
fn r2_3_flymake_teardown_clears_foreign_header_count() {
    let mut vm = romacs_lines();
    let dir = std::env::temp_dir().join(format!("romacs-r2-3-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let (c_file, h_file) = (dir.join("m.c"), dir.join("m.h"));
    std::fs::write(&c_file, "#include \"m.h\"\nint x;\n").unwrap();
    std::fs::write(&h_file, "int err_here;\n").unwrap();
    eval(&mut vm, &format!("(progn (require 'flymake) (setq trusted-content :all)
        (defvar r23-h (find-file-noselect {:?}))
        (defvar r23-c (find-file-noselect {:?}))
        (defun r23-backend (report &rest _)
          (funcall report (list (flymake-make-diagnostic r23-h 1 4 :error \"hdr\"))))
        (with-current-buffer r23-h (flymake-mode 1))
        (switch-to-buffer r23-c)
        (setq-local flymake-diagnostic-functions '(r23-backend))
        (flymake-mode 1) (flymake-start))",
        h_file.to_str().unwrap(), c_file.to_str().unwrap()));
    eval(&mut vm, "(switch-to-buffer r23-h)");
    let diag_text = |vm: &mut Vm| {
        let shown = bar(vm);
        let seg = shown.marks.segments.iter().find(|s| s.name == "diagnostics").expect("diagnostics segment");
        shown.text.utf8[seg.bytes.clone()].chars().filter(|c| c.is_ascii_digit()).collect::<String>()
    };
    assert_eq!(diag_text(&mut vm), "100", "header must show 1 error, 0 warnings, 0 notes");
    eval(&mut vm, "(with-current-buffer r23-c (flymake-mode -1))");
    assert_eq!(diag_text(&mut vm), "000", "disabling flymake in C buffer must clear foreign count in header to 000");
    eval(&mut vm, "(progn (with-current-buffer r23-c (kill-buffer)) (with-current-buffer r23-h (flymake-mode -1) (kill-buffer)))");
    std::fs::remove_dir_all(&dir).ok();
}

/// R2-4: Global write to a watched variable refreshes buffer-local `:function'
/// segments in every buffer that has one, and refreshes `:local nil' once.
#[test]
fn r2_4_global_variable_trigger_refreshes_all_locals_and_global_once() {
    let mut vm = romacs_lines();
    eval(&mut vm, "(progn (defvar r24-v \"A\") (defvar r24-gcalls 0)
        (defvar r24-b1 (get-buffer-create \"r24-1\"))
        (defvar r24-b2 (get-buffer-create \"r24-2\"))
        (setopt romacs-status-bar-segments
                (append romacs-status-bar-segments
                        '((r24l :function (lambda () (concat \" L:\" (buffer-name) \"=\" r24-v)) :on (r24-v) :local t)
                          (r24g :function (lambda () (setq r24-gcalls (1+ r24-gcalls)) (concat \" G:\" r24-v)) :on (r24-v) :local nil)))))");
    eval(&mut vm, "(switch-to-buffer r24-b1)");
    assert!(bar(&mut vm).text.utf8.contains("L:r24-1=A"));
    eval(&mut vm, "(switch-to-buffer r24-b2)");
    assert!(bar(&mut vm).text.utf8.contains("L:r24-2=A"));
    let g0: i64 = eval(&mut vm, "r24-gcalls").parse().unwrap();
    eval(&mut vm, "(setq-default r24-v \"B\")");
    assert_eq!(eval(&mut vm, "r24-gcalls").parse::<i64>().unwrap(), g0 + 1, "global segment must refresh exactly once");
    assert!(bar(&mut vm).text.utf8.contains("L:r24-2=B") && bar(&mut vm).text.utf8.contains("G:B"));
    eval(&mut vm, "(switch-to-buffer r24-b1)");
    assert!(bar(&mut vm).text.utf8.contains("L:r24-1=B"), "other buffer's local segment must also refresh on global write");
}

/// R2-5: `ielm-change-working-buffer' (`C-c C-b`) calls `force-mode-line-update'
/// so IELM's cached `mode-line-process' immediately reflects the new working buffer.
#[test]
fn r2_5_ielm_change_working_buffer_updates_status_bar() {
    let mut vm = romacs_lines();
    eval(&mut vm, "(progn (require 'ielm)
        (defvar r25-b1 (get-buffer-create \"ielm-w1\"))
        (defvar r25-b2 (get-buffer-create \"ielm-w2\"))
        (switch-to-buffer (get-buffer-create \"*ielm-test*\"))
        (setq-local ielm-working-buffer r25-b1)
        (setq-local mode-line-process '(\":%s on \" (:eval (buffer-name ielm-working-buffer)))))");
    assert!(bar(&mut vm).text.utf8.contains("on ielm-w1"));
    eval(&mut vm, "(ielm-change-working-buffer r25-b2)");
    let after = bar(&mut vm).text.utf8;
    assert!(after.contains("on ielm-w2"), "ielm-change-working-buffer must invalidate cached mode-line-process: {after:?}");
}

#[test]
fn status_bar_omits_ignored_recursive_depth_and_pads_brackets() {
    let mut vm = romacs_lines();
    eval(&mut vm, "(progn (defvar romacs-status-bar-ignore-recursive-depth 0)
        (setq romacs--command-loop-level 1 romacs-status-bar-ignore-recursive-depth 1))");
    let hidden = bar(&mut vm);
    assert!(!hidden.text.utf8.contains("[]"), "ignored recursive depth should hide brackets: {:?}", hidden.text.utf8);
    assert!(hidden.marks.segments.iter().all(|s| s.name != "state"), "no empty state pill when only ignored recursion is active");

    eval(&mut vm, "(overwrite-mode 1)");
    let with_ovr = bar(&mut vm);
    assert!(!with_ovr.text.utf8.contains("[]"), "ignored recursive depth must still omit brackets with overwrite: {:?}", with_ovr.text.utf8);
    assert!(with_ovr.marks.segments.iter().any(|s| s.name == "state"), "overwrite state segment must remain visible: {:?}", with_ovr.marks.segments);

    eval(&mut vm, "(progn (overwrite-mode -1) (start-kbd-macro nil))");
    let with_macro = bar(&mut vm);
    assert!(!with_macro.text.utf8.contains("[]"), "ignored recursive depth must still omit brackets during kbd macro: {:?}", with_macro.text.utf8);
    assert!(with_macro.marks.segments.iter().any(|s| s.name == "state"), "kbd-macro state segment must remain visible");

    eval(&mut vm, "(progn (end-kbd-macro) (setq romacs--command-loop-level 2 romacs-status-bar-ignore-recursive-depth 1))");
    let genuine = bar(&mut vm).text.utf8;
    assert!(genuine.contains(" [] "), "genuine recursive edit above ignored depth renders padded brackets without force-mode-line-update: {genuine:?}");

    eval(&mut vm, "(setq romacs--command-loop-level 1 romacs-status-bar-ignore-recursive-depth 1)");
    let unwound = bar(&mut vm);
    assert!(!unwound.text.utf8.contains("[]"), "unwinding nested recursive edit must clear cached brackets immediately: {:?}", unwound.text.utf8);
    assert!(unwound.marks.segments.iter().all(|s| s.name != "state"), "unwound state pill must clear immediately");

    eval(&mut vm, "(setq romacs--command-loop-level 6 romacs-status-bar-ignore-recursive-depth 0)");
    let deep = bar(&mut vm).text.utf8;
    assert!(deep.contains(" ... "), "deep recursive edit renders padded ellipsis without force-mode-line-update: {deep:?}");
}
