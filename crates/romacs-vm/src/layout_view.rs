//! VM adapters (`BufferView`) and `WindowCtx` construction for pure layout
//! queries (`LayoutHost::query`). Plain buffers borrow `&TextBody` and
//! `FaceTable::faces_borrow()` directly; buffers with display specs, face
//! properties, overlays, line numbers, or mini-window splicing use `ShownText`.
use crate::coordinates::ByteOffset;
use crate::data::Object;
use crate::display::ShownText;
use crate::known::Known;
use crate::properties::Key;
use crate::text::{Text, TextBody};
use crate::{Result, Value, Vm};
use romacs_layout_input::{
    Face, FaceRun, FontAlternativeState, FontSelectionState, FontsetState, Hscroll, LineNumbers,
    LineWrap, NoFont, Query, Reply, Slice, SliceView, TextView, WindowCtx, WindowSnapshot,
};
use std::ops::Range;
use std::sync::Arc;

const RAW_BYTE_TABLE: [u8; 256] = {
    let (mut table, mut i) = ([0u8; 256], 0);
    while i < 256 { table[i] = i as u8; i += 1; }
    table
};

/// Zero-copy `TextView` directly over a plain buffer's `TextBody`.
pub(crate) struct BufferView<'a> { body: &'a TextBody, bounds: Range<usize> }

impl<'a> BufferView<'a> {
    pub(crate) fn new(text: &'a Text) -> Self {
        let r = text.accessible();
        Self { body: text.body(), bounds: r.start.0..r.end.0 }
    }

    fn push_utf8<'b>(&'b self, range: Range<usize>, out: &mut Vec<Slice<'b>>) {
        if range.start >= range.end { return; }
        for s in self.body.str_chunks_in(range) { out.push(Slice::Utf8(s)); }
    }
}

impl TextView for BufferView<'_> {
    fn bounds(&self) -> Range<usize> { self.bounds.clone() }

    fn slices<'a>(&'a self, range: Range<usize>, out: &mut Vec<Slice<'a>>) {
        let end = range.end.min(self.bounds.end);
        let start = range.start.max(self.bounds.start).min(end);
        if start == end { return; }
        if !self.body.has_raw() { self.push_utf8(start..end, out); return; }
        let mut cursor = start;
        for &raw_pos in self.body.raw_in(start..end) {
            let at = raw_pos as usize;
            if at >= end { break; }
            self.push_utf8(cursor..at, out);
            if let Some(lead) = self.body.byte_at(at) {
                let len = crate::text::placeholder_len(lead);
                if crate::text::raw_byte_lead(lead) && let Some(b2) = self.body.byte_at(at + 1) {
                    let b = usize::from(((lead & 0x03) << 6) | (b2 & 0x3F));
                    out.push(Slice::Raw(&RAW_BYTE_TABLE[b..=b]));
                } else {
                    let internal = self.body.bytes();
                    if at + len <= internal.len() { out.push(Slice::Verbatim(&internal[at..at + len])); }
                }
                cursor = (at + len).min(end);
            }
        }
        self.push_utf8(cursor..end, out);
    }

    fn newline_after(&self, at: usize, limit: usize) -> Option<usize> {
        let end = limit.min(self.bounds.end);
        if at >= end { return None; }
        let local_end = at.saturating_add(4096).min(end);
        if let Some(nl) = self.body.newline_after(at, local_end) { return Some(nl); }
        if local_end >= end { return None; }
        let line = self.body.line_of_byte(ByteOffset(local_end)).ok()?;
        let next = self.body.byte_of_line(line + 1).ok()?.0;
        (next > local_end && next <= end && self.body.byte_at(next - 1) == Some(b'\n')).then_some(next - 1)
    }

    fn newline_before(&self, at: usize, limit: usize) -> Option<usize> {
        let (end, lo) = (at.min(self.bounds.end), limit.max(self.bounds.start));
        if lo >= end { return None; }
        let local_lo = end.saturating_sub(4096).max(lo);
        if let Some(nl) = self.body.newline_before(end, local_lo) { return Some(nl); }
        if local_lo <= lo { return None; }
        let line = self.body.line_of_byte(ByteOffset(local_lo)).ok()?;
        let start = self.body.byte_of_line(line).ok()?.0;
        (start > lo && start <= local_lo && self.body.byte_at(start - 1) == Some(b'\n')).then_some(start - 1)
    }

    fn face_runs(&self, _range: Range<usize>, _out: &mut Vec<FaceRun>) {}

    fn floor_char_boundary(&self, at: usize) -> usize {
        if at >= self.bounds.end { return self.bounds.end; }
        if at <= self.bounds.start { return self.bounds.start; }
        self.body.char_start_before(at + 1).max(self.bounds.start)
    }
}

