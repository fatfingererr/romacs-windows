//! Project identified updates into byte edits while keeping committed rows.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;

use alacritty_terminal::grid::{ReflowedRow, SourceSpan};
use alacritty_terminal::term::TermMode;
use alacritty_terminal::vte::ansi::NamedColor;
use romacs_vm::{TerminalDelta, TerminalEdit, TerminalSnapshot, TerminalStyleRun};

use crate::terminal_proto::{self, Push, damage::{Damage, GridDamage}};
use crate::terminal_service::{Projected, project};

#[derive(Clone)]
struct Row {
    text: Arc<Projected>,
    id: u64,
    /// Absolute history coordinate. Screen rows use their local coordinate.
    at: usize,
}

#[derive(Default)]
struct Grid {
    history: VecDeque<Row>,
    screen: Vec<Row>,
    cursor: usize,
}

struct Prepared {
    drop: usize,
    keep: usize,
    history: Vec<Row>,
    screen: Vec<Row>,
    cursor: usize,
    delta: TerminalDelta,
}

/// Gaps between unchanged source spans. Source coordinates must move
/// forward in both transcripts.
struct Splices<'a> {
    edits: Vec<TerminalEdit>,
    new_text: &'a str,
    old_at: usize,
    new_at: usize,
}

impl Splices<'_> {
    fn copy_to(&mut self, old: usize, new: usize, bytes: usize) -> Result<(), ()> {
        if old < self.old_at || new < self.new_at {
            return Err(());
        }
        if old != self.old_at || new != self.new_at {
            let text = self.new_text.get(self.new_at..new).ok_or(())?.to_owned();
            self.edits.push(TerminalEdit { bytes: self.old_at..old, text });
        }
        self.old_at = old + bytes;
        self.new_at = new + bytes;
        Ok(())
    }

    fn columns(&mut self, old: &Row, new: &Row, span: &SourceSpan) -> Result<(), ()> {
        let count = span.columns.min(old.text.cells().saturating_sub(span.old_column))
            .min(new.text.cells().saturating_sub(span.new_column));
        for displacement in 0..count {
            let a = old.text.cell_bytes(span.old_column + displacement);
            let b = new.text.cell_bytes(span.new_column + displacement);
            let (before, after) = (&old.text.text[a.clone()], &new.text.text[b.clone()]);
            let keep = if before == after { a.len() } else {
                before.chars().zip(after.chars()).take_while(|(a, b)| a == b)
                    .map(|(ch, _)| ch.len_utf8()).sum()
            };
            if keep != 0 {
                self.copy_to(old.at + a.start, new.at + b.start, keep)?;
            }
        }
        Ok(())
    }

    fn row(&mut self, old: &Row, new: &Row) -> Result<(), ()> {
        if old.text.text == new.text.text {
            return self.copy_to(old.at, new.at, old.text.text.len());
        }
        self.columns(old, new, &SourceSpan {
            old_row: old.id, old_column: 0, new_column: 0,
            columns: old.text.cells().min(new.text.cells()),
        })?;
        self.newline(old, new)
    }

    fn newline(&mut self, old: &Row, new: &Row) -> Result<(), ()> {
        if old.text.text.ends_with('\n') && new.text.text.ends_with('\n') {
            let before = old.at + old.text.text.len() - 1;
            if before >= self.old_at {
                self.copy_to(before, new.at + new.text.text.len() - 1, 1)?;
            }
        }
        Ok(())
    }
}

impl Grid {
    fn origin(&self) -> usize {
        self.history.front().map_or(0, |row| row.at)
    }

    fn screen_at(&self) -> usize {
        self.history.back().map_or(0, |row| row.at + row.text.text.len() - self.origin())
    }

    fn len(&self) -> usize {
        self.screen_at() + self.screen.last().map_or(0, |row| row.at + row.text.text.len())
    }

    fn history_byte(&self, index: usize) -> usize {
        self.history.get(index).map_or_else(|| self.screen_at(), |row| row.at - self.origin())
    }

    /// Only old rows affected by the publication can occur in its tail.
    fn old_rows(&self, first: usize) -> HashMap<u64, Row> {
        let (origin, screen_at) = (self.origin(), self.screen_at());
        let history = self.history.range(first..).map(|row| Row { at: row.at - origin, ..row.clone() });
        let screen = self.screen.iter().map(|row| Row { at: row.at + screen_at, ..row.clone() });
        history.chain(screen).map(|row| (row.id, row)).collect()
    }

