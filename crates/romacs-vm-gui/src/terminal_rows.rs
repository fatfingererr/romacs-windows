//! Identify changed grid rows without reading the contents of retained history.

use std::collections::{HashMap, VecDeque};

use alacritty_terminal::grid::{Dimensions, Grid};
use alacritty_terminal::index::Line;
use alacritty_terminal::term::cell::Cell;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ChangedRow {
    pub(crate) id: u64,
    pub(crate) line: Line,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct GridDamage {
    pub(crate) drop_history: usize,
    pub(crate) keep_history: usize,
    pub(crate) history: Vec<u64>,
    pub(crate) screen: Vec<u64>,
    pub(crate) rows: Vec<ChangedRow>,
    pub(crate) cleared: bool,
    pub(crate) reflowed: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct ScreenRow {
    revision: u64,
    cursor: Option<(usize, bool)>,
    bottom: bool,
}

#[derive(Default)]
pub(crate) struct KnownRows {
    history: VecDeque<u64>,
    /// Ranks start at FIRST and advancing the head does not reindex survivors.
    ranks: HashMap<u64, usize>,
    first: usize,
    screen: HashMap<u64, ScreenRow>,
    width_revision: u64,
    cleared_at: u64,
}

impl KnownRows {
    /// The history window of GRID which still belongs to this publication.
    /// Height growth can move a suffix of known history back to the screen.
    fn overlap(&self, grid: &Grid<Cell>, history: usize, cleared: bool) -> (usize, usize) {
        if history != 0 && !cleared && self.width_revision == grid.width_revision() {
            let oldest = grid[Line(-(history as i32))].row_stamp().0;
            if let Some(&rank) = self.ranks.get(&oldest) {
                let drop = rank - self.first;
                let keep = (self.history.len() - drop).min(history);
                return (drop, keep);
            }
        }
        (self.history.len(), 0)
    }

    fn trim(&mut self, drop: usize, keep: usize) {
        for id in self.history.drain(..drop) {
            self.ranks.remove(&id);
        }
        self.first += drop;
        while self.history.len() > keep {
            if let Some(id) = self.history.pop_back() {
                self.ranks.remove(&id);
            }
        }
    }

    fn screen(&mut self, grid: &Grid<Cell>, damage: &mut GridDamage, resized: bool) {
        let previous = std::mem::take(&mut self.screen);
        for row in 0..grid.screen_lines() {
            let line = Line(row as i32);
            let (id, revision) = grid[line].row_stamp();
            let cursor = (grid.cursor.point.line == line)
                .then_some((grid.cursor.point.column.0, grid.cursor.input_needs_wrap));
            let state = ScreenRow {
                revision,
                cursor,
                bottom: row + 1 == grid.screen_lines(),
            };
            if resized || previous.get(&id) != Some(&state) {
                damage.rows.push(ChangedRow { id, line });
            }
            self.screen.insert(id, state);
            damage.screen.push(id);
        }
    }

    /// Capture positions for a publication. Their cells must be read under
    /// the same grid observation.
    pub(crate) fn capture(&mut self, grid: &Grid<Cell>, with_history: bool) -> GridDamage {
        let history = if with_history { grid.history_size() } else { 0 };
        let cleared = self.cleared_at != grid.history_clear_revision();
        let (drop, keep) = self.overlap(grid, history, cleared);
        self.trim(drop, keep);

        let mut damage = GridDamage {
            drop_history: drop,
            keep_history: keep,
            history: Vec::with_capacity(history - keep),
            screen: Vec::with_capacity(grid.screen_lines()),
            rows: Vec::new(),
            cleared,
            reflowed: self.width_revision != grid.width_revision(),
        };
        for row in keep..history {
            let line = Line(row as i32 - history as i32);
            let id = grid[line].row_stamp().0;
            self.ranks.insert(id, self.first + self.history.len());
            self.history.push_back(id);
            damage.history.push(id);
            damage.rows.push(ChangedRow { id, line });
        }
        self.screen(grid, &mut damage, self.width_revision != grid.width_revision());
        self.width_revision = grid.width_revision();
        self.cleared_at = grid.history_clear_revision();
        damage
    }
}
