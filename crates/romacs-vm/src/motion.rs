//! Lisp's row questions answered by paint's layout (ledger/divergences
//! VM2-VMOTION1): the rows a question needs are the lines it touches, laid
//! out alone as painting lays them out (`Vm::rows_between`), in the GUI's
//! fonts or a batch session's character cells.
use crate::coordinates::ByteOffset;
use crate::text::{Newlines, TextBody};
use crate::display::{Ask, Span, SpanRow};
use crate::known::Known;
use crate::{Result, Value, Vm};

/// A step of rows motion: the byte reached and the first its row shows,
/// the rows moved, and whether another step is due.
type MotionStep = ((usize, usize), i64, bool);

/// A span laid out as a question asked (`Vm::lay_out_asking`).
type Laid = (romacs_layout_input::WindowEnd, romacs_layout_input::Answer, crate::display::ShownText);

/// One cut long truncated line (`Vm::cut_long_line`).
struct LongCut { to: usize, laid: Laid, mine: bool, past: bool }

/// The rows a motion goes between polls, at least.
const MOTION_STEP: usize = 1024;

impl Vm {
    /// GNU's vertical-motion over paint's rows: from the row holding byte
    /// PT of WINDOW's buffer, LINES rows down (up when negative), as far as
    /// the accessible text allows: the byte the row reached starts at (the
    /// text's end when the rows end first, the first row's start when they
    /// begin first), and the rows moved; None with no layout host. A row
    /// that starts at PT (a display string's) is stepped over, as the row
    /// holding PT is the last to start at or before it.
    ///
    /// A long motion goes in steps of [`MOTION_STEP`] rows or more, each
    /// laid out from the row the last reached, and polls between them, so
    /// C-g, `debug-on-event` and an inspection land within one step.
    /// With GOAL_X, the motion goes on to the byte at that x on the row
    /// reached (`Ask::goal_x`).
    pub(crate) fn rows_vertical_motion(&mut self, window: Value, pt: usize, lines: i64, goal_x: Option<f32>) -> Result<Option<(usize, i64)>> {
        self.with_window_buffer(window, |vm, buffer| {
            let (mut at, mut moved) = (pt, 0i64);
            let shows = loop {
                let Some(((reached, first), taken, more)) = vm.rows_motion_step(window, buffer, at, lines - moved, moved != 0)? else { return Ok(None) };
                (at, moved) = (reached, moved + taken);
                if !more || taken == 0 { break first; }
                vm.native_poll_text()?;
            };
            let Some(goal_x) = goal_x else { return Ok(Some((at, moved))) };
            // The row laid out from the first byte it shows: text hidden
            // before it may run past the end of AT's line.
            let Some(goal) = vm.row_goal(window, buffer, shows, goal_x)? else { return Ok(None) };
            Ok(Some((goal, moved)))
        })
    }

    /// The byte at text-relative GOAL_X on the row of WINDOW's BUFFER
    /// starting at FROM, reading only as far as that row shows (doubling
    /// from `row_bytes` with a quit poll).
    fn row_goal(&mut self, window: Value, buffer: Value, from: usize, goal_x: f32) -> Result<Option<usize>> {
        let mut budget = self.row_bytes(window)?;
        let ask = Ask { goal: Some(romacs_layout_input::Goal::Text(goal_x)), ..Ask::default() };
        loop {
            let (to, whole) = self.line_end(window, buffer, from, budget)?;
            let Some((end, answer, shown)) = self.lay_out_asking(window, Span::Upto(from, to), ask)? else { return Ok(None) };
            if whole || end.rows.len() > 1 || end.point.is_some_and(|place| place.truncated_right) {
                return Ok(Some(answer.goal.map_or(from, |goal| shown.buffer_byte(goal))));
            }
            self.native_poll_text()?;
            budget = budget.saturating_mul(2);
        }
    }

