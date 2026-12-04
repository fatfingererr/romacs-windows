//! Point visibility (one rule) and horizontal scrolling.
//!
//! After a command, if point's row is not fully shown inside `scroll-margin`:
//! within a window's height of the screen (or with `scroll-conservatively`
//! above 100), scroll just enough; farther, centre it. A row taller than the
//! window counts as shown. A forced start stands and moves point to the nearest
//! shown row inside `scroll-margin`. Over a layout host this runs through
//! `romacs-layout`'s pure `just_visible` query; bare VMs without a host apply
//! the same rule over logical lines.
//!
//! The rows a window shows are what its redisplay fontifies
//! ([`Vm::displayed_range`]), counted the same way.
use crate::{
    coordinates::{ByteOffset, CharOffset},
    data::Object,
    known::Known,
    text::{Newlines, TextBody},
    *,
};
use romacs_layout_input::Visibility;

/// The byte where the `rows` logical lines from `from` end: after their last
/// newline, or `zv`. The text's line index gives it: in a folded buffer the
/// lines run through hidden text, which this never reads.
fn rows_end(text: &TextBody, from: usize, rows: usize, zv: usize) -> usize {
    if rows == 0 { return from; }
    let end = text.line_of_byte(ByteOffset(from)).and_then(|line| text.byte_of_line(line.saturating_add(rows)));
    end.map_or(zv, |end| end.0.min(zv))
}

/// The start of the line holding byte AT of TEXT, not before BEGV.
pub(crate) fn line_start(text: &TextBody, begv: usize, at: usize) -> usize {
    text.previous_newline(at, begv).map_or(begv, |newline| newline + 1)
}

/// How many newlines TEXT holds in FROM..TO, LIMIT at most.
pub(crate) fn newlines(text: &TextBody, from: usize, to: usize, limit: usize) -> usize {
    if from >= to { return 0; }
    text.newlines_after(from, to, limit).count
}

/// The bytes of TEXT a window starting at START can show in ROWS rows,
/// within ACCESSIBLE: from the start of START's line through the end of
/// the ROWS-th line from START. Every row is at least one frame line tall
/// and every line takes at least one row, so no shown byte lies outside.
pub(crate) fn shown_bytes(text: &TextBody, accessible: std::ops::Range<usize>, start: usize, rows: usize) -> std::ops::Range<usize> {
    let start = start.clamp(accessible.start, accessible.end);
    line_start(text, accessible.start, start)..rows_end(text, start, rows, accessible.end)
}

type RowSpan = Vec<(usize, f32, usize)>;

impl Vm {
    /// Redisplay's one point-visibility step for live WINDOW, whose text
    /// area is TEXT_HEIGHT pixels: its start shows point on a whole row
    /// (`redisplay_point_visibility'), then its hscroll keeps point's
    /// cursor inside the text area (`hscroll_window'). A changed hscroll
    /// can change how lines wrap, so the start is checked again.
    /// Returns true when `window-start` changed.
    pub(crate) fn keep_point_visible(&mut self, window: Value, text_height: u32) -> Result<bool> {
        let mut moved = self.redisplay_point_visibility(window, text_height)?;
        if self.hscroll_window(window, None)? {
            moved |= self.redisplay_point_visibility(window, text_height)?;
        }
        Ok(moved)
    }

