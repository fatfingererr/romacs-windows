use alacritty_terminal::grid::Grid;
use alacritty_terminal::index::{Column, Line};
use alacritty_terminal::term::cell::Cell;

#[path = "../src/terminal_rows.rs"]
mod terminal_rows;
use terminal_rows::KnownRows;

fn scroll(grid: &mut Grid<Cell>, mut lines: usize) {
    while lines != 0 {
        let count = lines.min(4);
        grid.scroll_up(&(Line(0)..Line(4)), count);
        lines -= count;
    }
}

#[test]
fn rollover_only_reads_appended_history_and_changed_screen_rows() {
    for history in [1_000, 10_000, 100_000] {
        let mut grid = Grid::<Cell>::new(4, 12, history);
        scroll(&mut grid, history);
        let mut known = KnownRows::default();
        let first = known.capture(&grid, true);
        assert_eq!(first.history.len(), history);
        grid.scroll_up(&(Line(0)..Line(4)), 1);
        let damage = known.capture(&grid, true);
        assert_eq!((damage.drop_history, damage.keep_history), (1, history - 1));
        assert_eq!(damage.history, [first.screen[0]]);
        assert_eq!(&damage.screen[..3], &first.screen[1..]);
        assert!(damage.rows.len() <= 4, "{history}: {damage:?}");
    }
}

#[test]
fn screen_first_backfill_uses_the_ids_already_drawn() {
    let mut grid = Grid::<Cell>::new(4, 8, 16);
    scroll(&mut grid, 10);
    let mut known = KnownRows::default();
    let screen = known.capture(&grid, false);
    assert!(screen.history.is_empty());
    grid.scroll_up(&(Line(0)..Line(4)), 1);
    let backfill = known.capture(&grid, true);
    assert_eq!(backfill.history.last(), screen.screen.first());
    assert_eq!(&backfill.screen[..3], &screen.screen[1..]);
}

#[test]
fn growth_moves_a_history_row_into_the_screen_and_clear_is_explicit() {
    let mut grid = Grid::<Cell>::new(4, 8, 8);
    scroll(&mut grid, 8);
    let mut known = KnownRows::default();
    let first = known.capture(&grid, true);
    grid.resize(true, 5, 8);
    let grown = known.capture(&grid, true);
    assert_eq!((grown.drop_history, grown.keep_history), (0, 7));
    assert_eq!(grown.screen.first(), first.history.last());
    assert!(!grown.cleared);

    grid.clear_history();
    let cleared = known.capture(&grid, true);
    assert!(cleared.cleared);
    assert_eq!((cleared.drop_history, cleared.keep_history), (7, 0));
    assert_eq!(cleared.screen, grown.screen);
    assert!(cleared.rows.is_empty());
}

#[test]
fn a_cursor_only_move_invalidates_old_and_new_projection() {
    let mut grid = Grid::<Cell>::new(4, 8, 8);
    let mut known = KnownRows::default();
    let first = known.capture(&grid, true);
    grid.cursor.point.line = Line(2);
    grid.cursor.point.column = Column(5);
    let changed = known.capture(&grid, true);
    assert_eq!(changed.screen, first.screen);
    assert_eq!(changed.rows.iter().map(|row| row.id).collect::<Vec<_>>(),
               [first.screen[0], first.screen[2]]);
    assert!(known.capture(&grid, true).rows.is_empty());
}

#[test]
fn coalesced_width_changes_are_visible_even_if_the_final_width_matches() {
    let mut grid = Grid::<Cell>::new(4, 8, 8);
    scroll(&mut grid, 8);
    let mut known = KnownRows::default();
    let first = known.capture(&grid, true);
    grid.resize(true, 4, 4);
    grid.resize(true, 4, 8);
    let reflowed = known.capture(&grid, true);
    assert_eq!(reflowed.screen, first.screen);
    assert_eq!(reflowed.keep_history, 0);
    assert_eq!(reflowed.history, first.history);
}

#[test]
fn a_row_rewritten_between_grow_and_shrink_is_sent_back_as_history() {
    let mut grid = Grid::<Cell>::new(4, 8, 8);
    scroll(&mut grid, 8);
    grid.cursor.point.line = Line(3);
    let mut known = KnownRows::default();
    let before = known.capture(&grid, true);

    grid.resize(true, 5, 8);
    known.note_resize(&grid);
    assert_eq!(Some(&grid[Line(0)].row_stamp().0), before.history.last());
    grid[Line(0)][Column(0)].c = 'X';
    grid.resize(true, 4, 8);
    known.note_resize(&grid);

    let after = known.capture(&grid, true);
    assert_eq!(after.keep_history, 7);
    assert_eq!(after.history, before.history[7..]);
    assert!(after.rows.iter().any(|row| row.line == Line(-1)));
}
