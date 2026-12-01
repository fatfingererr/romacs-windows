//! The editor's own picture for one frame: the glyphs, the child frames
//! stacked over them, and the overlays that live in the editor's coordinate
//! space rather than the window's.
//!
//! Owns: the root glyph pass (including the pointer selection handed to it),
//! the child-frame stack in its render order, and the content overlays —
//! scroll indicators.
//!
//! Must not: draw window chrome (that is `chrome`), pick a target view, or
//! decide whether the frame happens. It draws onto the view it is handed and
//! reports continued animation the only way this pass may: by marking the
//! frame dirty, so the scheduler asks for another one.
//!
//! A child frame from a stale font-catalog generation is skipped rather than
//! drawn: its glyph indices name fonts the current atlas no longer has, and
//! drawing it would resolve them against the wrong table.

use romacs_display_protocol::types::DisplayFrameId;
use crate::render_thread::frame_stats;
use crate::render_thread::frame_windows::GuiFrameRenderState;

#[cfg(test)]
#[path = "scene/tests/scene_test.rs"]
mod tests;
use crate::render_thread::state::ChildFrameStyle;
use romacs_renderer_wgpu::WgpuRenderer;

#[allow(clippy::too_many_arguments)]
pub(super) fn render_frame_root_glyphs(
    renderer: &mut WgpuRenderer,
    render: &mut GuiFrameRenderState,
    surface_view: &wgpu::TextureView,
    frame: &romacs_display_protocol::frame_glyphs::FrameGlyphBuffer,
    present_mapping: romacs_display_protocol::PresentMapping,
    cursor_visible: bool,
    root_animated_cursor: Option<romacs_display_protocol::types::AnimatedCursor>,
) {
    frame_stats::count(&frame_stats::ROOT_GLYPH_PASSES);
    if frame.status_bar.is_some() { frame_stats::count(&frame_stats::CHROME_BAR_BANDS); }
    let pointer_selection = render.pointer_selection_for(frame);
    let hovered_scroll_bar = render.hovered_scroll_bar(frame);
    if let Some(atlas) = render.compositor.glyph_atlas.as_mut() {
        atlas.set_current_frame_fonts(frame.font_bindings());
    }
    // The cursor's light is the renderer's before any root is painted: a
    // child frame drawn after the root reads it too.
    renderer.cursor_light = render.cursor.light;
    let size = romacs_renderer_wgpu::SnapshotSize::new(renderer.width(), renderer.height())
        .filter(|_| pictured(render, frame, pointer_selection.is_some(), hovered_scroll_bar.is_some()));
    if let Some(size) = size
        && render.compositor.root_picture.as_ref().is_none_or(|picture| !picture.fits(size))
    {
        render.compositor.root_picture = Some(romacs_renderer_wgpu::RootPicture::new(renderer, size));
    }
    renderer.with_frame_effects(&mut render.compositor.renderer_effects, |renderer| {
        let atlas = render.compositor.glyph_atlas.as_mut().unwrap();
        match render.compositor.root_picture.as_mut().filter(|_| size.is_some()) {
            Some(picture) => {
                let target = romacs_renderer_wgpu::PaintTarget {
                    view: surface_view,
                    mapping: present_mapping,
                    cursor_visible,
                    animated_cursor: root_animated_cursor,
                };
                let painted = picture.paint(renderer, atlas, frame, target);
                if painted == romacs_renderer_wgpu::Painted::Clean {
                    frame_stats::count(&frame_stats::RETAINED_ROOT_BLITS);
                }
            }
            None => renderer.render_frame_glyphs(
                surface_view,
                frame,
                atlas,
                present_mapping,
                cursor_visible,
                root_animated_cursor,
                hovered_scroll_bar,
                pointer_selection,
            ),
        }
    });
    // The root pass draws the panes (VM2-PANE-CHROME).
    frame_stats::add(&frame_stats::CHROME_DIVIDER_QUADS, renderer.take_pane_quads() as u64);
}

/// Whether FRAME's root pass is drawn through the root picture: whether its
/// pixels, cursors apart, are a function of its glyphs, tables and settings
/// alone. Not under a pointer's highlight (a POINTER selection, a HOVERED
/// scroll bar), a box border that animates, or with media glyphs, whose textures
/// change under the frame; nor under `ROMACS_DISABLE_RETAINED_ROOT`.  A
/// translucent frame is pictured too: through the picture it holds the same
/// pixels, alpha and all, as its whole pass draws (root_picture_test,
/// translucent).
fn pictured(
    render: &GuiFrameRenderState,
    frame: &romacs_display_protocol::frame_glyphs::FrameGlyphBuffer,
    pointer: bool,
    hovered: bool,
) -> bool {
    use romacs_display_protocol::frame_glyphs::FrameGlyph;
    let plain = |glyph: &FrameGlyph| {
        matches!(
            glyph,
            FrameGlyph::Char { .. }
                | FrameGlyph::Stretch { .. }
                | FrameGlyph::Background { .. }
                | FrameGlyph::Border { .. }
                | FrameGlyph::FringeBitmap { .. }
                | FrameGlyph::ScrollBar { .. }
        )
    };
    !pointer
        && !hovered
        && !render.compositor.renderer_effects.needs_redraw()
        && !frame.faces.values().any(|face| face.box_corner_radius > 0 && face.box_border_style.is_fancy())
        && frame.glyphs.iter().all(plain)
        && std::env::var_os("ROMACS_DISABLE_RETAINED_ROOT").is_none()
}

