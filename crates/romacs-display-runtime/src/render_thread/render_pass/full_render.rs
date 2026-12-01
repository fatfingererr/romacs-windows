//! The strategy that runs the glyph pipeline for a frame: draw it straight
//! onto the target view, content and overlays together.
//!
//! Owns: that draw, and the drain of install-time observations after it.
//!
//! Must not: decide which strategy applies, acquire or present a surface.

use super::FrameDrawInputs;
use crate::render_thread::frame_windows::{GuiFrameNativeWindowState, GuiFrameRenderState};
use romacs_renderer_wgpu::WgpuRenderer;

/// Draw the frame — content and overlays together — straight onto
/// `composition_view`.
#[allow(clippy::too_many_arguments)]
pub(super) fn onto_target(
    acquired: &super::surface::SurfaceAcquired,
    renderer: &mut WgpuRenderer,
    native: &GuiFrameNativeWindowState,
    render: &mut GuiFrameRenderState,
    composition_view: &wgpu::TextureView,
    frame: &romacs_display_protocol::frame_glyphs::FrameGlyphBuffer,
    inputs: &FrameDrawInputs<'_>,
    accept_derived_effects: bool,
) -> Result<(), super::surface::FrameRenderFailure> {
    super::render_frame_window_contents(
        renderer,
        native,
        render,
        composition_view,
        frame,
        inputs,
        true,
    )?;
    let _non_root = romacs_renderer_wgpu::diagnostics::Span::new(
        romacs_display_protocol::present_trace::Stage::NonRootStart,
        romacs_display_protocol::present_trace::Stage::NonRootEnd,
        render.emacs_frame_id,
        frame.presentation_id,
    );
    drain_continuity(acquired, render, accept_derived_effects);
    render.mark_active_visuals_dirty();
    Ok(())
}

/// Drain the observations measured at install.
///
/// Called after the content is drawn. Takes the acquisition proof because the
/// drain is one-shot: running it above a surface-loss return would consume
/// what was measured at install for a frame that is then abandoned.
fn drain_continuity(
    acquired: &super::surface::SurfaceAcquired,
    render: &mut GuiFrameRenderState,
    accept_derived_effects: bool,
) {
    render.take_pending_continuity(acquired, accept_derived_effects);
}