    /// GNU's hscroll_window_tree (xdisp.c:16625) for live WINDOW: with
    /// `auto-hscroll-mode' and no explicit scroll holding it, scroll so
    /// that point's cursor is in the text area outside `hscroll-margin'
    /// columns of either edge, by `hscroll-step' or, when that is 0, to put
    /// point mid-window (near the right edge at a line's end); never below
    /// the window's `min_hscroll'. Remembers point as the window's old
    /// point. True when the hscroll changed. PUBLISHED, the window's last
    /// published snapshot with point at that byte of its text, places
    /// point from its line (`point_line_snapshot') without building the
    /// window's text and faces again.
    pub(crate) fn hscroll_window(&mut self, window: Value, published: Option<(&romacs_layout_input::WindowSnapshot, usize)>) -> Result<bool> {
        let w = self.window(window)?;
        if w.mini || !w.live() { return Ok(false); }
        let (buffer, hscroll, min, old) = (w.buffer, w.hscroll, w.min_hscroll, w.old_point);
        let point = self.window_point_value(window)?.as_integer()?;
        // Moving point ends an explicit scroll's hold.
        let old = if old == Value::NIL { None } else { self.marker_position_value(old)?.integer_value() };
        if self.window(window)?.suspend_auto_hscroll && old != Some(point) { self.window_mut(window)?.suspend_auto_hscroll = false; }
        self.set_window_old_point(window, Value::integer(point)?, buffer)?;
        if self.window(window)?.suspend_auto_hscroll || self.buffer_variable(buffer, "auto-hscroll-mode")? == Value::NIL { return Ok(false); }
        // Only a truncated row needs scrolling: a window that continues its
        // lines and is not scrolled has none.
        if hscroll == 0 && self.window_line_wrap(window, buffer)? != romacs_layout_input::LineWrap::Truncate { return Ok(false); }
        let Ok(b) = self.shown_text(buffer) else { return Ok(false) };
        let accessible = b.accessible();
        let point_byte = b.byte_of_char(CharOffset((point.max(1) - 1) as usize))?.0.clamp(accessible.start.0, accessible.end.0);
        let place = match published {
            Some((snapshot, at)) if self.has_layout_host() => match self.query_snapshot(snapshot, buffer, romacs_layout_input::Query::XOf { pos: at })? {
                Some(romacs_layout_input::Reply::XOf(place)) => Some(place),
                _ => None,
            },
            // Point's line alone is laid out.
            _ => self.point_place(window, point_byte)?,
        };
        let Some(place) = place else { return Ok(false) };
        let current_line = self.hscrolls_current_line(window, buffer)?;
        let column = i64::from(self.window_state.column.max(1));
        let width = i64::from(self.window_text_width(window)?);
        let margin = self.buffer_variable(buffer, "hscroll-margin")?.integer_value().unwrap_or(0).clamp(0, 1_000_000) * column;
        let step = self.buffer_variable(buffer, "hscroll-step")?;
        let step = Step::of(step.integer_value(), match self.object(step) { Ok(Object::Float(f)) => Some(*f), _ => None });
        let (x, offset, line_x) = (place.x.round() as i64, place.gutter.round() as i64, place.line_x.round() as i64);
        let scroll = (hscroll != 0 && x <= margin + offset)
            || (place.truncated_right && x >= width - margin)
            || (current_line && hscroll != min && !place.truncated_left);
        if !scroll { return Ok(false); }
        let wanted = match step {
            Step::Columns(0) => if place.at_eol { width - 4 * column } else { width / 2 },
            _ if x >= width - margin => match step {
                Step::Fraction(f) => (width as f64 * (1.0 - f)) as i64 - margin,
                Step::Columns(n) => width - n * column - margin,
            },
            Step::Fraction(f) => (width as f64 * f) as i64 + margin + offset,
            Step::Columns(n) => n * column + margin + offset,
        };
        let new = ((line_x - wanted).max(0) / column).max(min);
        // Point's row in `current-line' mode can need the same amount
        // re-applied on another line: the snapshot places it by point.
        if new == hscroll { return Ok(false); }
        self.window_mut(window)?.hscroll = new;
        self.display_state.version += 1;
        Ok(true)
    }

    /// Text-area rows of the window with `text_height` pixels: (fully
    /// visible, displayed including a partial last row).
    pub(crate) fn window_rows(&self, text_height: u32) -> (usize, usize) {
        let line = self.window_state.line.max(1);
        ((text_height / line) as usize, text_height.div_ceil(line) as usize)
    }

