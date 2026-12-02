//! Cell provenance for the duration of a width change.
use std::ops::{Deref, DerefMut, Range};

use super::{GridCell, Row};
use crate::term::cell::Flags;

/// A run copied from an old row into a row made by reflow.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SourceSpan {
    pub old_row: u64,
    pub old_column: usize,
    pub new_column: usize,
    pub columns: usize,
}

/// The source cells of one surviving row, in new column order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReflowedRow {
    pub id: u64,
    pub sources: Vec<SourceSpan>,
    /// The old row whose hard line break ends this row.
    pub hard_break: Option<u64>,
}

pub(super) fn in_columns(sources: &[SourceSpan], columns: Range<usize>) -> Vec<SourceSpan> {
    sources
        .iter()
        .filter_map(|source| {
            let start = columns.start.max(source.new_column);
            let end = columns.end.min(source.new_column + source.columns);
            (start < end).then(|| SourceSpan {
                old_row: source.old_row,
                old_column: source.old_column + start - source.new_column,
                new_column: start - columns.start,
                columns: end - start,
            })
        })
        .collect()
}

fn offset(sources: &mut [SourceSpan], columns: usize) {
    for source in sources {
        source.new_column += columns;
    }
}

pub(super) struct ReflowCells<T> {
    cells: Vec<T>,
    sources: Vec<SourceSpan>,
    pub(super) hard_break: Option<u64>,
}

impl<T> ReflowCells<T> {
    pub(super) fn empty() -> Self {
        Self {
            cells: Vec::new(),
            sources: Vec::new(),
            hard_break: None,
        }
    }

    pub(super) fn push_spacer(&mut self, spacer: T) {
        self.cells.push(spacer);
    }

    pub(super) fn move_first(&mut self, cell: T, mut sources: Vec<SourceSpan>) {
        self.cells.insert(0, cell);
        offset(&mut self.sources, 1);
        sources.append(&mut self.sources);
        self.sources = sources;
    }

    pub(super) fn truncate(&mut self, columns: usize) {
        self.cells.truncate(columns);
        self.sources = in_columns(&self.sources, 0..columns);
    }
}

impl<T> Deref for ReflowCells<T> {
    type Target = [T];

    fn deref(&self) -> &Self::Target {
        &self.cells
    }
}

impl<T> DerefMut for ReflowCells<T> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.cells
    }
}

pub(super) struct ReflowRow<T> {
    row: Row<T>,
    sources: Vec<SourceSpan>,
    pub(super) hard_break: Option<u64>,
}

impl<T: Default + GridCell> ReflowRow<T> {
    pub(super) fn old(mut row: Row<T>) -> Self {
        let id = row.row_stamp().0;
        let hard_break = (!row.last().is_some_and(|cell| cell.flags().contains(Flags::WRAPLINE))).then_some(id);
        let sources = row.take_column_sources().unwrap_or_else(|| vec![SourceSpan {
            old_row: id,
            old_column: 0,
            new_column: 0,
            columns: row.len(),
        }]);
        Self { row, sources, hard_break }
    }

    pub(super) fn blank(columns: usize) -> Self {
        Self {
            row: Row::new(columns),
            sources: Vec::new(),
            hard_break: None,
        }
    }

    pub(super) fn from_wrapped(mut wrapped: ReflowCells<T>, columns: usize) -> Self {
        let occ = wrapped.len();
        if occ < columns {
            wrapped.cells.resize_with(columns, T::default);
        }
        Self {
            row: Row::from_vec(wrapped.cells, occ),
            sources: wrapped.sources,
            hard_break: wrapped.hard_break,
        }
    }

    pub(super) fn into_parts(self) -> (Row<T>, ReflowedRow) {
        let lineage = ReflowedRow {
            id: self.row.row_stamp().0,
            sources: self.sources,
            hard_break: self.hard_break.filter(|_| {
                !self.row.last().is_some_and(|cell| cell.flags().contains(Flags::WRAPLINE))
            }),
        };
        (self.row, lineage)
    }

    pub(super) fn front_split_off(&mut self, columns: usize) -> ReflowCells<T> {
        let cells = self.row.front_split_off(columns);
        let sources = in_columns(&self.sources, 0..columns);
        self.sources = in_columns(&self.sources, columns..columns + self.row.len());
        ReflowCells { cells, sources, hard_break: None }
    }

    pub(super) fn shrink(&mut self, columns: usize) -> Option<ReflowCells<T>> {
        let old_len = self.row.len();
        let cells = self.row.shrink(columns);
        if old_len == self.row.len() {
            return None;
        }

        let sources = std::mem::take(&mut self.sources);
        self.sources = in_columns(&sources, 0..columns);
        cells.map(|cells| ReflowCells {
            sources: in_columns(&sources, columns..columns + cells.len()),
            cells,
            hard_break: None,
        })
    }

    pub(super) fn append(&mut self, cells: &mut ReflowCells<T>) {
        offset(&mut cells.sources, self.row.len());
        self.row.append(&mut cells.cells);
        self.sources.append(&mut cells.sources);
    }

    pub(super) fn append_front(&mut self, mut cells: ReflowCells<T>) {
        offset(&mut self.sources, cells.len());
        self.row.append_front(cells.cells);
        cells.sources.append(&mut self.sources);
        self.sources = cells.sources;
    }

    pub(super) fn last_origin(&mut self, last: usize) -> Vec<SourceSpan> {
        let sources = in_columns(&self.sources, last..last + 1);
        self.sources = in_columns(&self.sources, 0..last);
        sources
    }
}

impl<T> Deref for ReflowRow<T> {
    type Target = Row<T>;

    fn deref(&self) -> &Self::Target {
        &self.row
    }
}

impl<T> DerefMut for ReflowRow<T> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.row
    }
}