/// Optional per-query overrides for `WindowCtx`.
#[derive(Clone, Copy, Default)]
pub(crate) struct QueryOpts {
    pub(crate) width: Option<u32>,
    pub(crate) body_height: Option<f32>,
    pub(crate) vscroll_px: Option<u32>,
    pub(crate) point_byte: Option<usize>,
}

struct WindowParams {
    window_id: u64, width: u32, body_height: f32, vscroll_px: u32,
    hscroll: Hscroll, wrap: LineWrap, tab_width: u32,
    left_fringe: u32, right_fringe: u32, line_glyphs: [Option<char>; 2],
    font_selection: FontSelectionState, fontsets: Arc<FontsetState>, no_font: NoFont,
    point_byte: Option<usize>,
}

#[expect(clippy::cast_precision_loss, reason = "window pixel dimensions fit in f32")]
pub(crate) fn px_f32(v: u32) -> f32 { v as f32 }

impl WindowParams {
    fn ctx<'a>(&'a self, faces: &'a [Face], line_numbers: Option<&'a LineNumbers>, alts: &'a FontAlternativeState) -> WindowCtx<'a> {
        WindowCtx {
            window_id: self.window_id, width: self.width, body_height: self.body_height,
            vscroll_px: self.vscroll_px, hscroll: self.hscroll, wrap: self.wrap,
            tab_width: self.tab_width, left_fringe: self.left_fringe, right_fringe: self.right_fringe,
            line_glyphs: self.line_glyphs, line_numbers, faces, point_byte: self.point_byte,
            font_selection: self.font_selection, font_alternatives: alts, fontsets: &self.fontsets, no_font: &self.no_font,
        }
    }
}

impl Vm {
    /// O(1) check whether WINDOW showing BUFFER can use zero-copy `BufferView`.
    pub(crate) fn is_plain_for_query(&mut self, window: Value, buffer: Value) -> Result<bool> {
        let w = self.window(window)?;
        if w.mini || w.display_table != Value::NIL { return Ok(false); }
        let Ok(b) = self.shown_text(buffer) else { return Ok(false) };
        let (is_ascii, has_raw, props_empty) = (b.is_ascii(), b.has_raw(), b.properties.is_empty());
        if !props_empty {
            let syms = [Known::Display, Known::Invisible, Known::Category, Known::Face].map(|k| self.known_symbol(k));
            let b = self.shown_text(buffer)?;
            if syms.into_iter().filter_map(Key::of).any(|k| b.properties.has_key(k)) { return Ok(false); }
        }
        if self.overlay_store(buffer).is_some_and(|s| s.intervals.storage_bytes(true) != 0) { return Ok(false); }
        if self.terminal_bindings.iter().any(|tb| tb.contains_buffer(buffer)) { return Ok(false); }
        let (aliases, defaults) = self.textget_variables();
        if aliases != Value::NIL || defaults != Value::NIL { return Ok(false); }
        for k in [Known::DisplayLineNumbers, Known::SelectiveDisplay, Known::BufferDisplayTable, Known::StandardDisplayTable] {
            if !matches!(self.buffer_known(buffer, k)?, Value::NIL | Value::UNBOUND) { return Ok(false); }
        }
        if !matches!(self.buffer_known(buffer, Known::MarkActive)?, Value::NIL | Value::UNBOUND)
            && !self.region_matches_default_layout(window)?
        { return Ok(false); }
        if self.buffer_known(buffer, Known::CtlArrow)? == Value::NIL { return Ok(false); }
        if !is_ascii {
            if has_raw || !matches!(self.buffer_variable(buffer, "nobreak-char-display")?, Value::NIL | Value::UNBOUND) { return Ok(false); }
            let gcd = self.buffer_known(buffer, Known::GlyphlessCharDisplay)?;
            if let Some(Object::CharTable(t)) = self.object_if(gcd) && !t.all_nil() { return Ok(false); }
        }
        Ok(true)
    }

    fn region_matches_default_layout(&mut self, window: Value) -> Result<bool> {
        let table = self.window_faces(window)?;
        let Some(region) = self.named(self.face_table(&table), "region") else { return Ok(true) };
        let faces = self.face_table(&table).faces_borrow();
        let (a, b) = (&faces[0], &faces[region.0 as usize]);
        Ok(a.family == b.family && a.pixel_size.to_bits() == b.pixel_size.to_bits()
            && a.weight == b.weight && a.italic == b.italic && a.width == b.width && a.decor.boxed == b.decor.boxed)
    }

