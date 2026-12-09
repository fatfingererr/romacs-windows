//! Background collection and overlay-background draw phases of
//! `render_frame_glyphs` (z-order steps 1 and 5).

// `bg` is an `Option<Color>` consumed by an `is_some()` guard above; by the
// `unwrap_or` it is provably `Some`, but the fallback is retained alongside the
// Option typing, so the literal-unwrap lint is allowed module-wide.
#![allow(clippy::unnecessary_literal_unwrap)]

use std::collections::HashMap;

use romacs_display_protocol::FrameFaceMap;
use romacs_display_protocol::frame_glyphs::{FrameGlyph, FrameGlyphBuffer, MaterializedFaceData};
use romacs_display_protocol::types::{Color, DisplayWindowId, FaceId, Rect};

use super::super::vertex::{RectVertex, RoundedRectVertex};
use super::WgpuRenderer;
use super::dynamic_buffer::FrameVertexArena;
use super::frame_pass::{BoxSpan, BoxSpanSet, FrameParams, FramePassCtx, collect_frame_box_spans};

/// A floating pill's halo: how far it reaches past the pill's left and
/// right, top, and bottom edges and its corners, and its colour, a soft
/// neutral shadow that parts the pill from busy content passing behind it.
const PILL_HALO: (f32, f32, f32, f32) = (1.5, 0.5, 2.0, 1.5);
const PILL_HALO_COLOR: Color = Color::new(0.0, 0.0, 0.0, 0.22);

/// A floating header's pills (`RoundedFill::opaque`), drawn whole at full
/// alpha over a translucent frame (`alpha-background`), never scaled by
/// it: each one's halo and fill, which the shader fills premultiplied,
/// and its outline, which it strokes in straight alpha, each batch in the
/// pipeline that blends it as it is made.
#[derive(Default)]
pub(super) struct OpaquePills { fills: Vec<RoundedRectVertex>, outlines: Vec<RoundedRectVertex> }

impl OpaquePills {
    /// Draw them in PASS, in its bind group or BINDING: the fills in FILL,
    /// a premultiplied source-over pipeline, the outlines over them in
    /// OUTLINE, a straight-alpha one, uploaded through ARENA.
    pub(super) fn draw(&self, pass: &mut wgpu::RenderPass<'_>, (fill, outline): (&wgpu::RenderPipeline, &wgpu::RenderPipeline), binding: Option<&wgpu::BindGroup>,
                       (device, queue, arena): (&wgpu::Device, &wgpu::Queue, &mut FrameVertexArena<RoundedRectVertex>)) {
        for (pipeline, vertices) in [(fill, &self.fills), (outline, &self.outlines)] {
            let Some(upload) = arena.upload(device, queue, vertices) else { continue };
            pass.set_pipeline(pipeline);
            if let Some(binding) = binding { pass.set_bind_group(0, binding, &[]); }
            pass.set_vertex_buffer(0, upload.buffer_slice());
            pass.draw(0..u32::try_from(vertices.len()).unwrap_or(u32::MAX), 0..1);
        }
    }
}

/// True when `face_id` draws a visible box (sharp or rounded), whose background
/// must stay tight to its border rather than flattening to the row's band.
fn face_is_boxed(faces: &FrameFaceMap, face_id: FaceId) -> bool {
    faces.get(&face_id).is_some_and(|face| {
        !matches!(face.box_type, romacs_display_protocol::face::BoxType::None)
            && (face.box_line_width.is_visible()
                || face.box_vertical_line_width.is_some_and(romacs_display_protocol::BoxLineWidth::is_visible))
    })
}

type BgKey = (i64, [u32; 4]);
type CharBandKey = (i64, u32, [u32; 4]);
type RowBandEntry = (u32, f32, f32, bool);

/// Vertical background bands `(top, bottom)` for non-chrome, non-boxed rows
/// whose glyphs share a background color across different font heights (e.g.
/// CJK fallback + ASCII on a selected row), keeping highlight bands flush.
pub(super) struct RowBgBands {
    chars: HashMap<CharBandKey, (f32, f32)>,
    stretches: HashMap<BgKey, Vec<(f32, f32)>>,
}