    /// RUN with WINDOW showing BUFFER, as GNU's vertical-motion and
    /// buffer-text-pixel-size set a window showing another buffer to the
    /// one they measure (wset_buffer) for the question: its point is then
    /// BUFFER's (`window_point_value`), its start none, and no Lisp runs
    /// before it shows its own again.
    pub(crate) fn showing<T>(&mut self, window: Value, buffer: Value, run: impl FnOnce(&mut Self) -> Result<T>) -> Result<T> {
        let own = self.window(window)?.buffer;
        if own == buffer { return run(self); }
        self.window_mut(window)?.buffer = buffer;
        let out = run(self);
        self.window_mut(window)?.buffer = own;
        out
    }

    /// RUN with WINDOW's buffer current, as a row question reads its
    /// variables (`buffer-invisibility-spec`) there.
    fn with_window_buffer<T>(&mut self, window: Value, run: impl FnOnce(&mut Self, Value) -> Result<T>) -> Result<T> {
        let buffer = self.window(window)?.buffer;
        let saved = self.replace_buffer_cell(buffer);
        let out = run(self, buffer);
        self.set_buffer_cell(saved);
        out
    }

    /// A step of `rows_vertical_motion`, LINES rows (those left) from byte
    /// PT, laid out from PT when ROW_START, a row's start a step reached:
    /// the byte reached and the first its row shows, the rows moved, and
    /// whether another step is due.
    fn rows_motion_step(&mut self, window: Value, buffer: Value, pt: usize, lines: i64, row_start: bool) -> Result<Option<MotionStep>> {
        let start = self.window(window)?.start;
        // A window shown another buffer for the question has no start there.
        let start = if self.marker(start)?.buffer != buffer { 1 } else { usize::try_from(self.marker_position_value(start)?.integer_value().unwrap_or(1)).unwrap_or(1).max(1) };
        let (begv, zv, start) = {
            let b = self.shown_text(buffer)?;
            let r = b.accessible();
            (r.start.0, r.end.0, b.byte_of_char(crate::coordinates::CharOffset(start - 1))?.0)
        };
        let line = if row_start { pt } else { self.visible_line_start(window, buffer, pt)? };
        // A line holding the window's start is laid out from there, as the
        // window shows it: a long line costs a window, not the line.
        let anchor = if !row_start && line < start && start <= pt { start } else { line };
        // Where rows are lines, the line index answers: a long line costs
        // nothing past its first row.
        let (at, moved) = if lines == 0 { (anchor, 0) } else { self.line_motion(buffer, if lines > 0 { anchor } else { pt }, lines)? };
        if self.rows_are_lines(window, buffer, at.min(anchor)..at.max(pt))? { return Ok(Some(((at, at), moved, false))); }
        if lines < 0 && anchor > line && let Some(at) = self.rows_up_in_window(window, buffer, anchor, pt, lines)? {
            return Ok(Some(((at, at), lines, false)));
        }
        let left = usize::try_from(lines.unsigned_abs()).unwrap_or(usize::MAX);
        let wanted = left.min(MOTION_STEP);
        // Each line is a row or more: down, the line it starts on and those
        // wanted below it; up, those wanted above it.
        let mut span = if lines < 0 { wanted } else { wanted.saturating_add(1) };
        // The bytes read past PT: up, they need only settle PT's row.
        let mut budget = self.row_bytes(window)?.saturating_mul(if lines < 0 { 1 } else { span.saturating_add(1) });
        let origin = Start { begv, zv, line, anchor, pt };
        loop {
            let (from, mut to, mut whole, limit) = origin.read(self.shown_text(buffer)?, lines, span, budget);
            // A hidden newline starts no line: up from the line before the
            // first read, and a read that ends in one goes on to its limit.
            let from = if lines < 0 { self.visible_line_start(window, buffer, from)? } else { from };
            if whole && to < zv && self.hides_newline(window, buffer, to - 1)? { (to, whole) = (limit, limit >= zv); }
            let Some((rows, _)) = self.rows_of_span(window, Span::Upto(from, to))? else { return Ok(None) };
            if rows.is_empty() { return Ok(Some(((pt, pt), 0, false))); }
            // A row the text was cut inside may start elsewhere in the whole
            // line (a word that wraps): the rows before it are settled.
            let settled = if whole { rows.len() } else { rows.len() - 1 };
            let at = rows.iter().rposition(|row| row.0 <= pt).unwrap_or(0);
            let rows_moved = |n: usize| i64::try_from(n).unwrap_or(i64::MAX);
            let reached = |row: SpanRow| (row.0, row.2);
            if at < settled && lines >= 0 {
                let below = settled - 1 - at;
                if left <= below { return Ok(Some((reached(rows[at + left]), lines, false))); }
                // Past the last row: the text's end, on that row.
                if to >= zv { return Ok(Some(((zv, zv), rows_moved(below), false))); }
                // Else a step's worth, to the last row settled.
                if below >= wanted { return Ok(Some((reached(rows[at + below]), rows_moved(below), true))); }
            } else if at < settled {
                // Up to a first row that shows nothing, all of the text
                // hidden, GNU's iterator stands at its end.
                let first = if from <= begv && rows[0].2 >= zv { (zv, zv) } else { reached(rows[0]) };
                if at > left { return Ok(Some((reached(rows[at - left]), lines, false))); }
                if at == left || from <= begv { return Ok(Some((first, -rows_moved(at), false))); }
                // Else a step's worth, to the first row, a line's start.
                if at >= wanted { return Ok(Some((reached(rows[0]), -rows_moved(at), true))); }
            }
            self.native_poll_text()?;
            span = span.saturating_mul(2);
            budget = budget.saturating_mul(2);
        }
    }

