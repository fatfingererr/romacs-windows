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

fn landing(window_id: i64, row: f32) -> Landing {
    Landing {
        window_id,
        buffer_id: 1,
        window_start: 1,
        modiff: BufferModiff::new(7),
        rect: Rect::new(10.0, row * 16.0, 8.0, 16.0),
    }
}

/// A cursor that lands at FROM and then at TO under the default config.
fn moved(from: Landing, to: Landing) -> CursorState {
    let mut state = CursorState::default();
    let config = CursorStreakConfig::default();
    state.land(Some(from), &config);
    state.land(Some(to), &config);
    state
}

#[test]
fn a_jump_of_five_rows_in_one_window_streaks_and_four_does_not() {
    assert!(moved(landing(1, 0.0), landing(1, 5.0)).streak_running());
    assert!(moved(landing(1, 10.0), landing(1, 5.0)).streak_running(), "up as down");
    assert!(!moved(landing(1, 0.0), landing(1, 4.0)).streak_running());
}

#[test]
fn another_window_a_scroll_or_an_edit_never_streaks() {
    assert!(!moved(landing(1, 0.0), landing(2, 9.0)).streak_running(), "C-x o");
    let scrolled = Landing { window_start: 400, ..landing(1, 9.0) };
    assert!(!moved(landing(1, 0.0), scrolled).streak_running(), "a viewport jump");
    let edited = Landing { modiff: BufferModiff::new(8), ..landing(1, 9.0) };
    assert!(!moved(landing(1, 0.0), edited).streak_running(), "typing or a yank");
    let other_buffer = Landing { buffer_id: 2, ..landing(1, 9.0) };
    assert!(!moved(landing(1, 0.0), other_buffer).streak_running());
}

#[test]
fn a_streak_turned_off_or_reduced_never_starts() {
    let mut state = CursorState::default();
    let off = CursorStreakConfig { enabled: false, ..CursorStreakConfig::default() };
    state.land(Some(landing(1, 0.0)), &off);
    state.land(Some(landing(1, 9.0)), &off);
    assert!(!state.streak_running());
}

#[test]
fn a_streak_starts_only_after_the_frame_that_shows_the_cursor_landed_and_then_ends() {
    let start = romacs_display_protocol::frame_time::observe_platform_now();
    let t = |ms| start.plus(Duration::from_millis(ms));
    let mut state = moved(landing(1, 0.0), landing(1, 9.0));
    assert_eq!(state.streak_for_frame(t(0)), None, "the destination frame draws the cursor alone");
    let early = state.streak_for_frame(t(8)).expect("the next frame draws the streak");
    assert_eq!((early.from, early.to), (landing(1, 0.0).rect, landing(1, 9.0).rect));
    assert!((early.progress - 0.08).abs() < 1e-3);
    assert!(state.streak_running());
    assert_eq!(state.streak_for_frame(t(100)), None, "its time is up");
    assert!(!state.streak_running(), "and it asks for no more frames");
    assert_eq!(state.streak_for_frame(t(108)), None);
}

#[test]
fn the_same_landing_again_keeps_the_streak_and_another_move_ends_it() {
    let config = CursorStreakConfig::default();
    let mut state = moved(landing(1, 0.0), landing(1, 9.0));
    state.land(Some(landing(1, 9.0)), &config);
    assert!(state.streak_running(), "the same frame again");
    state.land(Some(Landing { modiff: BufferModiff::new(8), ..landing(1, 9.0) }), &config);
    assert!(!state.streak_running(), "typing at the landing ends it");
}
