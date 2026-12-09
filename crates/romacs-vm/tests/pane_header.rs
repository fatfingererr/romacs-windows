//! Pane headers (`romacs-pane-header`): one header atop each pane of the
//! root frame, in GNU's per-window tab-line slot above the header line, on
//! a window-system frame of 1216x876 pixels and 10x25 cells with GNU's
//! Lisp. Their geometry as GNU's tab line answers it, batch left alone,
//! what each header shows, and what a click there finds.
use romacs_vm::Vm;
#[path = "support/gui_probe.rs"]
mod gui_probe;
#[path = "support/tree_lisp.rs"]
mod tree_lisp;
use gui_probe::{gnu_ert_vm, gnu_session};

fn eval(vm: &mut Vm, form: &str) -> String {
    vm.eval_source(form).unwrap_or_else(|e| panic!("{form}: {e}")).display().unwrap()
}

/// A session whose root frame shows pane headers in STYLE.
fn session(style: &str) -> Vm {
    let mut vm = gnu_session();
    eval(&mut vm, &format!("(modify-frame-parameters nil '((romacs-pane-header . {style})))"));
    vm
}

fn snapshot(vm: &mut Vm) -> romacs_layout_input::FrameSnapshot {
    vm.frame_snapshot(1216, 876).unwrap()
}

const GEOMETRY: &str = "(list (window-tab-line-height) (window-header-line-height) (window-mode-line-height) (window-body-height nil t) (window-pixel-top) (window-inside-pixel-edges))";

#[test]
fn a_pane_header_takes_the_tab_line_slot() {
    let mut vm = gnu_session();
    assert_eq!(eval(&mut vm, GEOMETRY), "(0 0 25 826 0 (8 0 1208 826))");
    eval(&mut vm, "(modify-frame-parameters nil '((romacs-pane-header . pill)))");
    // The header owns the mode line: a line and its pill's room (12 px)
    // tall, the body under it.
    assert_eq!(eval(&mut vm, GEOMETRY), "(37 0 0 814 0 (8 37 1208 851))");
    assert_eq!(eval(&mut vm, "(window-edges nil nil nil t)"), "(0 0 1216 851)");
    assert_eq!(eval(&mut vm, "(window-line-height 'tab-line)"), "(37 0 0 0)");
    assert_eq!(eval(&mut vm, "(window-body-height)"), "32");
    assert_eq!(eval(&mut vm, "(posn-area (posn-at-x-y 100 30))"), "tab-line");
    assert_eq!(eval(&mut vm, "(posn-area (posn-at-x-y 100 40))"), "nil");
    // The window's body is published below its header.
    let frame = snapshot(&mut vm);
    let w = &frame.windows[0];
    assert_eq!((w.y, w.snapshot.height), (37, 814));
    eval(&mut vm, "(modify-frame-parameters nil '((romacs-pane-header . none)))");
    assert_eq!(eval(&mut vm, GEOMETRY), "(0 0 25 826 0 (8 0 1208 826))");
    assert_eq!(eval(&mut vm, "(window-line-height 'tab-line)"), "nil");
}

/// `romacs-pane-header` in a buffer: `auto` (the default) shows a header
/// line on the pane header's right, no band of its own; `t` stacks the
/// header above it, nil shows none; the mode line stays the header's
/// either way.
#[test]
fn a_header_line_and_the_pane_header_coexist() {
    let mut vm = session("strip");
    eval(&mut vm, "(setq-local header-line-format \"bespoke\")");
    assert_eq!(eval(&mut vm, GEOMETRY), "(35 0 0 816 0 (8 35 1208 851))");
    eval(&mut vm, "(setq-local romacs-pane-header t)");
    assert_eq!(eval(&mut vm, GEOMETRY), "(35 25 0 791 0 (8 60 1208 851))");
    assert_eq!(eval(&mut vm, "(posn-area (posn-at-x-y 100 10))"), "tab-line");
    assert_eq!(eval(&mut vm, "(posn-area (posn-at-x-y 100 40))"), "header-line");
    assert_eq!(eval(&mut vm, "(posn-area (posn-at-x-y 100 65))"), "nil");
    let size = |lines: &str| format!("(cdr (window-text-pixel-size nil nil nil nil nil {lines}))");
    assert_eq!(eval(&mut vm, &format!("(list (- {} {}) (- {} {}))", size("'tab-line"), size("nil"), size("t"), size("nil"))), "(35 60)");
    let frame = snapshot(&mut vm);
    assert_eq!((frame.windows[0].y, frame.windows[0].snapshot.height), (35, 816));
    eval(&mut vm, "(setq-local romacs-pane-header nil)");
    assert_eq!(eval(&mut vm, GEOMETRY), "(0 25 0 826 0 (8 25 1208 851))");
    eval(&mut vm, "(kill-local-variable 'header-line-format)");
    assert_eq!(eval(&mut vm, GEOMETRY), "(0 0 0 851 0 (8 0 1208 851))");
}

/// Every pane has a header of its own, the frame's one height.
#[test]
fn each_pane_has_its_header() {
    let mut vm = session("pill");
    eval(&mut vm, "(setq w1 (selected-window) w2 (split-window-below))");
    assert_eq!(eval(&mut vm, "(list (window-pixel-top w2) (window-tab-line-height w2) (nth 1 (window-inside-pixel-edges w2)))"), "(426 37 463)");
    let frame = snapshot(&mut vm);
    let tops: Vec<_> = frame.windows.iter().filter(|w| w.snapshot.height > 30).map(|w| w.y).collect();
    assert_eq!(tops, vec![37, 463]);
}

/// A batch session draws no pane header, whatever its frame says: GNU's
/// geometry stands and GNU's tests do not move.
#[test]
fn batch_frames_have_no_pane_header() {
    let mut vm = gnu_ert_vm::bootstrapped();
    vm.set_frame_geometry(1216, 876, 25, 10).unwrap();
    vm.eval_source("(set-buffer \"*scratch*\")").unwrap();
    let before = eval(&mut vm, "(list (window-tab-line-height) (window-body-height) (window-mode-line-height) (window-edges))");
    eval(&mut vm, "(modify-frame-parameters nil '((romacs-pane-header . pill)))");
    eval(&mut vm, "(setq-local romacs-pane-header t)");
    assert_eq!(eval(&mut vm, "(list (window-tab-line-height) (window-body-height) (window-mode-line-height) (window-edges))"), before);
    assert!(before.starts_with("(0 "), "{before}");
}

fn headers(vm: &mut Vm) -> romacs_layout_input::PaneHeaders {
    snapshot(vm).pane_headers.expect("pane headers")
}

/// The id the frame's snapshot gives the window FORM names, found by its
/// body's place (no border on these frames).
fn id(vm: &mut Vm, form: &str) -> u64 {
    let top = eval(vm, &format!("(+ (window-pixel-top {form}) (window-tab-line-height {form}))"));
    let left = eval(vm, &format!("(window-pixel-left {form})"));
    let frame = snapshot(vm);
    frame.windows.iter().find(|w| w.y.to_string() == top && (w.x - w.snapshot.chrome.insets().0).to_string() == left)
        .unwrap_or_else(|| panic!("no window at {left} {top}")).snapshot.id
}

fn header_of(vm: &mut Vm, form: &str) -> Option<romacs_layout_input::PaneHeaderSnapshot> {
    let id = id(vm, form);
    headers(vm).headers.into_iter().find(|h| h.window == id)
}

fn segments(header: &romacs_layout_input::PaneHeaderSnapshot) -> Vec<String> {
    header.marks.segments.iter().map(|s| s.name.clone()).collect()
}

fn built(vm: &mut Vm) -> String {
    eval(vm, "(cdr (assq 'pane-headers-built (romacs--display-stats)))")
}

/// Two panes, W1 on *scratch* and W2 on another buffer, each with a header
/// of its tab and, on its right, its header line.
fn two_panes(style: &str) -> Vm {
    let mut vm = session(style);
    eval(&mut vm, "(setq romacs-pane-header-segments '(tab right-align header-line vc) romacs-pane-header-inactive-segments romacs-pane-header-segments)");
    eval(&mut vm, "(setq w1 (selected-window) w2 (split-window-right))");
    eval(&mut vm, "(set-window-buffer w2 (get-buffer-create \"other\"))");
    vm
}

