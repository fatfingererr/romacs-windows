//! Lisp's row questions answered by pure layout queries (`LayoutHost::query`;
//! ledger/divergences VM2-VMOTION1): plain buffers borrow `&TextBody` directly
//! via `BufferView` with zero snapshot or text copying; buffers with display
//! specs, invisibility, overlays, or face properties fall back to `ShownText`.
use crate::coordinates::{ByteOffset, CharOffset};
use crate::display::ShownText;
use crate::known::Known;
use crate::layout_view::{QueryOpts, px_f32};
use crate::text::Newlines;
use crate::{Result, Value, Vm};
use romacs_layout_input::{Goal, LineWrap, Query, Reply};

/// The rows a motion goes between quit polls, at most.
const MOTION_STEP: i64 = 1024;
const ZERO_VSCROLL: QueryOpts = QueryOpts { width: None, body_height: None, vscroll_px: Some(0), point_byte: None };

impl Vm {
    /// GNU's vertical-motion over paint's rows, stepping in [`MOTION_STEP`]
    /// chunks with quit polls. None with no layout host.
    pub(crate) fn rows_vertical_motion(&mut self, window: Value, pt: usize, lines: i64, goal_x: Option<f32>) -> Result<Option<(usize, i64)>> {
        if !self.has_layout_host() { return Ok(None); }
        self.with_window_buffer(window, |vm, buffer| vm.vertical_motion_in(window, buffer, pt, lines, goal_x, false))
    }

    fn vertical_motion_in(&mut self, window: Value, buffer: Value, pt: usize, lines: i64, goal_x: Option<f32>, from_row: bool) -> Result<Option<(usize, i64)>> {
        if self.is_plain_for_query(window, buffer)? {
            return self.plain_vertical_motion(window, buffer, pt, lines, goal_x, from_row);
        }
        self.shown_vertical_motion(window, buffer, pt, lines, goal_x, from_row)
    }

    fn plain_vertical_motion(&mut self, window: Value, buffer: Value, pt: usize, lines: i64, goal_x: Option<f32>, from_row: bool) -> Result<Option<(usize, i64)>> {
        let (begv, start) = self.motion_bounds(window, buffer)?;
        let (mut at, moved) = if !from_row && self.window_line_wrap(window, buffer)? == LineWrap::Truncate {
            let line = crate::window::line_start(self.shown_text(buffer)?, begv, pt);
            let anchor = if line < start && start <= pt { start } else { line };
            if lines == 0 { (anchor, 0) } else { self.line_motion(buffer, if lines > 0 { anchor } else { pt }, lines)? }
        } else {
            let (mut at, mut moved) = (pt, 0i64);
            loop {
                let step = (lines - moved).clamp(-MOTION_STEP, MOTION_STEP);
                let q = Query::Rows { from: at, n: step, anchor: (moved == 0).then_some(start), row_start: from_row || moved != 0 };
                let Some(Reply::Rows(r)) = self.query_plain(window, buffer, ZERO_VSCROLL, q)? else { return Ok(None) };
                (at, moved) = (r.pos, moved + r.moved);
                if moved == lines || r.moved != step || r.moved == 0 { break; }
                self.native_poll_text()?;
            }
            (at, moved)
        };
        if let Some(gx) = goal_x {
            let Some(Reply::PositionAt(byte)) = self.query_plain(window, buffer, ZERO_VSCROLL, Query::PositionAt { row_start: at, goal: Goal::Text(gx) })? else { return Ok(None) };
            at = byte;
        }
        Ok(Some((at, moved)))
    }

