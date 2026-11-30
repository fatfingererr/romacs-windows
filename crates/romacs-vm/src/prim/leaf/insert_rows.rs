//! Rows of cells as text and its properties, for `romacs-insert-rows'
//! (prims/insert_rows.rs): one text and one run a row and property, read
//! from the rows with no Lisp called and nothing allocated in the heap.
use super::*;
use crate::properties::{Key, Runs};
use crate::width_rule::WidthRule;
use std::borrow::Cow;
use std::io::Write as _;
use std::ops::Range;

type R<T> = std::result::Result<T, Fault>;

/// The most properties of its own a cell's character may have: the ranks
/// below the columns'.
const OWN: u32 = 8;

/// The longest cell printed here, in bytes: past it Lisp prints it, which
/// can be quit.
const LONGEST: usize = 1 << 16;
/// The rows printed or matched between two asks whether to quit.
pub(super) const ROWS_A_POLL: usize = 64;
/// The most columns a column fills.
const WIDEST: usize = 10_000;

/// A column: which element of a row is its cell, the columns it fills, and
/// the properties its text gets.
struct Column {
    cell: usize,
    width: Option<usize>,
    right: bool,
    properties: Vec<(Key, Value)>,
    /// Where each of PROPERTIES' runs are in a print's layers.
    layers: Vec<usize>,
}

/// Where a whole row's value of a property comes from.
enum Source {
    Cell(usize),
    Row,
    Constant(Value),
}

/// What a print of rows reads once.
pub(crate) struct RowSpec {
    columns: Vec<Column>,
    properties: Vec<(Key, Source)>,
    ellipsis: String,
    ellipsis_columns: usize,
    rule: WidthRule,
    /// `composition-function-table', by which characters may show as one.
    compositions: Option<Value>,
    /// The properties a cell of which is no plain text.
    shaping: Vec<Key>,
    /// The rank of the first row property.
    row_rank: u32,
    /// The keys of a print's first layers: the row's, then the columns'.
    keys: Vec<Key>,
}

/// Rows printed: their text, its properties and how many there are.
pub(crate) struct PrintedRows {
    /// In GNU's internal form, which is UTF-8 here.
    pub(crate) text: Vec<u8>,
    pub(crate) layers: Vec<(Key, Runs)>,
    pub(crate) rows: usize,
}

impl PrintedRows {
    /// KEY's runs, a layer of their own if no row had one.
    fn layer(&mut self, key: Key) -> &mut Runs {
        let at = self.layers.iter().position(|(k, _)| *k == key).unwrap_or_else(|| {
            self.layers.push((key, Runs::default()));
            self.layers.len() - 1
        });
        &mut self.layers[at].1
    }

    fn pad(&mut self, columns: usize) {
        self.text.resize(self.text.len() + columns, b' ');
    }
}

/// A cell's text: a string's, in ASCII or not, or an integer that fits its
/// column.
enum Content<'a> {
    Ascii(&'a [u8]),
    Text(Cow<'a, str>),
    Integer(i64),
}

/// A cell of a row as it prints: its whole text, its properties run by run
/// (none: one bare run), and the bytes that show of it, in how many columns.
struct Cell<'a> {
    content: Content<'a>,
    runs: Vec<(Range<usize>, Vec<(Key, Value)>)>,
    shown: usize,
    columns: usize,
    elided: bool,
}

impl RowSpec {
    /// The columns that show, of COLUMNS, in WIDTH, and whether an ellipsis
    /// follows them: `romacs-truncate's cut.
    fn room(&self, columns: usize, width: Option<usize>) -> Option<(usize, bool)> {
        let width = width.filter(|&width| columns > width)?;
        let elided = width > self.ellipsis_columns;
        Some((if elided { width - self.ellipsis_columns } else { width }, elided))
    }

    /// The bytes of TEXT, COLUMNS wide, that show in WIDTH columns, their
    /// columns, and whether an ellipsis follows.
    fn fit(&self, text: &str, columns: usize, width: Option<usize>) -> (usize, usize, bool) {
        let Some((end, elided)) = self.room(columns, width) else { return (text.len(), columns, false) };
        let mut used = 0;
        for (at, c) in text.char_indices() {
            let next = used + self.rule.width(c as u32);
            if next > end {
                return (at, used, elided);
            }
            used = next;
        }
        (text.len(), used, elided)
    }

