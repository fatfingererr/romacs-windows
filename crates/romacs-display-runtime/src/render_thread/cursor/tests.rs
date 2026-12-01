use super::*;

fn at(window_id: i64, x: f32, y: f32) -> CursorTarget {
    CursorTarget::new(window_id, (x, y, 8.0, 16.0), 0)
}

#[test]
fn a_move_of_any_kind_stands_the_cursor_at_its_destination_at_once() {
    let mut state = CursorState::default();
    assert!(state.set_target(at(1, 10.0, 20.0)), "the first place is a change");
    // One cell after typing, a line down, a jump, another window.
    for target in [at(1, 18.0, 20.0), at(1, 18.0, 36.0), at(1, 400.0, 600.0), at(2, 5.0, 5.0)] {
        assert!(state.set_target(target.clone()));
        assert_eq!(state.target_cloned(), Some(target));
    }
}

#[test]
fn the_same_place_again_is_no_change() {
    let mut state = CursorState::default();
    state.set_target(at(1, 10.0, 20.0));
    assert!(!state.set_target(at(1, 10.0, 20.0)));
    state.clear_target();
    assert!(state.target_cloned().is_none());
    assert!(state.set_target(at(1, 10.0, 20.0)), "a cursor that comes back is a change");
}

#[test]
fn focus_shows_at_once() {
    let mut state = CursorState::default();
    assert!(state.focused(), "a new window is lit");
    assert!(!state.set_focused(true));
    assert!(state.set_focused(false));
    assert!(!state.focused());
    assert!(state.set_focused(true));
    assert!(state.focused());
}