    fn prepare(&self, damage: GridDamage, state: &Push) -> Result<Prepared, ()> {
        let (drop, keep) = (damage.drop_history as usize, damage.keep_history as usize);
        if drop + keep > self.history.len() || damage.screen.len() != usize::from(state.rows)
            || usize::from(damage.cursor_line) >= damage.screen.len()
            || damage.cursor_column >= state.columns
        {
            return Err(());
        }
        let (head, kept_end) = (self.history_byte(drop), self.history_byte(drop + keep));
        let reflowed = damage.reflowed;
        if reflowed && keep != 0 { return Err(()); }
        let old_rows = self.old_rows(if reflowed { 0 } else { drop + keep });
        let tail = Tail::prepare(damage, &old_rows, state.columns)?;
        let mut splices = Splices { edits: Vec::new(), new_text: &tail.text,
                                   old_at: kept_end, new_at: 0 };
        let preserve_from = if reflowed { 0 } else { head };
        if preserve_from != 0 {
            splices.edits.push(TerminalEdit { bytes: 0..preserve_from, text: String::new() });
        } else if reflowed {
            splices.old_at = 0;
        }
        tail.match_old(&old_rows, &mut splices)?;
        splices.copy_to(self.len(), tail.text.len(), 0)?;
        let edits = splices.edits;
        let stable = kept_end - head;
        let cursor = stable + tail.cursor;
        let delta = TerminalDelta {
            edits: if self.screen.is_empty() && edits.is_empty() { vec![TerminalEdit { bytes: 0..0, text: String::new() }] } else { edits },
            keep_styles: head..kept_end,
            styles: tail.styles(stable),
            cursor_byte: cursor,
            screen_start_byte: stable + tail.history_bytes,
            alternate_screen: tail.alternate,
        };
        let history = tail.history;
        let screen = tail.screen;
        Ok(Prepared { drop, keep, history, screen, cursor, delta })
    }

    fn commit(&mut self, prepared: Prepared) -> TerminalDelta {
        self.history.drain(..prepared.drop);
        self.history.truncate(prepared.keep);
        let base = self.history.back().map_or(0, |row| row.at + row.text.text.len());
        self.history.extend(prepared.history.into_iter().map(|row| Row { at: base + row.at, ..row }));
        self.screen = prepared.screen;
        self.cursor = prepared.cursor;
        prepared.delta
    }
}

struct Tail {
    alternate: bool,
    history: Vec<Row>,
    screen: Vec<Row>,
    text: String,
    history_bytes: usize,
    cursor: usize,
    reflow: HashMap<u64, ReflowedRow>,
}

impl Tail {
    fn prepare(damage: GridDamage, old_rows: &HashMap<u64, Row>, columns: u16) -> Result<Self, ()> {
        let cursor_row = damage.cursor_line as usize;
        let last = damage.screen.len() - 1;
        let change_count = damage.rows.len();
        let mut changed: HashMap<_, _> = damage.rows.into_iter().collect();
        if changed.len() != change_count { return Err(()); }
        let mut seen = HashSet::with_capacity(damage.history.len() + damage.screen.len());
        let mut text = String::new();
        let mut cursor = 0;
        let mut read = |id, cursor_at, bottom| {
            if id == 0 || !seen.insert(id) { return Err(()); }
            let projection = if let Some(row) = changed.remove(&id) {
                if row.len() > usize::from(columns) { return Err(()); }
                Arc::new(project(&row, usize::from(columns), cursor_at, bottom, None))
            } else {
                old_rows.get(&id).ok_or(())?.text.clone()
            };
            let at = text.len();
            if let Some(within) = projection.cursor {
                cursor = at + within;
            }
            text.push_str(&projection.text);
            Ok(Row { text: projection, id, at })
        };
        let history = damage.history.into_iter().map(|id| read(id, None, false)).collect::<Result<Vec<_>, ()>>()?;
        let history_bytes = history.last().map_or(0, |row| row.at + row.text.text.len());
        let mut screen = Vec::new();
        for (line, id) in damage.screen.into_iter().enumerate() {
            let cursor_at = (line == cursor_row).then_some((usize::from(damage.cursor_column), damage.cursor_wraps));
            screen.push(read(id, cursor_at, line == last)?);
        }
        if !changed.is_empty() {
            return Err(());
        }
        let reflow = damage.reflow.into_iter().map(|row| (row.id, row)).collect();
        let mut result = Self {
            alternate: damage.alternate, history, screen, text, history_bytes, cursor, reflow,
        };
        for row in &mut result.screen {
            row.at -= history_bytes;
        }
        Ok(result)
    }

