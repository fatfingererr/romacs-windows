//! Pure layout queries over `TextView` and `WindowCtx` (motion r3).
//!
//! All five query entrypoints (`rows`, `rows_between`, `position_at` /
//! `position_at_xy`, `x_of`, `visible`) reuse `LayoutEngine`'s font and line
//! caches without allocating a `FrameSnapshot` or copying `TextSlice`s.
//! Truncated long lines are read in bounded prefixes so cost follows the
//! window width rather than the line length, bypassing `rows::Cache` when cut
//! before a newline.
use crate::faces::Table;
use crate::line::{LineText, LineView, ViewScratch, ViewSpan};
use crate::rows::drawn;
use crate::window::Kept;
use crate::wrap::{Ask, Clip, Context, Mode, Pointed, Restart, Row as Wrapped, Walk, Walked, settled_cursor};
use crate::{LayoutEngine, Metrics, px};
use romacs_layout_input::{
    Columns, Goal, HitPos, LineNumbers, LineWrap, MotionRows, PlacedPos, PointPlace, Query, Reply,
    Row, Slice, SpanRows, TextView, WindowCtx,
};
use std::borrow::Cow;
use std::rc::Rc;

/// Decode borrowed `Slice` chunks into contiguous UTF-8 (borrowing when the
/// range is a single `Slice::Utf8`) and record byte offsets of raw/non-Unicode
/// placeholder characters into `raw`.
pub fn slices_to_text<'a>(slices: &[Slice<'a>], raw: &mut Vec<usize>) -> Cow<'a, str> {
    raw.clear();
    match slices {
        [] => Cow::Borrowed(""),
        [Slice::Utf8(s)] => Cow::Borrowed(s),
        _ => {
            let cap: usize = slices.iter().map(|s| match s {
                Slice::Utf8(s) => s.len(),
                Slice::Raw(b) | Slice::Verbatim(b) => b.len(),
            }).sum();
            let mut out = String::with_capacity(cap);
            for &slice in slices {
                match slice {
                    Slice::Utf8(s) => out.push_str(s),
                    Slice::Raw(bytes) => push_raw(bytes, &mut out, raw),
                    Slice::Verbatim(bytes) => push_verbatim(bytes, &mut out, raw),
                }
            }
            Cow::Owned(out)
        }
    }
}

fn push_raw(bytes: &[u8], out: &mut String, raw: &mut Vec<usize>) {
    for &b in bytes {
        if b >= 0x80 { raw.push(out.len()); }
        out.push(char::from(b));
    }
}

fn push_verbatim(bytes: &[u8], out: &mut String, raw: &mut Vec<usize>) {
    let mut i = 0;
    while i < bytes.len() {
        let lead = bytes[i];
        if lead < 0x80 {
            out.push(char::from(lead));
            i += 1;
        } else if matches!(lead, 0xC0 | 0xC1) && i + 1 < bytes.len() && bytes[i + 1] & 0xC0 == 0x80 {
            let b = 0x80 | ((lead & 1) << 6) | (bytes[i + 1] & 0x3F);
            raw.push(out.len());
            out.push(char::from(b));
            i += 2;
        } else if lead == 0xED && i + 2 < bytes.len() && (0xA0..=0xBF).contains(&bytes[i + 1]) && bytes[i + 2] & 0xC0 == 0x80 {
            let code = 0xE800 | (u32::from(bytes[i + 1] & 0x1F) << 6) | u32::from(bytes[i + 2] & 0x3F);
            raw.push(out.len());
            out.push(char::from_u32(code).unwrap_or('\u{FFFD}'));
            i += 3;
        } else if ((lead == 0xF4 && i + 1 < bytes.len() && bytes[i + 1] >= 0x90) || (0xF5..=0xF7).contains(&lead))
            && i + 3 < bytes.len()
            && bytes[i + 1..i + 4].iter().all(|&b| b & 0xC0 == 0x80)
        {
            let code = (u32::from((lead - 4) & 0x07) << 18)
                | (u32::from(bytes[i + 1] & 0x3F) << 12)
                | (u32::from(bytes[i + 2] & 0x3F) << 6)
                | u32::from(bytes[i + 3] & 0x3F);
            raw.push(out.len());
            out.push(char::from_u32(code).unwrap_or('\u{FFFD}'));
            i += 4;
        } else {
            let w = utf8_seq_len(lead);
            if i + w <= bytes.len() && let Ok(s) = std::str::from_utf8(&bytes[i..i + w]) {
                out.push_str(s);
                i += w;
            } else {
                raw.push(out.len());
                out.push(char::from(lead));
                i += 1;
            }
        }
    }
}

fn utf8_seq_len(lead: u8) -> usize {
    match lead {
        0xC2..0xE0 => 2,
        0xE0..0xF0 => 3,
        0xF0..0xF8 => 4,
        _ => 1,
    }
}

/// Start of the display line holding `at`, stepping back over any newline
/// `view.invisible_run_at` marks invisible.
pub fn visible_line_start(view: &dyn TextView, at: usize) -> usize {
    let begv = view.bounds().start;
    let mut start = view.newline_before(at.max(begv), begv).map_or(begv, |nl| nl + 1);
    while start > begv {
        if let Some((run, _)) = view.invisible_run_at(start - 1) {
            let before = run.start.max(begv);
            start = view.newline_before(before, begv).map_or(begv, |nl| nl + 1);
        } else {
            break;
        }
    }
    start
}

/// First visible newline in `from..limit` (skipping invisible newlines).
fn visible_newline_after(view: &dyn TextView, mut from: usize, limit: usize) -> Option<usize> {
    while from < limit {
        let nl = view.newline_after(from, limit)?;
        if let Some((run, _)) = view.invisible_run_at(nl) {
            from = run.end.max(nl + 1);
        } else {
            return Some(nl);
        }
    }
    None
}

/// Whether `place` on a row scrolled by `shift` pixels lies left of its text.
#[must_use]
pub fn place_truncated_left(place: PointPlace, shift: f64) -> bool {
    place.truncated_left && f64::from(place.line_x) - shift < f64::from(place.gutter) - 0.5
}