    fn shown_vertical_motion(&mut self, window: Value, buffer: Value, pt: usize, lines: i64, goal_x: Option<f32>, from_row: bool) -> Result<Option<(usize, i64)>> {
        let (begv, start) = self.motion_bounds(window, buffer)?;
        if !from_row {
            let line = self.visible_line_start(window, buffer, pt)?;
            let anchor = if line < start && start <= pt { start } else { line };
            let (fast_at, fast_moved) = if lines == 0 { (anchor, 0) } else { self.line_motion(buffer, if lines > 0 { anchor } else { pt }, lines)? };
            if self.rows_are_lines(window, buffer, fast_at.min(anchor)..fast_at.max(pt))? {
                let at = match goal_x { Some(gx) => match self.shown_row_goal(window, buffer, fast_at, gx)? { Some(b) => b, None => return Ok(None) }, None => fast_at };
                return Ok(Some((at, fast_moved)));
            }
        }
        let (mut at, mut moved) = (pt, 0i64);
        let mut shows;
        loop {
            let step = (lines - moved).clamp(-MOTION_STEP, MOTION_STEP);
            let Some(((reached, first), taken, more)) = self.shown_motion_step(window, buffer, at, step, from_row || moved != 0, begv, start)? else { return Ok(None) };
            (at, moved, shows) = (reached, moved + taken, first);
            if !more || taken == 0 || moved == lines { break; }
            self.native_poll_text()?;
        }
        if let Some(gx) = goal_x {
            let Some(byte) = self.shown_row_goal(window, buffer, shows, gx)? else { return Ok(None) };
            at = byte;
        }
        Ok(Some((at, moved)))
    }

    #[expect(clippy::too_many_arguments, reason = "internal step helper for ShownText motion fallback")]
    fn shown_motion_step(&mut self, window: Value, buffer: Value, pt: usize, lines: i64, row_start: bool, begv: usize, win_start: usize) -> Result<Option<((usize, usize), i64, bool)>> {
        let zv = self.shown_text(buffer)?.accessible().end.0;
        let line = if row_start { pt } else { self.visible_line_start(window, buffer, pt)? };
        let anchor = if !row_start && line < win_start && win_start <= pt { win_start } else { line };
        let mut span = usize::try_from(lines.unsigned_abs()).unwrap_or(usize::MAX).saturating_add(usize::from(lines >= 0));
        loop {
            let (from, to) = {
                let b = self.shown_text(buffer)?;
                if lines >= 0 {
                    let found = b.newlines_after(pt, zv, span);
                    (anchor, found.last.filter(|_| found.count == span).map_or(zv, |nl| nl + 1))
                } else {
                    let found = b.newlines_before(line, begv, span.saturating_add(1));
                    let from = if found.count <= span { begv } else { found.last.map_or(begv, |n| n + 1) };
                    (from, b.newline_after(pt, zv).map_or(zv, |nl| nl + 1))
                }
            };
            let from = if lines < 0 { self.visible_line_start(window, buffer, from)? } else { from };
            let to = self.visible_line_end(window, buffer, to, zv)?;
            let shown = self.window_text_kept(window, 0, Some(from..to), true, Some(pt))?;
            let q = Query::Rows { from: shown.point_byte, n: lines, anchor: None, row_start };
            let Some(Reply::Rows(r)) = self.query_shown(window, buffer, &shown, ZERO_VSCROLL, q)? else { return Ok(None) };
            let hit_edge = if lines >= 0 { to >= zv } else { from <= begv };
            if hit_edge || (r.moved == lines && (lines < 0 || r.pos < shown.text.utf8.len())) {
                let first = if lines < 0 && from <= begv && r.pos == 0 && shown.buffer_byte(0) >= zv { (zv, zv) }
                    else { (shown_row_start(&shown, self.shown_text(buffer)?, from, r.pos), shown.buffer_byte(r.pos)) };
                return Ok(Some((first, r.moved, !hit_edge && r.moved == lines)));
            }
            self.native_poll_text()?;
            span = span.saturating_mul(2);
        }
    }

    fn visible_line_end(&mut self, window: Value, buffer: Value, mut to: usize, zv: usize) -> Result<usize> {
        while to < zv && to > 0 && self.hides_newline(window, buffer, to - 1)? {
            to = self.shown_text(buffer)?.newline_after(to, zv).map_or(zv, |nl| nl + 1);
            self.native_poll_text()?;
        }
        Ok(to)
    }

    fn shown_row_goal(&mut self, window: Value, buffer: Value, from: usize, goal_x: f32) -> Result<Option<usize>> {
        let zv = self.shown_text(buffer)?.accessible().end.0;
        let to = self.shown_text(buffer)?.newline_after(from, zv).map_or(zv, |nl| nl + 1);
        let to = self.visible_line_end(window, buffer, to, zv)?;
        let shown = self.window_text_kept(window, 0, Some(from..to), true, None)?;
        let Some(Reply::PositionAt(byte)) = self.query_shown(window, buffer, &shown, ZERO_VSCROLL, Query::PositionAt { row_start: 0, goal: Goal::Text(goal_x) })? else { return Ok(None) };
        Ok(Some(shown.buffer_byte(byte)))
    }

