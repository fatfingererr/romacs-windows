//! The frame's own furniture: the custom titlebar and the rounded corner mask.
//!
//! What makes a band a band: it is part of the window's shape. It is there
//! because the frame is configured that way, and it is redrawn every frame
//! with the same content until the configuration changes it. Nothing here
//! animates, and nothing here asks for another frame — contrast
//! `transient_overlays`, whose members exist because of something that just
//! happened and several of which keep the frame dirty until they finish.
//!
//! Must not: own the order it is drawn in. The corner mask goes on *after* the
//! visual bell, so it cannot be drawn in the same pass as the titlebar; `super`
//! keeps that sequence.

use crate::render_thread::frame_windows::{GuiFrameNativeWindowState, GuiFrameRenderState};
use crate::render_thread::state::WindowChrome;
use romacs_renderer_wgpu::WgpuRenderer;

/// Draw the custom titlebar of an undecorated window.
pub(super) fn draw_titlebar(
    renderer: &mut WgpuRenderer,
    native: &GuiFrameNativeWindowState,
    render: &mut GuiFrameRenderState,
    surface_view: &wgpu::TextureView,
    frame: &romacs_display_protocol::frame_glyphs::FrameGlyphBuffer,
) {
    let native_chrome = &native.chrome;
    if native_chrome.decorations_enabled || native_chrome.titlebar_height <= 0.0 {
        return;
    }
    let (width, height) = native.content_size();
    let titlebar_background = (frame.background.r, frame.background.g, frame.background.b);
    let glyph_atlas = render.compositor.glyph_atlas.as_mut().unwrap();
    renderer.render_custom_titlebar(
        surface_view,
        &native_chrome.title,
        native_chrome.titlebar_height,
        native_chrome.titlebar_hover,
        Some(titlebar_background),
        glyph_atlas,
        width,
        height,
    );
}

/// Cut the window's rounded corners out of whatever has been drawn so far.
///
/// Only for an undecorated, non-fullscreen window with a corner radius: a
/// decorated window's corners belong to the compositor, and a fullscreen one
/// has none.
pub(super) fn draw_corner_mask(
    renderer: &mut WgpuRenderer,
    surface_view: &wgpu::TextureView,
    chrome: &WindowChrome,
    width: u32,
    height: u32,
) {
    if !chrome.decorations_enabled && chrome.corner_radius > 0.0 {
        renderer.render_corner_mask(surface_view, chrome.corner_radius, width, height);
    }
}