    fn window_params(&mut self, window: Value, buffer: Value, opts: QueryOpts, read_glyphs: bool) -> Result<WindowParams> {
        let (width, height) = self.window_body_size(window)?;
        let w = self.window(window)?;
        let (window_id, vscroll) = (w.id, w.vscroll_px);
        let [left_fringe, right_fringe] = self.window_fringe_widths(window)?;
        let line_glyphs = if read_glyphs && (left_fringe == 0 || right_fringe == 0) { self.line_glyphs(buffer)? } else { [None; 2] };
        let (tab_width, wrap) = (self.buffer_tab_width(buffer)?, self.window_line_wrap(window, buffer)?);
        let hscroll = self.window_hscroll_px(window, buffer)?;
        if self.font_alternatives_moved() { self.font_alternative_state()?; }
        Ok(WindowParams {
            window_id, width: opts.width.unwrap_or(width), body_height: opts.body_height.unwrap_or(px_f32(height)),
            vscroll_px: opts.vscroll_px.unwrap_or(vscroll), hscroll, wrap, tab_width, left_fringe, right_fringe,
            line_glyphs, font_selection: self.display_state.font_selection_order, fontsets: self.fontset_state(),
            no_font: self.no_font_display(), point_byte: opts.point_byte,
        })
    }

    /// Run QUERY over a plain buffer's `TextBody` with zero text/face copies.
    pub(crate) fn query_plain(&mut self, window: Value, buffer: Value, opts: QueryOpts, q: Query) -> Result<Option<Reply>> {
        if !self.has_layout_host() { return Ok(None); }
        let (columns, table) = (self.buffer_width_rule(buffer)?, self.window_faces(window)?);
        let params = self.window_params(window, buffer, opts, false)?;
        let Ok(body) = self.shown_text(buffer) else { return Ok(None) };
        let faces = self.face_table(&table).faces_borrow();
        let view = BufferView::new(body);
        let ctx = params.ctx(&faces, None, &self.display_state.font_alternatives);
        self.ui_layout(|host| host.query(&view, &ctx, &columns, q)).transpose()
    }

    /// Run QUERY over a materialized `ShownText`.
    pub(crate) fn query_shown(&mut self, window: Value, buffer: Value, shown: &ShownText, opts: QueryOpts, q: Query) -> Result<Option<Reply>> {
        if !self.has_layout_host() { return Ok(None); }
        let columns = self.buffer_width_rule(buffer)?;
        let params = self.window_params(window, buffer, opts, true)?;
        let faces = shown.published_faces(self);
        let view = shown.view();
        let ctx = params.ctx(&faces, shown.line_numbers(), &self.display_state.font_alternatives);
        self.ui_layout(|host| host.query(&view, &ctx, &columns, q)).transpose()
    }

    /// Run QUERY directly over an already-published `WindowSnapshot`.
    pub(crate) fn query_snapshot(&mut self, snapshot: &WindowSnapshot, buffer: Value, q: Query) -> Result<Option<Reply>> {
        if !self.has_layout_host() { return Ok(None); }
        let columns = self.buffer_width_rule(buffer)?;
        if self.font_alternatives_moved() { self.font_alternative_state()?; }
        let (fontsets, no_font) = (self.fontset_state(), self.no_font_display());
        let view = SliceView::with_elements(&snapshot.text, &snapshot.stretches, &snapshot.images, &snapshot.wrap_flips);
        let ctx = WindowCtx {
            window_id: snapshot.id, width: snapshot.width, body_height: px_f32(snapshot.height),
            vscroll_px: snapshot.vscroll_px, hscroll: snapshot.hscroll, wrap: snapshot.wrap,
            tab_width: snapshot.tab_width, left_fringe: snapshot.chrome.left_fringe,
            right_fringe: snapshot.chrome.right_fringe, line_glyphs: snapshot.chrome.line_glyphs,
            line_numbers: snapshot.line_numbers.as_ref(), faces: &snapshot.faces,
            point_byte: Some(snapshot.point_byte), font_selection: self.display_state.font_selection_order,
            font_alternatives: &self.display_state.font_alternatives, fontsets: &fontsets, no_font: &no_font,
        };
        self.ui_layout(|host| host.query(&view, &ctx, &columns, q)).transpose()
    }
}