    /// Keep point visible in live, non-minibuffer `window`, whose text area is
    /// `text_height` pixels, via the single point-visibility rule.
    /// Returns true when `window-start` moved.
    #[expect(clippy::cast_precision_loss, reason = "scroll margin pixels fit in f32")]
    pub(crate) fn redisplay_point_visibility(&mut self, window: Value, text_height: u32) -> Result<bool> {
        let w = self.window(window)?;
        if w.mini || !w.live() || text_height == 0 { return Ok(false); }
        let (buffer, start_marker, forced) = (w.buffer, w.start, w.force_start);
        self.window_mut(window)?.force_start = false;
        self.mirror_shown(buffer)?;
        let old_point = self.window_point_value(window)?.as_integer()?;
        let old_start = self.marker_position_value(start_marker)?.integer_value().unwrap_or(1);
        let Ok(b) = self.shown_text(buffer) else { return Ok(false) };
        let (begv, zv) = (b.accessible().start.0, b.accessible().end.0);
        let start_byte = b.byte_of_char(CharOffset(usize::try_from(old_start - 1).unwrap_or(0)))?.0.clamp(begv, zv);
        let point_byte = b.byte_of_char(CharOffset(usize::try_from(old_point - 1).unwrap_or(0)))?.0.clamp(begv, zv);
        let never_centre = self.buffer_known(buffer, Known::ScrollConservatively)?.integer_value().unwrap_or(0) > 100;
        let margin_rows = self.scroll_margin_rows(window, text_height)?;
        let margin_px = (margin_rows * i64::from(self.window_state.line.max(1))) as f32;
        let vis = if let Some(v) = self.window_just_visible(window, start_byte, point_byte, text_height, margin_px, forced, never_centre)? {
            v
        } else {
            self.lines_just_visible(buffer, text_height, start_byte, point_byte, usize::try_from(margin_rows).unwrap_or(0), forced, never_centre)?
        };
        let Ok(b) = self.shown_text(buffer) else { return Ok(false) };
        let new_start = i64::try_from(b.char_of_byte(ByteOffset(vis.start.clamp(begv, zv)))?.0).unwrap_or(i64::MAX) + 1;
        let new_point = i64::try_from(b.char_of_byte(ByteOffset(vis.point.clamp(begv, zv)))?.0).unwrap_or(i64::MAX) + 1;
        let moved = new_start != old_start;
        if moved {
            self.set_marker_object(start_marker, Value::integer(new_start)?, buffer)?;
            self.window_mut(window)?.end_valid = false;
        }
        if vis.clear_vscroll && self.window(window)?.vscroll_px != 0 {
            self.window_mut(window)?.vscroll_px = 0;
            self.display_state.version += 1;
        }
        if new_point != old_point {
            self.set_window_point_position(window, Value::integer(new_point)?)?;
        }
        Ok(moved)
    }

    /// Logical-line fallback of the point-visibility rule for bare VMs with no layout host.
    #[expect(clippy::too_many_arguments, reason = "mirrors window_just_visible for bare VM fallback")]
    fn lines_just_visible(
        &self, buffer: Value, text_height: u32, start: usize, pos: usize,
        margin: usize, forced: bool, never_centre: bool,
    ) -> Result<Visibility> {
        let rows = self.window_rows(text_height).0;
        if rows == 0 { return Ok(Visibility { start, point: pos, clear_vscroll: false }); }
        let Ok(b) = self.shown_text(buffer) else { return Ok(Visibility { start, point: pos, clear_vscroll: false }) };
        let begv = b.accessible().start.0;
        let margin = margin.min(rows / 4).min(rows.saturating_sub(1) / 2);
        let at_bob = start == begv;
        let row = (pos >= start).then(|| newlines(b, start, pos, rows + 1));
        let top_ok = row.is_some_and(|r| at_bob || r >= margin);
        let bot_ok = row.is_some_and(|r| r + margin < rows);
        if top_ok && bot_ok { return Ok(Visibility { start, point: pos, clear_vscroll: false }); }
        if forced {
            let above = pos < start || !top_ok;
            let step = if above { if at_bob { 0 } else { margin } } else { rows.saturating_sub(1 + margin) };
            let chosen = self.line_motion(buffer, start, i64::try_from(step).unwrap_or(i64::MAX))?.0;
            return Ok(Visibility { start, point: chosen, clear_vscroll: false });
        }
        let point_line = line_start(b, begv, pos);
        let above = pos < start || !top_ok;
        let dist = if pos >= start && row.is_some_and(|r| r < rows) { 0 }
            else if above { newlines(b, point_line, start, rows + 1) }
            else { newlines(b, start, pos, 2 * rows + 1).saturating_sub(rows - 1) };
        let back = if never_centre || dist <= rows {
            if above { margin } else { rows.saturating_sub(1 + margin) }
        } else {
            rows / 2
        };
        let new_start = self.line_motion(buffer, point_line, -i64::try_from(back).unwrap_or(i64::MAX))?.0;
        Ok(Visibility { start: new_start, point: pos, clear_vscroll: true })
    }