/// Whether `place` on a row scrolled by `shift` pixels lies past its truncated right edge.
#[must_use]
pub fn place_truncated_right(place: PointPlace, shift: f64) -> bool {
    place.truncated_right && f64::from(place.line_x) - shift > f64::from(place.x) + 0.5
}

/// Dispatch a `Query` against `engine`, `view`, `ctx`, and `columns`.
///
/// # Errors
///
/// Returns an error if font resolution or layout fails.
pub fn query(
    engine: &mut LayoutEngine,
    view: &dyn TextView,
    ctx: &WindowCtx<'_>,
    columns: &dyn Columns,
    q: Query,
) -> Result<Reply, String> {
    match q {
        Query::Rows { from, n, anchor, row_start } => Ok(Reply::Rows(rows(engine, view, ctx, columns, from, n, anchor, row_start)?)),
        Query::RowsBetween { from, to, y_limit } => Ok(Reply::RowsBetween(rows_between(engine, view, ctx, columns, from, to, y_limit)?)),
        Query::PositionAt { row_start, goal } => Ok(Reply::PositionAt(position_at(engine, view, ctx, columns, row_start, goal)?)),
        Query::PositionAtXy { win_start, x, y } => Ok(Reply::PositionAtXy(position_at_xy(engine, view, ctx, columns, win_start, x, y)?)),
        Query::XOf { pos } => Ok(Reply::XOf(x_of(engine, view, ctx, columns, pos)?)),
        Query::Visible { start, pos } => Ok(Reply::Visible(visible(engine, view, ctx, columns, start, pos)?)),
    }
}

/// Precomputed window geometry for one query pass.
struct Env<'a, 'v> {
    ctx: &'a WindowCtx<'a>,
    table: Table<'a>,
    line_view: LineView,
    scratch: ViewScratch,
    slices: Vec<Slice<'v>>,
    metrics0: Metrics,
    truncate: bool,
    word: bool,
    special: char,
    left_glyph: char,
    glyphs_mark: bool,
    last_x: f32,
    dollar: f32,
    numbers_cell: f32,
    point_line: Option<usize>,
}

impl<'a, 'v> Env<'a, 'v> {
    fn new(ctx: &'a WindowCtx<'a>, view: &'v dyn TextView, kept: &mut Kept<'_, '_>) -> Result<Self, String> {
        if ctx.faces.is_empty() { return Err("missing face".into()); }
        let mut table = Table::new(ctx.faces);
        let default = table.get(0, kept.faces, kept.fonts)?;
        let metrics0 = default.metrics;
        let truncate = ctx.wrap == LineWrap::Truncate || !ctx.hscroll.is_zero();
        let word = ctx.wrap == LineWrap::Word && !truncate;
        let [truncation, continuation] = ctx.line_glyphs;
        let special = if truncate { truncation.unwrap_or('$') } else { continuation.unwrap_or('\\') };
        let glyphs_mark = ctx.right_fringe == 0;
        let last_x = px::of(ctx.width) - if glyphs_mark { default.advance(special, kept.faces, kept.fonts) } else { 0.0 };
        let left_glyph = truncation.unwrap_or('$');
        let dollar = if ctx.left_fringe == 0 { default.advance(left_glyph, kept.faces, kept.fonts) } else { 0.0 };
        let numbers_cell = match ctx.line_numbers {
            Some(numbers) => table.get(numbers.face.0 as usize, kept.faces, kept.fonts)?.metrics.2,
            None => 0.0,
        };
        let point_line = (ctx.hscroll.point_row != ctx.hscroll.rows)
            .then(|| ctx.point_byte.map(|pt| visible_line_start(view, pt)))
            .flatten();
        Ok(Self {
            ctx, table, line_view: LineView::default(), scratch: ViewScratch::default(), slices: Vec::new(),
            metrics0, truncate, word, special, left_glyph, glyphs_mark, last_x, dollar, numbers_cell, point_line,
        })
    }

    fn context(&self, line_start: usize, force_point_shift: bool) -> Context {
        let shift = if force_point_shift || self.point_line == Some(line_start) {
            px::of(self.ctx.hscroll.point_row)
        } else {
            px::of(self.ctx.hscroll.rows)
        };
        Context {
            width: px::of(self.ctx.width),
            mode: if self.truncate { Mode::Truncate } else if self.word { Mode::Word } else { Mode::Window },
            last_x: self.last_x, glyphs_mark: self.glyphs_mark, special: self.special,
            left_glyph: self.left_glyph, dollar: self.dollar, tab_width: self.ctx.tab_width,
            x0: gutter_of(self.ctx.line_numbers, self.numbers_cell, line_start),
            number_cell: self.numbers_cell, numbered: self.ctx.line_numbers.is_some(), shift, ghosts: None,
        }
    }

    fn row_budget(&self, shift: f32) -> usize {
        let cols = ((px::of(self.ctx.width) + shift) / self.metrics0.2.max(1.0)).ceil() as usize;
        cols.saturating_mul(2).max(128)
    }

    /// Read one line starting at `start` (up to `limit`), using bounded prefix
    /// chunking when truncated. `must_reach` forces a truncated prefix to cover
    /// at least that byte (for `x_of`).
    fn read_line(
        &mut self,
        view: &'v dyn TextView,
        kept: &mut Kept<'_, '_>,
        start: usize,
        limit: usize,
        force_point_shift: bool,
        must_reach: Option<usize>,
    ) -> Result<LineHandle, String> {
        let bounds = view.bounds();
        let context = self.context(start, force_point_shift);
        if !self.truncate {
            let nl = visible_newline_after(view, start, limit);
            let end = nl.unwrap_or(limit);
            let whole = nl.is_some() || end == bounds.end;
            let span = ViewSpan { start, end, has_newline: nl.is_some(), line_numbers: self.ctx.line_numbers };
            return self.make_line(view, kept, span, whole, context);
        }
        let mut budget = self.row_budget(context.shift);
        if let Some(reach) = must_reach {
            budget = budget.max(reach.saturating_sub(start).saturating_add(16));
        }
        self.read_truncated_line(view, kept, start, limit, budget, context)
    }