/// Typing in one pane expands its header again only when what it shows
/// changes, and never the other pane's.
#[test]
fn editing_one_pane_leaves_the_others_header() {
    let mut vm = two_panes("pill");
    let first = headers(&mut vm);
    assert_eq!(first.headers.len(), 2);
    eval(&mut vm, "(romacs--display-stats t)");
    headers(&mut vm);
    assert_eq!(built(&mut vm), "0", "nothing moved");
    // The first edit modifies W1's buffer: W1's header alone.
    eval(&mut vm, "(with-selected-window w1 (insert \"x\"))");
    headers(&mut vm);
    assert_eq!(built(&mut vm), "1");
    // Typing on moves nothing a header shows.
    eval(&mut vm, "(romacs--display-stats t)");
    eval(&mut vm, "(with-selected-window w1 (insert \"yz\") (backward-char))");
    headers(&mut vm);
    assert_eq!(built(&mut vm), "0");
    // `force-mode-line-update' updates its buffer's headers, `t' all.
    eval(&mut vm, "(with-selected-window w1 (force-mode-line-update))");
    headers(&mut vm);
    assert_eq!(built(&mut vm), "1");
    eval(&mut vm, "(romacs--display-stats t)");
    eval(&mut vm, "(set-buffer-modified-p t)");
    headers(&mut vm);
    assert_eq!(built(&mut vm), "1", "set-buffer-modified-p: its own buffer's");
    eval(&mut vm, "(romacs--display-stats t)");
    eval(&mut vm, "(force-mode-line-update t)");
    headers(&mut vm);
    assert_eq!(built(&mut vm), "2");
}

/// The active pane is the one the mode line's face rule treats as
/// selected: during a prompt, the window it was entered from.
#[test]
fn the_prompts_origin_keeps_the_active_header() {
    let mut vm = two_panes("strip");
    let (w1, w2) = (id(&mut vm, "w1"), id(&mut vm, "w2"));
    let accented = |vm: &mut Vm| headers(vm).headers.iter().filter(|h| h.accent.is_some()).map(|h| h.window).collect::<Vec<_>>();
    assert_eq!(accented(&mut vm), vec![w1]);
    eval(&mut vm, "(progn (setq romacs--minibuf-level 1 romacs--minibuf-selected-window w1) (select-window (minibuffer-window)))");
    assert_eq!(accented(&mut vm), vec![w1]);
    eval(&mut vm, "(progn (setq romacs--minibuf-level 0) (select-window w2))");
    assert_eq!(accented(&mut vm), vec![w2]);
}

/// The frame's own state (a macro being recorded) shows once: on the
/// active pane's header, else, where the active pane shows none (a
/// bespoke view's header line), on the last used pane that has one.
#[test]
fn frame_wide_state_shows_on_one_header() {
    let mut vm = two_panes("pill");
    eval(&mut vm, "(setq romacs-pane-header-segments '(state tab) romacs-pane-header-inactive-segments '(tab))");
    eval(&mut vm, "(setq defining-kbd-macro t)");
    assert!(segments(&header_of(&mut vm, "w1").unwrap()).contains(&"state".into()));
    assert!(!segments(&header_of(&mut vm, "w2").unwrap()).contains(&"state".into()));
    eval(&mut vm, "(with-selected-window w1 (setq-local header-line-format \"bespoke\" romacs-pane-header nil))");
    assert!(header_of(&mut vm, "w1").is_none());
    assert!(segments(&header_of(&mut vm, "w2").unwrap()).contains(&"state".into()), "the other pane holds it");
    eval(&mut vm, "(setq defining-kbd-macro nil)");
}

/// A narrow pane drops its segments lowest priority first: the branch
/// before a diagnostics count, never the tab, whose name is cut in its
/// middle to fit.
#[test]
fn a_narrow_pane_drops_segments_by_priority() {
    let mut vm = session("pill");
    vm.set_frame_geometry(320, 876, 25, 10).unwrap();
    eval(&mut vm, "(setq diagnostics \" E2\" romacs-pane-header-segments '(tab right-align (diagnostics :var diagnostics :priority 70) vc))");
    eval(&mut vm, "(rename-buffer \"a-very-long-buffer-name-here.el\")");
    eval(&mut vm, "(setq-local mode-name \"Mo\" vc-mode \" Git:main\")");
    let header = vm.frame_snapshot(320, 876).unwrap().pane_headers.unwrap().headers.remove(0);
    let names = segments(&header);
    assert!(names.contains(&"tab".into()) && names.contains(&"diagnostics".into()), "{names:?}");
    assert!(!names.contains(&"vc".into()), "{names:?}");
    assert!(header.text.utf8.contains('…'), "{}", header.text.utf8);
    vm.set_frame_geometry(1216, 876, 25, 10).unwrap();
    let names = segments(&headers(&mut vm).headers[0]);
    assert!(names.contains(&"vc".into()), "{names:?}");
}

/// `pill' and `strip' show the same text: a pill behind the tab and a
/// hairline across the room before the right side, or no pill, an accent
/// on the focused pane and a rule along the bottom edge.
#[test]
fn pill_and_strip_differ_only_in_their_marks() {
    let shown = |style: &str| {
        let mut vm = two_panes(style);
        eval(&mut vm, "(defface romacs-pane-header-tab '((t :background \"#336699\" :foreground \"#ffffff\")) \"Tab.\")");
        let header = header_of(&mut vm, "w1").unwrap();
        let pill = header.marks.segments.iter().find(|s| s.name == "tab").and_then(|s| s.pill);
        (header.text.utf8.clone(), pill.map(|p| p.background), header.rule.is_some(), header.accent.is_some(), header.shape)
    };
    let (pill, strip) = (shown("pill"), shown("strip"));
    assert_eq!(pill.0, strip.0);
    assert_eq!((pill.1, pill.2, pill.3, pill.4), (Some([0x33, 0x66, 0x99]), true, false, romacs_layout_input::HeaderShape::Pill));
    assert_eq!((strip.1, strip.2, strip.3, strip.4), (None, true, true, romacs_layout_input::HeaderShape::Strip));
}

/// A click on a header finds its character and the properties it reads:
/// the buffer name's map, a segment's own; nothing in the padding or the
/// right side's room.
#[test]
fn a_click_finds_the_headers_string() {
    let mut vm = two_panes("pill");
    eval(&mut vm, "(setq diagnostics (propertize \"E2\" 'local-map (make-sparse-keymap) 'help-echo \"Errors\"))");
    eval(&mut vm, "(setq romacs-pane-header-segments '(tab right-align (diagnostics :var diagnostics) vc))");
    eval(&mut vm, "(with-selected-window w1 (setq-local vc-mode (propertize \" Git:main\" 'local-map (make-sparse-keymap))))");
    let header = header_of(&mut vm, "w1").unwrap();
    let at = |vm: &mut Vm, x: f64| eval(vm, &format!("(let ((hit (romacs--pane-header-string-at w1 {x}))) (and hit (list (cdr hit) (and (get-text-property (cdr hit) 'local-map (car hit)) t))))"));
    // Padding, then the tab's leading blank and its name (`*scratch*').
    assert_eq!(at(&mut vm, 5.0), "nil");
    assert_eq!(at(&mut vm, 12.0 + 10.0 * 2.0 + 1.0), "(2 t)", "{}", header.text.utf8);
    // The right side, flush with the right padding: the diagnostics' map,
    // then the branch's (`  main').
    let count = header.text.utf8.chars().count();
    let width = f64::from(header.width);
    let right = |from_end: u32| width - 12.0 - 10.0 * f64::from(from_end) + 1.0;
    assert_eq!(at(&mut vm, right(8)), format!("({} t)", count - 8));
    assert_eq!(at(&mut vm, right(1)), format!("({} t)", count - 1));
    // The room before the right side holds the hairline: nothing.
    assert_eq!(at(&mut vm, right(8) - 40.0), "nil");
    assert_eq!(eval(&mut vm, "(romacs--pane-header-string-at w2 5)"), "nil");
}

/// A session showing Romacs's pane headers, `pill', with its Lisp
/// (romacs-pane-header.el) and its segments, its panes without gaps so
/// `id' finds them.
fn romacs_headers() -> Vm {
    let mut vm = gnu_session();
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../lisp/ui");
    eval(&mut vm, &format!("(setq load-path (cons {:?} load-path))", root.to_str().unwrap()));
    for file in ["romacs-layer.el", "romacs-chrome.el", "romacs-icons.el", "romacs-theme.el", "romacs-pane-header.el"] {
        vm.load_file(&root.join(file)).unwrap_or_else(|e| panic!("{file}: {e}"));
    }
    eval(&mut vm, "(progn (setq romacs-icons--font t romacs-pane-gap 0) (romacs-pane-header-mode 1))");
    assert_eq!(eval(&mut vm, "(frame-parameter nil 'romacs-pane-header)"), "pill");
    vm
}

/// The selected pane's header text.
fn shown(vm: &mut Vm) -> String {
    header_of(vm, "(selected-window)").expect("a header").text.utf8
}

/// The digits of the selected pane's diagnostics segment, or None when it shows none.
fn diagnostics(vm: &mut Vm) -> Option<String> {
    let header = header_of(vm, "(selected-window)").expect("a header");
    let segment = header.marks.segments.iter().find(|s| s.name == "diagnostics")?;
    Some(header.text.utf8[segment.bytes.clone()].chars().filter(char::is_ascii_digit).collect())
}

