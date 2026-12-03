//! Lisp's row questions answered by paint's layout (ledger/divergences
//! VM2-VMOTION1): the rows a question needs are the lines it touches, laid
//! out alone as painting lays them out (`Vm::rows_between`), in the GUI's
//! fonts or a batch session's character cells.
use crate::coordinates::ByteOffset;
use crate::text::{Newlines, TextBody};
use crate::display::{Span, SpanRow};
use crate::{Result, Value, Vm};

/// The rows a motion goes between polls.
const MOTION_STEP: i64 = 1024;

impl Vm {
    /// GNU's vertical-motion over paint's rows: from the row holding byte
    /// PT of WINDOW's buffer, LINES rows down (up when negative), as far as
    /// the accessible text allows: the byte the row reached starts at (the
    /// text's end when the rows end first, the first row's start when they
    /// begin first), and the rows moved; None with no layout host. A row
    /// that starts at PT (a display string's) is stepped over, as the row
    /// holding PT is the last to start at or before it.
    ///
    /// A long motion down goes [`MOTION_STEP`] rows at a time, each laid
    /// out from the row the last reached, and polls between them, so C-g,
    /// `debug-on-event' and an inspection land within one step. Up, a step
    /// would lay out from its line's start again, so it goes at once,
    /// polled only by the display iterator.
    pub(crate) fn rows_vertical_motion(&mut self, window: Value, pt: usize, lines: i64) -> Result<Option<(usize, i64)>> {
        self.with_window_buffer(window, |vm, _| {
            if lines < 0 { return vm.rows_motion_step(window, pt, lines, false); }
            let (mut at, mut moved) = (pt, 0i64);
            loop {
                let want = (lines - moved).min(MOTION_STEP);
                let Some((reached, taken)) = vm.rows_motion_step(window, at, want, moved > 0)? else { return Ok(None) };
                (at, moved) = (reached, moved + taken);
                if taken != want || moved == lines { return Ok(Some((at, moved))); }
                vm.native_poll_text()?;
            }
        })
    }

    /// RUN with WINDOW's buffer current, as a row question reads its
    /// variables (`buffer-invisibility-spec', the display table) there.
    fn with_window_buffer<T>(&mut self, window: Value, run: impl FnOnce(&mut Self, Value) -> Result<T>) -> Result<T> {
        let buffer = self.window(window)?.buffer;
        let saved = self.replace_buffer_cell(buffer);
        let out = run(self, buffer);
        self.set_buffer_cell(saved);
        out
    }