    fn read_truncated_line(
        &mut self,
        view: &'v dyn TextView,
        kept: &mut Kept<'_, '_>,
        start: usize,
        limit: usize,
        mut budget: usize,
        context: Context,
    ) -> Result<LineHandle, String> {
        let bounds = view.bounds();
        loop {
            let probe = if limit.saturating_sub(start) <= budget {
                limit
            } else {
                let cut = view.floor_char_boundary(start.saturating_add(budget));
                if cut <= start { limit } else { cut }
            };
            let nl = visible_newline_after(view, start, probe);
            if nl.is_some() || probe >= limit {
                let end = nl.unwrap_or(limit);
                let whole = nl.is_some() || end == bounds.end;
                let span = ViewSpan { start, end, has_newline: nl.is_some(), line_numbers: self.ctx.line_numbers };
                return self.make_line(view, kept, span, whole, context);
            }
            let span = ViewSpan { start, end: probe, has_newline: false, line_numbers: self.ctx.line_numbers };
            let text = self.line_view.read_from_view(view, span, &mut self.scratch, &mut self.slices, &mut self.table, kept)?;
            let line = Rc::new(self.line_view.own(&text));
            let rise = (self.metrics0.0, self.metrics0.1);
            let (row, _, _) = wrap_loose(&line, &context, &Restart::start(rise), None, None, kept);
            if row.truncated {
                return Ok(LineHandle {
                    start, end: probe, has_newline: false, cut_short: true,
                    kind: LineKind::Direct { line, context, first: Some(row) },
                });
            }
            budget = budget.saturating_mul(2);
        }
    }

    fn make_line(
        &mut self,
        view: &'v dyn TextView,
        kept: &mut Kept<'_, '_>,
        span: ViewSpan<'_>,
        whole: bool,
        context: Context,
    ) -> Result<LineHandle, String> {
        let text = self.line_view.read_from_view(view, span, &mut self.scratch, &mut self.slices, &mut self.table, kept)?;
        let kind = if whole {
            let key = kept.cache.key(&self.line_view, &text, self.ctx.window_id);
            let layout = kept.cache.layout(key, &context);
            LineKind::Cached { key, layout, context }
        } else {
            LineKind::Direct { line: Rc::new(self.line_view.own(&text)), context, first: None }
        };
        Ok(LineHandle { start: span.start, end: span.end, has_newline: span.has_newline, cut_short: false, kind })
    }
}

fn gutter_of(line_numbers: Option<&LineNumbers>, cell: f32, byte: usize) -> f32 {
    let Some(numbers) = line_numbers else { return 0.0 };
    let at = numbers.labels.partition_point(|(b, ..)| *b <= byte);
    match at.checked_sub(1).map(|i| &numbers.labels[i]) {
        Some((_, label, _)) => px::count(label.len()) * cell,
        None => px::of(numbers.columns) * cell,
    }
}

enum LineKind {
    Cached { key: u64, layout: usize, context: Context },
    Direct { line: Rc<LineText>, context: Context, first: Option<Wrapped> },
}

/// One laid-out line (either cached in `rows::Cache` or direct/bypassed).
struct LineHandle {
    start: usize,
    end: usize,
    has_newline: bool,
    cut_short: bool,
    kind: LineKind,
}

impl LineHandle {
    fn context(&self) -> &Context {
        match &self.kind {
            LineKind::Cached { context, .. } | LineKind::Direct { context, .. } => context,
        }
    }

    fn line(&self, kept: &Kept<'_, '_>) -> Rc<LineText> {
        match &self.kind {
            LineKind::Cached { key, .. } => kept.cache.line(*key),
            LineKind::Direct { line, .. } => line.clone(),
        }
    }

    fn next_line_start(&self, view: &dyn TextView, limit: usize) -> Option<usize> {
        if self.has_newline { return Some(self.end + 1); }
        if !self.cut_short { return None; }
        visible_newline_after(view, self.end, limit).map(|nl| nl + 1)
    }

    fn row(&self, index: usize, kept: &mut Kept<'_, '_>) -> Option<Wrapped> {
        match &self.kind {
            LineKind::Cached { key, layout, .. } => kept.cache.row(*key, *layout, index, false, kept.faces, kept.fonts),
            LineKind::Direct { line, context, first } => {
                if index == 0 && let Some(row) = first { return Some(row.clone()); }
                direct_row(line, context, index, kept)
            }
        }
    }

    fn all_rows(&self, kept: &mut Kept<'_, '_>) -> Vec<Wrapped> {
        let mut out = Vec::new();
        let mut i = 0;
        while let Some(row) = self.row(i, kept) {
            let cont = row.continued;
            out.push(row);
            if !cont { break; }
            i += 1;
        }
        out
    }

    fn probe(&self, restart: &Restart, point: usize, clip: Option<Clip>, kept: &mut Kept<'_, '_>) -> (Wrapped, Option<Pointed>) {
        let line = self.line(kept);
        let (row, _, pointed) = wrap_loose(&line, self.context(), restart, Some(point), clip, kept);
        (row, pointed)
    }

    fn goal(&self, row: &Wrapped, goal: Goal, kept: &mut Kept<'_, '_>) -> usize {
        let line = self.line(kept);
        let mut walk = Walk { line: &line, context: self.context(), faces: kept.faces, fonts: kept.fonts.reborrow() };
        match walk.row(&walk.standing(&row.restart, false), &row.restart, Ask { goal: Some(goal), ..Ask::default() }) {
            Walked::At(standing) => standing.at,
            Walked::Row { .. } if row.continued && row.end > row.restart.at => {
                walk.line.text[..row.end].char_indices().next_back().map_or(row.restart.at, |(at, _)| at)
            }
            Walked::Row { .. } => row.end,
        }
    }
}

