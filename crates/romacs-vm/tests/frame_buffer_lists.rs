//! Each frame's `buffer-list` and `buried-buffer-list` against pinned GNU:
//! recorded by selecting a window, moved by burying, dropped by a kill and
//! set by `modify-frame-parameters`, and read first by `buffer-list` and
//! `other-buffer` of the frame (`frame_buffer_lists.el`), evaluated form by
//! form in one session over a host that shows two top-level frames, and
//! compared, as printed, with pinned GNU X11's answers
//! (`frame_buffer_lists.gnu`, `child_frames_oracle.py --probe`).
use romacs_vm::{HostEvent, HostFrame, HostInput, Vm};
#[path = "support/gui_probe.rs"]
#[expect(dead_code, reason = "only uses the display host on a prelude-only VM")]
mod gui_probe;

/// A host whose display shows any number of top-level frames, and which
/// is never asked for input.
struct Display;

impl HostInput for Display {
    fn input_pending(&mut self) -> bool { false }
    fn redisplay(&mut self, _: HostFrame) -> Result<Vec<romacs_vm::WindowEnd>, String> { Ok(vec![]) }
    fn next_event(&mut self, _: Option<std::time::Duration>) -> Result<HostEvent, String> { Err("no input".into()) }
    fn top_level_frames(&mut self) -> bool { true }
}

fn forms(text: &str) -> impl Iterator<Item = &str> {
    text.lines().filter(|line| !line.is_empty() && !line.starts_with(';'))
}

fn session() -> Vm {
    let mut vm = Vm::new();
    vm.install_lisp_prelude().unwrap();
    vm.set_frame_geometry(800, 600, 20, 10).unwrap();
    vm.set_display_host(Some(Box::new(gui_probe::Pgtk)));
    assert!(vm.open_display());
    vm.eval_source("(set-buffer \"*scratch*\")").unwrap();
    vm.set_host_input(Some(Box::new(Display)));
    vm
}

fn answer(vm: &mut Vm, form: &str) -> String {
    if form.starts_with("(setq ") {
        return vm.eval_source(form).map_or_else(|e| format!("setup failed: {e}"), |_| "-".to_owned());
    }
    let source = format!("(prin1-to-string (condition-case e {form} (error (list 'signal e))))");
    vm.eval_source(&source).and_then(romacs_vm::Local::display).map_or_else(|e| format!("eval failed: {e}"), |printed| {
        printed[1..printed.len() - 1].replace("\\\"", "\"").replace("\\\\", "\\")
    })
}

/// The probe's forms whose answer differs from pinned GNU's, each run
/// after BEFORE.
fn differences(vm: &mut Vm, before: &str) -> Vec<String> {
    let probe = include_str!("frame_buffer_lists.el");
    let expected: Vec<&str> = forms(include_str!("frame_buffer_lists.gnu")).collect();
    let actual: Vec<String> = forms(probe).map(|form| { vm.eval_source(before).unwrap(); answer(vm, form) }).collect();
    assert_eq!(actual.len(), expected.len(), "frame_buffer_lists.gnu is stale: rerun child_frames_oracle.py --probe");
    forms(probe).zip(&expected).zip(&actual).filter(|((_, gnu), romacs)| gnu != romacs)
        .map(|((form, gnu), romacs)| format!("{form}\n  GNU    {gnu}\n  Romacs {romacs}")).collect()
}

#[test]
fn frame_buffer_lists_match_pinned_gnu() {
    let failures = differences(&mut session(), "nil");
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// The lists are the frames' own roots: a collection at every allocation,
/// and a full one before each form, leaves every answer GNU's.
#[test]
fn frame_buffer_lists_survive_collections() {
    let mut vm = session();
    vm.set_collection_floor(1);
    let failures = differences(&mut vm, "(garbage-collect)");
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