    /// The character positions `window`, showing the current buffer, spans
    /// with a `text_height`-pixel text area: from its start through the end
    /// of its last displayed row, counting the rows layout paints from
    /// -vscroll. Over a host's layout the rows are screen lines, as the
    /// display iterator continues and truncates them; where it refuses the
    /// text, logical lines, which never show less. None when it shows no
    /// text.
    pub(crate) fn displayed_range(&mut self, window: Value, text_height: u32) -> Result<Option<(usize, usize)>> {
        self.mirror_shown(self.buffer_cell())?;
        let w = self.window(window)?;
        let (rows, start) = (self.window_rows(text_height.saturating_add(w.vscroll_px)).1, w.start);
        let start = self.marker_position_value(start)?.integer_value().unwrap_or(1).max(1) as usize;
        let painted = if self.display_state.hosted { self.window_layout(window)? } else { None };
        let Ok(b) = self.shown_text(self.buffer_cell()) else {
            return Ok(None);
        };
        let accessible = b.accessible();
        let from = b.byte_of_char(CharOffset(start - 1))?.0.clamp(accessible.start.0, accessible.end.0);
        let hosted = if painted.is_none() && self.display_state.hosted { self.rows_end(window, from, rows)? } else { None };
        let Ok(b) = self.shown_text(self.buffer_cell()) else {
            return Ok(None);
        };
        let accessible = b.accessible();
        let start = b.char_of_byte(ByteOffset(from))?.0 + 1;
        let end = match (painted, hosted) {
            (Some(laid), _) => b.char_of_byte(ByteOffset(laid.end.min(accessible.end.0)))?.0 + 1,
            (None, Some(end)) => b.char_of_byte(ByteOffset(end.min(accessible.end.0)))?.0 + 1,
            (None, None) => b.char_of_byte(ByteOffset(rows_end(b, from, rows, accessible.end.0)))?.0 + 1,
        };
        Ok((start < end).then_some((start, end)))
    }

    /// O(1) reuse-path check: POINT_BYTE is on a fully visible row of WINDOW
    /// from START_BYTE when there is no vertical scroll or scroll margin.
    pub(crate) fn point_on_visible_rows(&mut self, window: Value, start_byte: usize, point_byte: usize) -> Result<bool> {
        let w = self.window(window)?;
        if w.vscroll_px != 0 { return Ok(false); }
        let buffer = w.buffer;
        if self.buffer_known(buffer, Known::ScrollMargin)?.integer_value().is_some_and(|m| m > 0) {
            return Ok(false);
        }
        Ok(point_byte >= start_byte && self.window_layout(window)?.is_some_and(|laid| point_byte < laid.visible_end))
    }

    /// Each of ROWS with whether it starts a line (`recenter_row').
    fn rows_with_line_starts(&self, window: Value, rows: &[(usize, f32, usize)], begv: usize) -> Result<Vec<(usize, f32, bool)>> {
        let Object::Buffer(b) = self.object(self.window(window)?.buffer)? else { return Err("buffer required".into()) };
        Ok(rows.iter().map(|&(start, height, _)| (start, height, start <= begv || b.newline_at(start - 1))).collect())
    }