fn direct_row(line: &LineText, context: &Context, target: usize, kept: &mut Kept<'_, '_>) -> Option<Wrapped> {
    let rise = (line.faces[0].metrics.0, line.faces[0].metrics.1);
    let mut restart = Restart::start(rise);
    for i in 0..=target {
        let (row, next, _) = wrap_loose(line, context, &restart, None, None, kept);
        if i == target { return Some(row); }
        restart = next?;
    }
    None
}

fn wrap_loose(
    line: &LineText,
    context: &Context,
    restart: &Restart,
    point: Option<usize>,
    clip: Option<Clip>,
    kept: &mut Kept<'_, '_>,
) -> (Wrapped, Option<Restart>, Option<Pointed>) {
    let mut walk = Walk { line, context, faces: kept.faces, fonts: kept.fonts.reborrow() };
    let standing = walk.standing(restart, false);
    if clip.is_none()
        && let Walked::Row { row, next, point, unsettled: false, .. } = walk.row(&standing, restart, Ask { point, ..Ask::default() })
    {
        return (row, next, point);
    }
    let (row, next, point, _) = drawn(&mut walk, &standing, restart, &Ask { clip, point, ..Ask::default() });
    (row, next, point)
}

fn with_env<'v, T>(
    engine: &mut LayoutEngine,
    view: &'v dyn TextView,
    ctx: &WindowCtx<'_>,
    columns: &dyn Columns,
    run: impl FnOnce(&mut Env<'_, 'v>, &mut Kept<'_, '_>) -> Result<T, String>,
) -> Result<T, String> {
    let store = &mut engine.store;
    store.rules(ctx.font_selection, ctx.font_alternatives, ctx.fontsets, ctx.no_font);
    store.cache.begin();
    let res = store.kept(columns, |kept| {
        let mut env = Env::new(ctx, view, kept)?;
        run(&mut env, kept)
    });
    store.cache.finish();
    res
}

/// Step `n` screen rows from `from` (down when positive, up when negative).
///
/// # Errors
///
/// Returns an error if font resolution or layout fails.
#[expect(clippy::too_many_arguments, reason = "pure entrypoint taking engine, view, ctx, columns and motion parameters")]
pub fn rows(
    engine: &mut LayoutEngine,
    view: &dyn TextView,
    ctx: &WindowCtx<'_>,
    columns: &dyn Columns,
    from: usize,
    n: i64,
    anchor: Option<usize>,
    row_start: bool,
) -> Result<MotionRows, String> {
    with_env(engine, view, ctx, columns, |env, kept| {
        let bounds = view.bounds();
        let from = from.clamp(bounds.start, bounds.end);
        if ctx.width == 0 { return Ok(MotionRows { pos: from, moved: 0, height: env.metrics0.1 }); }
        let line = if row_start { from } else { visible_line_start(view, from) };
        let eff_anchor = anchor.filter(|&a| !row_start && a > line && a <= from).unwrap_or(line);
        if n >= 0 {
            rows_down(env, view, kept, eff_anchor, from, n)
        } else {
            rows_up(env, view, kept, line, eff_anchor, from, n)
        }
    })
}

fn rows_down<'v>(
    env: &mut Env<'_, 'v>,
    view: &'v dyn TextView,
    kept: &mut Kept<'_, '_>,
    start: usize,
    from: usize,
    n: i64,
) -> Result<MotionRows, String> {
    let zv = view.bounds().end;
    let mut cur = start;
    let mut past_from = false;
    let mut last_le = (from, env.metrics0.1);
    let mut moved = 0i64;
    let mut last_h = env.metrics0.1;
    loop {
        let handle = env.read_line(view, kept, cur, zv, false, None)?;
        let mut i = 0;
        while let Some(row) = handle.row(i, kept) {
            let rstart = handle.start + row.restart.at;
            last_h = row.height;
            if past_from {
                moved += 1;
                if moved == n { return Ok(MotionRows { pos: rstart, moved, height: row.height }); }
            } else if rstart <= from {
                last_le = (rstart, row.height);
            } else {
                past_from = true;
                if n == 0 { return Ok(MotionRows { pos: last_le.0, moved: 0, height: last_le.1 }); }
                moved += 1;
                if moved == n { return Ok(MotionRows { pos: rstart, moved, height: row.height }); }
            }
            if !row.continued { break; }
            i += 1;
        }
        if !past_from && n == 0 { return Ok(MotionRows { pos: last_le.0, moved: 0, height: last_le.1 }); }
        past_from = true;
        if let Some(next) = handle.next_line_start(view, zv) {
            cur = next;
        } else {
            return Ok(MotionRows { pos: zv, moved, height: last_h });
        }
    }
}

fn rows_up<'v>(
    env: &mut Env<'_, 'v>,
    view: &'v dyn TextView,
    kept: &mut Kept<'_, '_>,
    line: usize,
    anchor: usize,
    from: usize,
    n: i64,
) -> Result<MotionRows, String> {
    let bounds = view.bounds();
    let want = usize::try_from(n.unsigned_abs()).unwrap_or(usize::MAX);
    // Try stepping up from window-start anchor first to avoid walking before it.
    if anchor > line {
        let rows = line_rows_through(env, view, kept, anchor, from)?;
        let at = rows.iter().rposition(|r| r.0 <= from).unwrap_or(0);
        if at >= want {
            let (pos, height) = rows[at - want];
            return Ok(MotionRows { pos, moved: n, height });
        }
    }
    let cur_rows = line_rows_through(env, view, kept, line, from)?;
    let at = cur_rows.iter().rposition(|r| r.0 <= from).unwrap_or(0);
    if at >= want {
        let (pos, height) = cur_rows[at - want];
        return Ok(MotionRows { pos, moved: n, height });
    }
    let mut left = want - at;
    let mut taken = at;
    let mut top = cur_rows[0];
    let mut cur_line = line;
    while left > 0 && cur_line > bounds.start {
        let prev_start = visible_line_start(view, cur_line - 1);
        let handle = env.read_line(view, kept, prev_start, cur_line, false, None)?;
        let prev = handle.all_rows(kept);
        let k = prev.len();
        if k >= left {
            let row = &prev[k - left];
            return Ok(MotionRows { pos: handle.start + row.restart.at, moved: n, height: row.height });
        }
        left -= k;
        taken += k;
        top = (handle.start + prev[0].restart.at, prev[0].height);
        cur_line = prev_start;
    }
    Ok(MotionRows { pos: top.0, moved: -i64::try_from(taken).unwrap_or(i64::MAX), height: top.1 })
}

