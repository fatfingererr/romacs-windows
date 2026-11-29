use super::{CTRL, META, SHIFT, translate};
use romacs_display_runtime::thread_comm::{
    InputEvent, PointerAction, PointerPosition, PointerTarget, PositionedPointerInput, ScrollDelta,
};
use romacs_vm::{CommandEvent, HostEvent, HostFrame, HostInput, Vm, WindowEnd};
use std::{collections::VecDeque, time::Duration};

fn at(x: f32, y: f32, action: PointerAction) -> InputEvent {
    InputEvent::PositionedPointer(PositionedPointerInput {
        position: PointerPosition {
            x,
            y,
            target_frame_id: 1,
        },
        target: PointerTarget::Presented {
            presentation: 1,
            hit: None,
        },
        action,
    })
}

fn wheel(y: f32, modifiers: u32) -> PointerAction {
    PointerAction::Scroll {
        delta: ScrollDelta::Lines { x: 0.0, y },
        modifiers,
    }
}

fn button(button: u32, pressed: bool) -> PointerAction {
    PointerAction::Button {
        button,
        pressed,
        modifiers: 0,
    }
}

#[test]
fn pointer_wheel_retains_direction_and_position() {
    let down = translate(at(72.0, 33.0, wheel(-1.0, 0)));
    assert!(
        down.is_some(),
        "positioned downward detent must reach the evaluator as wheel-down"
    );
    assert_ne!(
        down,
        translate(at(72.0, 33.0, wheel(1.0, 0))),
        "wheel-up and wheel-down must differ"
    );
    assert_ne!(
        down,
        translate(at(80.0, 33.0, wheel(-1.0, 0))),
        "wheel events at different pixels must retain distinct positions"
    );
}

#[test]
fn pointer_wheel_retains_modifiers() {
    let down = translate(at(72.0, 33.0, wheel(-1.0, 0)));
    assert_ne!(
        down,
        translate(at(72.0, 33.0, wheel(-1.0, CTRL | META | SHIFT))),
        "C-M-S-wheel-down must differ from wheel-down"
    );
}

#[test]
fn pointer_wheel_retains_line_count() {
    let single = translate(at(72.0, 33.0, wheel(-1.0, 0)));
    assert_ne!(
        single,
        translate(at(72.0, 33.0, wheel(-3.0, 0))),
        "three coalesced detents must preserve their line count"
    );
}

#[test]
fn pointer_mouse_press_and_release_are_distinct() {
    let down = translate(at(72.0, 33.0, button(1, true)));
    let up = translate(at(72.0, 33.0, button(1, false)));
    assert!(
        down.is_some() && up.is_some(),
        "both edges of mouse-1 must reach the evaluator"
    );
    assert_ne!(
        down, up,
        "press and release must retain their distinct event kinds"
    );
}

#[test]
fn pointer_unsupported_actions_are_ignored() {
    for action in [
        PointerAction::Move { modifiers: 0 },
        button(2, true),
        button(3, false),
        wheel(0.0, 0),
        PointerAction::Scroll {
            delta: ScrollDelta::Pixels { x: 0.0, y: -12.0 },
            modifiers: 0,
        },
    ] {
        assert!(
            translate(at(72.0, 33.0, action)).is_none(),
            "out-of-scope or empty input must not enqueue a Lisp event: {action:?}"
        );
    }
}

struct PointerInput(VecDeque<CommandEvent>);

impl HostInput for PointerInput {
    fn input_pending(&mut self) -> bool {
        !self.0.is_empty()
    }

    fn next_event(&mut self, _: Option<Duration>) -> Result<HostEvent, String> {
        Ok(self
            .0
            .pop_front()
            .map_or(HostEvent::Timeout, HostEvent::Key))
    }

    fn redisplay(&mut self, _: HostFrame<'_>) -> Result<Vec<WindowEnd>, String> {
        Ok(vec![])
    }
}