    /// The rows painting lays out in WINDOW from FROM's line until they
    /// reach REACH pixels past the row showing FROM, or ZV: those rows and
    /// the index of FROM's.
    fn rows_down(&mut self, window: Value, from: usize, reach: f32) -> Result<Option<(RowSpan, usize)>> {
        let buffer = self.window(window)?.buffer;
        if self.is_plain_for_query(window, buffer)? {
            let Object::Buffer(b) = self.object(buffer)? else { return Ok(None) };
            let (begv, zv) = (b.accessible().start.0, b.accessible().end.0);
            let start = crate::prim::line_beginning(b.body(), begv, zv, from, 0);
            let mut limit = reach + 0.5;
            loop {
                let Some(rows) = self.rows_between(window, start, zv, Some(limit))? else { return Ok(None) };
                let Some(at) = rows.iter().rposition(|r| r.0 <= from) else { return Ok(None) };
                let before = rows[..at].iter().fold(0.0f32, |y, r| y + r.1);
                let total = rows[at..].iter().fold(before, |y, r| y + r.1);
                let next = before + reach + 0.5;
                if total < limit || rows[at..].iter().map(|r| r.1).sum::<f32>() > reach || next <= limit { return Ok(Some((rows, at))); }
                limit = next;
            }
        }
        let mut lines = (reach / self.window_state.line.max(1) as f32).ceil() as i64 + 2;
        loop {
            let Object::Buffer(b) = self.object(buffer)? else { return Ok(None) };
            let (begv, zv) = (b.accessible().start.0, b.accessible().end.0);
            let (start, to) = (crate::prim::line_beginning(b.body(), begv, zv, from, 0), crate::prim::line_beginning(b.body(), begv, zv, from, lines));
            let Some(rows) = self.rows_between(window, start, to, None)? else { return Ok(None) };
            let Some(at) = rows.iter().rposition(|r| r.0 <= from) else { return Ok(None) };
            if to >= zv || rows[at..].iter().map(|r| r.1).sum::<f32>() > reach { return Ok(Some((rows, at))); }
            lines = lines.saturating_mul(2);
        }
    }

    /// Frecenter's display branches (window.c:7296-7420) for WINDOW over
    /// the rows painting lays out: ARG none centres point's row
    /// (`move_it_vertically_backward` by half the text area), a negative ARG
    /// puts it that many rows from the bottom by pixels, and ARG zero or
    /// more that many rows from the top (`move_it_by_lines`); MARGIN and HT
    /// are the window's scroll margin and height in lines. Each measures
    /// from point's row, so a vertical scroll plays no part (the caller
    /// zeroes it, as GNU).
    pub(crate) fn recenter_start(&mut self, window: Value, arg: Option<i64>, (margin, ht): (i64, i64)) -> Result<Recentred> {
        let Some(body) = self.window_text_area_height(window)? else { return Ok(Recentred::Unlaid) };
        let line = self.window_state.line.max(1) as f32;
        let point = self.window_point_value(window)?.as_integer()?;
        let Object::Buffer(b) = self.object(self.window(window)?.buffer)? else { return Ok(Recentred::Unlaid) };
        let (begv, point) = (b.accessible().start.0, b.byte_of_char(CharOffset((point - 1).max(0) as usize))?.0);
        let up = arg.filter(|&arg| arg >= 0).map(|arg| usize::try_from(clip(margin, arg, ht - margin - 1)).unwrap_or(0));
        let Some(rows) = self.rows_above(window, point, up.map_or((body, 0), |up| (0.0, up)), begv)? else { return Ok(Recentred::Unlaid) };
        let rows = self.rows_with_line_starts(window, &rows, begv)?;
        let Some(at) = rows.iter().rposition(|r| r.0 <= point) else { return Ok(Recentred::Unlaid) };
        let top = match (arg, up) {
            (_, Some(up)) => at.saturating_sub(up),
            (None, None) => recenter_row(&rows, at, point, (body, (body / 2.0).floor()), line),
            (Some(arg), None) => {
                let lines = usize::try_from(clip(margin + 1, arg.saturating_neg(), ht - margin)).unwrap_or(0);
                let Some((below, from)) = self.rows_down(window, point, lines as f32 * line * 2.0)? else { return Ok(Recentred::Unlaid) };
                let height = recenter_height(&below[from..], lines, body, line);
                if height <= 0.0 { return Ok(Recentred::Kept); }
                let mut top = recenter_row(&rows, at, point, (body, height), line);
                while top < at && rows[top..at].iter().map(|r| r.1).sum::<f32>() > height { top += 1; }
                top
            }
        };
        let Object::Buffer(b) = self.object(self.window(window)?.buffer)? else { return Ok(Recentred::Unlaid) };
        Ok(Recentred::Start(b.char_of_byte(ByteOffset(rows[top].0))?.0 as i64 + 1))
    }

