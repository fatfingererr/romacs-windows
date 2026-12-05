//! VM adapters (`BufferView`) and `WindowCtx` construction for pure layout
//! queries (`LayoutHost::query`). Plain buffers borrow `&TextBody` and
//! `FaceTable::faces_borrow()` directly; buffers with display specs, face
//! properties, overlays, line numbers, or mini-window splicing use `ShownText`.
use crate::data::Object;
use crate::display::ShownText;
use crate::known::Known;
use crate::properties::Key;
use crate::text::{Text, TextBody};
use crate::{Result, Value, Vm};
use romacs_layout_input::{Face, FaceRun, Query, Reply, Slice, SliceView, TextView, WindowCtx, WindowSnapshot};
use std::cell::RefCell;
use std::ops::Range;

fn to_layout_slice(slice: romacs_store::Slice<'_>) -> Slice<'_> {
    match slice {
        romacs_store::Slice::Utf8(s) => Slice::Utf8(s),
        romacs_store::Slice::Raw(b) => Slice::Raw(b),
        romacs_store::Slice::Verbatim(b) => Slice::Verbatim(b),
    }
}

/// Zero-copy `TextView` over a plain buffer's `TextBody`, reusing one store
/// cursor so row walks scan in O(chunk) without per-line tree seeks.
pub(crate) struct BufferView<'a> {
    body: &'a TextBody,
    bounds: Range<usize>,
    // CELL(Plain)
    cursor: RefCell<romacs_store::Cursor<'a>>,
}

impl<'a> BufferView<'a> {
    pub(crate) fn new(text: &'a Text) -> Self {
        let (r, body) = (text.accessible(), text.body());
        Self {
            body,
            bounds: r.start.0..r.end.0,
            cursor: RefCell::new(body.store_text().cursor()),
        }
    }
}

