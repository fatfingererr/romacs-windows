//! Lisp's row questions answered by paint's layout (ledger/divergences
//! VM2-VMOTION1): the rows a question needs are the lines it touches, laid
//! out alone as painting lays them out (`Vm::rows_between`), in the GUI's
//! fonts or a batch session's character cells.
use crate::coordinates::ByteOffset;
use crate::text::{Newlines, TextBody};
use crate::display::Span;
use crate::{Result, Value, Vm};

impl Vm {
    /// GNU's vertical-motion over paint's rows: from the row holding byte
    /// PT of WINDOW's buffer, LINES rows down (up when negative), as far as
    /// the accessible text allows: the byte the row reached starts at (the
    /// text's end when the rows end first, the first row's start when they
    /// begin first), and the rows moved; None with no layout host. A row
    /// that starts at PT (a display string's) is stepped over, as the row
    /// holding PT is the last to start at or before it.
    pub(crate) fn rows_vertical_motion(&mut self, window: Value, pt: usize, lines: i64) -> Result<Option<(usize, i64)>> {
        let buffer = self.window(window)?.buffer;
        let start = self.window(window)?.start;
        let start = usize::try_from(self.marker_position_value(start)?.integer_value().unwrap_or(1)).unwrap_or(1).max(1);
        let (begv, zv, start) = {
            let b = self.shown_text(buffer)?;
            let r = b.accessible();
            (r.start.0, r.end.0, b.byte_of_char(crate::coordinates::CharOffset(start - 1))?.0)
        };
        let line = self.visible_line_start(window, buffer, pt)?;
        // A line holding the window's start is laid out from there, as the
        // window shows it: a long line costs a window, not the line.
        let anchor = if line < start && start <= pt { start } else { line };
        // Where rows are lines, the line index answers: a long line costs
        // nothing past its first row.
        let reach = if lines >= 0 { (anchor, self.line_motion(buffer, anchor, lines)?.0) } else { (self.line_motion(buffer, line, lines)?.0, pt) };
        if self.rows_are_lines(window, buffer, reach.0..reach.1)? {
            if lines == 0 { return Ok(Some((anchor, 0))); }
            return self.line_motion(buffer, if lines > 0 { anchor } else { pt }, lines).map(Some);
        }
        let mut span = usize::try_from(lines.unsigned_abs()).unwrap_or(usize::MAX / 2).saturating_add(1);
        let mut budget = self.row_bytes(window)?.saturating_mul(span.saturating_add(1));
        let origin = Start { begv, zv, line, anchor, pt };
        loop {
            let (from, mut to, mut whole, limit) = origin.read(self.shown_text(buffer)?, lines, span, budget);
            // A hidden newline starts no line: up from the line before the
            // first read, and a read that ends in one goes on to its limit.
            let from = if lines < 0 { self.visible_line_start(window, buffer, from)? } else { from };
            if whole && to < zv && self.hides_newline(window, buffer, to - 1)? { (to, whole) = (limit, limit >= zv); }
            let Some((rows, _)) = self.rows_of_span(window, Span::Upto(from, to))? else { return Ok(None) };
            if rows.is_empty() { return Ok(Some((pt, 0))); }
            // A row the text was cut inside may start elsewhere in the whole
            // line (a word that wraps): the rows before it are settled.
            let settled = if whole { rows.len() } else { rows.len() - 1 };
            let at = rows.iter().rposition(|row| row.0 <= pt).unwrap_or(0);
            if at < settled && lines >= 0 {
                let want = at.saturating_add(usize::try_from(lines).unwrap_or(usize::MAX / 2));
                if want < settled { return Ok(Some((rows[want].0, lines))); }
                // Past the last row: the text's end, on that row.
                if to >= zv { return Ok(Some((zv, i64::try_from(rows.len() - 1 - at).unwrap_or(i64::MAX)))); }
            } else if at < settled {
                // Up to a first row that shows nothing, all of the text
                // hidden, GNU's iterator stands at its end.
                let first = if from <= begv && rows[0].2 >= zv { zv } else { rows[0].0 };
                let back = usize::try_from(lines.unsigned_abs()).unwrap_or(usize::MAX);
                if at > back { return Ok(Some((rows[at - back].0, lines))); }
                if at == back { return Ok(Some((first, lines))); }
                if from <= begv { return Ok(Some((first, -i64::try_from(at).unwrap_or(i64::MAX)))); }
            }
            span = span.saturating_mul(2);
            budget = budget.saturating_mul(2);
        }
    }