    fn motion_bounds(&mut self, window: Value, buffer: Value) -> Result<(usize, usize)> {
        let start = self.window(window)?.start;
        let start_pos = if self.marker(start)?.buffer != buffer { 1 }
            else { usize::try_from(self.marker_position_value(start)?.integer_value().unwrap_or(1)).unwrap_or(1).max(1) };
        let b = self.shown_text(buffer)?;
        Ok((b.accessible().start.0, b.byte_of_char(CharOffset(start_pos - 1))?.0))
    }

    /// RUN with WINDOW showing BUFFER (wset_buffer) for a question.
    pub(crate) fn showing<T>(&mut self, window: Value, buffer: Value, run: impl FnOnce(&mut Self) -> Result<T>) -> Result<T> {
        let own = self.window(window)?.buffer;
        if own == buffer { return run(self); }
        self.window_mut(window)?.buffer = buffer;
        let out = run(self);
        self.window_mut(window)?.buffer = own;
        out
    }

    fn with_window_buffer<T>(&mut self, window: Value, run: impl FnOnce(&mut Self, Value) -> Result<T>) -> Result<T> {
        let buffer = self.window(window)?.buffer;
        let saved = self.replace_buffer_cell(buffer);
        let out = run(self, buffer);
        self.set_buffer_cell(saved);
        out
    }

    /// Where ROWS rows of WINDOW's buffer from byte START end, or ZV.
    pub(crate) fn rows_end(&mut self, window: Value, start: usize, rows: usize) -> Result<Option<usize>> {
        if !self.has_layout_host() { return Ok(None); }
        let n = i64::try_from(rows).unwrap_or(i64::MAX);
        self.with_window_buffer(window, |vm, buffer| Ok(vm.vertical_motion_in(window, buffer, start, n, None, true)?.map(|(pos, _)| pos)))
    }

    /// `window-end` with UPDATE over paint's rows: first byte at or below BODY pixels, or ZV.
    pub(crate) fn rows_window_end(&mut self, window: Value, top: usize, body: u32) -> Result<Option<usize>> {
        if !self.has_layout_host() { return Ok(None); }
        self.with_window_buffer(window, |vm, buffer| {
            let zv = vm.shown_text(buffer)?.accessible().end.0;
            let limit = px_f32(body);
            let opts = QueryOpts { body_height: Some(limit), ..ZERO_VSCROLL };
            if vm.is_plain_for_query(window, buffer)? {
                let q = Query::RowsBetween { from: top, to: zv, y_limit: Some(limit) };
                return Ok(match vm.query_plain(window, buffer, opts, q)? { Some(Reply::RowsBetween(s)) => Some(s.end), _ => None });
            }
            let mut lines = vm.rows_held(window, body)?.saturating_add(1);
            loop {
                let to = { let b = vm.shown_text(buffer)?; let f = b.newlines_after(top, zv, lines); f.last.filter(|_| f.count == lines).map_or(zv, |nl| nl + 1) };
                let shown = vm.window_text_kept(window, 0, Some(top..to), true, None)?;
                let q = Query::RowsBetween { from: 0, to: shown.text.utf8.len(), y_limit: Some(limit) };
                let Some(Reply::RowsBetween(span)) = vm.query_shown(window, buffer, &shown, opts, q)? else { return Ok(None) };
                if to >= zv || span.height >= limit {
                    return Ok(Some(if span.end >= shown.text.utf8.len() && to >= zv { zv } else { shown_row_start(&shown, vm.shown_text(buffer)?, top, span.end) }));
                }
                vm.native_poll_text()?;
                lines = lines.saturating_mul(2);
            }
        })
    }

    fn rows_held(&mut self, window: Value, body: u32) -> Result<usize> {
        let faces = self.window_faces(window)?;
        Ok(usize::try_from(body / self.row_floor_of(&faces).max(1)).unwrap_or(usize::MAX))
    }