fn with_display(check: impl FnOnce(&mut Vm, &crate::measure::Host) + Send + 'static) {
    std::thread::Builder::new()
        .stack_size(64 << 20)
        .spawn(move || {
            let mut vm = Vm::new();
            vm.set_frame_geometry(960, 800, 20, 10).unwrap();
            vm.set_display_host(Some(Box::new(crate::fonts::Display::new().unwrap())));
            crate::test_home::private_home(&mut vm, "wheel");
            crate::startup::initialize_loadup(&mut vm, crate::startup::Launch::Loadup, None)
                .unwrap();
            let engine = std::rc::Rc::new(std::cell::RefCell::new(
                romacs_layout::LayoutEngine::new().unwrap(),
            ));
            vm.set_layout_host(Some(Box::new(crate::measure::Host {
                engine: engine.clone(),
            })));
            vm.eval_source(include_str!("../harness/wheel_fixture.el"))
                .unwrap();
            check(&mut vm, &crate::measure::Host { engine });
        })
        .unwrap()
        .join()
        .unwrap();
}

fn printed(vm: &mut Vm, form: &str) -> String {
    vm.eval_source(form)
        .and_then(|v| v.display())
        .unwrap_or_else(|error| format!("VM-ERROR {error}"))
}

fn oracle(section: &str) -> serde_json::Value {
    let data: serde_json::Value =
        serde_json::from_str(include_str!("../harness/wheel_oracle.json")).unwrap();
    data[section].clone()
}

fn paint(vm: &mut Vm, host: &crate::measure::Host) {
    let snapshot = vm.frame_snapshot(960, 800).unwrap();
    let (_, ends) = host
        .engine
        .borrow_mut()
        .layout_frame(&snapshot, 1, None)
        .unwrap();
    vm.display_apply_layout(&ends).unwrap();
}

fn setup(vm: &mut Vm, host: &crate::measure::Host, layout: &str) {
    vm.eval_source(&format!("(wheel-fixture-setup '{layout})"))
        .unwrap();
    paint(vm, host);
    assert_eq!(
        printed(vm, "(wheel-fixture-state)"),
        "(origin 1 1 1)",
        "{layout} fixture"
    );
}

fn send(vm: &mut Vm, site: &str, actions: &[PointerAction]) {
    let coordinates = printed(vm, &format!("(wheel-fixture-coordinates '{site})"));
    let mut pixels = coordinates
        .trim_matches(['(', ')'])
        .split_whitespace()
        .map(str::parse::<f32>);
    let x = pixels
        .next()
        .unwrap()
        .unwrap_or_else(|_| panic!("{site} coordinates: {coordinates}"));
    let y = pixels.next().unwrap().unwrap();
    let events: VecDeque<_> = actions
        .iter()
        .filter_map(|&action| translate(at(x, y, action)))
        .collect();
    let count = events.len();
    vm.set_host_input(Some(Box::new(PointerInput(events))));
    for _ in 0..count {
        if vm.eval_source("(input-pending-p)").unwrap().is_nil() {
            break;
        }
        let outcome = vm.host_command().unwrap();
        assert!(
            outcome.signal.is_none(),
            "{site} pointer binding signalled: {outcome:?}"
        );
    }
    vm.set_host_input(None);
}

#[derive(Default)]
struct Differences(Vec<String>);

impl Differences {
    fn compare(&mut self, case: &str, got: &str, expected: &serde_json::Value) {
        let expected = expected.as_str().unwrap();
        if got != expected {
            self.0
                .push(format!("{case}: expected GNU {expected}, got {got}"));
        }
    }

    fn assert_match(self) {
        assert!(self.0.is_empty(), "{}", self.0.join("\n"));
    }
}

#[test]
fn pointer_posn_at_xy_agrees_with_gnu_display() {
    with_display(|vm, host| {
        let expected = oracle("hits");
        let mut differences = Differences::default();
        for layout in ["single", "below", "right"] {
            setup(vm, host, layout);
            for site in ["plain", "past-eol", "tab", "wide", "invisible", "wrapped"] {
                for system in ["frame", "text", "whole"] {
                    let actual = printed(vm, &format!("(wheel-fixture-hit '{site} '{system})"));
                    differences.compare(
                        &format!("posn-at-x-y at {layout}/{site}, {system} coordinates"),
                        &actual,
                        &expected[layout][site],
                    );
                }
            }
        }
        differences.assert_match();
    });
}

fn command(
    vm: &mut Vm,
    host: &crate::measure::Host,
    site: &str,
    actions: &[PointerAction],
) -> String {
    send(vm, site, actions);
    paint(vm, host);
    printed(vm, "(wheel-fixture-result)")
}

