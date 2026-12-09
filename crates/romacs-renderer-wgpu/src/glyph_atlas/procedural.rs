//! Procedural cell-sprite bridges for [`WgpuGlyphAtlas`].

use super::{GlyphPixelKind, RasterizeResult, WgpuGlyphAtlas, geometric};
use romacs_display_protocol::face::Face;
use romacs_display_protocol::font::GlyphSampling;

/// Rasterize GNU's `font_not_found_p` representation: a one-pixel empty
/// rectangle occupying the missing glyph's full advance and line height.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "clamped positive pixel dimensions"
)]
pub(super) fn rasterize_missing_glyph_box(
    advance_width: f32,
    line_height: f32,
    ascent: f32,
    scale_factor: f32,
) -> RasterizeResult {
    let scale = if scale_factor.is_finite() && scale_factor > 0.0 {
        scale_factor
    } else {
        1.0
    };
    let advance_width = if advance_width.is_finite() && advance_width > 0.0 {
        advance_width
    } else {
        1.0
    };
    let width = (advance_width * scale).round().max(1.0) as u32;
    let height = (line_height * scale).round().max(1.0) as u32;
    let mut pixel_data = vec![0; (width * height) as usize];
    for y in 0..height {
        for x in 0..width {
            if x == 0 || x + 1 == width || y == 0 || y + 1 == height {
                pixel_data[(y * width + x) as usize] = 255;
            }
        }
    }
    RasterizeResult {
        width,
        height,
        pixel_data,
        bearing_x: 0.0,
        bearing_y: ascent.max(0.0) * scale,
        pixel_kind: GlyphPixelKind::AlphaMask,
        advance_width: advance_width * scale,
        sampling: GlyphSampling::Linear,
    }
}

impl WgpuGlyphAtlas {
    /// Rasterize an isolated geometric character procedurally when the face
    /// provides valid fixed-cell/monospace metrics; returns `None` otherwise
    /// so proportional/icon fonts and degenerate metrics fall back safely.
    pub(super) fn try_rasterize_geometric_char(
        &self,
        c: char,
        face: Option<&Face>,
    ) -> Option<RasterizeResult> {
        if !geometric::is_geometric_char(c) {
            return None;
        }
        let face = face?;
        let scale = self.scale_factor;
        if !scale.is_finite() || scale <= 0.0 || face.font_ascent <= 0 {
            return None;
        }
        let logical_height = face.font_ascent.checked_add(face.font_descent)?;
        let logical_height_u32 = u32::try_from(logical_height).ok()?;
        let logical_ascent_u32 = u32::try_from(face.font_ascent).ok()?;
        let primary = self.face_resolved_font(face)?;
        let cell_advance = primary.glyph_advance.cell_advance_px()?;
        let logical_width = self
            .resolved_glyph_for_char(c, face)
            .map(|glyph| glyph.advance_px)
            .filter(|&adv| adv.is_finite() && adv >= 1.0)
            .unwrap_or(cell_advance);

        let width = geometric::f32_to_u32_clamped((logical_width * scale).round());
        let height =
            geometric::f32_to_u32_clamped((geometric::u32_to_f32(logical_height_u32) * scale).round());
        let bitmap = geometric::rasterize_geometric_sprite(c, width, height)?;
        let bearing_y = (geometric::u32_to_f32(logical_ascent_u32) * scale).round();

        Some(RasterizeResult {
            width: bitmap.width,
            height: bitmap.height,
            pixel_data: bitmap.pixels,
            bearing_x: 0.0,
            bearing_y,
            pixel_kind: GlyphPixelKind::AlphaMask,
            advance_width: logical_width * scale,
            sampling: GlyphSampling::Linear,
        })
    }
}