#[allow(clippy::too_many_arguments)]
pub(super) fn render_frame_content_overlays(
    renderer: &mut WgpuRenderer,
    content_size: (u32, u32),
    render: &mut GuiFrameRenderState,
    surface_view: &wgpu::TextureView,
    frame: &romacs_display_protocol::frame_glyphs::FrameGlyphBuffer,
    cursor_visible: bool,
    animated_cursor: Option<romacs_display_protocol::types::AnimatedCursor>,
    child_frame_style: &ChildFrameStyle,
    scroll_indicators_enabled: bool,
) -> Result<(), super::surface::FrameRenderFailure> {
    let pointer_appearance = render.pointer_appearance;
    // One sample draws every rising glow on this surface: sampled, not
    // stepped, so a frame redrawn at the same instant is identical.
    let sample = renderer.frame_sample();
    let mut glow_rising = false;
    let result = renderer.with_frame_effects(&mut render.compositor.renderer_effects, |renderer| {
        let order = render.compositor.child_frames.sorted_for_rendering().to_vec();
        for child_id in order {
            let Some(child_entry) = render.compositor.child_frames.frames.get(&child_id) else {
                continue;
            };
            if child_entry.frame.font_catalog_generation != frame.font_catalog_generation {
                tracing::debug!(
                    frame_id = child_id,
                    child_generation = child_entry.frame.font_catalog_generation.get(),
                    root_generation = frame.font_catalog_generation.get(),
                    "skipping retained child frame from a stale font catalog generation"
                );
                continue;
            }
            let alpha = child_entry.applied_frame_alpha;
            if alpha <= 0.0 {
                continue;
            }
            let romacs_display_protocol::PresentedClip::Rect(clip_in_root) = child_entry.clip_in_root else {
                continue;
            };
            let child_frame = &child_entry.frame;
            let glow = child_entry.glow(sample);
            glow_rising |= glow < 1.0;
            let size = romacs_renderer_wgpu::SnapshotSize::new(content_size.0, content_size.1)
                .ok_or(super::surface::FrameRenderFailure::WindowNotReady)?;
            let prepared = romacs_renderer_wgpu::renderer::PreparedChildFrame::new(
                child_frame,
                alpha,
                size,
                render.child_opacity_src.as_ref(),
            )
            .map_err(|error| {
                tracing::error!(?error, child_id, "child preparation rejected; retrying without present");
                super::surface::FrameRenderFailure::WindowNotReady
            })?;
            let pointer_selection = pointer_appearance.selection_for(child_frame);
            if let Some(atlas) = render.compositor.glyph_atlas.as_mut() {
                atlas.set_current_frame_fonts(child_frame.font_bindings());
            }
            tracing::debug!(
                parent_frame_id = render.emacs_frame_id,
                frame_id = child_id,
                x = child_entry.abs_x,
                y = child_entry.abs_y,
                width = child_frame.width,
                height = child_frame.height,
                alpha,
                glow,
                glyphs = child_frame.glyphs.len(),
                "child_frame_lifecycle: render_child_frame_start"
            );
            renderer.render_child_frame_prepared(
                surface_view,
                prepared,
                child_entry.abs_x,
                child_entry.abs_y,
                clip_in_root,
                render.compositor.glyph_atlas.as_mut().unwrap(),
                cursor_visible,
                animated_cursor.filter(|ac| ac.frame_id == DisplayFrameId::new(child_id)),
                child_frame_style.corner_radius,
                child_frame_style.shadow_enabled,
                child_frame_style.shadow_layers,
                child_frame_style.shadow_offset,
                child_frame_style.shadow_opacity,
                pointer_selection,
                glow,
            );
            tracing::debug!(
                parent_frame_id = render.emacs_frame_id,
                frame_id = child_id,
                "child_frame_lifecycle: render_child_frame_done"
            );
        }
        Ok(())
    });
    // Restore the root font bindings even when a later child fails preparation.
    if let Some(atlas) = render.compositor.glyph_atlas.as_mut() {
        atlas.set_current_frame_fonts(frame.font_bindings());
    }
    result?;
    // The pass reports a glow still rising the only way it may: by marking
    // the frame dirty, so the scheduler asks for another one.
    if glow_rising || render.compositor.renderer_effects.needs_redraw() {
        render.mark_dirty();
    }

    if scroll_indicators_enabled {
        renderer.render_scroll_indicators(
            surface_view,
            &frame.window_infos,
            content_size.0,
            content_size.1,
        );
    }
    if render.compositor.renderer_effects.needs_redraw() {
        render.mark_dirty();
    }
    Ok(())
}