    /// Motion by LINES lines (back when negative) from the line holding
    /// byte PT of BUFFER's accessible text: the start of the line reached
    /// (BEGV before the first, the text's end past the last) and the lines
    /// moved, found in the text's line index. Rows are these lines with no
    /// layout host, and where `rows_are_lines`.
    pub(crate) fn line_motion(&self, buffer: Value, pt: usize, lines: i64) -> Result<(usize, i64)> {
        let b = self.shown_text(buffer)?;
        let r = b.accessible();
        let (begv, zv) = (r.start.0, r.end.0);
        let line_of = |byte: usize| b.line_of_byte(ByteOffset(byte));
        let (first, here, last) = (line_of(begv)?, line_of(pt.clamp(begv, zv))?, line_of(zv)?);
        let want = i64::try_from(here).unwrap_or(i64::MAX).saturating_add(lines);
        let line = |n: usize| -> Result<i64> { Ok(i64::try_from(n).unwrap_or(i64::MAX)) };
        if want > line(last)? { return Ok((zv, line(last)? - line(here)?)); }
        let want = usize::try_from(want.max(line(first)?)).unwrap_or(first);
        Ok((b.byte_of_line(want)?.0.max(begv), line(want)? - line(here)?))
    }

    /// GNU's `back_to_previous_visible_line_start`: the start of the line holding
    /// byte AT of BUFFER, the current buffer, as WINDOW shows it, passing
    /// back over each newline that is itself invisible, which starts no
    /// line. A hidden run is passed at once, back to where it begins.
    fn visible_line_start(&mut self, window: Value, buffer: Value, at: usize) -> Result<usize> {
        let line_start = |vm: &Self, at: usize| -> Result<(usize, usize)> {
            let b = vm.shown_text(buffer)?;
            let begv = b.accessible().start.0;
            Ok((begv, crate::window::line_start(b, begv, at)))
        };
        let (begv, mut start) = line_start(self, at)?;
        while start > begv && self.hides_newline(window, buffer, start - 1)? {
            let run = self.hidden_run_start(buffer, start - 1)?;
            start = line_start(self, run)?.1;
        }
        Ok(start)
    }

    /// Whether the newline at byte AT of BUFFER, the current buffer, is
    /// hidden as WINDOW shows it: `invisible-p` of it.
    fn hides_newline(&mut self, window: Value, buffer: Value, at: usize) -> Result<bool> {
        let invisible = self.intern("invisible");
        if self.char_property_absent(buffer, invisible, at..at + 1) { return Ok(false); }
        let property = self.char_property_at_byte(buffer, at, invisible, Some(window))?.0;
        Ok(crate::prim::Leaf::new(self).invisible_kind(property).map_err(crate::watchers::fault_text)? != 0)
    }

    /// Where the run of BUFFER's text holding the newline at byte AT, with
    /// its `invisible` value, begins: `previous-single-char-property-change`
    /// after it.
    fn hidden_run_start(&mut self, buffer: Value, at: usize) -> Result<usize> {
        let (after, begv) = {
            let b = self.shown_text(buffer)?;
            let pos = |byte: usize| -> Result<Value> { Value::integer(i64::try_from(b.char_of_byte(ByteOffset(byte))?.0).unwrap_or(i64::MAX).saturating_add(1)) };
            (pos(at + 1)?, pos(b.accessible().start.0)?)
        };
        let invisible = self.intern("invisible");
        let found = self.previous_single_char_property_change_values(after, invisible, buffer, begv).map_err(crate::watchers::fault_text)?;
        let found = usize::try_from(found.integer_value().unwrap_or(1).saturating_sub(1)).unwrap_or(0);
        Ok(self.shown_text(buffer)?.byte_of_char(crate::coordinates::CharOffset(found))?.0)
    }

    /// Whether WINDOW's rows over BUFFER's bytes AT are its lines: it
    /// truncates them, and nothing there shows other text, hides or
    /// replaces it (a property, an overlay, `selective-display` or a
    /// display table), so that each line is one row whatever its length.
    fn rows_are_lines(&mut self, window: Value, buffer: Value, at: std::ops::Range<usize>) -> Result<bool> {
        if self.window_line_wrap(window, buffer)? != romacs_layout_input::LineWrap::Truncate { return Ok(false); }
        if self.window(window)?.display_table != Value::NIL { return Ok(false); }
        for name in ["selective-display", "buffer-display-table", "standard-display-table"] {
            if !matches!(self.buffer_variable(buffer, name)?, Value::NIL | Value::UNBOUND) { return Ok(false); }
        }
        self.char_properties_absent(buffer, &["display", "invisible", "before-string", "after-string"], at)
    }