impl RowBgBands {
    fn color_key(bg: Color) -> [u32; 4] {
        [bg.r.to_bits(), bg.g.to_bits(), bg.b.to_bits(), bg.a.to_bits()]
    }

    pub(super) fn collect(frame: &FrameGlyphBuffer, faces: &FrameFaceMap) -> Self {
        let mut by_bg: HashMap<BgKey, Vec<RowBandEntry>> = HashMap::new();
        for glyph in &frame.glyphs {
            let FrameGlyph::Char { window_id, y, height, baseline, face_id, row_role, .. } = glyph else { continue };
            if row_role.is_chrome() || face_is_boxed(faces, *face_id) { continue; }
            let bg = frame.resolved_face(*face_id).bg;
            if bg.a <= f32::EPSILON { continue; }
            let (base, bottom) = (baseline.to_bits(), *y + *height);
            let rows = by_bg.entry((window_id.get(), Self::color_key(bg))).or_default();
            if let Some((_, top, bot, mixed)) = rows.iter_mut().find(|r| r.0 == base) {
                if (*y - *top).abs() > 0.25 || (bottom - *bot).abs() > 0.25 { *mixed = true; }
                (*top, *bot) = (top.min(*y), bot.max(bottom));
            } else {
                rows.push((base, *y, bottom, false));
            }
        }
        for glyph in &frame.glyphs {
            let FrameGlyph::Stretch { window_id, y, height, face_id, row_role, .. } = glyph else { continue };
            if row_role.is_chrome() || face_is_boxed(faces, *face_id) { continue; }
            let bg = frame.resolved_face(*face_id).bg;
            if bg.a <= f32::EPSILON { continue; }
            let bottom = *y + *height;
            if let Some(rows) = by_bg.get_mut(&(window_id.get(), Self::color_key(bg)))
                && let Some((_, top, bot, mixed)) = rows.iter_mut().find(|r| r.1 < bottom && *y < r.2)
                && ((*y - *top).abs() > 0.25 || (bottom - *bot).abs() > 0.25)
            {
                *mixed = true;
                (*top, *bot) = (top.min(*y), bot.max(bottom));
            }
        }
        let mut chars = HashMap::new();
        let mut stretches: HashMap<BgKey, Vec<(f32, f32)>> = HashMap::new();
        for ((wid, bg), rows) in by_bg {
            for (base, top, bot, mixed) in rows {
                if mixed {
                    chars.insert((wid, base, bg), (top, bot));
                    stretches.entry((wid, bg)).or_default().push((top, bot));
                }
            }
        }
        Self { chars, stretches }
    }

    pub(super) fn char_span(
        &self,
        window_id: DisplayWindowId,
        face_id: FaceId,
        faces: &FrameFaceMap,
        baseline: f32,
        bg: Color,
        y: f32,
        height: f32,
    ) -> (f32, f32) {
        if self.chars.is_empty() || face_is_boxed(faces, face_id) { return (y, height); }
        self.chars.get(&(window_id.get(), baseline.to_bits(), Self::color_key(bg)))
            .map_or((y, height), |&(top, bot)| (top, bot - top))
    }

    pub(super) fn stretch_span(
        &self,
        window_id: DisplayWindowId,
        face_id: FaceId,
        faces: &FrameFaceMap,
        bg: Color,
        y: f32,
        height: f32,
    ) -> (f32, f32) {
        if self.stretches.is_empty() || face_is_boxed(faces, face_id) { return (y, height); }
        let bottom = y + height;
        self.stretches.get(&(window_id.get(), Self::color_key(bg)))
            .and_then(|bands| bands.iter().find(|&&(top, bot)| top <= y + 0.5 && bottom <= bot + 0.5 && bot - top > height))
            .map_or((y, height), |&(top, bot)| (top, bot - top))
    }
}

impl WgpuRenderer {
    /// Merge adjacent boxed glyphs into spans.
    pub(super) fn collect_box_spans(&self, params: &FrameParams<'_>) -> BoxSpanSet {
        BoxSpanSet {
            spans: collect_frame_box_spans(params.frame_glyphs, params.faces),
        }
    }