    /// Up LINES rows (negative) from byte PT, whose line holds the
    /// window's start ANCHOR before it, over the rows laid out from there,
    /// as the window shows them: a long line costs what the window shows
    /// of it. None where the motion goes above the window's start.
    fn rows_up_in_window(&mut self, window: Value, buffer: Value, anchor: usize, pt: usize, lines: i64) -> Result<Option<usize>> {
        let back = usize::try_from(lines.unsigned_abs()).unwrap_or(usize::MAX);
        let mut budget = self.row_bytes(window)?;
        loop {
            let (to, whole) = self.line_end(window, buffer, pt, budget)?;
            let Some((rows, _)) = self.rows_of_span(window, Span::Upto(anchor, to))? else { return Ok(None) };
            let settled = if whole { rows.len() } else { rows.len().saturating_sub(1) };
            let at = rows.iter().rposition(|row| row.0 <= pt).unwrap_or(0);
            if at < settled { return Ok(at.checked_sub(back).map(|k| rows[k].0)); }
            self.native_poll_text()?;
            budget = budget.saturating_mul(2);
        }
    }

    /// Where the line holding byte PT of BUFFER ends as WINDOW shows it,
    /// read no further than BUDGET bytes past PT: past its newline, or at
    /// the limit (passing a hidden newline, which ends no row); and whether
    /// that ends the line or the text.
    fn line_end(&mut self, window: Value, buffer: Value, pt: usize, budget: usize) -> Result<(usize, bool)> {
        let (to, whole, limit, zv) = {
            let b = self.shown_text(buffer)?;
            let zv = b.accessible().end.0;
            let limit = boundary(b, pt.saturating_add(budget), zv).max(pt);
            let (to, whole) = b.newline_after(pt, limit).map_or((limit, limit >= zv), |newline| (newline + 1, true));
            (to, whole, limit, zv)
        };
        if whole && to < zv && self.hides_newline(window, buffer, to - 1)? { return Ok((limit, limit >= zv)); }
        Ok((to, whole))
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
        let wanted = self.rows_held(window, body)?.saturating_add(1);
        self.rows_from(window, top, wanted, |laid, whole| {
            let mut y = 0.0;
            for row in laid {
                if y >= f64::from(body) { return Some(row.0); }
                y += f64::from(row.1);
            }
            whole.then_some(zv)
        })
    }