/// Motion evaluates no Lisp: a `global-mode-string' `:eval' runs only
/// when its state changes; `:var' and `:function :on' segments follow
/// their variable or hook only; VC, `mode-line-process' and minor modes show.
#[test]
fn motion_evaluates_no_segment() {
    let mut vm = romacs_headers();
    eval(&mut vm, "(progn (switch-to-buffer (get-buffer-create \"v21r\")) (insert \"one two\\nthree four\\nfive\\n\") (goto-char 1))");
    eval(&mut vm, "(progn (defvar j-status \"Online\") (defvar j-runs 0)
                     (setq global-mode-string '(\"\" (:eval (progn (setq j-runs (1+ j-runs)) (concat \" [\" j-status \"]\"))))))");
    assert!(shown(&mut vm).contains("[Online]"));
    let (runs, evals) = (eval(&mut vm, "j-runs"), vm.mode_line_evals());
    for _ in 0..5 {
        eval(&mut vm, "(forward-char 1)");
        shown(&mut vm);
    }
    assert_eq!((eval(&mut vm, "j-runs"), vm.mode_line_evals()), (runs, evals), "no :eval on motion");
    eval(&mut vm, "(progn (setq j-status \"Away\") (force-mode-line-update t))");
    assert!(shown(&mut vm).contains("[Away]"));
    eval(&mut vm, "(setq global-mode-string nil)");
    eval(&mut vm, "(progn (defvar u-var \"V1\") (defvar u-src \"S1\") (defvar u-calls 0)
                     (defun u-fn () (setq u-calls (1+ u-calls)) (concat \" F:\" u-src))
                     (setopt romacs-pane-header-segments (append romacs-pane-header-segments '((uv :var u-var) (uf :function u-fn :on (u-src))))))");
    let text = shown(&mut vm);
    assert!(text.contains("V1") && text.contains(" F:S1"), "{text:?}");
    let calls = eval(&mut vm, "u-calls");
    eval(&mut vm, "(forward-char 1)");
    shown(&mut vm);
    assert_eq!(eval(&mut vm, "u-calls"), calls, ":function does not run on motion");
    eval(&mut vm, "(setq u-var \"V2\" u-src \"S2\")");
    let text = shown(&mut vm);
    assert!(text.contains("V2") && text.contains(" F:S2"), "{text:?}");
    eval(&mut vm, "(progn (setq vc-mode \" Git-main\" mode-line-process \":run\" minor-mode-alist '((t \" Min\")))
                     (setopt romacs-pane-header-segments (append romacs-pane-header-segments '(minor-modes))))");
    let text = shown(&mut vm);
    assert!(text.contains("main") && !text.contains("Git-") && text.contains(":run") && text.contains(" Min"), "{text:?}");
}

/// A process's status shows as it changes, without `force-mode-line-update':
/// from `mode-line-process' (Comint's `:%s'), else from the process.
#[test]
fn a_process_status_shows_as_it_changes() {
    let mut vm = romacs_headers();
    eval(&mut vm, "(progn (setq delete-exited-processes nil)
                     (switch-to-buffer (get-buffer-create \"comint-b\"))
                     (setq-local mode-line-process (list (propertize \":%s\" 'help-echo \"Process status\")))
                     (defvar s3-p (start-process \"s3\" (current-buffer) \"sh\" \"-c\" \"sleep 0.15\"))
                     (set-process-sentinel s3-p #'ignore))");
    assert!(shown(&mut vm).contains(":run"));
    eval(&mut vm, "(while (eq (process-status s3-p) 'run) (accept-process-output s3-p 0.05))");
    assert!(shown(&mut vm).contains(":exit"));
    eval(&mut vm, "(setq-local mode-line-process nil)");
    assert!(shown(&mut vm).contains(":exit"), "the process's own status");
    eval(&mut vm, "(delete-process s3-p)");
    assert!(!shown(&mut vm).contains(":exit"));
}

/// Flymake's diagnostics in another buffer (a header file's, from its C
/// file's backend) show in its pane and clear with them: on a new report,
/// and when the C buffer turns Flymake off. A zero count shows nothing.
#[test]
fn foreign_diagnostics_show_and_clear() {
    let mut vm = romacs_headers();
    let dir = std::env::temp_dir().join(format!("romacs-ph-flymake-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let (c_file, h_file) = (dir.join("m.c"), dir.join("m.h"));
    std::fs::write(&c_file, "#include \"m.h\"\nint x;\n").unwrap();
    std::fs::write(&h_file, "int err_here;\n").unwrap();
    eval(&mut vm, &format!("(progn (require 'flymake) (setq trusted-content :all)
        (defvar fd-h (find-file-noselect {:?}))
        (defvar fd-c (find-file-noselect {:?}))
        (defvar fd-emit t)
        (defun fd-backend (report &rest _)
          (funcall report (when fd-emit (list (flymake-make-diagnostic fd-h 1 4 :error \"hdr\")))))
        (with-current-buffer fd-h (flymake-mode 1))
        (switch-to-buffer fd-c)
        (setq-local flymake-diagnostic-functions '(fd-backend))
        (flymake-mode 1) (flymake-start))", h_file.to_str().unwrap(), c_file.to_str().unwrap()));
    eval(&mut vm, "(switch-to-buffer fd-h)");
    assert_eq!(diagnostics(&mut vm).as_deref(), Some("1"));
    eval(&mut vm, "(with-current-buffer fd-c (setq fd-emit nil) (flymake-start))");
    assert_eq!(diagnostics(&mut vm), None, "a new report without them");
    eval(&mut vm, "(with-current-buffer fd-c (setq fd-emit t) (flymake-start))");
    assert_eq!(diagnostics(&mut vm).as_deref(), Some("1"));
    eval(&mut vm, "(with-current-buffer fd-c (flymake-mode -1))");
    assert_eq!(diagnostics(&mut vm), None, "Flymake off in the C buffer");
    eval(&mut vm, "(progn (with-current-buffer fd-c (kill-buffer)) (with-current-buffer fd-h (flymake-mode -1) (kill-buffer)))");
    std::fs::remove_dir_all(&dir).ok();
}

/// Segment triggers: a plural `-hooks' name wires as a hook; a `:local nil'
/// segment fired from a hidden buffer refreshes every pane once; a global
/// write to a watched variable refreshes each buffer's local segment.
#[test]
fn segment_triggers_refresh_where_due() {
    let mut vm = romacs_headers();
    eval(&mut vm, "(progn (defvar s6-hooks nil) (defvar s6-state \"init\") (defvar r24-v \"A\") (defvar r24-gcalls 0)
        (get-buffer-create \"r24-2\") (switch-to-buffer (get-buffer-create \"r24-1\"))
        (setopt romacs-pane-header-segments
                (append romacs-pane-header-segments
                        '((s6g :function (lambda () (concat \" G:\" s6-state)) :on (s6-hooks) :local nil)
                          (r24l :function (lambda () (concat \" L:\" (buffer-name) \"=\" r24-v)) :on (r24-v) :local t)
                          (r24g :function (lambda () (setq r24-gcalls (1+ r24-gcalls)) (concat \" W:\" r24-v)) :on (r24-v) :local nil)))))");
    assert!(shown(&mut vm).contains("G:init"));
    eval(&mut vm, "(with-current-buffer (get-buffer-create \" *s6-hidden*\") (setq s6-state \"done\") (run-hooks 's6-hooks))");
    assert!(shown(&mut vm).contains("G:done"));
    assert!(shown(&mut vm).contains("L:r24-1=A"));
    eval(&mut vm, "(switch-to-buffer \"r24-2\")");
    assert!(shown(&mut vm).contains("L:r24-2=A"));
    let calls: i64 = eval(&mut vm, "r24-gcalls").parse().unwrap();
    eval(&mut vm, "(setq-default r24-v \"B\")");
    assert_eq!(eval(&mut vm, "r24-gcalls").parse::<i64>().unwrap(), calls + 1, "the global segment once");
    let text = shown(&mut vm);
    assert!(text.contains("L:r24-2=B") && text.contains("W:B"), "{text:?}");
    eval(&mut vm, "(switch-to-buffer \"r24-1\")");
    assert!(shown(&mut vm).contains("L:r24-1=B"));
}

/// `ielm-change-working-buffer' refreshes IELM's `mode-line-process'.
#[test]
fn ielm_working_buffer_shows_at_once() {
    let mut vm = romacs_headers();
    eval(&mut vm, "(progn (require 'ielm)
        (defvar r25-b1 (get-buffer-create \"ielm-w1\"))
        (defvar r25-b2 (get-buffer-create \"ielm-w2\"))
        (switch-to-buffer (get-buffer-create \"*ielm-test*\"))
        (setq-local ielm-working-buffer r25-b1)
        (setq-local mode-line-process '(\":%s on \" (:eval (buffer-name ielm-working-buffer)))))");
    assert!(shown(&mut vm).contains("on ielm-w1"));
    eval(&mut vm, "(ielm-change-working-buffer r25-b2)");
    assert!(shown(&mut vm).contains("on ielm-w2"));
}

/// The `state' segment omits the recursive edits Romacs enters itself
/// (`romacs-pane-header-ignore-recursive-depth'), keeps overwrite and a
/// macro, and shows a genuine recursive edit's brackets at once.
#[test]
fn the_state_omits_internal_recursive_edits() {
    let mut vm = romacs_headers();
    let state = |vm: &mut Vm| header_of(vm, "(selected-window)").unwrap().marks.segments.iter().any(|s| s.name == "state");
    eval(&mut vm, "(setq romacs--command-loop-level 1 romacs-pane-header-ignore-recursive-depth 1)");
    assert!(!shown(&mut vm).contains("[]") && !state(&mut vm));
    eval(&mut vm, "(overwrite-mode 1)");
    assert!(!shown(&mut vm).contains("[]") && state(&mut vm));
    eval(&mut vm, "(progn (overwrite-mode -1) (start-kbd-macro nil))");
    assert!(!shown(&mut vm).contains("[]") && state(&mut vm));
    eval(&mut vm, "(progn (end-kbd-macro) (setq romacs--command-loop-level 2 romacs-pane-header-ignore-recursive-depth 1))");
    assert!(shown(&mut vm).contains(" [] "));
    eval(&mut vm, "(setq romacs--command-loop-level 1 romacs-pane-header-ignore-recursive-depth 1)");
    assert!(!shown(&mut vm).contains("[]") && !state(&mut vm));
    eval(&mut vm, "(setq romacs--command-loop-level 6 romacs-pane-header-ignore-recursive-depth 0)");
    assert!(shown(&mut vm).contains(" ... "));
}

/// A mode line wrapping the marker (Ediff's) splices the window's segments
/// in as they are, `%' kept, with their click properties, under GC stress
/// too, and `format-mode-line' on another window formats that window's.
#[test]
fn a_wrapped_marker_splices_the_segments() {
    let mut vm = romacs_headers();
    eval(&mut vm, "(modify-frame-parameters nil '((romacs-pane-header . none)))");
    eval(&mut vm, "(progn (switch-to-buffer (get-buffer-create \"ed-a\"))
        (dotimes (i 120) (insert (format \"line %d\\n\" i)))
        (goto-char (point-min)) (forward-line 40) (set-window-start (selected-window) (point))
        (defvar ed-map (let ((m (make-sparse-keymap))) (define-key m [mode-line mouse-1] #'ignore) m))
        (setq romacs-pane-header-segments '(tab position global-mode))
        (setq mode-line-misc-info (list (propertize \"[my-fn]\" 'local-map ed-map 'help-echo \"fn tip\")))
        (setq-local mode-line-format (list \" A: \" romacs-pane-header-mode-line-format))
        (let ((w2 (split-window-right))) (with-selected-window w2 (switch-to-buffer (get-buffer-create \"ed-b\")))))");
    vm.set_gc_stress(1);
    let line = eval(&mut vm, "(let* ((noninteractive nil) (s (format-mode-line mode-line-format)) (pos (string-search \"[my-fn]\" s)))
        (list (string-prefix-p \" A: \" s) (not (null (string-search \"%\" s))) (not (null (string-search \"ed-a\" s)))
              (and pos (eq (get-text-property pos 'local-map s) ed-map)) (and pos (get-text-property pos 'help-echo s))))");
    vm.set_gc_stress(0);
    assert_eq!(line, "(t t t t \"fn tip\")");
    assert_eq!(eval(&mut vm, "(buffer-name (window-buffer (selected-window)))"), "\"ed-a\"");
    let other = eval(&mut vm, "(let ((noninteractive nil)) (format-mode-line romacs-pane-header-mode-line-format nil (next-window)))");
    assert!(other.contains("ed-b") && !other.contains("ed-a"), "{other:?}");
}

/// A collection alone rebuilds no header: what one shows is keyed by its
/// content, never by where its Lisp values sit in the heap.
#[test]
fn a_collection_rebuilds_no_header() {
    let mut vm = romacs_headers();
    eval(&mut vm, "(progn (setq w1 (selected-window) w2 (split-window-right)) (set-window-buffer w2 (get-buffer-create \"other\"))
                     (setq-local mode-name '(\"Lisp\" (:propertize \"/l\" face bold))))");
    headers(&mut vm);
    eval(&mut vm, "(romacs--display-stats t)");
    headers(&mut vm);
    assert_eq!(built(&mut vm), "0");
    eval(&mut vm, "(garbage-collect)");
    headers(&mut vm);
    assert_eq!(built(&mut vm), "0", "a collection");
}

/// A click on a header finds which piece it is on: the tab's buffer name
/// and mode name, else the segment's name.
#[test]
fn a_click_names_its_piece() {
    let mut vm = romacs_headers();
    eval(&mut vm, "(progn (setq diagnostics \" E2\" romacs-pane-header-segments '(tab right-align (diagnostics :var diagnostics)))
                     (setq-local mode-name \"Lisp\"))");
    let header = header_of(&mut vm, "(selected-window)").unwrap();
    let text = header.text.utf8.clone();
    let piece = |vm: &mut Vm, needle: &str| {
        let column = text[..text.find(needle).unwrap_or_else(|| panic!("{needle} in {text:?}"))].chars().count();
        eval(vm, &format!("(let ((hit (romacs--pane-header-string-at nil {}))) (and hit (get-text-property (cdr hit) 'romacs-pane-header-piece (car hit))))",
                          12 + 10 * column + 1))
    };
    assert_eq!(piece(&mut vm, "*scratch*"), "buffer-name");
    assert_eq!(piece(&mut vm, "Lisp"), "mode-name");
    let right = eval(&mut vm, &format!("(let ((hit (romacs--pane-header-string-at nil {}))) (and hit (get-text-property (cdr hit) 'romacs-pane-header-piece (car hit))))",
                                       header.width - 12 - 10 * 2 + 1));
    assert_eq!(right, "diagnostics");
}

/// The right zone's last character in pixels from HEADER's left: its
/// right end less half a pixel, 10 px a character with no host.
fn right_end(header: &romacs_layout_input::PaneHeaderSnapshot) -> f64 {
    f64::from(header.width) - 12.0 - 0.5
}

/// A resize that keeps a header's columns reuses it, and a click finds
/// the right side where it is painted now, not where it was.
#[test]
fn a_click_follows_a_resize_within_the_same_columns() {
    let mut vm = session("pill");
    eval(&mut vm, "(setq diagnostics \" E2\" romacs-pane-header-segments '(tab right-align (diagnostics :var diagnostics)))");
    let at = |vm: &mut Vm, x: f64| eval(vm, &format!("(let ((hit (romacs--pane-header-string-at nil {x}))) (and hit (cdr hit)))"));
    let before = headers(&mut vm).headers.remove(0);
    let count = before.text.utf8.chars().count();
    assert_eq!(at(&mut vm, right_end(&before)), (count - 1).to_string());
    // Wider by less than a column's room: the same columns, the right side 7 px on.
    let spare = 9 - (before.width - 24) % 10;
    assert!(spare >= 7, "{}", before.width);
    vm.set_frame_geometry(1216 + 7, 876, 25, 10).unwrap();
    eval(&mut vm, "(romacs--display-stats t)");
    let after = vm.frame_snapshot(1216 + 7, 876).unwrap().pane_headers.unwrap().headers.remove(0);
    assert_eq!(built(&mut vm), "0", "the same columns: the header kept");
    assert_eq!(after.width, before.width + 7);
    // Placed at the old width, the last character ends 7 px short of here.
    assert_eq!(at(&mut vm, right_end(&after)), (count - 1).to_string(), "where it is painted now");
}

/// The `selection' segment counts the region again when the mark alone
/// moves (`mark-word' twice), point standing still.
#[test]
fn moving_the_mark_alone_counts_the_region_again() {
    let mut vm = session("pill");
    eval(&mut vm, "(progn (setq romacs-pane-header-segments '(tab right-align selection)) (transient-mark-mode 1)
                     (erase-buffer) (insert \"one two three four\") (goto-char 1) (push-mark 4 t t))");
    let shown = |vm: &mut Vm| headers(vm).headers.remove(0).text.utf8;
    assert!(shown(&mut vm).ends_with(" 3c"), "{}", shown(&mut vm));
    eval(&mut vm, "(set-marker (mark-marker) 8)");
    assert!(shown(&mut vm).ends_with(" 7c"), "{}", shown(&mut vm));
    // Across lines: the lines, then the characters.
    eval(&mut vm, "(progn (goto-char (point-max)) (insert \"\\nfive\") (set-marker (mark-marker) 1))");
    assert!(shown(&mut vm).ends_with(" 2L 23c"), "{}", shown(&mut vm));
}

/// A long process status never takes a narrow pane's tab: it ranks below
/// diagnostics and drops first, and where it shows it is cut short.
#[test]
fn a_long_process_status_never_takes_the_tab() {
    let mut vm = session("pill");
    eval(&mut vm, "(progn (setq romacs-pane-header-segments '(tab right-align process (vc :priority 40)))
                     (setq-local mode-name \"M\" vc-mode \" Git:main\"
                                 mode-line-process (make-string 60 ?p)))");
    let header = headers(&mut vm).headers.remove(0);
    let process = header.marks.segments.iter().find(|s| s.name == "process").expect("process shows on a wide pane");
    let text = &header.text.utf8[process.bytes.clone()];
    assert_eq!(text.chars().count(), 24, "{text:?}");
    assert!(text.ends_with('…'), "{text:?}");
    vm.set_frame_geometry(300, 876, 25, 10).unwrap();
    let header = vm.frame_snapshot(300, 876).unwrap().pane_headers.unwrap().headers.remove(0);
    let names = segments(&header);
    assert!(!names.contains(&"process".into()) && !names.contains(&"vc".into()), "{names:?}");
    let tab = header.marks.segments.iter().find(|s| s.name == "tab").unwrap();
    let places = header.places(&vec![10.0; header.text.utf8.chars().count()]);
    let chars = header.text.utf8[..tab.bytes.end].chars().count();
    assert!(places[..chars].iter().all(Option::is_some), "the tab whole: {:?}", header.text.utf8);
    // A right side the priorities leave too wide still never covers it.
    eval(&mut vm, "(setq romacs-pane-header-segments '(tab right-align (wide :var mode-line-process)))");
    let header = vm.frame_snapshot(300, 876).unwrap().pane_headers.unwrap().headers.remove(0);
    let tab = header.marks.segments.iter().find(|s| s.name == "tab").unwrap();
    let places = header.places(&vec![10.0; header.text.utf8.chars().count()]);
    assert!(places[..header.text.utf8[..tab.bytes.end].chars().count()].iter().all(Option::is_some), "{:?}", header.text.utf8);
}

/// The tab: its name, then its mode two spaces after, one space at either
/// end and no blank kept for a state glyph; no mode that only repeats
/// the name (`*Ibuffer*', `IBuffer').
#[test]
fn the_tab_is_compact_and_names_its_mode_once() {
    let mut vm = session("pill");
    eval(&mut vm, "(progn (setq romacs-pane-header-segments '(tab)) (setq-local mode-name \"Org\"))");
    assert_eq!(headers(&mut vm).headers.remove(0).text.utf8, " *scratch*  Org ");
    eval(&mut vm, "(progn (rename-buffer \"*Ibuffer*\") (setq-local mode-name \"IBuffer\"))");
    assert_eq!(headers(&mut vm).headers.remove(0).text.utf8, " *Ibuffer* ");
    eval(&mut vm, "(setq-local mode-name nil)");
    assert_eq!(headers(&mut vm).headers.remove(0).text.utf8, " *Ibuffer* ");
}

/// The tab's parts in their own faces, each the focused pane's or another
/// pane's: the mode's icon calm whatever its own face, the mode's name
/// dim.
#[test]
fn the_tabs_parts_take_their_own_faces() {
    let mut vm = two_panes("pill");
    eval(&mut vm, "(progn (setq romacs-pane-header-segments '(tab) romacs-pane-header-inactive-segments '(tab))
        (defface romacs-pane-header-icon '((t :foreground \"#010101\")) \"I.\")
        (defface romacs-pane-header-icon-inactive '((t :foreground \"#020202\")) \"I.\")
        (defface romacs-pane-header-dim '((t :foreground \"#030303\")) \"D.\")
        (defface romacs-pane-header-dim-inactive '((t :foreground \"#040404\")) \"D.\")
        (defvar-local romacs-pane-header--mode-icon \"\")
        (dolist (w (list w1 w2)) (with-current-buffer (window-buffer w)
          (setq-local romacs-pane-header--mode-icon (propertize \"R \" 'face '(:foreground \"#ff0000\")) mode-name \"Mode\"))))");
    let check = |vm: &mut Vm, form: &str, icon: [u8; 3], dim: [u8; 3]| {
        let id = id(vm, form);
        let all = headers(vm);
        let header = all.headers.iter().find(|h| h.window == id).unwrap();
        let face_at = |needle: &str| {
            let at = header.text.utf8.find(needle).unwrap_or_else(|| panic!("{needle} in {:?}", header.text.utf8));
            header.text.face_runs.iter().find(|r| r.bytes.contains(&at)).map(|r| all.faces[r.face.0 as usize].foreground)
        };
        assert_eq!(face_at("R"), Some(icon), "{form}: the icon");
        assert_eq!(face_at("Mode"), Some(dim), "{form}: the mode");
    };
    check(&mut vm, "w1", [1; 3], [3; 3]);
    check(&mut vm, "w2", [2; 3], [4; 3]);
}

/// Another pane's details are its quiet face, never brighter than its
/// name: its read-only glyph and its process status (`*Ibuffer*''s
/// `by recency') in `romacs-pane-header-dim-inactive'.
#[test]
fn another_panes_details_take_its_quiet_face() {
    let mut vm = two_panes("pill");
    eval(&mut vm, "(progn (setq romacs-pane-header-segments '(tab) romacs-pane-header-inactive-segments '(tab right-align process))
        (defface romacs-pane-header-tab-inactive '((t :foreground \"#050505\")) \"T.\")
        (defface romacs-pane-header-dim-inactive '((t :foreground \"#040404\")) \"D.\")
        (setq romacs-pane-header--icons [\"n\" \"m\" \"L\" \"r\" \"c\" \"o\" \"b\"])
        (setq romacs-pane-header--icon-epoch (1+ (if (boundp 'romacs-pane-header--icon-epoch) romacs-pane-header--icon-epoch 0)))
        (with-current-buffer \"other\" (setq-local buffer-read-only t mode-name nil mode-line-process \" by recency\")))");
    let id = id(&mut vm, "w2");
    let all = headers(&mut vm);
    let header = all.headers.iter().find(|h| h.window == id).unwrap();
    let face_at = |needle: &str| {
        let at = header.text.utf8.find(needle).unwrap_or_else(|| panic!("{needle} in {:?}", header.text.utf8));
        header.text.face_runs.iter().find(|r| r.bytes.contains(&at)).map(|r| all.faces[r.face.0 as usize].foreground)
    };
    assert_eq!(face_at("other"), Some([5; 3]), "the name");
    assert_eq!(face_at("L"), Some([4; 3]), "the read-only glyph");
    assert_eq!(face_at("by recency"), Some([4; 3]), "the process status");
}

/// The pane header showing W's header line on its right: its segment's text.
fn embedded(header: &romacs_layout_input::PaneHeaderSnapshot) -> Option<String> {
    let segment = header.marks.segments.iter().find(|s| s.name == "header-line")?;
    Some(header.text.utf8[segment.bytes.clone()].to_owned())
}

/// By default (`embed`) a buffer's header line shows on its pane header's
/// right, two spaces after the room, its blanks at either end gone and its
/// gaps two spaces: one header, no band of its own, the band's row the
/// body's.
#[test]
fn a_header_line_shows_on_the_pane_headers_right() {
    let mut vm = session("pill");
    eval(&mut vm, "(setq-local header-line-format \"  ✦ gemini-4-neon · high      bypass  39%%  24s   \")");
    assert_eq!(eval(&mut vm, GEOMETRY), "(37 0 0 814 0 (8 37 1208 851))");
    let frame = snapshot(&mut vm);
    assert!(frame.windows[0].snapshot.header_line.is_none(), "no band of its own");
    assert_eq!(frame.windows[0].snapshot.header_line_rule, None);
    let header = frame.pane_headers.expect("pane headers").headers.remove(0);
    assert!(header.text.utf8.starts_with(" *scratch*"), "{:?}", header.text.utf8);
    assert_eq!(embedded(&header).as_deref(), Some("✦ gemini-4-neon · high  bypass  39%  24s"), "no blank before it: nothing on its right side shows first");
    assert!(segments(&header).contains(&"right-align".into()), "{:?}", segments(&header));
    // Lisp still reads the buffer's own format.
    assert_eq!(eval(&mut vm, "(window-header-line-height)"), "0");
    assert!(eval(&mut vm, "header-line-format").contains("bypass"));
    // An empty header line shows the pane header alone.
    eval(&mut vm, "(setq-local header-line-format \"\")");
    let header = headers(&mut vm).headers.remove(0);
    assert_eq!(embedded(&header), None, "{:?}", header.text.utf8);
}

/// A header line's update expands its own pane's header again, never
/// another's, even set with no `force-mode-line-update`.
#[test]
fn a_header_lines_update_rebuilds_only_its_pane() {
    let mut vm = two_panes("pill");
    eval(&mut vm, "(with-selected-window w1 (setq-local header-line-format \"✦ neon  24s\"))");
    assert_eq!(embedded(&header_of(&mut vm, "w1").unwrap()).as_deref(), Some("✦ neon  24s"));
    eval(&mut vm, "(romacs--display-stats t)");
    headers(&mut vm);
    assert_eq!(built(&mut vm), "0", "nothing moved");
    eval(&mut vm, "(with-current-buffer (window-buffer w1) (setq header-line-format \"✦ neon  25s\"))");
    assert_eq!(embedded(&header_of(&mut vm, "w1").unwrap()).as_deref(), Some("✦ neon  25s"));
    eval(&mut vm, "(romacs--display-stats t)");
    eval(&mut vm, "(with-current-buffer (window-buffer w1) (setq header-line-format \"✦ neon  26s\"))");
    headers(&mut vm);
    assert_eq!(built(&mut vm), "1", "W1's alone");
    assert_eq!(embedded(&header_of(&mut vm, "w2").unwrap()), None);
}

/// An embedded header line keeps its own faces on the pane's canvas, a
/// `header-line` face's dropped, and its clickable spans' maps: an
/// `:align-to` space shows as one space, a wide gap as two.
#[test]
fn an_embedded_header_line_keeps_its_faces_and_maps() {
    let mut vm = two_panes("pill");
    eval(&mut vm, "(progn (defface romacs-test-accent '((t :foreground \"#112233\")) \"A.\")
        (with-selected-window w1 (setq-local header-line-format
          (list (propertize \"✦ neon\" 'face 'romacs-test-accent)
                (propertize \" \" 'display '(space :align-to (- right 20)))
                (propertize \"bypass\" 'face 'header-line 'local-map (make-sparse-keymap))
                \"     \" (propertize \"39%%\" 'face '(:foreground \"#445566\"))))))");
    let id = id(&mut vm, "w1");
    let all = headers(&mut vm);
    let header = all.headers.iter().find(|h| h.window == id).unwrap();
    assert_eq!(embedded(header).as_deref(), Some("✦ neon bypass  39%"), "{:?}", header.text.utf8);
    let face_at = |needle: &str| {
        let at = header.text.utf8.rfind(needle).unwrap();
        header.text.face_runs.iter().find(|r| r.bytes.contains(&at)).map(|r| all.faces[r.face.0 as usize].foreground)
    };
    assert_eq!(face_at("✦"), Some([0x11, 0x22, 0x33]), "its own face");
    assert_eq!(face_at("bypass"), None, "the band's face dropped: the header's own text");
    let count = header.text.utf8.chars().count();
    let x = f64::from(header.width) - 12.0 - 10.0 * 11.0 + 1.0;
    let hit = eval(&mut vm, &format!("(let ((hit (romacs--pane-header-string-at w1 {x}))) (and hit (list (cdr hit) (and (get-text-property (cdr hit) 'local-map (car hit)) t) (get-text-property (cdr hit) 'romacs-pane-header-piece (car hit)))))"));
    assert_eq!(hit, format!("({} t header-line)", count - 11), "{:?}", header.text.utf8);
}

/// A narrow pane keeps its tab whole, the whole tab in 48% of the
/// columns, and cuts the header line on its right after its last whole
/// segment that fits the room left, no ellipsis.
#[test]
fn a_narrow_pane_cuts_its_header_line_not_its_tab() {
    let mut vm = session("pill");
    vm.set_frame_geometry(400, 876, 25, 10).unwrap();
    eval(&mut vm, "(progn (rename-buffer \"a-very-long-buffer-name-for-the-agent-chat.el\")
        (setq-local mode-name \"M\" header-line-format (concat \"✦ gemini-4-neon · high  bypass  \" (make-string 40 ?x))))");
    let header = vm.frame_snapshot(400, 876).unwrap().pane_headers.unwrap().headers.remove(0);
    let tab = header.marks.segments.iter().find(|s| s.name == "tab").unwrap();
    let name = &header.text.utf8[tab.bytes.clone()];
    assert!(name.contains('…') && !name.contains("..."), "{name:?}");
    let places = header.places(&vec![10.0; header.text.utf8.chars().count()]);
    assert!(places[..header.text.utf8[..tab.bytes.end].chars().count()].iter().all(Option::is_some), "the tab whole: {:?}", header.text.utf8);
    let line = embedded(&header).expect("the header line shows");
    assert_eq!(line, "✦ gemini-4-neon", "whole segments, no ellipsis");
    let columns = romacs_layout_input::band_columns(header.width, 10);
    assert!(header.text.utf8.chars().count() <= columns, "{} > {columns}: {:?}", header.text.utf8.chars().count(), header.text.utf8);
}

/// A 52-column pane beside a long header line: its tab keeps the buffer's
/// name, cut in its middle, and drops its mode's name, and the header line
/// keeps at least 20 columns.
#[test]
fn a_narrow_tab_leaves_its_header_line_room() {
    let mut vm = session("pill");
    vm.set_frame_geometry(WIDTH_52, 876, 25, 10).unwrap();
    eval(&mut vm, "(progn (rename-buffer \"a-very-long-buffer-name-for-the-agent-chat.el\")
        (setq romacs-pane-header--icons [\"n\" \"m\" \"L\" \"r\" \"c\" \"o\" \"b\"])
        (setq romacs-pane-header--icon-epoch (1+ (if (boundp 'romacs-pane-header--icon-epoch) romacs-pane-header--icon-epoch 0)))
        (setq-local buffer-read-only t mode-name \"Fundamental\"
                    header-line-format (concat \"✦ gemini-4-neon · high  bypass  39%%  24s  \" (make-string 40 ?x))))");
    let header = vm.frame_snapshot(WIDTH_52, 876).unwrap().pane_headers.unwrap().headers.remove(0);
    let columns = romacs_layout_input::band_columns(header.width, 10);
    assert_eq!(columns, 52, "{}", header.width);
    let tab = header.marks.segments.iter().find(|s| s.name == "tab").unwrap();
    let tab = &header.text.utf8[tab.bytes.clone()];
    assert!(tab.contains("a-very") && tab.contains("chat.el") && tab.contains('L'), "{tab:?}");
    assert!(!tab.contains("Fundamental"), "{tab:?}");
    let line = embedded(&header).expect("the header line shows");
    assert!(line.trim_start().starts_with("✦ gemini-4-neon · high") && line.trim_start().chars().count() >= 20, "{line:?}");
    assert!(header.text.utf8.chars().count() <= columns, "{:?}", header.text.utf8);
}

/// The frame width whose single pane header is 52 columns wide.
const WIDTH_52: u32 = 550;

/// `below` (the frame's or the buffer's, or t) stacks the header line as a
/// band of its own under the pane header, ruled off the body in
/// `romacs-pane-header-rule`; `replace` shows it in the pane header's
/// place, as GNU.
#[test]
fn below_stacks_and_replace_restores_the_header_line() {
    let mut vm = session("pill");
    eval(&mut vm, "(progn (face-spec-set 'romacs-pane-header-rule '((t :foreground \"#abcdef\"))) (setq-local header-line-format \"PID  Command\"))");
    let heights = "(list (window-tab-line-height) (window-header-line-height))";
    eval(&mut vm, "(modify-frame-parameters nil '((romacs-pane-header-header-line . below)))");
    assert_eq!(eval(&mut vm, heights), "(37 25)");
    let frame = snapshot(&mut vm);
    assert!(frame.windows[0].snapshot.header_line.as_ref().is_some_and(|h| h.utf8.contains("PID")));
    assert_eq!(frame.windows[0].snapshot.header_line_rule, Some([0xab, 0xcd, 0xef]));
    assert_eq!(embedded(&frame.pane_headers.unwrap().headers[0]), None);
    eval(&mut vm, "(modify-frame-parameters nil '((romacs-pane-header-header-line . replace)))");
    assert_eq!(eval(&mut vm, heights), "(0 25)");
    let frame = snapshot(&mut vm);
    assert_eq!(frame.windows[0].snapshot.header_line_rule, None);
    assert!(frame.pane_headers.is_none_or(|h| h.headers.is_empty()));
    // The buffer's own choice wins over the frame's.
    for want in ["t", "'below"] {
        eval(&mut vm, &format!("(setq-local romacs-pane-header {want})"));
        assert_eq!(eval(&mut vm, heights), "(37 25)", "{want}");
    }
    eval(&mut vm, "(setq-local romacs-pane-header 'embed)");
    assert_eq!(eval(&mut vm, heights), "(37 0)");
    eval(&mut vm, "(modify-frame-parameters nil '((romacs-pane-header-header-line . embed)))");
    eval(&mut vm, "(setq-local romacs-pane-header 'replace)");
    assert_eq!(eval(&mut vm, heights), "(0 25)");
}

/// A batch session and a frame showing no pane headers keep GNU's header
/// line whatever the header line parameter says.
#[test]
fn batch_and_none_keep_gnus_header_line() {
    let mut vm = gnu_ert_vm::bootstrapped();
    vm.set_frame_geometry(1216, 876, 25, 10).unwrap();
    vm.eval_source("(set-buffer \"*scratch*\")").unwrap();
    eval(&mut vm, "(setq-local header-line-format \"head\")");
    let shown = "(list (window-tab-line-height) (window-header-line-height) (window-body-height) (window-edges))";
    let before = eval(&mut vm, shown);
    eval(&mut vm, "(modify-frame-parameters nil '((romacs-pane-header . pill) (romacs-pane-header-header-line . embed)))");
    assert_eq!(eval(&mut vm, shown), before);
    let mut vm = session("none");
    eval(&mut vm, "(setq-local header-line-format \"head\")");
    assert_eq!(eval(&mut vm, "(list (window-tab-line-height) (window-header-line-height))"), "(0 25)");
    assert!(snapshot(&mut vm).windows[0].snapshot.header_line.is_some());
}

/// A header line stacked under a pane header, `pill` or `strip`, paints
/// in `romacs-pane-header-sub` / `-inactive` where defined; `replace`
/// keeps `header-line-active` / `-inactive`.
#[test]
fn a_stacked_header_line_uses_the_sub_faces() {
    let mut vm = two_panes("pill");
    eval(&mut vm, "(progn
        (defface romacs-pane-header-sub '((t :foreground \"#111111\" :background \"#222222\")) \"S.\")
        (defface romacs-pane-header-sub-inactive '((t :foreground \"#333333\" :background \"#444444\")) \"SI.\")
        (face-spec-set 'header-line-active '((t :foreground \"#555555\" :background \"#666666\")))
        (face-spec-set 'header-line-inactive '((t :foreground \"#777777\" :background \"#888888\")))
        (modify-frame-parameters nil '((romacs-pane-header-header-line . below)))
        (dolist (w (list w1 w2)) (with-current-buffer (window-buffer w) (setq-local header-line-format \"PID  CMD\"))))");
    let header_face_colors = |vm: &mut Vm, win: &str| {
        let wid = id(vm, win);
        let frame = snapshot(vm);
        let w = frame.windows.iter().find(|w| w.snapshot.id == wid).unwrap();
        let face = &w.snapshot.faces[w.snapshot.header_line_face.0 as usize];
        (face.foreground, face.background)
    };
    assert_eq!(header_face_colors(&mut vm, "w1"), ([0x11; 3], [0x22; 3]), "active stacked pill uses sub");
    assert_eq!(header_face_colors(&mut vm, "w2"), ([0x33; 3], [0x44; 3]), "inactive stacked pill uses sub-inactive");
    eval(&mut vm, "(modify-frame-parameters nil '((romacs-pane-header . strip)))");
    assert_eq!(header_face_colors(&mut vm, "w1"), ([0x11; 3], [0x22; 3]), "active stacked strip uses sub");
    assert_eq!(header_face_colors(&mut vm, "w2"), ([0x33; 3], [0x44; 3]), "inactive stacked strip uses sub-inactive");
    eval(&mut vm, "(modify-frame-parameters nil '((romacs-pane-header . pill) (romacs-pane-header-header-line . replace)))");
    assert_eq!(header_face_colors(&mut vm, "w1"), ([0x55; 3], [0x66; 3]), "replace keeps header-line-active");
}

/// Whether C is a wide (CJK) character, two columns.
fn wide(c: char) -> bool {
    matches!(c, '\u{1100}'..='\u{115F}' | '\u{2E80}'..='\u{A4CF}' | '\u{AC00}'..='\u{D7A3}' | '\u{F900}'..='\u{FAFF}' | '\u{FF00}'..='\u{FF60}' | '\u{FFE0}'..='\u{FFE6}')
}

/// The columns TEXT takes.
fn columns_of(text: &str) -> usize {
    text.chars().map(|c| if wide(c) { 2 } else { 1 }).sum()
}

/// A narrow pane of wide characters: the tab and the header line are cut
/// by their columns, not their characters, so both show whole within the
/// header.
#[test]
fn wide_characters_are_cut_by_their_columns() {
    let mut vm = session("pill");
    vm.set_frame_geometry(WIDTH_52, 876, 25, 10).unwrap();
    eval(&mut vm, "(progn (rename-buffer \"日本語のとても長いバッファの名前のテストです.txt\")
        (setq-local mode-name \"M\" header-line-format \"✦ 双子座ネオン 高い  迂回  三十九パーセント  二十四秒です\"))");
    assert_eq!(eval(&mut vm, "(char-width ?日)"), "2");
    let header = vm.frame_snapshot(WIDTH_52, 876).unwrap().pane_headers.unwrap().headers.remove(0);
    let tab = header.marks.segments.iter().find(|s| s.name == "tab").unwrap();
    assert!(header.text.utf8[tab.bytes.clone()].contains('…'), "{:?}", header.text.utf8);
    let line = embedded(&header).expect("the header line shows");
    assert_eq!(line, "✦ 双子座ネオン 高い  迂回", "whole segments by their columns");
    assert!(columns_of(&header.text.utf8) <= 52, "{} columns: {:?}", columns_of(&header.text.utf8), header.text.utf8);
    let advances: Vec<f32> = header.text.utf8.chars().map(|c| if wide(c) { 20.0 } else { 10.0 }).collect();
    assert!(header.places(&advances).iter().all(Option::is_some), "every character shows: {:?}", header.text.utf8);
}

/// A header line whose format reads the buffer (an `:eval` form) follows
/// each edit at once; a string of its own text is kept across edits.
#[test]
fn a_dynamic_header_line_follows_each_edit() {
    let mut vm = session("pill");
    eval(&mut vm, "(progn (insert \"Subject hello\") (setq-local header-line-format '(:eval (buffer-substring-no-properties 1 (min 10 (point-max))))))");
    assert_eq!(embedded(&headers(&mut vm).headers[0]).as_deref(), Some("Subject h"));
    eval(&mut vm, "(progn (goto-char (point-min)) (insert \"Re: \"))");
    assert_eq!(embedded(&headers(&mut vm).headers[0]).as_deref(), Some("Re: Subje"));
    eval(&mut vm, "(progn (setq-local header-line-format \"To: 100%% read\") (insert \"x\"))");
    assert_eq!(embedded(&headers(&mut vm).headers[0]).as_deref(), Some("To: 100% read"));
    eval(&mut vm, "(romacs--display-stats t)");
    eval(&mut vm, "(insert \"y\")");
    headers(&mut vm);
    assert_eq!(built(&mut vm), "0", "a literal header line is kept across an edit");
}

/// A buffer's `romacs-pane-header' going from `auto' to `below' stacks its
/// header line under the pane header: its body shrinks, so the next
/// redisplay runs `window-size-change-functions'.
#[test]
fn a_new_placement_runs_the_size_change_functions() {
    let mut vm = session("pill");
    vm.eval_source(&tree_lisp::text("vm/window-change.el")).unwrap();
    eval(&mut vm, "(progn (setq-local header-line-format \"PID  Command\") (setq probe-log nil))");
    snapshot(&mut vm);
    eval(&mut vm, "(add-hook 'window-size-change-functions (lambda (_) (push 'size probe-log)))");
    snapshot(&mut vm);
    eval(&mut vm, "(setq-local romacs-pane-header 'below)");
    snapshot(&mut vm);
    eval(&mut vm, "(push 'below probe-log)");
    snapshot(&mut vm);
    assert_eq!(eval(&mut vm, "(reverse probe-log)"), "(size below)");
}

/// A segment list naming no `header-line` shows none, embedded or not.
#[test]
fn a_header_line_the_segments_leave_out_shows_nowhere() {
    let mut vm = session("pill");
    eval(&mut vm, "(setq-local header-line-format \"bespoke\")");
    assert_eq!(embedded(&headers(&mut vm).headers[0]).as_deref(), Some("bespoke"));
    eval(&mut vm, "(setq romacs-pane-header-segments '(tab right-align vc))");
    let header = headers(&mut vm).headers.remove(0);
    assert_eq!(embedded(&header), None, "{:?}", header.text.utf8);
    assert!(!header.text.utf8.contains("bespoke"), "{:?}", header.text.utf8);
}

/// A click on an embedded header line's span finds its own
/// `[header-line mouse-1]' binding, the event a `tab-line' one; a click
/// on the tab still finds the pane header's.
#[test]
fn a_click_on_an_embedded_header_line_runs_its_binding() {
    let mut vm = session("pill");
    eval(&mut vm, "(progn (defvar hl-clicked nil)
        (setq-local header-line-format
          (list (propertize \"CLICKME\" 'local-map
                  (let ((m (make-sparse-keymap)))
                    (define-key m [header-line mouse-1] (lambda (event) (interactive \"e\") (setq hl-clicked (posn-area (event-start event)))))
                    m)))))");
    let header = headers(&mut vm).headers.remove(0);
    assert_eq!(embedded(&header).as_deref(), Some("CLICKME"));
    let click = |vm: &mut Vm, x: f64| eval(vm, &format!("(progn
        (romacs--pointer-event (list 'romacs-pointer nil 'down-mouse-1 {x} 10 1 0))
        (let* ((event (romacs--pointer-event (list 'romacs-pointer nil 'mouse-1 {x} 10 1 0)))
               (binding (key-binding [tab-line mouse-1] nil nil (event-start event))))
          (setq hl-clicked nil)
          (when (commandp binding) (funcall binding event))
          (list (posn-area (event-start event)) (eq binding (lookup-key global-map [tab-line mouse-1])) hl-clicked)))"));
    let x = f64::from(header.x + header.width) - 12.0 - 35.0;
    assert_eq!(click(&mut vm, x), "(tab-line nil tab-line)", "the header line's own binding");
    assert_eq!(click(&mut vm, f64::from(header.x) + 40.0), "(tab-line t nil)", "the tab's: the pane header's");
}

/// Off the active pane an embedded header line's own colours recede: each
/// foreground 45% of the way to the header's background.
#[test]
fn an_inactive_header_lines_colours_recede() {
    let mut vm = two_panes("pill");
    eval(&mut vm, "(progn (defface romacs-test-accent '((t :foreground \"#ff2000\")) \"A.\")
        (dolist (w (list w1 w2)) (with-current-buffer (window-buffer w)
          (setq-local header-line-format (list (propertize \"✦ neon\" 'face 'romacs-test-accent) \"  plain\")))))");
    let all = headers(&mut vm);
    let colour = |window: u64| {
        let header = all.headers.iter().find(|h| h.window == window).unwrap();
        let at = header.text.utf8.find('✦').unwrap();
        let run = header.text.face_runs.iter().find(|r| r.bytes.contains(&at)).expect("a face of its own");
        (all.faces[run.face.0 as usize].foreground, all.faces[header.face.0 as usize].background)
    };
    let (active, _) = colour(id(&mut vm, "w1"));
    assert_eq!(active, [0xff, 0x20, 0x00]);
    let (inactive, ground) = colour(id(&mut vm, "w2"));
    let blend = |a: u8, b: u8| { let (a, b) = (i32::from(a), i32::from(b)); u8::try_from(a + ((b - a) * 45 + if b >= a { 50 } else { -50 }) / 100).unwrap() };
    assert_eq!(inactive, [blend(0xff, ground[0]), blend(0x20, ground[1]), blend(0x00, ground[2])]);
    assert_ne!(inactive, active);
}

/// The right side opens at its text: a header line after another
/// segment's text keeps a gap from it, and none where a narrow pane
/// dropped that segment.
#[test]
fn the_right_side_opens_at_its_text() {
    let mut vm = session("pill");
    eval(&mut vm, "(progn (setq my-status \"STATUS-TEXT\" romacs-pane-header-segments '(tab right-align (status :var my-status :priority 10) header-line))
        (setq-local header-line-format (concat \"✦ gemini-4-neon · high  bypass  \" (make-string 40 ?x))))");
    let header = headers(&mut vm).headers.remove(0);
    assert!(segments(&header).contains(&"status".into()), "{:?}", header.text.utf8);
    assert!(embedded(&header).is_some_and(|l| l.starts_with("  ✦")), "{:?}", header.text.utf8);
    vm.set_frame_geometry(WIDTH_52, 876, 25, 10).unwrap();
    let header = vm.frame_snapshot(WIDTH_52, 876).unwrap().pane_headers.unwrap().headers.remove(0);
    assert!(!segments(&header).contains(&"status".into()), "{:?}", header.text.utf8);
    assert!(embedded(&header).is_some_and(|l| l.starts_with('✦')), "{:?}", header.text.utf8);
}

/// A header line that names its buffer (`%b`) follows a rename at once.
#[test]
fn a_header_line_follows_its_buffers_new_name() {
    let mut vm = session("pill");
    eval(&mut vm, "(setq-local header-line-format \"Buffer: %b\")");
    assert_eq!(embedded(&headers(&mut vm).headers[0]).as_deref(), Some("Buffer: *scratch*"));
    eval(&mut vm, "(rename-buffer \"renamed-buf\")");
    assert_eq!(embedded(&headers(&mut vm).headers[0]).as_deref(), Some("Buffer: renamed-buf"));
}

/// The text of the segment NAME of W's single header.
fn segment_text(vm: &mut Vm, name: &str) -> String {
    let header = headers(vm).headers.remove(0);
    let segment = header.marks.segments.iter().find(|s| s.name == name).unwrap_or_else(|| panic!("{name} in {:?}", header.text.utf8));
    header.text.utf8[segment.bytes.clone()].to_owned()
}

/// The columns Lisp gives TEXT (`string-width`).
fn string_width(vm: &mut Vm, text: &str) -> usize {
    eval(vm, &format!("(string-width {text:?})")).parse().unwrap()
}

/// Where `…` takes two columns (a Japanese language environment), a name
/// cut in its middle and a status cut at its end, wide or ASCII, keep to
/// their columns with it.
#[test]
fn a_wide_ellipsis_keeps_each_cut_to_its_columns() {
    let mut vm = session("pill");
    eval(&mut vm, "(set-language-environment \"Japanese\")");
    assert_eq!(eval(&mut vm, "(char-width ?…)"), "2");
    eval(&mut vm, "(progn (setq romacs-pane-header-segments '(tab right-align process) romacs-pane-header-name-width 12)
        (setq-local mode-name \"M\" mode-line-process (make-string 60 ?p)))");
    for name in ["日本abcdefghijk.txt", "abcdefghijklmnop.txt"] {
        eval(&mut vm, &format!("(rename-buffer {name:?})"));
        let tab = segment_text(&mut vm, "tab");
        let shown = tab.trim().split("  ").next().unwrap().to_owned();
        assert!(shown.contains('…') && string_width(&mut vm, &shown) <= 12, "{shown:?}");
    }
    let process = segment_text(&mut vm, "process");
    assert!(process.ends_with('…') && string_width(&mut vm, &process) <= 24, "{process:?}");
}

/// A segment list that leaves out `header-line` leaves the tab its usual
/// room: its whole name and its mode, even beside a header line.
#[test]
fn a_tab_with_no_header_line_segment_keeps_its_room() {
    let mut vm = session("pill");
    vm.set_frame_geometry(WIDTH_60, 876, 25, 10).unwrap();
    eval(&mut vm, "(progn (rename-buffer \"a-long-buffer-name-here.el\")
        (setq romacs-pane-header-segments '(tab right-align))
        (setq-local mode-name \"Fundamental\" header-line-format \"✦ gemini-4-neon · high  bypass  39%%\"))");
    let header = vm.frame_snapshot(WIDTH_60, 876).unwrap().pane_headers.unwrap().headers.remove(0);
    assert_eq!(romacs_layout_input::band_columns(header.width, 10), 60, "{}", header.width);
    assert_eq!(header.text.utf8.trim_end(), " a-long-buffer-name-here.el  Fundamental");
}

/// The frame width whose single pane header is 60 columns wide.
const WIDTH_60: u32 = 630;

/// A header line too long for its room drops its last whole segments, no
/// `…`; a special buffer's prose name is cut at its end, its start kept.
#[test]
fn a_cut_header_line_drops_whole_segments() {
    let mut vm = session("pill");
    vm.set_frame_geometry(WIDTH_52, 876, 25, 10).unwrap();
    eval(&mut vm, "(progn (rename-buffer \"*agent: Romacs Status Bar*\")
        (setq-local mode-name \"Agent\" header-line-format \"✦ gemini-4-neon · high  bypass  39%%  24s · C-c TAB stops\"))");
    let header = vm.frame_snapshot(WIDTH_52, 876).unwrap().pane_headers.unwrap().headers.remove(0);
    let tab = header.marks.segments.iter().find(|s| s.name == "tab").unwrap();
    assert_eq!(&header.text.utf8[tab.bytes.clone()], " *agent: Romacs Status… ", "{:?}", header.text.utf8);
    assert_eq!(embedded(&header).as_deref(), Some("✦ gemini-4-neon · high"), "{:?}", header.text.utf8);
}

/// A header line of one segment too long for its room is cut with one
/// `…`, of its own columns where a language environment makes it wide.
#[test]
fn a_lone_long_header_line_segment_takes_an_ellipsis() {
    let mut vm = session("pill");
    vm.set_frame_geometry(WIDTH_52, 876, 25, 10).unwrap();
    eval(&mut vm, "(setq-local mode-name \"M\" header-line-format (make-string 60 ?x))");
    for japanese in [false, true] {
        if japanese { eval(&mut vm, "(set-language-environment \"Japanese\")"); }
        let header = vm.frame_snapshot(WIDTH_52, 876).unwrap().pane_headers.unwrap().headers.remove(0);
        let line = embedded(&header).expect("the header line shows");
        assert!(line.starts_with("xxxx") && line.ends_with('…'), "{line:?}");
        let width = string_width(&mut vm, &header.text.utf8);
        assert!(width <= 52, "{width} columns: {:?}", header.text.utf8);
    }
}