    /// Whether no property NAMES names, of text or an overlay, is on
    /// BUFFER's bytes AT or the characters either side of them: an overlay
    /// ending at the first shows its after-string there, one starting at
    /// the last newline its before-string, and the newline before AT ends
    /// the line it starts, or does not when it is hidden.
    fn char_properties_absent(&mut self, buffer: Value, names: &[&str], at: std::ops::Range<usize>) -> Result<bool> {
        let around = {
            let b = self.shown_text(buffer)?;
            let r = b.accessible();
            let high = b.byte_at(at.end).map_or(at.end, |lead| at.end + crate::display::utf8_width(lead));
            b.char_start_before(at.start).max(r.start.0)..high.min(r.end.0)
        };
        let keys: Vec<Value> = names.iter().map(|name| self.intern(name)).collect();
        Ok(keys.into_iter().all(|key| self.char_property_absent(buffer, key, around.clone())))
    }

    /// The bytes a row question first reads for each row of WINDOW it
    /// wants: twice the columns a row shows, its hscroll's too, so that a
    /// long line costs what it reads; doubled while the rows are not there.
    fn row_bytes(&self, window: Value) -> Result<usize> {
        let w = self.window(window)?;
        let columns = self.window_text_width(window)? / self.window_state.column.max(1);
        let scrolled = usize::try_from(w.hscroll).unwrap_or(0);
        Ok(usize::try_from(columns).unwrap_or(80).saturating_add(scrolled).saturating_mul(2).max(64))
    }

    /// GNU's line-pixel-height over paint's rows: the height of the row
    /// holding WINDOW's buffer's point (the row after the last newline at
    /// the text's end); None with no layout host.
    #[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss, reason = "a row is whole pixels tall")]
    pub(crate) fn rows_line_height(&mut self, window: Value) -> Result<Option<u32>> {
        let buffer = self.window(window)?.buffer;
        let mut budget = self.row_bytes(window)?;
        loop {
            let (pt, mut to, mut whole, limit, zv) = {
                let Ok(b) = self.shown_text(buffer) else { return Ok(None) };
                let (pt, zv) = (b.point.0, b.accessible().end.0);
                let limit = boundary(b, pt.saturating_add(budget), zv).max(pt);
                let (to, whole) = b.newline_after(pt, limit).map_or((limit, limit >= zv), |newline| (newline + 1, true));
                (pt, to, whole, limit, zv)
            };
            // A hidden newline ends no row: read on to the limit.
            if whole && to < zv && self.hides_newline(window, buffer, to - 1)? { (to, whole) = (limit, limit >= zv); }
            let line = self.visible_line_start(window, buffer, pt)?;
            let Some((rows, end)) = self.rows_of_span(window, Span::Upto(line, to))? else { return Ok(None) };
            let Some(at) = rows.iter().rposition(|row| row.0 <= pt) else { return Ok(None) };
            // Point's row is whole when another follows it, the line ends,
            // or the row was truncated before the text read ends.
            if whole || at + 1 < rows.len() || end.is_some_and(|place| place.truncated_right) {
                return Ok(Some(rows[at].1.round() as u32));
            }
            budget = budget.saturating_mul(2);
        }
    }
}

/// Where a motion over rows starts in its buffer's accessible text, BEGV
/// to ZV: byte PT, on the line starting at LINE, laid out from ANCHOR.
struct Start { begv: usize, zv: usize, line: usize, anchor: usize, pt: usize }

impl Start {
    /// The text a motion by LINES lays out, its SPAN lines read no further
    /// than BUDGET bytes past the row it starts from: from, to, whether
    /// that ends a line or the text, and how far BUDGET reaches.
    fn read(&self, b: &TextBody, lines: i64, span: usize, budget: usize) -> (usize, usize, bool, usize) {
        let Self { begv, zv, line, anchor, pt } = *self;
        let reach = |at: usize| boundary(b, at.saturating_add(budget), zv).max(at);
        if lines >= 0 {
            let limit = reach(anchor);
            let found = b.newlines_after(anchor, limit, span);
            return match found.last.filter(|_| found.count == span) {
                Some(newline) => (anchor, newline + 1, true, limit),
                None => (anchor, limit, limit >= zv, limit),
            };
        }
        let found = b.newlines_before(line, begv, span.saturating_add(1));
        let from = if found.count <= span { begv } else { found.last.map_or(begv, |n| n + 1) };
        let limit = reach(pt);
        match b.newline_after(pt, limit) {
            Some(newline) => (from, newline + 1, true, limit),
            None => (from, limit, limit >= zv, limit),
        }
    }
}

/// The start of the character holding byte AT of TEXT, or ZV past it.
fn boundary(text: &TextBody, at: usize, zv: usize) -> usize {
    if at >= zv { zv } else { text.char_start_before(at + 1) }
}
