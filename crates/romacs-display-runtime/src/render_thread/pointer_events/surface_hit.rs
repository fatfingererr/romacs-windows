//! Which `(surface :id ID ...)` glyph a pointer is over, and where in it.
//!
//! The one route from a pointer position to a surface: a shader's `iMouse`
//! takes the place as a fraction of the glyph, and a surface whose pixels
//! another process draws (a browser page) takes it in device pixels from its
//! top-left, as its producer laid them out.

use romacs_display_protocol::PresentationFramePoint;
use romacs_display_protocol::frame_glyphs::FrameGlyph;

use super::super::RenderApp;
use super::super::frame_windows::{GuiFrameRenderState, GuiFrameWindowState};

/// A pointer over surface `surface`: where, in logical pixels from the
/// glyph's top-left, in a glyph `size` logical pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(in crate::render_thread) struct SurfaceHit {
    pub surface: u32,
    pub local: (f32, f32),
    pub size: (f32, f32),
}

impl SurfaceHit {
    /// The place as a fraction of the glyph, top-left origin.
    pub fn fraction(self) -> (f32, f32) { (self.local.0 / self.size.0, self.local.1 / self.size.1) }

    /// The place in device pixels at SCALE device pixels per logical one.
    #[expect(clippy::cast_possible_truncation, reason = "a display scale factor fits in f32")]
    pub fn device(self, scale: f64) -> (f32, f32) {
        let scale = scale as f32;
        (self.local.0 * scale, self.local.1 * scale)
    }
}

/// The topmost surface glyph of GLYPHS under POINT (the
/// `webview_glyph_hit_test` mirror), within the glyph's clip rect too, as
/// it draws: a point on a clipped-away part reaches what lies beneath. The
/// place stays measured from the glyph's top-left, clipped or not.
///
/// Takes the witnessed point: a raw surface position stops naming the place
/// a user points at the moment the surface's pane starts moving.
pub(in crate::render_thread) fn surface_hit(glyphs: &romacs_display_protocol::Glyphs, point: PresentationFramePoint) -> Option<SurfaceHit> {
    let point = point.in_frame_space();
    let (x, y) = (point.x(), point.y());
    let within = |left: f32, top: f32, width: f32, height: f32| x >= left && x < left + width && y >= top && y < top + height;
    glyphs.iter().rev().find_map(|glyph| match glyph {
        FrameGlyph::Surface { surface_id, x: sx, y: sy, width, height, clip_rect, .. }
            if within(*sx, *sy, *width, *height)
                && clip_rect.is_none_or(|clip| within(clip.x, clip.y, clip.width, clip.height)) =>
        {
            Some(SurfaceHit { surface: surface_id.get(), local: (x - *sx, y - *sy), size: (*width, *height) })
        }
        _ => None,
    })
}

/// As [`surface_hit`], as `(surface_id, u, v)`: the place as a fraction of
/// the glyph, for a shader's `iMouse`.
pub(in crate::render_thread) fn surface_glyph_hit_test(glyphs: &romacs_display_protocol::Glyphs, point: PresentationFramePoint) -> Option<(u32, f32, f32)> {
    surface_hit(glyphs, point).map(|hit| {
        let (u, v) = hit.fraction();
        (hit.surface, u, v)
    })
}

/// Whether POINT falls on any chrome pill (`rounded_fills`) drawn over the
/// frame's media, as it is drawn and as the VM hits it
/// (`RoundedFill::contains`, its corners' cutouts outside), so surface
/// clicks never fire through a floating pill and do through its corners.
fn covered_by_pill(frame: &romacs_display_protocol::FrameGlyphBuffer, point: PresentationFramePoint) -> bool {
    let p = point.in_frame_space();
    let at = romacs_display_protocol::Point::new(p.x(), p.y());
    frame.rounded_fills.iter().any(|fill| fill.contains(at))
}

impl RenderApp {
    /// The shader surface under a pointer at frame-local `(x, y)` of frame
    /// `target_fid`, and where inside it the pointer is, as a fraction.
    ///
    /// Press and hover both come through here, so the two cannot answer
    /// differently about the same pixel.
    pub(in crate::render_thread) fn surface_target_for_frame_window(
        render: &GuiFrameRenderState,
        target_fid: u64,
        x: f32,
        y: f32,
    ) -> Option<(u32, f32, f32)> {
        let (frame, point) = render.glyph_hit_target(target_fid, x, y)?;
        if covered_by_pill(frame, point) { return None; }
        surface_glyph_hit_test(&frame.glyphs, point)
    }

    /// The surface under the pointer at `window_state`'s logical `(x, y)`,
    /// in its child frames first, and where in it, in device pixels from
    /// its top-left: `(surface_id, x, y)`, what a page's producer takes.
    #[cfg_attr(not(test), expect(dead_code, reason = "the browser's pointer forwarding, next, calls it"))]
    pub(in crate::render_thread) fn surface_at_window_point(window_state: &GuiFrameWindowState, x: f32, y: f32) -> Option<(u32, f32, f32)> {
        let (frame_x, frame_y, target) = Self::pointer_target_for_frame_window(window_state, x, y);
        let (frame, point) = window_state.render.glyph_hit_target(target, frame_x, frame_y)?;
        if covered_by_pill(frame, point) { return None; }
        let hit = surface_hit(&frame.glyphs, point)?;
        let (device_x, device_y) = hit.device(window_state.scale_factor());
        Some((hit.surface, device_x, device_y))
    }
}