    fn rows(&self) -> impl Iterator<Item = Row> + '_ {
        self.history.iter().cloned().chain(self.screen.iter().map(|row| Row {
            at: self.history_bytes + row.at, ..row.clone()
        }))
    }

    fn match_old(&self, old: &HashMap<u64, Row>, splices: &mut Splices<'_>) -> Result<(), ()> {
        for row in self.rows() {
            if let Some(origins) = self.reflow.get(&row.id) {
                for source in &origins.sources {
                    if let Some(old) = old.get(&source.old_row) {
                        splices.columns(old, &row, source)?;
                    }
                }
                if let Some(source) = origins.hard_break.and_then(|id| old.get(&id)) {
                    splices.newline(source, &row)?;
                }
            } else if let Some(old) = old.get(&row.id) {
                splices.row(old, &row)?;
            }
        }
        Ok(())
    }

    fn styles(&self, stable: usize) -> Vec<TerminalStyleRun> {
        let mut styles = Vec::new();
        for row in self.rows() {
            let at = stable + row.at;
            styles.extend(row.text.styles.iter().map(|run| TerminalStyleRun {
                bytes: at + run.bytes.start..at + run.bytes.end,
                style: run.style,
            }));
        }
        styles
    }
}

#[derive(Default)]
pub(crate) struct Projection {
    main: Grid,
    alternate: Grid,
    revision: u64,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::terminal_proto::Cell;
    use crate::terminal_publication::Publisher;
    use alacritty_terminal::event::VoidListener;
    use alacritty_terminal::grid::Dimensions;
    use alacritty_terminal::index::Column;
    use alacritty_terminal::vte::ansi::{Processor, StdSyncHandler};

    struct Size(usize, usize);

    impl Dimensions for Size {
        fn columns(&self) -> usize { self.0 }
        fn screen_lines(&self) -> usize { self.1 }
        fn total_lines(&self) -> usize { self.1 }
    }

    fn one_reflow(sources: Vec<SourceSpan>) -> HashMap<u64, ReflowedRow> {
        [(7, ReflowedRow { id: 7, sources, hard_break: Some(7) })].into_iter().collect()
    }

    #[test]
    fn reflow_preserves_an_unchanged_hard_break() {
        let raw = vec![Cell { c: 'x', ..Cell::default() }];
        let line = |columns| Row { text: Arc::new(project(&raw, columns, None, false, None)), id: 7, at: 0 };
        let before = line(8);
        let after = line(16);
        let tail = Tail {
            text: String::from("x\n"), alternate: false, history: vec![after], screen: vec![],
            history_bytes: 2, cursor: 0, reflow: one_reflow(vec![SourceSpan {
                old_row: 7, old_column: 0, new_column: 0, columns: 8,
            }]),
        };
        let mut edits = Splices { edits: vec![], new_text: &tail.text, old_at: 0, new_at: 0 };
        tail.match_old(&[(7, before)].into_iter().collect(), &mut edits).unwrap();
        edits.copy_to(2, 2, 0).unwrap();
        assert!(edits.edits.is_empty(), "{:?}", edits.edits);
    }

    #[test]
    fn deleting_all_columns_preserves_the_rows_hard_break() {
        let line = |raw| Row { text: Arc::new(project(&raw, 8, None, false, None)), id: 7, at: 0 };
        let before = line(vec![Cell { c: 'x', ..Cell::default() }]);
        let after = line(vec![]);
        let tail = Tail {
            text: String::from("\n"), alternate: false, history: vec![after], screen: vec![],
            history_bytes: 1, cursor: 0, reflow: one_reflow(vec![]),
        };
        let mut edits = Splices { edits: vec![], new_text: &tail.text, old_at: 0, new_at: 0 };
        tail.match_old(&[(7, before)].into_iter().collect(), &mut edits).unwrap();
        edits.copy_to(2, 1, 0).unwrap();
        assert_eq!(edits.edits, [TerminalEdit { bytes: 0..1, text: String::new() }]);
    }

    #[test]
    fn delete_and_width_change_in_one_publication_keep_the_hard_break() {
        for (initial, cols, before, after, deleted) in [
            ("x\r\n", 16, "\x1b[H\x1b[8P\x1b[2;1H", "", 0..1),
            ("abcdefgh\r\n", 4, "", "\x1b[H\x1b[4P\x1b[2;1H", 4..8),
        ] {
            let mut term = alacritty_terminal::Term::new(Default::default(), &Size(8, 4), VoidListener);
            let mut parser = Processor::<StdSyncHandler>::new();
            let mut publisher = Publisher::default();
            let mut projection = Projection::default();
            let capture = |term: &mut alacritty_terminal::Term<VoidListener>, publisher: &mut Publisher,
                           columns, revision| {
                let state = Push { columns, rows: 4, running: true, ..Push::default() };
                let (primary, alternate) = term.grids_mut();
                publisher.capture(primary, alternate, false, true, state, revision, |row, columns| {
                    (0..columns).map(|column| {
                        let cell = &row[Column(column)];
                        Cell { c: cell.c, flags: cell.flags, ..Cell::default() }
                    }).collect()
                }).unwrap()
            };
            parser.advance(&mut term, initial.as_bytes());
            projection.apply(capture(&mut term, &mut publisher, 8, 1)).unwrap();
            parser.advance(&mut term, before.as_bytes());
            let lineage = term.resize_with_lineage(Size(usize::from(cols), 4));
            let (primary, alternate) = term.grids_mut();
            publisher.resized(lineage, primary, alternate);
            parser.advance(&mut term, after.as_bytes());

            let delta = projection.apply(capture(&mut term, &mut publisher, cols, 2)).unwrap();
            assert_eq!(delta[0].edits, [TerminalEdit { bytes: deleted, text: String::new() }]);
        }
    }