    /// window_scroll_pixel_based's new start for a whole screen from
    /// character position START, down when FORWARD: `next-screen-context-lines'
    /// CONTEXT lines stay. None without a layout.
    pub(crate) fn scroll_start(&mut self, window: Value, start: i64, forward: bool, context: i64) -> Result<Option<i64>> {
        if self.window(window)?.vscroll_px != 0 { return Ok(None); }
        let Some(body) = self.window_text_area_height(window)? else { return Ok(None) };
        let line = self.window_state.line.max(1) as f32;
        let dy = line.max(((body / line).floor() - context as f32) * line);
        let Object::Buffer(b) = self.object(self.window(window)?.buffer)? else { return Ok(None) };
        let accessible = b.accessible();
        let (begv, zv, from) = (accessible.start.0, accessible.end.0, b.byte_of_char(CharOffset((start - 1).max(0) as usize))?.0);
        let byte = if forward {
            let Some((rows, at)) = self.rows_down(window, from, dy)? else { return Ok(None) };
            let (mut i, mut y) = (at, 0.0);
            while i < rows.len() && y + rows[i].1 <= dy { y += rows[i].1; i += 1; }
            match rows.get(i.max(at + 1)) { Some(row) => row.2, None => zv }
        } else {
            let Some(rows) = self.rows_above(window, from, (dy, 0), begv)? else { return Ok(None) };
            let rows = self.rows_with_line_starts(window, &rows, begv)?;
            let Some(at) = rows.iter().rposition(|r| r.0 <= from) else { return Ok(None) };
            let top = recenter_row(&rows, at, from, (body, dy), line);
            rows[if rows[top].0 >= from { top.saturating_sub(1) } else { top }].0
        };
        let Object::Buffer(b) = self.object(self.window(window)?.buffer)? else { return Ok(None) };
        Ok(Some(b.char_of_byte(ByteOffset(byte))?.0 as i64 + 1))
    }

    /// The whole rows WINDOW's text area shows from character position
    /// START. None without a layout.
    pub(crate) fn rows_shown_from(&mut self, window: Value, start: i64) -> Result<Option<i64>> {
        let Some(body) = self.window_text_area_height(window)? else { return Ok(None) };
        let Object::Buffer(b) = self.object(self.window(window)?.buffer)? else { return Ok(None) };
        let from = b.byte_of_char(CharOffset((start - 1).max(0) as usize))?.0;
        let Some((rows, at)) = self.rows_down(window, from, body)? else { return Ok(None) };
        let (mut y, mut count) = (0.0, 0);
        for row in &rows[at..] {
            if y + row.1 > body { break; }
            y += row.1;
            count += 1;
        }
        Ok(Some(count))
    }