fn line_rows_through<'v>(
    env: &mut Env<'_, 'v>,
    view: &'v dyn TextView,
    kept: &mut Kept<'_, '_>,
    start: usize,
    from: usize,
) -> Result<Vec<(usize, f32)>, String> {
    let zv = view.bounds().end;
    let handle = env.read_line(view, kept, start, zv, false, None)?;
    let mut out = Vec::new();
    let mut i = 0;
    while let Some(row) = handle.row(i, kept) {
        let rstart = handle.start + row.restart.at;
        if !out.is_empty() && rstart > from { break; }
        out.push((rstart, row.height));
        if !row.continued { break; }
        i += 1;
    }
    if out.is_empty() { out.push((start, env.metrics0.1)); }
    Ok(out)
}

/// Lay out rows from `from` through `to`, stopping once `y >= y_limit` if set.
///
/// # Errors
///
/// Returns an error if font resolution or layout fails.
pub fn rows_between(
    engine: &mut LayoutEngine,
    view: &dyn TextView,
    ctx: &WindowCtx<'_>,
    columns: &dyn Columns,
    from: usize,
    to: usize,
    y_limit: Option<f32>,
) -> Result<SpanRows, String> {
    with_env(engine, view, ctx, columns, |env, kept| {
        let bounds = view.bounds();
        let from = from.clamp(bounds.start, bounds.end);
        let to = to.clamp(from, bounds.end);
        if ctx.width == 0 || y_limit.is_some_and(|lim| lim <= 0.0) {
            return Ok(SpanRows { rows: vec![], widest: 0.0, height: 0.0, end: from });
        }
        rows_between_inner(env, view, kept, from, to, y_limit)
    })
}

fn rows_between_inner<'v>(
    env: &mut Env<'_, 'v>,
    view: &'v dyn TextView,
    kept: &mut Kept<'_, '_>,
    from: usize,
    to: usize,
    y_limit: Option<f32>,
) -> Result<SpanRows, String> {
    let mut rows = Vec::new();
    let (mut y, mut widest, mut cur, mut end_byte) = (0.0f32, 0.0f32, from, from);
    loop {
        if y_limit.is_some_and(|lim| y >= lim) { break; }
        let handle = env.read_line(view, kept, cur, to, false, None)?;
        let mut i = 0;
        let mut stopped = false;
        while let Some(row) = handle.row(i, kept) {
            if y_limit.is_some_and(|lim| y >= lim) { stopped = true; break; }
            let rstart = handle.start + row.restart.at;
            widest = widest.max(row.pen);
            rows.push(Row { start: rstart, y, height: row.height });
            y += row.height;
            end_byte = if row.continued {
                handle.start + row.end
            } else {
                handle.next_line_start(view, to).unwrap_or(to)
            };
            if !row.continued { break; }
            i += 1;
        }
        if stopped { break; }
        match handle.next_line_start(view, to) {
            Some(next) if next < to => cur = next,
            Some(next) => {
                // Trailing empty row at `to` after a final newline.
                if y_limit.is_none_or(|lim| y < lim) {
                    widest = widest.max(gutter_of(env.ctx.line_numbers, env.numbers_cell, next));
                    rows.push(Row { start: next, y, height: env.metrics0.1 });
                    y += env.metrics0.1;
                }
                end_byte = next;
                break;
            }
            None => { end_byte = to; break; }
        }
    }
    Ok(SpanRows { rows, widest, height: y, end: end_byte })
}

/// Find the byte offset at `goal` on the single row starting at `row_start`.
///
/// # Errors
///
/// Returns an error if font resolution or layout fails.
pub fn position_at(
    engine: &mut LayoutEngine,
    view: &dyn TextView,
    ctx: &WindowCtx<'_>,
    columns: &dyn Columns,
    row_start: usize,
    goal: Goal,
) -> Result<HitPos, String> {
    with_env(engine, view, ctx, columns, |env, kept| {
        let bounds = view.bounds();
        let start = row_start.clamp(bounds.start, bounds.end);
        if ctx.width == 0 { return Ok(HitPos { byte: start }); }
        let handle = env.read_line(view, kept, start, bounds.end, false, None)?;
        let Some(row) = handle.row(0, kept) else { return Ok(HitPos { byte: start }) };
        Ok(HitPos { byte: handle.start + handle.goal(&row, goal, kept) })
    })
}

/// Place `pos` on its row (`PointPlace`).
///
/// # Errors
///
/// Returns an error if font resolution or layout fails.
pub fn x_of(
    engine: &mut LayoutEngine,
    view: &dyn TextView,
    ctx: &WindowCtx<'_>,
    columns: &dyn Columns,
    pos: usize,
) -> Result<PointPlace, String> {
    with_env(engine, view, ctx, columns, |env, kept| {
        let bounds = view.bounds();
        let pos = pos.clamp(bounds.start, bounds.end);
        if ctx.width == 0 { return Ok(PointPlace::default()); }
        let line_start = visible_line_start(view, pos);
        let handle = env.read_line(view, kept, line_start, bounds.end, true, Some(pos))?;
        let local = pos - handle.start;
        let mut i = 0;
        while let Some(row) = handle.row(i, kept) {
            let on_row = row.restart.at <= local && (local < row.end || !row.continued);
            if on_row {
                let (_, pointed) = handle.probe(&row.restart, local, None, kept);
                return Ok(pointed.map_or_else(PointPlace::default, |p| p.place));
            }
            if !row.continued { break; }
            i += 1;
        }
        Ok(PointPlace::default())
    })
}