    /// Collect the non-overlay background layer: background gradient, window
    /// backgrounds, stretches, char backgrounds, fringe bitmaps, line
    /// highlight, indent guides, and whitespace dots.
    pub(super) fn collect_non_overlay_backgrounds(
        &self,
        params: &FrameParams<'_>,
        spans: &BoxSpanSet,
    ) -> (Vec<RectVertex>, Vec<RectVertex>) {
        let frame_glyphs = params.frame_glyphs;
        let faces = params.faces;
        let box_spans = &spans.spans;
        let row_bands = RowBgBands::collect(frame_glyphs, faces);
        // --- Collect non-overlay backgrounds ---
        let mut non_overlay_rect_vertices: Vec<RectVertex> = Vec::new();
        let mut foreground_rect_vertices: Vec<RectVertex> = Vec::new();

        // Window backgrounds
        for glyph in &frame_glyphs.glyphs {
            if let FrameGlyph::Background { bounds, color } = glyph {
                self.add_rect(
                    &mut non_overlay_rect_vertices,
                    bounds.x,
                    bounds.y,
                    bounds.width,
                    bounds.height,
                    color,
                );
            }
        }
        // Non-overlay stretches (skip those inside a box span)
        for glyph in &frame_glyphs.glyphs {
            if let FrameGlyph::Stretch { window_id, x, y, width, height, bg, face_id, row_role, clip_rect, .. } = glyph && !row_role.is_chrome() {
                let (by, bh) = row_bands.stretch_span(*window_id, *face_id, faces, *bg, *y, *height);
                let paint = super::clip::FacePaint::new(*face_id, Rect::new(*x, by, *width, bh), *clip_rect);
                let face_id = paint.face_id();
                let effective_clip = paint.clip();
                if Self::paint_has_rounded_box_span(
                    *x,
                    *y,
                    *width,
                    *height,
                    face_id,
                    effective_clip.as_ref(),
                    *row_role,
                    box_spans,
                    faces,
                ) {
                    continue;
                }
                let face = faces.get(&face_id);
                self.add_face_paint_background(
                    &mut non_overlay_rect_vertices,
                    face,
                    bg,
                    paint,
                    0.0,
                    0.0,
                );
                // Draw the face's own `:stipple` over the stretch background,
                // 1-bits in the face foreground (GNU `stippled_p`). A run of
                // indentation whitespace carrying a stipple face (indent-bars /
                // highlight-indent-guides) may be emitted as a Stretch, so —
                // like the Char background path below — the stretch honors
                // `face.stipple` (the single source of truth for stipples).
                if let Some(pat) = face.and_then(|f| f.stipple.as_deref()) {
                    let rf = frame_glyphs.resolved_face(face_id);
                    self.add_stipple_paint(
                        &mut foreground_rect_vertices,
                        &rf.fg,
                        pat,
                        paint,
                        0.0,
                        0.0,
                    );
                }
            }
        }
        // Non-overlay char backgrounds (skip boxed chars — they get rounded bg instead)
        let mut bg_face_cache: Option<(FaceId, MaterializedFaceData)> = None;
        for glyph in &frame_glyphs.glyphs {
            if let FrameGlyph::Char { window_id, x, y, baseline, width, height, face_id, row_role, clip_rect, .. } = glyph && !row_role.is_chrome() {
                let rf = match bg_face_cache {
                    Some((id, ref data)) if id == *face_id => *data,
                    _ => { let data = frame_glyphs.resolved_face(*face_id); bg_face_cache = Some((*face_id, data)); data }
                };
                let (by, bh) = row_bands.char_span(*window_id, *face_id, faces, *baseline, rf.bg, *y, *height);
                let paint = super::clip::FacePaint::new(*face_id, Rect::new(*x, by, *width, bh), *clip_rect);
                let face_id = paint.face_id();
                let effective_clip = paint.clip();
                let bg: Option<Color> = Some(rf.bg);
                let face = faces.get(&face_id);
                let has_gradient = face
                    .and_then(|resolved| resolved.background_gradient.as_deref())
                    .is_some();
                let has_solid_bg = face.map(|f| f.background.a > f32::EPSILON).unwrap_or(false);
                if bg.is_some() || has_gradient || has_solid_bg {
                    if Self::paint_has_rounded_box_span(
                        *x,
                        *y,
                        *width,
                        *height,
                        face_id,
                        effective_clip.as_ref(),
                        *row_role,
                        box_spans,
                        faces,
                    ) {
                        continue;
                    }
                    let fallback = bg.unwrap_or(
                        face.map(|resolved| resolved.background)
                            .unwrap_or(Color::TRANSPARENT),
                    );
                    self.add_face_paint_background(
                        &mut non_overlay_rect_vertices,
                        face,
                        &fallback,
                        paint,
                        0.0,
                        0.0,
                    );
                    // Stipple: tile the face's `:stipple` bitmap over the
                    // glyph background, 1-bits in the face foreground (GNU
                    // `stippled_p`). This is how `indent-bars` /
                    // `highlight-indent-guides` draw their vertical bars.
                    if let Some(pat) = face.and_then(|f| f.stipple.as_deref()) {
                        self.add_stipple_paint(
                            &mut foreground_rect_vertices,
                            &rf.fg,
                            pat,
                            paint,
                            0.0,
                            0.0,
                        );
                    }
                }
            }
        }

        // Non-overlay image backgrounds: the image texture covers only its
        // margin-inset content rect, so the face background for the full GNU
        // box extent must be painted here, exactly like the char path above.
        // Without it a masked/transparent image (telega's reply icon) shows
        // the window background through its slot instead of the face
        // background GNU paints behind the glyph.
        for glyph in &frame_glyphs.glyphs {
            if let FrameGlyph::Image {
                face_id,
                row_role,
                clip_rect,
                box_rect,
                ..
            } = glyph
                && !row_role.is_chrome()
            {
                let (x, y, width, height) =
                    (box_rect.x, box_rect.y, box_rect.width, box_rect.height);
                let paint = super::clip::FacePaint::new(
                    *face_id,
                    *box_rect,
                    *clip_rect,
                );
                let face_id = paint.face_id();
                let effective_clip = paint.clip();
                let rf = match bg_face_cache {
                    Some((id, ref data)) if id == face_id => *data,
                    _ => {
                        let data = frame_glyphs.resolved_face(face_id);
                        bg_face_cache = Some((face_id, data));
                        data
                    }
                };
                let bg: Option<Color> = Some(rf.bg);
                let face = faces.get(&face_id);
                let has_gradient = face
                    .and_then(|resolved| resolved.background_gradient.as_deref())
                    .is_some();
                let has_solid_bg = face.map(|f| f.background.a > f32::EPSILON).unwrap_or(false);
                if bg.is_some() || has_gradient || has_solid_bg {
                    if Self::paint_has_rounded_box_span(
                        x,
                        y,
                        width,
                        height,
                        face_id,
                        effective_clip.as_ref(),
                        *row_role,
                        box_spans,
                        faces,
                    ) {
                        continue;
                    }
                    let fallback = bg.unwrap_or(
                        face.map(|resolved| resolved.background)
                            .unwrap_or(Color::TRANSPARENT),
                    );
                    self.add_face_paint_background(
                        &mut non_overlay_rect_vertices,
                        face,
                        &fallback,
                        paint,
                        0.0,
                        0.0,
                    );
                    if let Some(pat) = face.and_then(|f| f.stipple.as_deref()) {
                        self.add_stipple_paint(
                            &mut foreground_rect_vertices,
                            &rf.fg,
                            pat,
                            paint,
                            0.0,
                            0.0,
                        );
                    }
                }
            }
        }

        // --- Fringe bitmaps (own fringe column, drawn with the non-overlay
        // backgrounds so they sit below text — magit section fold arrows). ---
        for glyph in &frame_glyphs.glyphs {
            if let FrameGlyph::FringeBitmap {
                window_id,
                x,
                y,
                width,
                height,
                bitmap_index,
                face_id,
                ..
            } = glyph
            {
                let Some(bitmap) = frame_glyphs.fringe_bitmaps.get(bitmap_index) else {
                    continue;
                };
                let face = frame_glyphs.resolved_face(*face_id);
                let start = foreground_rect_vertices.len();
                self.render_fringe_bitmap(
                    &mut foreground_rect_vertices,
                    *x,
                    *y,
                    *width,
                    *height,
                    &face.fg,
                    bitmap,
                );
                // A bitmap wider than its column spills past it.
                super::root_picture::reach::note_points(
                    window_id.get(),
                    romacs_display_protocol::types::Rect::new(*x, *y, *width, *height),
                    foreground_rect_vertices[start..].iter().map(|v| v.position),
                );
            }
        }

        (non_overlay_rect_vertices, foreground_rect_vertices)
    }