    /// The rows of the least height WINDOW's faces give (`row_floor_of`)
    /// BODY pixels hold.
    fn rows_held(&mut self, window: Value, body: u32) -> Result<usize> {
        let faces = self.window_faces(window)?;
        Ok(usize::try_from(body / self.row_floor_of(&faces).max(1)).unwrap_or(usize::MAX))
    }

    /// Whether byte POINT of WINDOW's buffer shows on a whole row of a
    /// text area BODY pixels tall from byte TOP, a row's start, the rows its
    /// vscroll hides above it hidden.
    fn shows_whole(&mut self, window: Value, top: usize, point: usize, body: u32) -> Result<bool> {
        if point < top { return Ok(false); }
        let vscroll = self.window(window)?.vscroll_px;
        let wanted = self.rows_held(window, body.saturating_add(vscroll))?.saturating_add(1);
        let body = f64::from(body);
        let shown = self.rows_from(window, top, wanted, |laid, whole| {
            let mut y = -f64::from(vscroll);
            for (k, row) in laid.iter().enumerate() {
                if y >= body { return Some(false); }
                // Point's row: the last to start at or before it.
                if laid.get(k + 1).is_some_and(|next| next.0 > point) || (k + 1 == laid.len() && whole) {
                    return Some(row.0 <= point && y >= 0.0 && y + f64::from(row.1) <= body);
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
            Ok(vm.rows_vertical_motion(window, point, lines, None)?.map(|(byte, _)| byte))
        };
        if !minimal || point < start { return above(self, if minimal { 0 } else { back }); }
        // As many whole rows above point's as still show it: laid out once
        // from the farthest, the first whose rows reach point's bottom.
        let most = self.rows_held(window, body)?;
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
        let line = |n: usize| i64::try_from(n).unwrap_or(i64::MAX);
        if want > line(last) { return Ok((zv, line(last) - line(here))); }
        let want = usize::try_from(want.max(line(first))).unwrap_or(first);
        Ok((b.byte_of_line(want)?.0.max(begv), line(want) - line(here)))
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
            self.native_poll_text()?;
        }
        Ok(start)
    }

    /// Whether the newline at byte AT of BUFFER, the current buffer, is
    /// hidden as WINDOW shows it: `invisible-p` of it.
    fn hides_newline(&mut self, window: Value, buffer: Value, at: usize) -> Result<bool> {
        let invisible = self.known_symbol(Known::Invisible);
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
        let invisible = self.known_symbol(Known::Invisible);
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
        for k in [Known::SelectiveDisplay, Known::BufferDisplayTable, Known::StandardDisplayTable] {
            if !matches!(self.buffer_known(buffer, k)?, Value::NIL | Value::UNBOUND) { return Ok(false); }
        }
        self.char_properties_absent(buffer, &[Known::Display, Known::Invisible, Known::BeforeString, Known::AfterString], at)
    }

    /// Whether no property NAMES names, of text or an overlay, is on
    /// BUFFER's bytes AT or the characters either side of them: an overlay
    /// ending at the first shows its after-string there, one starting at
    /// the last newline its before-string, and the newline before AT ends
    /// the line it starts, or does not when it is hidden.
    fn char_properties_absent(&mut self, buffer: Value, names: &[Known], at: std::ops::Range<usize>) -> Result<bool> {
        let around = {
            let b = self.shown_text(buffer)?;
            let r = b.accessible();
            let high = b.byte_at(at.end).map_or(at.end, |lead| at.end + crate::display::utf8_width(lead));
            b.char_start_before(at.start).max(r.start.0)..high.min(r.end.0)
        };
        let keys: Vec<Value> = names.iter().map(|&k| self.known_symbol(k)).collect();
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
            let Ok(pt) = vm.shown_text(buffer).map(|b| b.point.0) else { return Ok(None) };
            let mut budget = vm.row_bytes(window)?;
            let line = vm.visible_line_start(window, buffer, pt)?;
            loop {
                let (to, whole) = vm.line_end(window, buffer, pt, budget)?;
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

/// One row of `Vm::cut_rows`: the buffer byte it starts at, its top and
/// height, and the byte a question about it lays its text out to.
#[derive(Clone, Copy, Debug)]
pub(crate) struct CutRow { pub start: usize, pub y: f32, pub height: f32, pub end: usize }

/// What `Vm::cut_rows` answers: the rows, through the first the text
/// area's bottom cuts; the cursor at the byte asked about, if it shows;
/// whether that byte lies past what its row read (the cursor then stands
/// on the row's edge); and the text area's height.
pub(crate) struct CutRows { pub rows: Vec<CutRow>, pub cursor: Option<[f32; 4]>, pub past: bool, pub left: bool, pub body: f32 }

/// What `Vm::cut_span` lays out: from byte FROM, a line's start or the
/// window's, to byte TO (else ZV), LINES lines at most, the first row at
/// TOP, until a row starts at LIMIT or below; AT placed, and WIDTH the
/// text area's width when given (X-LIMIT).
#[derive(Clone, Copy)]
pub(crate) struct Cut { pub from: usize, pub to: Option<usize>, pub lines: usize, pub top: f32, pub limit: f32, pub at: Option<usize>, pub width: Option<u32> }

impl Vm {
    /// WINDOW's rows from its start as paint lays them out, where it
    /// truncates its lines, nothing there shows other text (`rows_are_lines`),
    /// and a line it shows is longer than a row reads (`row_bytes`): such a
    /// line is laid out only through what its row can show, read again
    /// twice as far until its row is truncated, and the lines between
    /// together. A question costs what the window shows, not a long line's
    /// length. AT, when given, is placed: a byte past what its row read
    /// stands on the row's edge. None elsewhere: the window is laid out
    /// whole (`Span::Window`).
    pub(crate) fn cut_rows(&mut self, window: Value, at: Option<usize>) -> Result<Option<CutRows>> {
        if !self.may_lay_out(window)? { return Ok(None); }
        self.with_window_buffer(window, |vm, buffer| {
            let w = vm.window(window)?;
            let (start, vscroll) = (w.start, w.vscroll_px);
            if vm.marker(start)?.buffer != buffer { return Ok(None); }
            let start = usize::try_from(vm.marker_position_value(start)?.integer_value().unwrap_or(1)).unwrap_or(1).max(1);
            let Some(body) = vm.window_text_area_height(window)? else { return Ok(None) };
            let start = vm.shown_text(buffer)?.byte_of_char(crate::coordinates::CharOffset(start - 1))?.0;
            // The lines the text area can show, at least the shortest face's height each.
            let table = vm.window_faces(window)?;
            let floor = vm.row_floor_of(&table).max(1);
            let lines = ((f64::from(body) + f64::from(vscroll)) / f64::from(floor)).ceil() as usize;
            let cut = vm.cut_span(window, buffer, Cut { from: start, to: None, lines, top: -(vscroll as f32), limit: body, at, width: None })?;
            Ok(cut.map(|(rows, _)| CutRows { body, ..rows }))
        })
    }

    /// `cut_rows` over WINDOW's BUFFER as CUT asks, the window's buffer
    /// current: the rows and the widest row's width.
    pub(crate) fn cut_span(&mut self, window: Value, buffer: Value, cut: Cut) -> Result<Option<(CutRows, f32)>> {
        let Cut { from: start, to: end, lines, top, limit, at, width } = cut;
        let budget = self.row_bytes(window)?.max(width.map_or(0, |w| 2 * w as usize / self.window_state.column.max(1) as usize));
        let zv = self.shown_text(buffer)?.accessible().end.0;
        let end = end.map_or(zv, |end| end.min(zv));
        // ZV is in the last line read, on the row after a newline there.
        let holds = |at: usize, from: usize, to: usize| (from..to).contains(&at) || at == to && to == zv;
        let bounds = line_bounds(self.shown_text(buffer)?, start.min(end), end, lines)?;
        let long = |&(from, to): &(usize, usize)| to - from > budget;
        let Some(&(_, last)) = bounds.last() else { return Ok(None) };
        if !bounds.iter().any(long) || !self.rows_are_lines(window, buffer, bounds[0].0..last)? { return Ok(None); }
        let (mut y, mut rows, mut cursor, mut past, mut left, mut widest) = (top, vec![], None, false, false, 0.0f32);
        let mut k = 0;
        while k < bounds.len() && y < limit {
            self.native_poll_text()?;
            let (from, line_end) = bounds[k];
            let rem = (limit - y).ceil();
            let height = (rem < (1 << 24) as f32).then(|| rem.max(1.0) as u32);
            let (to, asked) = if long(&bounds[k]) {
                k += 1;
                let target = at.filter(|&at| holds(at, from, line_end));
                let Some(done) = self.cut_long_line(window, buffer, (from, line_end), (budget, width), target)? else { return Ok(None) };
                past |= done.past;
                (done.to, (done.laid, done.mine))
            } else {
                let mut j = k;
                while j < bounds.len() && !long(&bounds[j]) { j += 1; }
                let to = bounds[j - 1].1;
                k = j;
                let ask = Ask { at: at.filter(|&at| holds(at, from, to)), width, height, ..Ask::default() };
                let Some(asked) = self.lay_out_asking(window, Span::Upto(from, to), ask)? else { return Ok(None) };
                (to, (asked, ask.at.is_some()))
            };
            let ((laid_end, answer, shown), mine) = asked;
            widest = widest.max(answer.widest);
            if mine && let Some([x, row_top, w, h]) = answer.cursor {
                let shift = f64::from(self.window_hscroll_px(window, buffer)?.point_row);
                let left_at = laid_end.point.filter(|&place| place_truncated_left(place, shift));
                let cx = left_at.map_or(x, |place| (f64::from(place.line_x) - shift) as f32);
                cursor = Some([cx, y + row_top, w, h]);
                left |= left_at.is_some();
                past |= laid_end.point.is_some_and(|place| place_truncated_right(place, shift));
            }
            // Keep the trailing row at ZV, or at TO for the final chunk of an explicit span.
            let keep_end = to >= zv || cut.to.is_some() && k == bounds.len() && to == end;
            y += push_cut_rows(&mut rows, &laid_end.rows, &shown, (y, to), (to < line_end, keep_end));
            if cut.to.is_some() && k == bounds.len() && to < line_end && line_end == end && end > from && self.shown_text(buffer)?.newline_at(end - 1) {
                rows.push(CutRow { start: end, y, height: 0.0, end });
            }
        }
        Ok(Some((CutRows { rows, cursor, past, left, body: limit }, widest)))
    }

    /// Lay out one long truncated line FROM..LINE_END as far as its row
    /// shows, placing AT when given.
    fn cut_long_line(&mut self, window: Value, buffer: Value, span: (usize, usize), (budget, width): (usize, Option<u32>),
                     at: Option<usize>) -> Result<Option<LongCut>> {
        let Some((to, laid)) = self.read_truncated(window, buffer, span, budget, width)? else { return Ok(None) };
        let Some(at) = at else { return Ok(Some(LongCut { to, laid, mine: false, past: false })); };
        let Some(laid) = self.lay_out_asking(window, Span::Upto(span.0, to), Ask { at: Some(at.min(to)), width, ..Ask::default() })? else { return Ok(None) };
        Ok(Some(LongCut { to, laid, mine: true, past: at > to }))
    }

    /// The long line FROM..LINE_END of WINDOW's BUFFER laid out from FROM
    /// as far as its row shows: twice the row's columns (BUDGET bytes)
    /// read, more where its glyphs are narrow, until the row is truncated.
    /// The end read, and its layout.
    fn read_truncated(&mut self, window: Value, buffer: Value, (from, line_end): (usize, usize), budget: usize, width: Option<u32>)
                      -> Result<Option<(usize, Laid)>> {
        let mut read = budget;
        loop {
            let to = boundary(self.shown_text(buffer)?, from.saturating_add(read), line_end);
            // Unasked, the cursor stands at the end read: its row says
            // whether that was truncated.
            let Some(asked) = self.lay_out_asking(window, Span::Upto(from, to), Ask { width, ..Ask::default() })? else { return Ok(None) };
            if to >= line_end || asked.0.point.is_some_and(|place| place.truncated_right) { return Ok(Some((to, asked))); }
            self.native_poll_text()?;
            read = read.saturating_mul(2);
        }
    }
}

/// Where a motion over rows starts in its buffer's accessible text, BEGV
/// to ZV: byte PT, on the line starting at LINE, laid out from ANCHOR.
struct Start { begv: usize, zv: usize, line: usize, anchor: usize, pt: usize }

impl Start {
    /// The text a motion by LINES lays out, its SPAN lines read no further
    /// than BUDGET bytes past PT: from, to, whether that ends a line or the
    /// text, and how far BUDGET reaches.
    fn read(&self, b: &TextBody, lines: i64, span: usize, budget: usize) -> (usize, usize, bool, usize) {
        let Self { begv, zv, line, anchor, pt } = *self;
        let reach = |at: usize| boundary(b, at.saturating_add(budget), zv).max(at);
        if lines >= 0 {
            let limit = reach(pt);
            let found = b.newlines_after(pt, limit, span);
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
/// Each line's bytes, FROM's line's first, up to LINES lines and END.
fn line_bounds(text: &TextBody, mut from: usize, end: usize, lines: usize) -> Result<Vec<(usize, usize)>> {
    let line = text.line_of_byte(ByteOffset(from))?;
    let mut bounds = vec![];
    for n in 1..=lines {
        if from >= end && !bounds.is_empty() { break; }
        let to = text.byte_of_line(line + n).map_or(end, |next| next.0.min(end));
        bounds.push((from, to));
        from = to;
    }
    Ok(bounds)
}

fn boundary(text: &TextBody, at: usize, zv: usize) -> usize {
    if at >= zv { zv } else { text.char_start_before(at + 1) }
}

/// Append a chunk's laid-out rows to ROWS shifted by Y, returning the height
/// added. A cut long line keeps only its first row; intermediate chunks drop
/// the trailing empty row after their final newline.
fn push_cut_rows(rows: &mut Vec<CutRow>, laid: &[romacs_layout_input::Row], shown: &crate::display::ShownText,
                 (y, to): (f32, usize), (cut_long, keep_end): (bool, bool)) -> f32 {
    let kept: Vec<_> = laid.iter().filter(|row| row.start < shown.text.utf8.len() || keep_end)
        .take(if cut_long { 1 } else { usize::MAX }).copied().collect();
    for (n, row) in kept.iter().enumerate() {
        let start = shown.buffer_byte(row.start);
        let end = kept.get(n + 1).map_or(to, |next| shown.buffer_byte(next.start));
        rows.push(CutRow { start, y: y + row.y, height: row.height, end });
    }
    kept.last().map_or(0.0, |row| row.y + row.height)
}

/// Whether PLACE on a row scrolled by SHIFT pixels lies left of its text
/// (scrolled off the left edge).
pub(crate) fn place_truncated_left(place: romacs_layout_input::PointPlace, shift: f64) -> bool {
    place.truncated_left && f64::from(place.line_x) - shift < f64::from(place.gutter) - 0.5
}

/// Whether PLACE on a row scrolled by SHIFT pixels lies past its truncated
/// right edge.
pub(crate) fn place_truncated_right(place: romacs_layout_input::PointPlace, shift: f64) -> bool {
    place.truncated_right && f64::from(place.line_x) - shift > f64::from(place.x) + 0.5
}