/// Visibility and cursor rectangle of `pos` (or the last visible row if `None`)
/// in a window starting at `start`.
///
/// # Errors
///
/// Returns an error if font resolution or layout fails.
pub fn visible(
    engine: &mut LayoutEngine,
    view: &dyn TextView,
    ctx: &WindowCtx<'_>,
    columns: &dyn Columns,
    start: usize,
    pos: Option<usize>,
) -> Result<Option<PlacedPos>, String> {
    with_env(engine, view, ctx, columns, |env, kept| {
        let bounds = view.bounds();
        let start = start.clamp(bounds.start, bounds.end);
        if ctx.width == 0 || pos.is_some_and(|p| p < start) { return Ok(None); }
        visible_inner(env, view, kept, start, pos)
    })
}

/// Hit-test text-area coordinates `(x, y)` in a window starting at `win_start`.
///
/// # Errors
///
/// Returns an error if font resolution or layout fails.
pub fn position_at_xy(
    engine: &mut LayoutEngine,
    view: &dyn TextView,
    ctx: &WindowCtx<'_>,
    columns: &dyn Columns,
    win_start: usize,
    x: f32,
    y: f32,
) -> Result<Option<PlacedPos>, String> {
    with_env(engine, view, ctx, columns, |env, kept| {
        let bounds = view.bounds();
        let start = win_start.clamp(bounds.start, bounds.end);
        if ctx.width == 0 { return Ok(None); }
        hit_xy_inner(env, view, kept, start, x, y)
    })
}

/// One visible row emitted while walking a window from its start.
struct VisRow {
    row: Wrapped,
    y: f32,
    vpos: usize,
}

fn first_line_rows<'v>(
    env: &mut Env<'_, 'v>,
    view: &'v dyn TextView,
    kept: &mut Kept<'_, '_>,
    start: usize,
) -> Result<(LineHandle, usize), String> {
    let zv = view.bounds().end;
    let line_start = visible_line_start(view, start);
    if start == line_start || env.truncate {
        return Ok((env.read_line(view, kept, start, zv, false, None)?, 0));
    }
    let handle = env.read_line(view, kept, line_start, zv, false, None)?;
    let at = start - line_start;
    let mut i = 0;
    while let Some(row) = handle.row(i, kept) {
        if !row.continued || row.end > at { return Ok((handle, i)); }
        i += 1;
    }
    Ok((handle, 0))
}

fn visible_inner<'v>(
    env: &mut Env<'_, 'v>,
    view: &'v dyn TextView,
    kept: &mut Kept<'_, '_>,
    start: usize,
    pos: Option<usize>,
) -> Result<Option<PlacedPos>, String> {
    let zv = view.bounds().end;
    let body = env.ctx.body_height;
    let mut y = -px::of(env.ctx.vscroll_px);
    let mut vpos = 0usize;
    let mut last_vis: Option<(usize, usize, f32, f32)> = None;
    let (mut handle, mut first_idx) = first_line_rows(env, view, kept, start)?;
    loop {
        let next_line = handle.next_line_start(view, zv);
        let line_limit = next_line.unwrap_or(zv);
        let mut i = first_idx;
        first_idx = 0;
        while let Some(row) = handle.row(i, kept) {
            let ends_text = !row.continued && next_line.is_none();
            if ends_text && y >= body { break; }
            let row = if y < 0.0 { handle.probe(&row.restart, 0, Some(Clip { y, body }), kept).0 } else { row };
            let rstart = handle.start + row.restart.at;
            let rend = if row.continued { handle.start + row.end } else { line_limit };
            last_vis = Some((vpos, rstart, y, row.height));
            if let Some(target) = pos {
                let on_row = rstart <= target && (if row.continued { target < rend } else { target < line_limit || (next_line.is_none() && target == zv) || (handle.has_newline && target == handle.end) });
                if on_row {
                    return Ok(Some(place_on_row(&handle, &VisRow { row, y, vpos }, target, body, kept)));
                }
            }
            y += row.height;
            vpos += 1;
            if ends_text || y >= body { break; }
            if !row.continued { break; }
            i += 1;
        }
        if y >= body { break; }
        let Some(next) = next_line else { break };
        handle = env.read_line(view, kept, next, zv, false, None)?;
    }
    if pos.is_some() { return Ok(None); }
    Ok(last_vis.map(|(vpos, row_start, row_y, row_height)| PlacedPos {
        byte: row_start, row_start, row_y, row_height, vpos, col: 0,
        rect: [0.0, row_y, 0.0, row_height], body_height: body, left_hidden: false, right_hidden: false,
    }))
}

fn hit_xy_inner<'v>(
    env: &mut Env<'_, 'v>,
    view: &'v dyn TextView,
    kept: &mut Kept<'_, '_>,
    start: usize,
    click_x: f32,
    click_y: f32,
) -> Result<Option<PlacedPos>, String> {
    let zv = view.bounds().end;
    let body = env.ctx.body_height;
    let mut y = -px::of(env.ctx.vscroll_px);
    let mut vpos = 0usize;
    let mut picked: Option<(LineHandle, VisRow)> = None;
    let (mut handle, mut first_idx) = first_line_rows(env, view, kept, start)?;
    loop {
        let next_line = handle.next_line_start(view, zv);
        let mut i = first_idx;
        first_idx = 0;
        let mut line_pick: Option<VisRow> = None;
        let mut done = false;
        while let Some(row) = handle.row(i, kept) {
            let ends_text = !row.continued && next_line.is_none();
            if ends_text && y >= body { done = true; break; }
            let row = if y < 0.0 { handle.probe(&row.restart, 0, Some(Clip { y, body }), kept).0 } else { row };
            if (picked.is_none() && line_pick.is_none()) || y <= click_y {
                line_pick = Some(VisRow { row: row.clone(), y, vpos });
            }
            y += row.height;
            vpos += 1;
            if y > click_y || ends_text || y >= body { done = true; break; }
            if !row.continued { break; }
            i += 1;
        }
        if let Some(vis) = line_pick { picked = Some((handle, vis)); }
        if done { break; }
        let Some(next) = next_line else { break };
        handle = env.read_line(view, kept, next, zv, false, None)?;
    }
    let Some((handle, vis)) = picked else { return Ok(None) };
    let shift = handle.context().shift;
    let hit = handle.start + handle.goal(&vis.row, Goal::Window(click_x + shift), kept);
    Ok(Some(place_on_row(&handle, &vis, hit, body, kept)))
}