    /// The rows painting lays out in WINDOW from a line above POINT_BYTE's
    /// through point's: from as few lines back as give the rows above
    /// point's REACH pixels and COUNT rows, else from STOP's line. A row
    /// can show many buffer lines (invisible text, a display property) or
    /// a line many rows, so the lines double until the rows suffice: one
    /// layout when the first guess, a row a line, holds. None as for
    /// `rows_between'.
    fn rows_above(&mut self, window: Value, point_byte: usize, (reach, count): (f32, usize), stop: usize) -> Result<Option<Vec<(usize, f32, usize)>>> {
        // Every row is at least a frame line tall: this many lines above
        // point's fill REACH when each shows on one row.
        let floor = { let table = self.window_faces(window)?; self.row_floor_of(&table) };
        let mut lines = ((reach / floor as f32).ceil() as i64).max(count as i64) + 1;
        loop {
            let Ok(b) = self.shown_text(self.window(window)?.buffer) else { return Ok(None) };
            let accessible = b.accessible();
            let (begv, zv) = (accessible.start.0, accessible.end.0);
            let stop = crate::prim::line_beginning(b.body(), begv, zv, stop.clamp(begv, point_byte), 0);
            let from = crate::prim::line_beginning(b.body(), begv, zv, point_byte, -lines).max(stop);
            let Some(rows) = self.rows_between(window, from, point_byte, None)? else { return Ok(None) };
            let (height, above) = above_point(&rows, point_byte);
            if from == stop || (height >= reach && above >= count) { return Ok(Some(rows)); }
            lines = lines.saturating_mul(2);
        }
    }

    fn set_window_point_position(&mut self, window: Value, position: Value) -> Result<()> {
        if window == self.selected_window_value()? {
            self.set_buffer_point_for_window(window, position)
        } else {
            let (marker, buffer) = (self.window(window)?.point, self.window(window)?.buffer);
            self.set_marker_object(marker, position, buffer).map(drop)
        }
    }
}

/// The height of the rows of ROWS (start byte, height, first shown byte;
/// top to bottom) above POINT's, and how many there are.
fn above_point(rows: &[(usize, f32, usize)], point: usize) -> (f32, usize) {
    let at = rows.iter().rposition(|r| r.0 <= point).unwrap_or(0);
    (rows[..at].iter().map(|r| r.1).sum(), at)
}

/// The row of ROWS (start byte, height, whether it starts a line; top to
/// bottom) redisplay's recentring starts the window at, POINT being on row
/// AT of a BODY-pixel text area whose lines are LINE pixels (xdisp.c:21150):
/// move_it_vertically_backward from point by BACK pixels, half the text
/// area there, which
/// goes back by whole lines, then further back when short of that by more
/// than two thirds of a row, or forward row by row when past it; point's
/// own row when that lands a whole window above it.
fn recenter_row(rows: &[(usize, f32, bool)], at: usize, point: usize, (body, back): (f32, f32), line: f32) -> usize {
    let target = body - back;
    let line_start = |i: usize| (0..=i).rev().find(|&j| rows[j].2).unwrap_or(0);
    let above = |i: usize| rows[i..at].iter().map(|r| r.1).sum::<f32>();
    // back_to_previous_visible_line_start from point: its line's start,
    // the line before when point starts a line.
    let (mut i, mut from_point, mut dy) = (at, true, back);
    loop {
        for _ in 0..((dy / line) as usize).max(1) {
            let back = if from_point && !(rows[i].2 && rows[i].0 == point) { Some(i) } else { i.checked_sub(1) };
            from_point = false;
            match back { Some(j) => i = line_start(j), None => break }
            if i == 0 { break; }
        }
        let y = body - above(i);
        let height = rows.get(i + 1).unwrap_or(&rows[i]).1;
        if target < y && y - target > body.min(height * 2.0 / 3.0) && i > 0 {
            dy = y - target;
            continue;
        }
        if target >= y + height {
            // Forward row by row while short of the target, back one past it.
            let mut y = y;
            while i < at && target > y {
                y += rows[i].1;
                i += 1;
            }
            if y > target { i -= 1; }
        }
        return if body - above(i) <= 0.0 { at } else { i };
    }
}

/// What `recenter` does to a window's start (`Vm::recenter_start`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Recentred {
    /// It starts at this character position.
    Start(i64),
    /// It keeps its start and vertical scroll: GNU returns at once when
    /// the rows below point fill the window.
    Kept,
    /// No host lays it out: the caller's lines serve.
    Unlaid,
}

/// GNU's `clip_to_bounds`: N within LOWER and UPPER, LOWER when they
/// cross.
fn clip(lower: i64, n: i64, upper: i64) -> i64 {
    n.min(upper).max(lower)
}