    fn shows_whole(&mut self, window: Value, top: usize, point: usize, body: u32) -> Result<bool> {
        if point < top || body == 0 || !self.has_layout_host() { return Ok(false); }
        self.with_window_buffer(window, |vm, buffer| {
            let vscroll = vm.window(window)?.vscroll_px;
            let limit = px_f32(body);
            let opts = QueryOpts { body_height: Some(limit), vscroll_px: Some(vscroll), point_byte: Some(point), width: None };
            if vm.is_plain_for_query(window, buffer)? {
                let reply = vm.query_plain(window, buffer, opts, Query::Visible { start: top, pos: Some(point) })?;
                return Ok(matches!(reply, Some(Reply::Visible(Some(p))) if p.row_y >= 0.0 && p.row_y + p.row_height <= limit));
            }
            let zv = vm.shown_text(buffer)?.accessible().end.0;
            let mut wanted = vm.rows_held(window, body.saturating_add(vscroll))?.saturating_add(1);
            loop {
                let to = { let b = vm.shown_text(buffer)?; let f = b.newlines_after(top, zv, wanted); f.last.filter(|_| f.count == wanted).map_or(zv, |nl| nl + 1) };
                let shown = vm.window_text_kept(window, 0, Some(top..to), true, Some(point))?;
                if point >= shown.range.start && (point < shown.range.end || to >= zv) {
                    let reply = vm.query_shown(window, buffer, &shown, QueryOpts { point_byte: Some(shown.point_byte), ..opts }, Query::Visible { start: shown.start_byte(), pos: Some(shown.point_byte) })?;
                    return Ok(matches!(reply, Some(Reply::Visible(Some(p))) if p.row_y >= 0.0 && p.row_y + p.row_height <= limit));
                }
                if to >= zv { return Ok(false); }
                if let Some(Reply::Visible(Some(last))) = vm.query_shown(window, buffer, &shown, QueryOpts { point_byte: None, ..opts }, Query::Visible { start: shown.start_byte(), pos: None })? {
                    let filled = if shown.text.utf8.ends_with('\n') {
                        last.row_start < shown.text.utf8.len() && last.row_y + last.row_height >= limit
                    } else {
                        last.row_y + last.row_height > limit
                    };
                    if filled { return Ok(false); }
                }
                vm.native_poll_text()?;
                wanted = wanted.saturating_mul(2);
            }
        })
    }

    /// redisplay_window's window start over paint's rows (VM2-RD1).
    pub(crate) fn rows_window_start(&mut self, window: Value, (start, point): (usize, usize), body: u32, (minimal, back): (bool, usize)) -> Result<Option<usize>> {
        if !self.has_layout_host() { return Ok(None); }
        if self.shows_whole(window, start, point, body)? { return Ok(Some(start)); }
        let above = |vm: &mut Self, rows: usize| -> Result<Option<usize>> {
            Ok(vm.rows_vertical_motion(window, point, i64::try_from(rows).map_or(i64::MIN, |r| -r), None)?.map(|(byte, _)| byte))
        };
        if !minimal || point < start { return above(self, if minimal { 0 } else { back }); }
        let most = self.rows_held(window, body)?;
        let Some(from) = above(self, most)? else { return Ok(None) };
        let Some(laid) = self.rows_between(window, from, point, None)? else { return Ok(None) };
        let Some(at) = laid.iter().rposition(|row| row.0 <= point) else { return Ok(None) };
        let tops: Vec<f64> = laid.iter().scan(0.0, |y, row| { let top = *y; *y += f64::from(row.1); Some(top) }).collect();
        let bottom = tops[at] + f64::from(laid[at].1);
        Ok(Some((0..=at).find(|&k| bottom - tops[k] <= f64::from(body)).map_or(laid[at].0, |k| laid[k].0)))
    }

    /// Motion by LINES buffer lines from byte PT of BUFFER's accessible text.
    pub(crate) fn line_motion(&self, buffer: Value, pt: usize, lines: i64) -> Result<(usize, i64)> {
        let b = self.shown_text(buffer)?;
        let (begv, zv) = (b.accessible().start.0, b.accessible().end.0);
        let (first, here, last) = (b.line_of_byte(ByteOffset(begv))?, b.line_of_byte(ByteOffset(pt.clamp(begv, zv)))?, b.line_of_byte(ByteOffset(zv))?);
        let line = |n: usize| i64::try_from(n).unwrap_or(i64::MAX);
        let want = line(here).saturating_add(lines);
        if want > line(last) { return Ok((zv, line(last) - line(here))); }
        let want = usize::try_from(want.max(line(first))).unwrap_or(first);
        Ok((b.byte_of_line(want)?.0.max(begv), line(want) - line(here)))
    }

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

