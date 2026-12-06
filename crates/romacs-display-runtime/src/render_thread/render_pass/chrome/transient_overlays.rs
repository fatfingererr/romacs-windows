//! The overlays that exist because of something that just happened: the
//! IME pre-edit box, the visual-bell flash, the FPS
//! readout and the busy indicator.
//!
//! Owns: how each one is drawn, and the small pieces of state two of them
//! carry across frames — the bell's start time and the FPS counter's
//! smoothed frame time.
//!
//! What makes an overlay transient: it is not part of the window's shape. It
//! appears over the picture in response to composition starting, a bell ringing, a
//! key being pressed, and it goes away on its own. Two of them are still
//! *animating* while they are drawn — the bell ramps down, the FPS number
//! decays towards a target — so they report by setting
//! the frame-dirty flag rather than by scheduling anything themselves. That is
//! the whole reason this phase runs last in the draw order: there is nothing
//! after it to invalidate.
//!
//! Must not: own the order it is drawn in. The corner mask goes on between the
//! visual bell and the FPS readout, so this is not one contiguous run; `super`
//! keeps the sequence.

use crate::render_thread::child_frames::ChildFrameManager;
use crate::render_thread::cursor::CursorTarget;
use crate::render_thread::frame_windows::{GuiFrameRenderState, ImePreedit};
use romacs_display_protocol::FrameGlyphBuffer;
use romacs_renderer_wgpu::WgpuRenderer;

/// How long the visual-bell flash ramps down over.
const VISUAL_BELL_DURATION_SECS: f32 = 0.15;

#[derive(Debug, PartialEq)]
pub(in crate::render_thread) struct GuiFrameImeOverlay<'a> {
    pub text: &'a str,
    pub x: f32,
    pub y: f32,
    pub height: f32,
}

fn frame_ime_preedit_overlay<'a>(
    preedit: Option<&'a ImePreedit>,
    target: Option<CursorTarget>,
    root_frame_id: u64,
    child_frames: &ChildFrameManager,
) -> Option<GuiFrameImeOverlay<'a>> {
    let preedit = preedit?;

    let target = target?;
    let (offset_x, offset_y) = if target.frame_id != root_frame_id {
        child_frames
            .frames
            .get(&target.frame_id)
            .map(|entry| (entry.abs_x, entry.abs_y))
            .unwrap_or((0.0, 0.0))
    } else {
        (0.0, 0.0)
    };

    Some(GuiFrameImeOverlay {
        text: &preedit.text,
        x: target.x + offset_x,
        y: target.y + offset_y,
        height: target.height,
    })
}

/// The IME pre-edit panel `draw_panels` draws for RENDER: its text and
/// where, at the cursor's target.
#[cfg(test)]
pub(in crate::render_thread) fn ime_preedit_overlay(render: &GuiFrameRenderState) -> Option<GuiFrameImeOverlay<'_>> {
    frame_ime_preedit_overlay(
        render.input_method.preedit(),
        render.cursor.target_cloned(),
        render.emacs_frame_id,
        &render.compositor.child_frames,
    )
}

/// Draw the IME pre-edit panel. Menus and tooltips use native surfaces.
pub(super) fn draw_panels(
    renderer: &mut WgpuRenderer,
    render: &mut GuiFrameRenderState,
    surface_view: &wgpu::TextureView,
    width: u32,
    height: u32,
) {
    let ime_preedit = frame_ime_preedit_overlay(
        render.input_method.preedit(),
        render.cursor.target_cloned(),
        render.emacs_frame_id,
        &render.compositor.child_frames,
    );
    let glyph_atlas = render.compositor.glyph_atlas.as_mut().unwrap();

    if let Some(preedit) = ime_preedit {
        renderer.render_ime_preedit(
            surface_view,
            preedit.text,
            preedit.x,
            preedit.y,
            preedit.height,
            glyph_atlas,
            width,
            height,
        );
    }
}

/// Flash the whole window, fading out over [`VISUAL_BELL_DURATION_SECS`].
///
/// Clears its own start time when the ramp is done, and keeps the frame dirty
/// until then so the fade is actually drawn rather than jumping to its end.
pub(super) fn draw_visual_bell(
    renderer: &mut WgpuRenderer,
    render: &mut GuiFrameRenderState,
    surface_view: &wgpu::TextureView,
    width: u32,
    height: u32,
) {
    let Some(start) = render.overlays.visual_bell_start else {
        return;
    };
    let elapsed = renderer
        .frame_sample()
        .since_at_presentation(start)
        .as_secs_f32();
    let duration = VISUAL_BELL_DURATION_SECS;
    if elapsed < duration {
        let alpha = (1.0 - elapsed / duration) * 0.3;
        renderer.render_visual_bell(surface_view, width, height, alpha);
        render.compositor.dirty = true;
    } else {
        render.overlays.visual_bell_start = None;
    }
}

/// Draw the FPS and frame-cost readout, and keep asking for another frame
/// while it is shown — a counter that only updates when something else
/// happens to redraw is measuring the wrong thing.
pub(super) fn draw_fps(
    renderer: &mut WgpuRenderer,
    render: &mut GuiFrameRenderState,
    surface_view: &wgpu::TextureView,
    frame: &romacs_display_protocol::frame_glyphs::FrameGlyphBuffer,
    width: u32,
    height: u32,
) {
    if !render.overlays.fps.enabled {
        return;
    }

    let glyph_count = frame.glyphs.len();
    let window_count = frame.window_cursors.len();

    let fps = &mut render.overlays.fps;
    // CLOCK: closes the CPU render-work span `begin_fps_cpu_span` began; the
    // frame sample is the same at both ends of it, so it cannot measure it.
    let frame_time = fps.cpu_span_start.elapsed().as_secs_f32() * 1000.0;
    fps.frame_time_ms = fps.frame_time_ms * 0.9 + frame_time * 0.1;
    let stats_lines = vec![
        format!("{:.0} FPS | {:.1}ms", fps.display_value, fps.frame_time_ms),
        format!(
            "{}g {}w  {}x{}",
            glyph_count, window_count, width, height
        ),
    ];

    let glyph_atlas = render.compositor.glyph_atlas.as_mut().unwrap();
    renderer.render_fps_overlay(surface_view, &stats_lines, glyph_atlas, width, height);
    render.mark_dirty();
}

/// Sample the busy mark at the expected presentation time.
pub(in crate::render_thread::render_pass) fn draw_busy(
    renderer: &mut WgpuRenderer,
    render: &mut GuiFrameRenderState,
    surface_view: &wgpu::TextureView,
    frame: &FrameGlyphBuffer,
    size: (u32, u32),
) {
    let Some(start) = render.overlays.busy_since else { return };
    let age = renderer.frame_sample().since_at_presentation(start);
    let glitch = render.overlays.busy_motion
        .then(|| romacs_display_protocol::busy_logo::BusyLogoSample::at(age).glitch)
        .flatten();
    render.overlays.busy_glitched = glitch.is_some();
    for area in frame.busy_logo_areas(&render.overlays.busy_owners) {
        let caption = render.compositor.glyph_atlas.as_mut()
            .map(|atlas| (crate::render_thread::busy_toast::LABEL, atlas));
        renderer.render_busy_logo(surface_view, (frame, area), size, glitch, caption, &mut render.overlays.busy_plate);
    }
}