    /// Collect the overlay (mode-line/echo area) background layer.
    pub(super) fn collect_overlay_backgrounds(
        &self,
        params: &FrameParams<'_>,
        spans: &BoxSpanSet,
    ) -> Vec<RectVertex> {
        let frame_glyphs = params.frame_glyphs;
        let faces = params.faces;
        let box_spans = &spans.spans;
        // --- Collect overlay backgrounds ---
        let mut overlay_rect_vertices: Vec<RectVertex> = Vec::new();

        // Overlay stretches (skip those inside a box span)
        for glyph in &frame_glyphs.glyphs {
            if let FrameGlyph::Stretch {
                x,
                y,
                width,
                height,
                bg,
                face_id,
                row_role,
                clip_rect,
                ..
            } = glyph
                && row_role.is_chrome()
            {
                let paint = super::clip::FacePaint::new(
                    *face_id,
                    romacs_display_protocol::Rect::new(*x, *y, *width, *height),
                    *clip_rect,
                );
                let face_id = paint.face_id();
                let effective_clip = paint.clip();
                if Self::paint_has_rounded_box_span(
                    *x,
                    *y,
                    *width,
                    *height,
                    face_id,
                    effective_clip.as_ref(),
                    *row_role,
                    box_spans,
                    faces,
                ) {
                    continue;
                }
                let face = faces.get(&face_id);
                self.add_face_paint_background(
                    &mut overlay_rect_vertices,
                    face,
                    bg,
                    paint,
                    0.0,
                    0.0,
                );
            }
        }
        // Overlay char backgrounds (skip those inside a box span)
        let mut overlay_bg_face_cache: Option<(FaceId, MaterializedFaceData)> = None;
        for glyph in &frame_glyphs.glyphs {
            if let FrameGlyph::Char {
                x,
                y,
                width,
                height,
                face_id,
                row_role,
                clip_rect,
                ..
            } = glyph
                && row_role.is_chrome()
            {
                let paint = super::clip::FacePaint::new(
                    *face_id,
                    romacs_display_protocol::Rect::new(*x, *y, *width, *height),
                    *clip_rect,
                );
                let face_id = paint.face_id();
                let effective_clip = paint.clip();
                // Background was inlined as `Some(face.background)`.
                let rf = match overlay_bg_face_cache {
                    Some((id, ref data)) if id == face_id => *data,
                    _ => {
                        let data = frame_glyphs.resolved_face(face_id);
                        overlay_bg_face_cache = Some((face_id, data));
                        data
                    }
                };
                let bg: Option<Color> = Some(rf.bg);
                let face = faces.get(&face_id);
                let has_gradient = face
                    .and_then(|resolved| resolved.background_gradient.as_deref())
                    .is_some();
                let has_solid_bg = face.map(|f| f.background.a > f32::EPSILON).unwrap_or(false);
                if bg.is_some() || has_gradient || has_solid_bg {
                    if Self::paint_has_rounded_box_span(
                        *x,
                        *y,
                        *width,
                        *height,
                        face_id,
                        effective_clip.as_ref(),
                        *row_role,
                        box_spans,
                        faces,
                    ) {
                        continue;
                    }
                    let fallback = bg.unwrap_or(
                        face.map(|resolved| resolved.background)
                            .unwrap_or(Color::TRANSPARENT),
                    );
                    self.add_face_paint_background(
                        &mut overlay_rect_vertices,
                        face,
                        &fallback,
                        paint,
                        0.0,
                        0.0,
                    );
                }
            }
        }

        overlay_rect_vertices
    }