/// How far back Frecenter moves for a negative ARG, LINES rows from the
/// bottom of a BODY-pixel text area: all of it less the rows from point's
/// (the first of ROWS) down LINES rows, and past ZV a LINE for each row
/// short.
fn recenter_height(rows: &[(usize, f32, usize)], lines: usize, body: f32, line: f32) -> f32 {
    if rows.len() > lines { return body - rows[..lines].iter().map(|r| r.1).sum::<f32>(); }
    let short = lines.saturating_sub(rows.len());
    body - rows.iter().map(|r| r.1).sum::<f32>() - short as f32 * line
}

/// `hscroll-step' as hscroll_window_tree reads it: a non-negative float is
/// a fraction of the text area, a non-negative fixnum columns, anything
/// else 0.
#[derive(Clone, Copy)]
enum Step { Columns(i64), Fraction(f64) }

impl Step {
    fn of(integer: Option<i64>, float: Option<f64>) -> Self {
        match (integer, float) {
            (Some(n), _) => Step::Columns(n.clamp(0, i64::from(i32::MAX))),
            (_, Some(f)) if f >= 0.0 => Step::Fraction(f),
            _ => Step::Columns(0),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::rows_end;
    use crate::coordinates::ByteOffset;

    /// The byte after the ROWS-th newline from FROM, or ZV, one byte at a time.
    fn by_bytes(text: &str, from: usize, rows: usize, zv: usize) -> usize {
        let Some(last) = rows.checked_sub(1) else { return from };
        text.as_bytes()[from..zv].iter().enumerate().filter(|(_, c)| **c == b'\n').nth(last).map_or(zv, |(i, _)| from + i + 1)
    }

    #[test]
    fn rows_end_finds_the_rows_th_newline_or_zv() {
        let text = "ab\ncd\n\nefg\nhi";
        let zv = text.len();
        for (from, rows, end, want) in [
            (0, 0, zv, 0),   // no rows: the start
            (3, 0, zv, 3),
            (0, 1, zv, 3),   // one line
            (0, 4, zv, 11),  // four lines, the fourth ending in a newline
            (0, 5, zv, zv),  // more rows than lines, the last without a newline: ZV
            (0, 9, zv, zv),
            (6, 2, zv, 11),  // from a newline: the empty line counts
            (zv, 3, zv, zv), // from ZV
            (0, 4, 8, 8),    // ZV before the rows end
        ] {
            let body = crate::text::Text::new(text.as_bytes()).unwrap();
            assert_eq!(rows_end(&body, from, rows, end), want, "from {from} rows {rows} zv {end}");
            assert_eq!(rows_end(&body, from, rows, end), by_bytes(text, from, rows, end));
        }
        let long: String = (0..5000).map(|i| if i % 7 == 6 { '\n' } else { 'x' }).collect();
        let body = crate::text::Text::new(long.as_bytes()).unwrap();
        for rows in [0, 1, 300, 714, 715, 2000] {
            assert_eq!(rows_end(&body, 11, rows, long.len()), by_bytes(&long, 11, rows, long.len()), "rows {rows}");
        }
        // Multibyte text just edited, narrowed and not.
        let mut text: String = (0..9000).map(|i| if i % 11 == 10 { '\n' } else if i % 5 == 0 { '\u{e9}' } else { 'y' }).collect();
        let mut body = crate::text::Text::new(text.as_bytes()).unwrap();
        for typed in ["typed\n", "more\nof it\n", "end"] {
            let end = text.len();
            body.set_view(ByteOffset(0)..ByteOffset(end), ByteOffset(end));
            assert!(body.append_utf8(typed));
            text.push_str(typed);
            for (from, zv) in [(0, text.len()), (text.len() / 2 - 1, text.len()), (end, text.len()), (13, end)] {
                let (from, zv) = (text.floor_char_boundary(from), text.floor_char_boundary(zv));
                for rows in [1, 2, 40, 410, 411, 820, 3000] {
                    assert_eq!(rows_end(&body, from, rows, zv), by_bytes(&text, from, rows, zv), "from {from} rows {rows} zv {zv}");
                }
            }
        }
    }
}