fn place_on_row(
    handle: &LineHandle,
    vis: &VisRow,
    target: usize,
    body: f32,
    kept: &mut Kept<'_, '_>,
) -> PlacedPos {
    let row_start = handle.start + vis.row.restart.at;
    let cut_past = handle.cut_short && target > handle.end;
    let probe_local = if cut_past { handle.end - handle.start } else { target - handle.start };
    let clip = (vis.y < 0.0).then_some(Clip { y: vis.y, body });
    let (probed_row, pointed) = handle.probe(&vis.row.restart, probe_local, clip, kept);
    let shift = f64::from(handle.context().shift);
    let (mut rect, left_hidden, right_hidden) = match pointed {
        Some(p) => {
            let (dy, h) = probed_row.settled.map_or((0.0, p.rect.2), |ascent| settled_cursor(p.rect, ascent, probed_row.height));
            let left = place_truncated_left(p.place, shift);
            let right = cut_past || place_truncated_right(p.place, shift);
            let rx = if left { (f64::from(p.place.line_x) - shift) as f32 } else { p.rect.0 };
            ([rx, vis.y + dy, p.rect.1, h], left, right)
        }
        None => ([0.0, vis.y, 0.0, probed_row.height], false, cut_past),
    };
    if cut_past { rect[0] = rect[0].max(0.0); }
    let col = if cut_past {
        0
    } else {
        let line = handle.line(kept);
        line.text.get(vis.row.restart.at..probe_local).map_or(0, |s| s.chars().count())
    };
    PlacedPos {
        byte: target, row_start, row_y: vis.y, row_height: probed_row.height,
        vpos: vis.vpos, col, rect, body_height: body, left_hidden, right_hidden,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use romacs_layout_input::{
        Face, FaceHandle, FaceRun, FontAlternativeState, FontSelectionState, FontsetState,
        Hscroll, NoFont, OneColumn, SliceView, TextSlice,
    };
    use std::cell::Cell;
    use std::ops::Range;
    use std::sync::Arc;

    fn default_face() -> Face {
        Face {
            foreground: [255, 255, 255], background: [0, 0, 0],
            family: "monospace".into(), pixel_size: 16.0,
            weight: 400, italic: false, width: 5, decor: Default::default(),
        }
    }

    struct CtxHold {
        faces: Vec<Face>,
        alts: FontAlternativeState,
        fontsets: Arc<FontsetState>,
        no_font: NoFont,
        line_numbers: Option<LineNumbers>,
    }

    impl CtxHold {
        fn new() -> Self {
            Self {
                faces: vec![default_face()],
                alts: FontAlternativeState::default(),
                fontsets: Arc::new(FontsetState::default()),
                no_font: NoFont::default(),
                line_numbers: None,
            }
        }
        fn ctx(&self, width: u32, body_height: f32, wrap: LineWrap, hscroll: Hscroll) -> WindowCtx<'_> {
            WindowCtx {
                window_id: 1, width, body_height, vscroll_px: 0, hscroll, wrap,
                tab_width: 8, left_fringe: 8, right_fringe: 8, line_glyphs: [None, None],
                line_numbers: self.line_numbers.as_ref(), faces: &self.faces, point_byte: None,
                font_selection: FontSelectionState::default(), font_alternatives: &self.alts,
                fontsets: &self.fontsets, no_font: &self.no_font,
            }
        }
    }

    fn plain_slice(s: &str) -> TextSlice {
        TextSlice { utf8: s.into(), face_runs: vec![], raw: vec![], extends: vec![] }
    }

    /// Counting wrapper over `SliceView` to verify bounded reads on huge lines.
    struct CountingSlice<'a> {
        inner: SliceView<'a>,
        bytes_read: Cell<usize>,
    }

    impl<'a> CountingSlice<'a> {
        fn new(text: &'a TextSlice) -> Self {
            Self { inner: SliceView::new(text), bytes_read: Cell::new(0) }
        }
    }

    impl TextView for CountingSlice<'_> {
        fn bounds(&self) -> Range<usize> { self.inner.bounds() }
        fn slices<'a>(&'a self, range: Range<usize>, out: &mut Vec<Slice<'a>>) {
            self.bytes_read.set(self.bytes_read.get() + range.end.saturating_sub(range.start));
            self.inner.slices(range, out);
        }
        fn newline_after(&self, at: usize, limit: usize) -> Option<usize> { self.inner.newline_after(at, limit) }
        fn newline_before(&self, at: usize, limit: usize) -> Option<usize> { self.inner.newline_before(at, limit) }
        fn face_runs(&self, range: Range<usize>, out: &mut Vec<FaceRun>) { self.inner.face_runs(range, out); }
        fn floor_char_boundary(&self, at: usize) -> usize { self.inner.floor_char_boundary(at) }
    }

    #[test]
    fn slices_to_text_borrows_single_utf8_and_decodes_raw_and_verbatim() {
        let mut raw = vec![99];
        let borrowed = slices_to_text(&[Slice::Utf8("hello")], &mut raw);
        assert!(matches!(borrowed, Cow::Borrowed("hello")));
        assert!(raw.is_empty());

        let decoded = slices_to_text(&[Slice::Utf8("a"), Slice::Raw(&[b'b', 0x80, 0xFF]), Slice::Utf8("z")], &mut raw);
        assert_eq!(decoded.as_ref(), "ab\u{80}\u{ff}z");
        assert_eq!(raw, vec![2, 4]);

        // Verbatim: raw byte 0x80 (C0 80), lone surrogate 0xD800 (ED A0 80), #x110000 (F4 90 80 80)
        let verb = [0xC0, 0x80, 0xED, 0xA0, 0x80, 0xF4, 0x90, 0x80, 0x80];
        let vtext = slices_to_text(&[Slice::Verbatim(&verb)], &mut raw);
        assert_eq!(vtext.len(), verb.len());
        assert_eq!(raw, vec![0, 2, 5]);
    }

    #[test]
    fn rows_wrapped_and_word_wrapped_up_and_down() {
        let mut engine = LayoutEngine::cells(10, 10);
        let hold = CtxHold::new();
        // 5 columns wide (width=50, fringes=8 so no continuation glyph column).
        let text = plain_slice("abcdefghij\nhello world again\nend");
        let view = SliceView::new(&text);

        // Window wrap: "abcde" (0), "fghij" (5), "hello" (11), " worl" (16), ...
        let ctx = hold.ctx(50, 100.0, LineWrap::Window, Hscroll::default());
        let r = rows(&mut engine, &view, &ctx, &OneColumn, 0, 1, None, false).unwrap();
        assert_eq!((r.pos, r.moved, r.height), (5, 1, 10.0));
        let r = rows(&mut engine, &view, &ctx, &OneColumn, 0, 2, None, false).unwrap();
        assert_eq!((r.pos, r.moved), (11, 2));
        let r = rows(&mut engine, &view, &ctx, &OneColumn, 16, -2, None, false).unwrap();
        assert_eq!((r.pos, r.moved), (5, -2));
        let r = rows(&mut engine, &view, &ctx, &OneColumn, 16, -99, None, false).unwrap();
        assert_eq!((r.pos, r.moved), (0, -3));

        // Word wrap on "hello world again": "hello " (11), "world " (17), "again" (23)
        let wctx = hold.ctx(70, 100.0, LineWrap::Word, Hscroll::default());
        let span = rows_between(&mut engine, &view, &wctx, &OneColumn, 11, 28, None).unwrap();
        let starts: Vec<usize> = span.rows.iter().map(|r| r.start).collect();
        assert_eq!(starts, vec![11, 17, 23]);
    }

    #[test]
    fn truncated_hscroll_x_of_visible_and_position_at_xy() {
        let mut engine = LayoutEngine::cells(10, 10);
        let hold = CtxHold::new();
        let text = plain_slice("0123456789abcdefghij\nsecond\n");
        let view = SliceView::new(&text);
        let ctx = hold.ctx(60, 100.0, LineWrap::Truncate, Hscroll::uniform(30));

        // Point at index 5 ('5'): line_x=50, shift=30 -> x=20, truncated_left & truncated_right.
        let place = x_of(&mut engine, &view, &ctx, &OneColumn, 5).unwrap();
        assert_eq!((place.x, place.line_x, place.truncated_left, place.truncated_right), (20.0, 50.0, true, true));

        // Point at index 1 ('1'): scrolled off left (line_x=10 < shift=30).
        let p_left = visible(&mut engine, &view, &ctx, &OneColumn, 0, Some(1)).unwrap().unwrap();
        assert!(p_left.left_hidden);
        assert_eq!(p_left.rect[0], -20.0);

        // Point at index 15 ('f'): past right edge (line_x=150 > last_x+shift=90).
        let p_right = visible(&mut engine, &view, &ctx, &OneColumn, 0, Some(15)).unwrap().unwrap();
        assert!(p_right.right_hidden);

        // Click at (25, 15) hits row 1 ("second"), col 2 + hscroll 3 = 'n' (21 + 5 = 26).
        let hit = position_at_xy(&mut engine, &view, &ctx, &OneColumn, 0, 25.0, 15.0).unwrap().unwrap();
        assert_eq!((hit.vpos, hit.byte), (1, 26));

        // `position_at` with Goal::Text(45.0) on row 0 hits index 4.
        let h = position_at(&mut engine, &view, &ctx, &OneColumn, 0, Goal::Text(45.0)).unwrap();
        assert_eq!(h.byte, 4);
    }

    #[test]
    fn line_numbers_shift_gutter_and_x() {
        let mut engine = LayoutEngine::cells(10, 10);
        let mut hold = CtxHold::new();
        hold.line_numbers = Some(LineNumbers {
            columns: 3, face: FaceHandle(0), current: FaceHandle(0),
            labels: vec![(0, " 1 ".into(), true), (4, " 2 ".into(), false)],
        });
        let text = plain_slice("abc\ndef");
        let view = SliceView::new(&text);
        let ctx = hold.ctx(100, 100.0, LineWrap::Window, Hscroll::default());
        let p = x_of(&mut engine, &view, &ctx, &OneColumn, 1).unwrap();
        assert_eq!((p.gutter, p.x), (30.0, 40.0));
        let hit = position_at(&mut engine, &view, &ctx, &OneColumn, 0, Goal::Window(45.0)).unwrap();
        assert_eq!(hit.byte, 1);
    }

    #[test]
    fn long_truncated_line_reads_bounded_prefix_only() {
        let mut engine = LayoutEngine::cells(10, 10);
        let hold = CtxHold::new();
        let ctx = hold.ctx(80, 100.0, LineWrap::Truncate, Hscroll::default());
        let counts = [10_000, 1_000_000].map(|len| {
            let s = format!("before\n{}\nafter\n", "x".repeat(len));
            let slice = plain_slice(&s);
            let view = CountingSlice::new(&slice);
            let span = rows_between(&mut engine, &view, &ctx, &OneColumn, 0, s.len(), None).unwrap();
            assert_eq!(span.rows.len(), 4);
            let hit = position_at_xy(&mut engine, &view, &ctx, &OneColumn, 0, 5.0, 25.0).unwrap().unwrap();
            assert_eq!(hit.byte, 7 + len + 1);
            let vis = visible(&mut engine, &view, &ctx, &OneColumn, 0, Some(7 + len / 2)).unwrap().unwrap();
            assert!(vis.right_hidden);
            assert_eq!(vis.vpos, 1);
            view.bytes_read.get()
        });
        assert_eq!(counts[0], counts[1], "work must follow view width, not line length: {counts:?}");
        assert!(counts[0] < 2048, "expected bounded read, read {} bytes", counts[0]);
    }
}