    pub(super) fn draw_non_overlay_backgrounds(
        &mut self,
        render_pass: &mut wgpu::RenderPass<'_>,
        non_overlay_rect_vertices: &[RectVertex],
        opacity: f32,
    ) {
        self.draw_background_rects(render_pass, non_overlay_rect_vertices, opacity);
    }

    pub(super) fn draw_background_rects(
        &mut self,
        pass: &mut wgpu::RenderPass<'_>,
        vertices: &[RectVertex],
        opacity: f32,
    ) {
        if opacity == 1.0 {
            self.draw_rect_vertex_layer(pass, vertices);
            return;
        }
        let mut vertices = vertices.to_vec();
        for vertex in &mut vertices {
            for channel in &mut vertex.color[..3] {
                *channel *= opacity;
            }
        }
        if let Some(upload) = self
            .arenas
            .rect
            .upload(&self.device, &self.queue, &vertices)
        {
            pass.set_blend_constant(wgpu::Color {
                r: 0.0,
                g: 0.0,
                b: 0.0,
                a: opacity as f64,
            });
            pass.set_pipeline(&self.pipelines.background_rect);
            pass.set_vertex_buffer(0, upload.buffer_slice());
            pass.draw(0..u32::try_from(vertices.len()).unwrap_or(u32::MAX), 0..1);
        }
    }