    fn print(&self, out: &mut PrintedRows, column: &Column, cell: &Cell<'_>) {
        let filled = cell.columns + if cell.elided { self.ellipsis_columns } else { 0 };
        let pad = column.width.unwrap_or(0).saturating_sub(filled);
        if column.right {
            out.pad(pad);
        }
        let from = out.text.len();
        match &cell.content {
            Content::Ascii(text) => out.text.extend_from_slice(&text[..cell.shown]),
            Content::Text(text) => out.text.extend_from_slice(&text.as_bytes()[..cell.shown]),
            Content::Integer(n) => {
                // A vector takes whatever is written.
                let _ = write!(out.text, "{n}");
            }
        }
        let to = out.text.len();
        for (run, own) in &cell.runs {
            Self::write(out, column, from + run.start.min(cell.shown)..from + run.end.min(cell.shown), own);
        }
        if cell.elided {
            out.text.extend_from_slice(self.ellipsis.as_bytes());
        }
        // What has none of its own: a bare cell, and an ellipsis.
        let bare = if cell.runs.is_empty() { from } else { to };
        Self::write(out, column, bare..out.text.len(), &[]);
        if !column.right {
            out.pad(pad);
        }
    }

    /// RANGE gets OWN, its properties newest first, and COLUMN's, whose value
    /// takes the place of one it has.
    fn write(out: &mut PrintedRows, column: &Column, range: Range<usize>, own: &[(Key, Value)]) {
        for (rank, &(key, value)) in own.iter().rev().enumerate() {
            let value = column.properties.iter().find(|(k, _)| *k == key).map_or(value, |&(_, value)| value);
            out.layer(key).put(range.clone(), value, rank as u32);
        }
        for (i, (&(key, value), &layer)) in column.properties.iter().zip(&column.layers).enumerate() {
            if own.iter().all(|&(k, _)| k != key) {
                out.layers[layer].1.put(range.clone(), value, OWN + i as u32);
            }
        }
    }

    /// A print of no row yet, with room for ROWS.
    fn empty_print(&self, rows: usize) -> PrintedRows {
        let line = self.columns.iter().map(|column| column.width.unwrap_or(16) + 1).sum::<usize>();
        PrintedRows {
            text: Vec::with_capacity(rows * line.min(256)),
            layers: self.keys.iter().map(|&key| (key, Runs::with_capacity(rows))).collect(),
            rows: 0,
        }
    }
}

/// Whether every byte of TEXT is a character and a column of its own.
fn one_column_each(text: &[u8]) -> bool {
    text.iter().fold(0, |other, &b| other | u8::from(b < 0x20) | u8::from(b > 0x7e)) == 0
}

/// The digits of N, its sign too.
fn digits(n: i64) -> usize {
    usize::from(n < 0) + n.unsigned_abs().checked_ilog10().map_or(1, |log| log as usize + 1)
}