    fn hides_newline(&mut self, window: Value, buffer: Value, at: usize) -> Result<bool> {
        let invisible = self.known_symbol(Known::Invisible);
        if self.char_property_absent(buffer, invisible, at..at + 1) { return Ok(false); }
        let property = self.char_property_at_byte(buffer, at, invisible, Some(window))?.0;
        Ok(crate::prim::Leaf::new(self).invisible_kind(property).map_err(crate::watchers::fault_text)? != 0)
    }

    fn hidden_run_start(&mut self, buffer: Value, at: usize) -> Result<usize> {
        let (after, begv) = {
            let b = self.shown_text(buffer)?;
            let pos = |byte: usize| Value::integer(i64::try_from(b.char_of_byte(ByteOffset(byte))?.0).unwrap_or(i64::MAX).saturating_add(1));
            (pos(at + 1)?, pos(b.accessible().start.0)?)
        };
        let invisible = self.known_symbol(Known::Invisible);
        let found = self.previous_single_char_property_change_values(after, invisible, buffer, begv).map_err(crate::watchers::fault_text)?;
        let found = usize::try_from(found.integer_value().unwrap_or(1).saturating_sub(1)).unwrap_or(0);
        Ok(self.shown_text(buffer)?.byte_of_char(CharOffset(found))?.0)
    }

    fn rows_are_lines(&mut self, window: Value, buffer: Value, at: std::ops::Range<usize>) -> Result<bool> {
        if self.window_line_wrap(window, buffer)? != LineWrap::Truncate || self.window(window)?.display_table != Value::NIL { return Ok(false); }
        for k in [Known::SelectiveDisplay, Known::BufferDisplayTable, Known::StandardDisplayTable] {
            if !matches!(self.buffer_known(buffer, k)?, Value::NIL | Value::UNBOUND) { return Ok(false); }
        }
        let around = {
            let b = self.shown_text(buffer)?;
            let r = b.accessible();
            let high = b.byte_at(at.end).map_or(at.end, |lead| at.end + crate::display::utf8_width(lead));
            b.char_start_before(at.start).max(r.start.0)..high.min(r.end.0)
        };
        let keys: Vec<Value> = [Known::Display, Known::Invisible, Known::BeforeString, Known::AfterString].into_iter().map(|k| self.known_symbol(k)).collect();
        Ok(keys.into_iter().all(|key| self.char_property_absent(buffer, key, around.clone())))
    }

    /// GNU's line-pixel-height: height of the row holding point in WINDOW.
    #[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss, reason = "a row is whole pixels tall")]
    pub(crate) fn rows_line_height(&mut self, window: Value) -> Result<Option<u32>> {
        if !self.has_layout_host() { return Ok(None); }
        self.with_window_buffer(window, |vm, buffer| {
            let Ok(pt) = vm.shown_text(buffer).map(|b| b.point.0) else { return Ok(None) };
            let reply = if vm.is_plain_for_query(window, buffer)? {
                vm.query_plain(window, buffer, ZERO_VSCROLL, Query::Rows { from: pt, n: 0, anchor: None, row_start: false })?
            } else {
                let line = vm.visible_line_start(window, buffer, pt)?;
                let zv = vm.shown_text(buffer)?.accessible().end.0;
                let to = vm.shown_text(buffer)?.newline_after(pt, zv).map_or(zv, |nl| nl + 1);
                let to = vm.visible_line_end(window, buffer, to, zv)?;
                let shown = vm.window_text_kept(window, 0, Some(line..to), true, Some(pt))?;
                vm.query_shown(window, buffer, &shown, ZERO_VSCROLL, Query::Rows { from: shown.point_byte, n: 0, anchor: None, row_start: false })?
            };
            Ok(match reply { Some(Reply::Rows(r)) => Some(r.height.round() as u32), _ => None })
        })
    }
}

/// Map display byte AT in SHOWN back to its buffer row start.
pub(crate) fn shown_row_start(shown: &ShownText, b: &crate::text::Text, from: usize, at: usize) -> usize {
    let bytes = shown.text.utf8.as_bytes();
    let own = |newline: usize| !shown.has_segments() || b.newline_at(newline);
    match at.checked_sub(1).filter(|&i| bytes.get(i) == Some(&b'\n')).map(|i| shown.buffer_byte(i)) {
        Some(newline) if own(newline) => newline + 1,
        None if at == 0 => from,
        _ => shown.buffer_byte(at),
    }
}