    pub(super) fn draw_background_rounded_rects(
        &mut self,
        pass: &mut wgpu::RenderPass<'_>,
        vertices: &[RoundedRectVertex],
        opacity: f32,
    ) {
        let mut vertices = vertices.to_vec();
        for vertex in &mut vertices {
            for channel in &mut vertex.color[..3] {
                *channel *= opacity;
            }
        }
        if let Some(upload) = self
            .arenas
            .rounded
            .upload(&self.device, &self.queue, &vertices)
        {
            pass.set_blend_constant(wgpu::Color {
                r: 0.0,
                g: 0.0,
                b: 0.0,
                a: opacity as f64,
            });
            pass.set_pipeline(if opacity == 1.0 {
                &self.pipelines.rounded_rect
            } else {
                &self.pipelines.background_rounded_rect
            });
            pass.set_vertex_buffer(0, upload.buffer_slice());
            pass.draw(0..u32::try_from(vertices.len()).unwrap_or(u32::MAX), 0..1);
        }
    }

    /// Draw the filled backgrounds of the boxed spans in the windows' bodies,
    /// rounded where their face asks for corners, at OPACITY.
    pub(super) fn draw_box_backgrounds(
        &mut self,
        pass: &mut wgpu::RenderPass<'_>,
        faces: &FrameFaceMap,
        box_spans: &[BoxSpan],
        opacity: f32,
    ) {
        let mut required_box_fill_vertices: Vec<RectVertex> = Vec::new();
        let mut box_fill_vertices: Vec<RoundedRectVertex> = Vec::new();
        for span in box_spans {
            if span.row_role.is_chrome() {
                continue;
            }
            if let Some(face) = faces.get(&span.face_id) {
                self.append_required_box_background_fill_geometry(
                    &mut required_box_fill_vertices,
                    span,
                    0.0,
                    0.0,
                );
                self.append_rounded_box_fill_geometry(&mut box_fill_vertices, span, face, 0.0, 0.0);
            }
        }
        self.draw_background_rects(pass, &required_box_fill_vertices, opacity);
        self.draw_background_rounded_rects(pass, &box_fill_vertices, opacity);
    }

    /// FILL, a chrome row's rounded background, moved OFFSET: filled, and
    /// outlined 1 px over it where it has a border.
    pub(super) fn add_rounded_fill(&self, vertices: &mut Vec<RoundedRectVertex>, fill: &romacs_display_protocol::RoundedFill, (x, y): (f32, f32)) {
        let b = fill.bounds;
        self.add_rounded_rect(vertices, b.x + x, b.y + y, b.width, b.height, 0.0, fill.radius, &fill.color);
        if let Some(border) = fill.border {
            self.add_rounded_rect(vertices, b.x + x, b.y + y, b.width, b.height, 1.0, fill.radius, &border);
        }
    }