    /// `rows_vertical_motion` of one step, LINES rows from byte PT; laid
    /// out from PT when ROW_START, a row's start a step down reached.
    fn rows_motion_step(&mut self, window: Value, pt: usize, lines: i64, row_start: bool) -> Result<Option<(usize, i64)>> {
        let buffer = self.window(window)?.buffer;
        let start = self.window(window)?.start;
        let start = usize::try_from(self.marker_position_value(start)?.integer_value().unwrap_or(1)).unwrap_or(1).max(1);
        let (begv, zv, start) = {
            let b = self.shown_text(buffer)?;
            let r = b.accessible();
            (r.start.0, r.end.0, b.byte_of_char(crate::coordinates::CharOffset(start - 1))?.0)
        };
        let line = if row_start { pt } else { self.visible_line_start(window, buffer, pt)? };
        // A line holding the window's start is laid out from there, as the
        // window shows it: a long line costs a window, not the line.
        let anchor = if line < start && start <= pt { start } else { line };
        // Where rows are lines, the line index answers: a long line costs
        // nothing past its first row. The rows it crosses reach point.
        let reach = match lines {
            0 => (anchor, pt),
            1.. => (anchor, self.line_motion(buffer, anchor, lines)?.0.max(pt)),
            _ => (self.line_motion(buffer, line, lines)?.0, pt),
        };
        if self.rows_are_lines(window, buffer, reach.0..reach.1)? {
            if lines == 0 { return Ok(Some((anchor, 0))); }
            return self.line_motion(buffer, if lines > 0 { anchor } else { pt }, lines).map(Some);
        }
        let mut span = usize::try_from(lines.unsigned_abs()).unwrap_or(usize::MAX / 2).saturating_add(1);
        let mut budget = self.row_bytes(window)?.saturating_mul(span.saturating_add(1));
        let origin = Start { begv, zv, line, anchor, pt };
        loop {
            let (from, mut to, mut whole, limit) = origin.read(self.shown_text(buffer)?, lines, span, budget);
            // A newline that ends no row starts no line: up from the line
            // before the first read, and a read that ends in one goes on
            // to its limit.
            let from = if lines < 0 { self.visible_line_start(window, buffer, from)? } else { from };
            if whole && to < zv && self.newline_hidden(window, buffer, to - 1)?.is_some() { (to, whole) = (limit, limit >= zv); }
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

    /// The rows WINDOW shows of its buffer from byte TOP, a row's start,
    /// laid out by paint until DONE answers over them: it is given the
    /// rows settled (all but one the text was cut inside) and whether they
    /// reach ZV. WANTED rows are read first. None with no layout host.
    fn rows_from<T>(&mut self, window: Value, top: usize, wanted: usize, mut done: impl FnMut(&[SpanRow], bool) -> Option<T>) -> Result<Option<T>> {
        self.with_window_buffer(window, |vm, buffer| {
            let mut budget = vm.row_bytes(window)?.saturating_mul(wanted.saturating_add(1));
            loop {
                let (to, zv) = {
                    let b = vm.shown_text(buffer)?;
                    let zv = b.accessible().end.0;
                    (boundary(b, top.saturating_add(budget), zv).max(top), zv)
                };
                let Some((rows, _)) = vm.rows_of_span(window, Span::Upto(top, to))? else { return Ok(None) };
                let whole = to >= zv;
                let settled = if whole { rows.len() } else { rows.len().saturating_sub(1) };
                if let Some(answer) = done(&rows[..settled], whole) { return Ok(Some(answer)); }
                if whole { return Ok(None); }
                vm.native_poll_text()?;
                budget = budget.saturating_mul(2);
            }
        })
    }

    /// Where ROWS rows of WINDOW's buffer from byte START end: the byte its
    /// next row starts at, or ZV (GNU's `window_end_pos` for a window of
    /// ROWS rows), over paint's rows; None with no layout host.
    pub(crate) fn rows_end(&mut self, window: Value, start: usize, rows: usize) -> Result<Option<usize>> {
        let zv = self.shown_text(self.window(window)?.buffer)?.accessible().end.0;
        self.rows_from(window, start, rows, |laid, whole| match laid.get(rows) {
            Some(row) => Some(row.0),
            None => whole.then_some(zv),
        })
    }

    /// `window-end` with UPDATE over paint's rows: from WINDOW's start TOP,
    /// the first byte of the first row at or below BODY pixels, as GNU's
    /// `move_it_vertically` and `move_it_past_eol` reach it, or ZV.
    pub(crate) fn rows_window_end(&mut self, window: Value, top: usize, body: u32) -> Result<Option<usize>> {
        let zv = self.shown_text(self.window(window)?.buffer)?.accessible().end.0;
        let wanted = self.rows_held(body).saturating_add(1);
        self.rows_from(window, top, wanted, |laid, whole| {
            let mut y = 0.0;
            for row in laid {
                if y >= f64::from(body) { return Some(row.0); }
                y += f64::from(row.1);
            }
            whole.then_some(zv)
        })
    }

    /// The rows of the least height (`min_row_height`) BODY pixels hold.
    fn rows_held(&mut self, body: u32) -> usize {
        usize::try_from(body / self.min_row_height().max(1)).unwrap_or(usize::MAX)
    }

    /// Whether byte POINT of WINDOW's buffer shows on a whole row of a
    /// text area BODY pixels tall from byte TOP, a row's start.
    fn shows_whole(&mut self, window: Value, top: usize, point: usize, body: u32) -> Result<bool> {
        if point < top { return Ok(false); }
        let wanted = self.rows_held(body).saturating_add(1);
        let body = f64::from(body);
        let shown = self.rows_from(window, top, wanted, |laid, whole| {
            let mut y = 0.0;
            for (k, row) in laid.iter().enumerate() {
                if y >= body { return Some(false); }
                // Point's row: the last to start at or before it.
                if laid.get(k + 1).is_some_and(|next| next.0 > point) || (k + 1 == laid.len() && whole) {
                    return Some(row.0 <= point && y + f64::from(row.1) <= body);
                }
                y += f64::from(row.1);
            }
            None
        })?;
        Ok(shown.unwrap_or(false))
    }

    /// redisplay_window's window start over paint's rows (VM2-RD1) for
    /// WINDOW showing its buffer from byte START with point at byte POINT
    /// in a text area BODY pixels tall: None when point shows on a whole
    /// row; else, when MINIMAL, the start that just shows it on the first
    /// or last whole row, otherwise the start BACK rows above point's.
    /// START when point shows; None with no layout host.
    pub(crate) fn rows_window_start(&mut self, window: Value, (start, point): (usize, usize), body: u32, (minimal, back): (bool, usize))
        -> Result<Option<usize>> {
        if !self.has_layout_host() { return Ok(None); }
        if self.shows_whole(window, start, point, body)? { return Ok(Some(start)); }
        let above = |vm: &mut Self, rows: usize| -> Result<Option<usize>> {
            let lines = i64::try_from(rows).map_or(i64::MIN, |rows| -rows);
            Ok(vm.rows_vertical_motion(window, point, lines)?.map(|(byte, _)| byte))
        };
        if !minimal || point < start { return above(self, if minimal { 0 } else { back }); }
        // As many whole rows above point's as still show it: laid out once
        // from the farthest, the first whose rows reach point's bottom.
        let most = self.rows_held(body);
        let Some(from) = above(self, most)? else { return Ok(None) };
        let body = f64::from(body);
        self.rows_from(window, from, most.saturating_add(1), |laid, whole| {
            let at = laid.iter().rposition(|row| row.0 <= point)?;
            if at + 1 == laid.len() && !whole { return None; }
            let tops: Vec<f64> = laid.iter().scan(0.0, |y, row| { let top = *y; *y += f64::from(row.1); Some(top) }).collect();
            let bottom = tops[at] + f64::from(laid[at].1);
            Some((0..=at).find(|&k| bottom - tops[k] <= body).map_or(laid[at].0, |k| laid[k].0))
        })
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
    /// back over each newline that ends no row (`newline_hidden`), to
    /// where the text hiding it begins at once.
    fn visible_line_start(&mut self, window: Value, buffer: Value, at: usize) -> Result<usize> {
        let line_start = |vm: &Self, at: usize| -> Result<(usize, usize)> {
            let b = vm.shown_text(buffer)?;
            let begv = b.accessible().start.0;
            Ok((begv, crate::window::line_start(b, begv, at)))
        };
        let (begv, mut start) = line_start(self, at)?;
        while start > begv && let Some(hidden) = self.newline_hidden(window, buffer, start - 1)? {
            start = line_start(self, hidden)?.1;
            self.native_poll_text()?;
        }
        Ok(start)
    }

    /// Where the text begins that hides the newline at byte AT of BUFFER,
    /// the current buffer, or shows in its place as WINDOW shows it, when
    /// that newline ends no row (`Source::hidden_newline`): an `invisible`
    /// run, a replacing `display`, or a display table's glyphs. None where
    /// it ends a row.
    fn newline_hidden(&mut self, window: Value, buffer: Value, at: usize) -> Result<Option<usize>> {
        let mut plain = true;
        for name in ["invisible", "display"] {
            let key = self.intern(name);
            plain &= self.char_property_absent(buffer, key, at..at + 1);
        }
        for name in ["buffer-display-table", "standard-display-table"] {
            plain &= matches!(self.buffer_variable(buffer, name)?, Value::NIL | Value::UNBOUND);
        }
        if plain { return Ok(None); }
        let pos = i64::try_from(self.shown_text(buffer)?.char_of_byte(ByteOffset(at))?.0).unwrap_or(i64::MAX).saturating_add(1);
        let hidden = match crate::prim::window_newline_hidden(self, window, pos) {
            Ok(hidden) => hidden,
            Err(fault) => {
                self.iterator_refused(&fault)?;
                return Err(crate::watchers::fault_text(fault));
            }
        };
        let Some(start) = hidden.and_then(|start| usize::try_from(start - 1).ok()) else { return Ok(None) };
        Ok(Some(self.shown_text(buffer)?.byte_of_char(crate::coordinates::CharOffset(start))?.0))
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
        self.with_window_buffer(window, |vm, buffer| {
            let mut budget = vm.row_bytes(window)?;
            loop {
                let (pt, mut to, mut whole, limit, zv) = {
                    let Ok(b) = vm.shown_text(buffer) else { return Ok(None) };
                    let (pt, zv) = (b.point.0, b.accessible().end.0);
                    let limit = boundary(b, pt.saturating_add(budget), zv).max(pt);
                    let (to, whole) = b.newline_after(pt, limit).map_or((limit, limit >= zv), |newline| (newline + 1, true));
                    (pt, to, whole, limit, zv)
                };
                // A newline that ends no row: read on to the limit.
                if whole && to < zv && vm.newline_hidden(window, buffer, to - 1)?.is_some() { (to, whole) = (limit, limit >= zv); }
                let line = vm.visible_line_start(window, buffer, pt)?;
                let Some((rows, end)) = vm.rows_of_span(window, Span::Upto(line, to))? else { return Ok(None) };
                let Some(at) = rows.iter().rposition(|row| row.0 <= pt) else { return Ok(None) };
                // Point's row is whole when another follows it, the line ends,
                // or the row was truncated before the text read ends.
                if whole || at + 1 < rows.len() || end.is_some_and(|place| place.truncated_right) {
                    return Ok(Some(rows[at].1.round() as u32));
                }
                vm.native_poll_text()?;
                budget = budget.saturating_mul(2);
            }
        })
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