    #[test]
    fn truncating_an_alternate_row_preserves_its_hard_break() {
        let raw = ('a'..='f').map(|c| Cell { c, ..Cell::default() }).collect::<Vec<_>>();
        let line = |columns| Row { text: Arc::new(project(&raw, columns, None, false, None)), id: 7, at: 0 };
        let (before, after) = (line(8), line(4));
        let tail = Tail {
            text: String::from("abcd\n"), alternate: true, history: vec![after], screen: vec![],
            history_bytes: 5, cursor: 0, reflow: one_reflow(vec![SourceSpan {
                old_row: 7, old_column: 0, new_column: 0, columns: 4,
            }]),
        };
        let mut edits = Splices { edits: vec![], new_text: &tail.text, old_at: 0, new_at: 0 };
        tail.match_old(&[(7, before)].into_iter().collect(), &mut edits).unwrap();
        edits.copy_to(7, 5, 0).unwrap();
        assert_eq!(edits.edits, [TerminalEdit { bytes: 4..6, text: String::new() }]);
    }

    #[test]
    fn adding_a_combining_mark_does_not_replace_the_base_character() {
        let base = Cell { c: '界', ..Cell::default() };
        let combined = Cell { zero_width: vec!['\u{301}'], ..base.clone() };
        let line = |cell| Row { text: Arc::new(project(&vec![cell], 8, None, false, None)), id: 1, at: 0 };
        let (old, new) = (line(base), line(combined));
        let mut edits = Splices { edits: vec![], new_text: &new.text.text, old_at: 0, new_at: 0 };
        edits.row(&old, &new).unwrap();
        edits.copy_to(old.text.text.len(), new.text.text.len(), 0).unwrap();
        assert_eq!(edits.edits, [TerminalEdit { bytes: 3..3, text: "\u{301}".into() }]);
    }
}

impl Projection {
    pub(crate) fn apply(&mut self, damage: Damage)
        -> Result<Vec<TerminalDelta>, ()>
    {
        if damage.base != self.revision && damage.base != 0 {
            return Err(());
        }
        let empty = Self::default();
        let base = if damage.base == 0 { &empty } else { &*self };
        if damage.state.colors.iter().any(|(index, _)| usize::from(*index) >= terminal_proto::COLORS) { return Err(()); }
        let mut pending = Vec::new();
        for grid in damage.grids {
            let alternate = grid.alternate;
            let owner = if alternate { &base.alternate } else { &base.main };
            pending.push((alternate, owner.prepare(grid, &damage.state)?));
        }
        if damage.base == 0 { *self = empty; }
        let mut deltas = Vec::new();
        for (alternate, prepared) in pending {
            let owner = if alternate { &mut self.alternate } else { &mut self.main };
            deltas.push(owner.commit(prepared));
        }
        self.revision = damage.state.revision;
        Ok(deltas)
    }

    pub(crate) fn snapshot(&self, state: &Push) -> TerminalSnapshot {
        let mode = TermMode::from_bits_truncate(state.mode);
        let alternate_screen = mode.contains(TermMode::ALT_SCREEN);
        let grid = if alternate_screen { &self.alternate } else { &self.main };
        let mut text = String::new();
        let mut styles = Vec::new();
        for row in grid.history.iter().chain(&grid.screen) {
            styles.extend(row.text.styles.iter().map(|run| TerminalStyleRun {
                bytes: text.len() + run.bytes.start..text.len() + run.bytes.end, style: run.style.with_palette(&state.colors),
            }));
            text.push_str(&row.text.text);
        }
        let color = |wanted: NamedColor| state.colors.iter().find_map(|&(index, color)| {
            (usize::from(index) == wanted as usize).then_some(color)
        });
        TerminalSnapshot { revision: self.revision, text: text.into(), styles: styles.into(),
            default_colors: [color(NamedColor::Foreground), color(NamedColor::Background)],
            cursor_byte: grid.cursor, screen_start_byte: grid.screen_at(),
            columns: state.columns, rows: state.rows, alternate_screen, running: state.running,
            application_cursor: mode.contains(TermMode::APP_CURSOR),
            bracketed_paste: mode.contains(TermMode::BRACKETED_PASTE) }
    }
}