    /// FILLS, chrome rows' rounded backgrounds, moved OFFSET onto VERTICES,
    /// but for the opaque ones (a floating header's pills), which it gives
    /// back apart (`OpaquePills`), each on its halo.
    pub(super) fn add_rounded_fills(&self, vertices: &mut Vec<RoundedRectVertex>, fills: &[romacs_display_protocol::RoundedFill], (x, y): (f32, f32)) -> OpaquePills {
        let mut opaque = OpaquePills::default();
        for fill in fills {
            if !fill.opaque { self.add_rounded_fill(vertices, fill, (x, y)); continue; }
            let (b, (side, top, bottom, corner)) = (fill.bounds, PILL_HALO);
            self.add_rounded_rect(&mut opaque.fills, b.x + x - side, b.y + y - top, b.width + 2.0 * side, b.height + top + bottom,
                                  0.0, fill.radius + corner, &PILL_HALO_COLOR);
            self.add_rounded_rect(&mut opaque.fills, b.x + x, b.y + y, b.width, b.height, 0.0, fill.radius, &fill.color);
            if let Some(border) = fill.border { self.add_rounded_rect(&mut opaque.outlines, b.x + x, b.y + y, b.width, b.height, 1.0, fill.radius, &border); }
        }
        opaque
    }

    /// Draw the overlay background rects and rounded box fills. Runs at the
    /// start of the overlay text pass so overlay text lands on top.
    pub(super) fn draw_overlay_background_layer(
        &mut self,
        ctx: &mut FramePassCtx<'_, '_>,
        spans: &BoxSpanSet,
        overlay_rect_vertices: &[RectVertex],
    ) {
        let render_pass = &mut ctx.pass;
        let faces = ctx.params.faces;
        let box_spans = &spans.spans;
        let opacity = ctx.params.frame_glyphs.background_alpha;
        self.draw_background_rects(render_pass, overlay_rect_vertices, opacity);

        // Image textures leave their GNU margin/row-sized box slot uncovered.
        let mut required_box_fill: Vec<RectVertex> = Vec::new();
        for span in box_spans {
            if span.row_role.is_chrome() {
                self.append_required_box_background_fill_geometry(
                    &mut required_box_fill,
                    span,
                    0.0,
                    0.0,
                );
            }
        }
        self.draw_background_rects(render_pass, &required_box_fill, opacity);

        // Draw filled rounded rect backgrounds for overlay ROUNDED boxed spans.
        {
            let mut overlay_box_fill: Vec<RoundedRectVertex> = Vec::new();
            // Chrome rows' rounded backgrounds (the pane headers' pills), the opaque apart.
            let opaque_fill = self.add_rounded_fills(&mut overlay_box_fill, &ctx.params.frame_glyphs.rounded_fills, (0.0, 0.0));
            for span in box_spans {
                if !span.row_role.is_chrome() {
                    continue;
                }
                if let Some(face) = faces.get(&span.face_id) {
                    self.append_rounded_box_fill_geometry(
                        &mut overlay_box_fill,
                        span,
                        face,
                        0.0,
                        0.0,
                    );
                }
            }
            self.draw_background_rounded_rects(render_pass, &overlay_box_fill, opacity);
            let pipelines = (&*self.pipelines.rounded_fill, &*self.pipelines.rounded_rect);
            opaque_fill.draw(render_pass, pipelines, None, (&*self.device, &*self.queue, &mut self.arenas.rounded));
        }
    }
}

#[cfg(test)]
mod row_bg_band_tests {
    use super::*;
    use romacs_display_protocol::frame_glyphs::GlyphRowRole;