impl Leaf<'_> {
    /// COLUMNS and PROPERTIES of `romacs-insert-rows', checked, with the
    /// current buffer's widths; None where a display table changes them.
    pub(crate) fn row_spec(&mut self, columns: Value, properties: Value, ellipsis: Value) -> R<Option<RowSpec>> {
        if self.display_table()?.is_some() {
            return Ok(None);
        }
        let mut columns = self.vector_values(columns)?.into_iter().map(|column| self.row_column(column)).collect::<R<Vec<_>>>()?;
        let mut sources = vec![];
        for pair in self.proper_list(properties)? {
            let (key, source) = self.pair(pair).ok_or_else(|| Fault::Wrong("consp", pair))?;
            let source = match (source.integer_value(), self.pair(source)) {
                (Some(n), _) => Source::Cell(usize::try_from(n).map_err(|_| Fault::Wrong("natnump", source))?),
                (None, Some((value, _))) => Source::Constant(value),
                (None, None) if source == Value::TRUE => Source::Row,
                _ => return Err(Fault::Wrong("natnump", source)),
            };
            sources.push((Key::of(key).ok_or_else(|| Fault::Wrong("symbolp", key))?, source));
        }
        // One key has one run a character.
        let row_key = |key: Key| sources.iter().filter(|(k, _)| *k == key).count();
        if sources.iter().any(|&(key, _)| row_key(key) > 1) || columns.iter().flat_map(|c| &c.properties).any(|&(key, _)| row_key(key) > 0) {
            return Err(Fault::Error("A property of a whole row is given twice".into()));
        }
        let ellipsis = if ellipsis == Value::NIL { String::new() } else { self.string_text(ellipsis)? };
        let rule = self.vm.width_rule().map_err(Fault::Error)?;
        let shaping = ["display", "composition", "invisible", "category"].into_iter()
            .filter_map(|name| { let symbol = self.intern(name); Key::of(symbol) }).collect();
        let mut keys: Vec<Key> = sources.iter().map(|&(key, _)| key).collect();
        for column in &mut columns {
            for &(key, _) in &column.properties {
                let layer = keys.iter().position(|&k| k == key).unwrap_or_else(|| {
                    keys.push(key);
                    keys.len() - 1
                });
                column.layers.push(layer);
            }
        }
        let most = columns.iter().map(|c| c.properties.len()).max().unwrap_or(0) as u32;
        Ok(Some(RowSpec {
            ellipsis_columns: rule.string_columns(&ellipsis), ellipsis, rule, shaping,
            compositions: self.composition_table()?, row_rank: OWN + most, columns, properties: sources, keys,
        }))
    }

    /// COLUMN as [CELL WIDTH ALIGN PROPERTIES].
    fn row_column(&mut self, column: Value) -> R<Column> {
        let fields = self.vector_values(column)?;
        let natural = |v: Value| v.integer_value().and_then(|n| usize::try_from(n).ok()).ok_or_else(|| Fault::Wrong("natnump", v));
        let field = |n: usize| fields.get(n).copied().unwrap_or(Value::NIL);
        let mut properties: Vec<(Key, Value)> = vec![];
        let plist = self.proper_list(field(3))?;
        for pair in plist.chunks(2) {
            let &[key, value] = pair else { return Err(Fault::Wrong("plistp", field(3))) };
            let key = Key::of(key).ok_or_else(|| Fault::Wrong("symbolp", key))?;
            match properties.iter_mut().find(|(k, _)| *k == key) {
                Some(put) => put.1 = value,
                None => properties.push((key, value)),
            }
        }
        Ok(Column {
            cell: natural(field(0))?,
            width: if field(1) == Value::NIL { None } else { Some(natural(field(1))?.min(WIDEST)) },
            right: field(2) == self.intern("right"),
            properties,
            layers: vec![],
        })
    }

    /// The elements of the proper list LIST.
    fn proper_list(&self, list: Value) -> R<Vec<Value>> {
        self.vm.list_values(list).map_err(|error| match &*error {
            "circular list" => Fault::Circular(list),
            _ => Fault::Wrong("listp", list),
        })
    }

    /// A vector's elements or a list's.
    pub(super) fn elements(&self, sequence: Value) -> R<Cow<'_, [Value]>> {
        match self.vm.object_if(sequence) {
            Some(data::Object::Vector(elements)) => Ok(Cow::Borrowed(elements)),
            _ => match self.proper_list(sequence) {
                Ok(elements) => Ok(Cow::Owned(elements)),
                Err(Fault::Wrong(..)) => Err(Fault::Wrong("sequencep", sequence)),
                Err(fault) => Err(fault),
            },
        }
    }

    /// Up to COUNT of ROWS from START, printed by SPEC, up to the first that
    /// takes Lisp to print.  A press quits: nothing is inserted yet.
    pub(crate) fn print_rows(&mut self, spec: &RowSpec, rows: Value, start: usize, count: usize) -> R<PrintedRows> {
        self.quittable(|cx| {
            let mut stop = cx.native_stop();
            loop {
                if let Some(rows) = cx.print_rows_until(spec, rows, start, count, &stop)? {
                    return Ok(rows);
                }
                cx.native_poll()?;
                // Stopped for something that does not quit.
                stop = crate::quit::NativeStop::never();
            }
        })
    }

    /// `print_rows', None when STOP is due.
    fn print_rows_until(&self, spec: &RowSpec, rows: Value, start: usize, count: usize, stop: &crate::quit::NativeStop) -> R<Option<PrintedRows>> {
        let rows = self.elements(rows)?;
        let mut out = spec.empty_print(rows.len().saturating_sub(start).min(count));
        let mut printable = Vec::with_capacity(spec.columns.len());
        for (n, &row) in rows.iter().skip(start).take(count).enumerate() {
            if n % ROWS_A_POLL == 0 && stop.due() { return Ok(None); }
            let cells = self.elements(row)?;
            printable.clear();
            if !self.printable_row(spec, &cells, &mut printable)? { break; }
            let from = out.text.len();
            for (i, (column, cell)) in spec.columns.iter().zip(&printable).enumerate() {
                if i > 0 { out.text.push(b' '); }
                spec.print(&mut out, column, cell);
            }
            out.text.push(b'\n');
            let line = from..out.text.len();
            for (i, (_, source)) in spec.properties.iter().enumerate() {
                let value = match source {
                    Source::Cell(n) => *cells.get(*n).ok_or_else(|| Fault::Wrong("natnump", row))?,
                    Source::Row => row,
                    Source::Constant(value) => *value,
                };
                out.layers[i].1.put(line.clone(), value, spec.row_rank + i as u32);
            }
            out.rows += 1;
        }
        Ok(if stop.due() { None } else { Some(out) })
    }

    /// Put the cells of a row that SPEC's columns print in OUT: whether all
    /// can be, none taking Lisp for what it is or for text that is not plain.
    fn printable_row<'a>(&'a self, spec: &RowSpec, cells: &[Value], out: &mut Vec<Cell<'a>>) -> R<bool> {
        for column in &spec.columns {
            let value = cells.get(column.cell).copied().unwrap_or(Value::NIL);
            let (text, runs) = match (value.integer_value(), self.vm.str_view(value)) {
                (Some(n), _) if column.width.is_none_or(|width| digits(n) <= width) => {
                    let columns = digits(n);
                    out.push(Cell { content: Content::Integer(n), runs: vec![], shown: columns, columns, elided: false });
                    continue;
                }
                (Some(n), _) => (Cow::Owned(n.to_string()), vec![]),
                (None, Some(view)) if view.bytes().len() <= LONGEST && one_column_each(view.bytes()) => {
                    let text = view.bytes();
                    let Some(runs) = self.own_runs(spec, value, text.len()) else { return Ok(false) };
                    let (shown, elided) = spec.room(text.len(), column.width).unwrap_or((text.len(), false));
                    out.push(Cell { content: Content::Ascii(text), runs, shown, columns: shown, elided });
                    continue;
                }
                (None, Some(view)) => {
                    let plain = view.is_multibyte() || view.bytes().is_ascii();
                    let Some(text) = std::str::from_utf8(view.bytes()).ok().filter(|_| plain) else { return Ok(false) };
                    let Some(runs) = self.own_runs(spec, value, text.len()) else { return Ok(false) };
                    (Cow::Borrowed(text), runs)
                }
                (None, None) if value == Value::NIL => (Cow::Borrowed(""), vec![]),
                _ => return Ok(false),
            };
            if text.len() > LONGEST { return Ok(false); }
            let Some(columns) = self.plain_columns(spec, &text)? else { return Ok(false) };
            let (shown, columns, elided) = spec.fit(&text, columns, column.width);
            out.push(Cell { content: Content::Text(text), runs, shown, columns, elided });
        }
        Ok(true)
    }

    /// STRING's properties run by run, none for a bare string, or None when
    /// one shapes its text, is a row's, or they are too many.
    fn own_runs(&self, spec: &RowSpec, string: Value, len: usize) -> Option<Vec<(Range<usize>, Vec<(Key, Value)>)>> {
        let Some(data::Object::String(s) | data::Object::RawString(s)) = self.vm.object_if(string) else { return Some(vec![]) };
        if s.properties.is_empty() {
            return Some(vec![]);
        }
        let whole = crate::coordinates::ByteOffset(0)..crate::coordinates::ByteOffset(len);
        let runs: Vec<_> = s.properties.runs(whole).into_iter().map(|(run, own)| (run.start.0..run.end.0, own)).collect();
        let simple = runs.iter().all(|(_, own)| own.len() <= OWN as usize
            && own.iter().all(|(key, _)| !spec.shaping.contains(key) && spec.properties.iter().all(|(k, _)| k != key)));
        simple.then_some(runs)
    }

    /// TEXT's columns, or None when it is not one character a glyph on one
    /// line: a newline, a tab, a character some composition starts.
    fn plain_columns(&self, spec: &RowSpec, text: &str) -> R<Option<usize>> {
        if one_column_each(text.as_bytes()) {
            return Ok(Some(text.len()));
        }
        let mut columns = 0;
        for c in text.chars() {
            if matches!(c, '\n' | '\t') {
                return Ok(None);
            }
            if let Some(table) = spec.compositions
                && self.vm.char_table_get(table, c as usize).map_err(Fault::Error)? != Value::NIL {
                return Ok(None);
            }
            columns += spec.rule.width(c as u32);
        }
        Ok(Some(columns))
    }
}