#[test]
fn pointer_default_mouse_and_wheel_bindings_match_gnu() {
    with_display(|vm, host| {
        let mut differences = Differences::default();
        let expected = oracle("commands");
        let click = [button(1, true), button(1, false)];
        let detent = [wheel(-1.0, 0)];
        for layout in ["single", "below", "right"] {
            for (name, actions) in [
                ("click", click.as_slice()),
                ("wheel-down", detent.as_slice()),
            ] {
                setup(vm, host, layout);
                let case = format!("{layout}/{name}");
                differences.compare(
                    &case,
                    &command(vm, host, "plain", actions),
                    &expected[&case],
                );
            }
        }
        setup(vm, host, "single");
        differences.compare(
            "single/three-lines",
            &command(vm, host, "plain", &[wheel(-3.0, 0)]),
            &expected["single/three-lines"],
        );
        differences.assert_match();
    });
}

fn check_logged(
    vm: &mut Vm,
    host: &crate::measure::Host,
    cases: &[(&str, &str, &[PointerAction])],
) {
    let mut differences = Differences::default();
    let expected = oracle("commands");
    for (index, &(case, site, actions)) in cases.iter().enumerate() {
        // Transport currently carries no event time. Keep independent
        // gestures outside GNU's default 500 ms multi-click interval.
        if index > 0 {
            std::thread::sleep(Duration::from_millis(550));
        }
        setup(vm, host, "single");
        vm.eval_source("(wheel-fixture-bind-log)").unwrap();
        differences.compare(case, &command(vm, host, site, actions), &expected[case]);
    }
    differences.assert_match();
}

#[test]
fn pointer_lisp_binding_receives_both_positions_and_counts() {
    with_display(|vm, host| {
        let mods = CTRL | META | SHIFT;
        let plain = [button(1, true), button(1, false)];
        let modified = [true, false].map(|pressed| PointerAction::Button {
            button: 1,
            pressed,
            modifiers: mods,
        });
        check_logged(
            vm,
            host,
            &[
                (
                    "logged/double-click",
                    "plain",
                    &[plain[0], plain[1], plain[0], plain[1]],
                ),
                ("logged/C-M-S-click", "plain", &modified),
                ("logged/C-M-S-wheel", "plain", &[wheel(-1.0, mods)]),
                ("logged/three-lines", "plain", &[wheel(-3.0, 0)]),
            ],
        );
    });
}

#[test]
fn pointer_lisp_area_prefixes_match_gnu() {
    with_display(|vm, host| {
        let click = [button(1, true), button(1, false)];
        // Bands of their own: the status bar's clicks are the loop's.
        vm.eval_source("(modify-frame-parameters nil '((romacs-status-bar-lines . 0)))").unwrap();
        check_logged(
            vm,
            host,
            &[
                ("logged/fringe/1", "fringe", &click),
                ("logged/mode-line/1", "mode-line", &click),
                ("logged/plain/4", "plain", &[wheel(1.0, 0)]),
            ],
        );
    });
}

#[test]
fn pointer_bars_and_child_frames_are_not_windows() {
    with_display(|vm, _| {
        vm.eval_source("(modify-frame-parameters nil '((romacs-status-bar-lines . 1) (tab-bar-lines . 1)))").unwrap();
        let frame = vm.frame_snapshot(960, 800).unwrap();
        let on = |x, y, action, frame_id| {
            let InputEvent::PositionedPointer(mut input) = at(x, y, action) else { unreachable!() };
            input.position.target_frame_id = frame_id;
            super::on_window(&InputEvent::PositionedPointer(input), Some(&frame))
        };
        let status = frame.status_bar.as_ref().expect("a status bar");
        let tab = frame.tab_bar.as_ref().expect("a tab bar");
        for action in [button(1, true), button(1, false), wheel(-1.0, 0)] {
            assert!(on(100.0, 300.0, action, 1), "text: {action:?}");
            assert!(!on(100.0, (status.y + status.height / 2) as f32, action, 1), "status bar: {action:?}");
            assert!(!on(100.0, tab.height as f32 / 2.0, action, 1), "tab bar: {action:?}");
            assert!(!on(100.0, 300.0, action, 2), "a child frame: {action:?}");
        }
        assert!(!super::on_window(&at(100.0, 300.0, button(1, true)), None), "before the first paint");
    });
}