    #[test]
    fn mixed_height_row_flattens_shared_highlight_band_only() {
        let mut frame = FrameGlyphBuffer::new();
        let hl = Color::rgb(0.2, 0.15, 0.05);
        let match_bg = Color::rgb(0.5, 0.35, 0.1);
        frame.set_face_with_font(FaceId::new(1), Color::WHITE, Some(hl), "Iosevka", 400, false, 22.0, 0, None, 0, None, 0, None, false);
        frame.set_face_with_font(FaceId::new(2), Color::WHITE, Some(match_bg), "Iosevka", 400, false, 22.0, 0, None, 0, None, 0, None, false);
        let wid = DisplayWindowId::new(1);
        frame.set_draw_context(wid, GlyphRowRole::Text, None);
        let edges = romacs_display_protocol::BoxVerticalEdges::Both;
        // Short ASCII char (25px) and tall CJK char (28px) on baseline 21.0 sharing hl bg, plus different match bg.
        frame.add_char_on_row('a', (0.0, 3.0, 0), (10.0, 25.0, 18.0), FaceId::new(1), edges);
        frame.add_char_on_row('田', (10.0, 0.0, 0), (20.0, 28.0, 21.0), FaceId::new(1), edges);
        frame.add_char_on_row('b', (30.0, 3.0, 0), (10.0, 25.0, 18.0), FaceId::new(2), edges);
        let bands = RowBgBands::collect(&frame, &frame.faces);
        assert_eq!(bands.char_span(wid, FaceId::new(1), &frame.faces, 21.0, hl, 3.0, 25.0), (0.0, 28.0));
        assert_eq!(bands.stretch_span(wid, FaceId::new(1), &frame.faces, hl, 3.0, 25.0), (0.0, 28.0));
        assert_eq!(bands.char_span(wid, FaceId::new(2), &frame.faces, 21.0, match_bg, 3.0, 25.0), (3.0, 25.0));

        // A highlighted tab stretch followed by a single taller CJK glyph flattens too,
        // while a square-boxed tab stretch stays tight to its box bounds.
        let mut tab_frame = FrameGlyphBuffer::new();
        tab_frame.set_face_with_font(FaceId::new(1), Color::WHITE, Some(hl), "Iosevka", 400, false, 22.0, 0, None, 0, None, 0, None, false);
        tab_frame.set_face_with_font(FaceId::new(3), Color::WHITE, Some(hl), "Iosevka", 400, false, 22.0, 0, None, 0, None, 0, None, false);
        let boxed = tab_frame.faces.get_mut(&FaceId::new(3)).expect("face 3");
        boxed.box_type = romacs_display_protocol::face::BoxType::Line;
        boxed.box_line_width = 1.into();
        tab_frame.set_draw_context(wid, GlyphRowRole::Text, None);
        tab_frame.add_stretch(0.0, 3.0, 40.0, 25.0, hl, FaceId::new(1), false);
        tab_frame.add_stretch(40.0, 3.0, 40.0, 25.0, hl, FaceId::new(3), false);
        tab_frame.add_char_on_row('田', (80.0, 0.0, 0), (20.0, 28.0, 21.0), FaceId::new(1), edges);
        let tab_bands = RowBgBands::collect(&tab_frame, &tab_frame.faces);
        assert_eq!(tab_bands.stretch_span(wid, FaceId::new(1), &tab_frame.faces, hl, 3.0, 25.0), (0.0, 28.0));
        assert_eq!(tab_bands.stretch_span(wid, FaceId::new(3), &tab_frame.faces, hl, 3.0, 25.0), (3.0, 25.0));
        // Even if only a square-boxed stretch accompanies a taller char, it does not trigger mixing.
        let mut box_only = FrameGlyphBuffer::new();
        box_only.set_face_with_font(FaceId::new(1), Color::WHITE, Some(hl), "Iosevka", 400, false, 22.0, 0, None, 0, None, 0, None, false);
        box_only.set_face_with_font(FaceId::new(3), Color::WHITE, Some(hl), "Iosevka", 400, false, 22.0, 0, None, 0, None, 0, None, false);
        let boxed = box_only.faces.get_mut(&FaceId::new(3)).expect("face 3");
        boxed.box_type = romacs_display_protocol::face::BoxType::Line;
        boxed.box_line_width = 1.into();
        box_only.set_draw_context(wid, GlyphRowRole::Text, None);
        box_only.add_stretch(0.0, 3.0, 40.0, 25.0, hl, FaceId::new(3), false);
        box_only.add_char_on_row('田', (40.0, 0.0, 0), (20.0, 28.0, 21.0), FaceId::new(1), edges);
        let box_bands = RowBgBands::collect(&box_only, &box_only.faces);
        assert_eq!(box_bands.stretch_span(wid, FaceId::new(3), &box_only.faces, hl, 3.0, 25.0), (3.0, 25.0));
    }
}