impl TextView for BufferView<'_> {
    fn bounds(&self) -> Range<usize> { self.bounds.clone() }

    fn slices<'a>(&'a self, range: Range<usize>, out: &mut Vec<Slice<'a>>) {
        let end = range.end.min(self.bounds.end);
        let start = range.start.max(self.bounds.start).min(end);
        if start < end {
            out.extend(self.cursor.borrow_mut().chunks_in(start..end).map(|(s, _)| to_layout_slice(s)));
        }
    }

    fn newline_after(&self, at: usize, limit: usize) -> Option<usize> {
        let (at, limit) = (at.max(self.bounds.start), limit.min(self.bounds.end));
        (at < limit).then(|| self.cursor.borrow_mut().newline_after(at, limit)).flatten()
    }

    fn newline_before(&self, at: usize, limit: usize) -> Option<usize> {
        let (at, limit) = (at.min(self.bounds.end), limit.max(self.bounds.start));
        (at > limit).then(|| self.cursor.borrow_mut().newline_before(at, limit)).flatten()
    }

    fn face_runs(&self, _range: Range<usize>, _out: &mut Vec<FaceRun>) {}

    fn floor_char_boundary(&self, at: usize) -> usize {
        if at >= self.bounds.end { return self.bounds.end; }
        if at <= self.bounds.start { return self.bounds.start; }
        if self.body.is_ascii() || !self.body.store_text().is_multibyte() { return at; }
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

#[expect(clippy::cast_precision_loss, reason = "window pixel dimensions fit in f32")]
pub(crate) fn px_f32(v: u32) -> f32 { v as f32 }

impl Vm {
    /// O(1) check whether WINDOW showing BUFFER can use zero-copy `BufferView`.
    pub(crate) fn is_plain_for_query(&mut self, window: Value, buffer: Value) -> Result<bool> {
        let w = self.window(window)?;
        if w.mini || w.display_table != Value::NIL { return Ok(false); }
        let Ok(b) = self.shown_text(buffer) else { return Ok(false) };
        let (is_ascii, has_raw, props_empty) = (b.is_ascii(), b.has_raw(), b.store().props_is_empty());
        if !props_empty {
            let syms = [Known::Display, Known::Invisible, Known::Category, Known::Face].map(|k| self.known_symbol(k));
            let b = self.shown_text(buffer)?;
            if syms.into_iter().filter_map(Key::of).any(|k| b.store().has_prop_key(crate::store_val::store_key(k))) { return Ok(false); }
        }
        if self.overlay_store(buffer).is_some_and(|s| !s.overlay_values.is_empty()) { return Ok(false); }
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

    fn query_window(&mut self, window: Value, buffer: Value, shown: Option<&ShownText>, opts: QueryOpts, q: Query) -> Result<Option<Reply>> {
        if !self.has_layout_host() { return Ok(None); }
        let (columns, (width, height)) = (self.buffer_width_rule(buffer)?, self.window_body_size(window)?);
        let (window_id, vscroll) = { let w = self.window(window)?; (w.id, w.vscroll_px) };
        let [left_fringe, right_fringe] = self.window_fringe_widths(window)?;
        let line_glyphs = if shown.is_some() && (left_fringe == 0 || right_fringe == 0) { self.line_glyphs(buffer)? } else { [None; 2] };
        let (tab_width, wrap, hscroll) = (self.buffer_tab_width(buffer)?, self.window_line_wrap(window, buffer)?, self.window_hscroll_px(window, buffer)?);
        if self.font_alternatives_moved() { self.font_alternative_state()?; }
        let (fontsets, no_font) = (self.fontset_state(), self.no_font_display());
        let table = if shown.is_none() { Some(self.window_faces(window)?) } else { None };
        let borrowed_faces = table.as_ref().map(|t| self.face_table(t).faces_borrow());
        let owned_faces = shown.map(|s| s.published_faces(self));
        let faces: &[Face] = match (&owned_faces, &borrowed_faces) {
            (Some(f), _) => f,
            (None, Some(f)) => f,
            _ => unreachable!(),
        };
        let ctx = WindowCtx {
            window_id, width: opts.width.unwrap_or(width), body_height: opts.body_height.unwrap_or(px_f32(height)),
            vscroll_px: opts.vscroll_px.unwrap_or(vscroll), hscroll, wrap, tab_width, left_fringe, right_fringe,
            line_glyphs, line_numbers: shown.and_then(ShownText::line_numbers), faces, point_byte: opts.point_byte,
            font_selection: self.display_state.font_selection_order,
            font_alternatives: &self.display_state.font_alternatives, fontsets: &fontsets, no_font: &no_font,
        };
        match shown {
            Some(s) => {
                // A query over copied text, and its bytes: copies per query.
                crate::host_calls::count("layout.shown-query");
                crate::host_calls::add("layout.shown-bytes", s.text.utf8.len() as u64);
                self.ui_layout(|host| host.query(&s.view(), &ctx, &columns, q)).transpose()
            }
            None => {
                let Ok(body) = self.shown_text(buffer) else { return Ok(None) };
                let view = BufferView::new(body);
                self.ui_layout(|host| host.query(&view, &ctx, &columns, q)).transpose()
            }
        }
    }

    /// Run QUERY over a plain buffer's `TextBody` with zero text/face copies.
    pub(crate) fn query_plain(&mut self, window: Value, buffer: Value, opts: QueryOpts, q: Query) -> Result<Option<Reply>> {
        self.query_window(window, buffer, None, opts, q)
    }

    /// Run QUERY over a materialized `ShownText`.
    pub(crate) fn query_shown(&mut self, window: Value, buffer: Value, shown: &ShownText, opts: QueryOpts, q: Query) -> Result<Option<Reply>> {
        self.query_window(window, buffer, Some(shown), opts, q)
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn buffer_view_finds_newlines_across_4096_byte_multibyte_boundary() {
        // 1 ASCII byte at each end around 2500 2-byte 'é' chars -> both +4096 and -4096 land mid-char.
        let line = format!("a{}b", "é".repeat(2500));
        let full = format!("first\n{line}\nthird");
        let text = Text::new(full.as_bytes()).unwrap();
        let view = BufferView::new(&text);
        let line_start = 6;
        let line_nl = line_start + line.len();
        assert!(!full.is_char_boundary(line_start + 4096));
        assert!(!full.is_char_boundary(line_nl - 4096));
        assert_eq!(view.newline_after(line_start, full.len()), Some(line_nl));
        assert_eq!(view.newline_before(line_nl, 0), Some(5));
    }

    #[test]
    fn buffer_view_streams_multi_chunk_lines_backward_narrow_and_raw() {
        use crate::coordinates::ByteOffset;
        let mut text = Text::empty();
        for p in ["line0\n", "line1\n", "sp", "lit-", "line2\n", "m3a\nm3b\n"] { assert!(text.append_utf8(p)); }
        for _ in 0..100 { assert!(text.append_utf8("0123456789abcdef0123456789abcdef0123456789abcdef")); }
        assert!(text.append_utf8("\ntail\n"));
        let full = text.store_text().contiguous(0..text.len_bytes()).unwrap().unwrap().into_owned();
        let view = BufferView::new(&text);
        let read_str = |v: &BufferView<'_>, r: Range<usize>| -> String {
            let mut out = Vec::new();
            v.slices(r, &mut out);
            out.into_iter().map(|s| match s { Slice::Utf8(x) => x, _ => panic!("utf8") }).collect()
        };
        let (mut pos, mut lines) = (0, Vec::new());
        while let Some(nl) = view.newline_after(pos, full.len()) {
            lines.push(read_str(&view, pos..nl));
            pos = nl + 1;
        }
        assert_eq!(lines, full.lines().collect::<Vec<_>>());
        assert_eq!((read_str(&view, 6..11), read_str(&view, full.len() - 5..full.len() - 1)), ("line1".into(), "tail".into()));
        drop(view);
        text.narrow(ByteOffset(6)..ByteOffset(26)).unwrap();
        let narrow = BufferView::new(&text);
        assert_eq!((narrow.bounds(), narrow.newline_before(11, 0), narrow.newline_after(24, full.len())), (6..26, None, None));
        assert_eq!(read_str(&narrow, 0..full.len()), &full[6..26]);
        let raw_text = Text::from_piece(romacs_store::Piece::from_raw(vec![0x80, b'\n', 0xFF, b'x'], true));
        let raw_view = BufferView::new(&raw_text);
        assert_eq!((raw_view.newline_after(0, raw_text.len_bytes()), raw_view.newline_before(raw_text.len_bytes(), 0)), (Some(2), Some(2)));
        let mut raw_out = Vec::new();
        raw_view.slices(3..raw_text.len_bytes(), &mut raw_out);
        assert_eq!(raw_out, vec![Slice::Raw(&[0xFF, b'x'])]);
    }
}
