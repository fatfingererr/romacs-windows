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
    renderer.cursor_focused = render.cursor.focused();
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
    // One sample drives every child-frame lifecycle animation on this
    // surface. Sampling -- not stepping -- is what makes a frame redrawn at
    // the same instant identical, so coalescing and dropped frames cannot
    // change where a fade lands.
    let sample = renderer.frame_sample();
    let mut child_animation_active = false;
    // Finished open animations are cleared after the pass, so the retained
    // path's activity check does not pin the surface to full renders
    // forever after the first popup.
    let mut finished_animations = Vec::new();
    // Positions each drifting frame was painted at, written back after the
    // pass so a re-anchor arriving before the drift finishes can retarget
    // from where the user actually saw the popup.
    let mut drift_drawn: Vec<(u64, f32, f32, f32)> = Vec::new();
    // Whether a drift finished this pass: the popup reached its placed
    // position, and the retained texture -- frozen mid-drift at an
    // interpolated origin -- must rebuild before it is blitted again.
    let mut drift_finished = false;
    // Reshape boxes and gliding bands where this sample puts them.
    render.compositor.child_frames.advance(sample);
    let result = renderer.with_frame_effects(&mut render.compositor.renderer_effects, |renderer| {
        // One merged draw order: living frames and dying corpses
        // interleaved in z-path order, a corpse drawing before a living
        // frame at equal z -- a dismissed popup is normally being replaced
        // by the popup that took its place at the same z, and the old
        // picture receding *beneath* the new one reads as the new one
        // arriving.
        let merged = render.compositor.child_frames.merged_render_order();
        for (child_id, dying) in merged {
            let (
                child_frame,
                base_x,
                base_y,
                clip_in_root,
                alpha,
                offset_y,
                reshape,
                scale,
            ) = if dying {
                let Some(dying_entry) = render.compositor.child_frames.dying_entry(child_id) else {
                    continue;
                };
                // A corpse's payload is frozen by definition -- nothing will
                // ever re-ingest it -- so the living-draw stale-catalog
                // guard below does not apply to it. The atlas is
                // content-addressed and retains its entries across
                // face-table updates, and the corpse is transient and
                // uninteractive; refusing its pixels here would make every
                // dismissal instantly vanish instead of fading.
                let animation = dying_entry.animation;
                let progress = animation.motion.sample(sample);
                if progress.finished {
                    continue;
                }
                child_animation_active = true;
                // The close path runs progress toward "gone": opacity
                // falls, and any slide distance carries the frame further
                // down.
                let alpha = 1.0 - progress.content_mix.get();
                if alpha <= 0.0 {
                    continue;
                }
                let offset_y = animation.slide_pixels * progress.progress;
                // The departing frame shrinks toward its configured start
                // scale on the slot's own curve, unclamped: a spring's
                // overshoot below the target scale is the point.
                let scale = 1.0 - (1.0 - animation.scale_from) * progress.progress;
                let romacs_display_protocol::PresentedClip::Rect(clip_in_root) =
                    dying_entry.entry.clip_in_root
                else {
                    continue;
                };
                (
                    &dying_entry.entry.frame,
                    dying_entry.entry.abs_x,
                    dying_entry.entry.abs_y,
                    clip_in_root,
                    alpha * dying_entry.entry.applied_frame_alpha,
                    offset_y,
                    None,
                    scale,
                )
            } else {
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
                // An entry without an animation draws settled, at full
                // opacity, at its placed position -- byte-identical to the
                // pre-animation path, which is what keeps this feature free
                // when it is off.
                let (alpha, offset_y, scale, finished) =
                    child_entry
                        .animation
                        .as_ref()
                        .map_or((1.0, 0.0, 1.0, true), |animation| {
                            let progress = animation.motion.sample(sample);
                            if progress.finished {
                                (1.0, 0.0, 1.0, true)
                            } else {
                                child_animation_active = true;
                                // The scale rides the slot's own curve,
                                // unclamped like the slide: a spring's
                                // overshoot past the settled size is the
                                // point of the pop.
                                let scale = if animation.closing {
                                    1.0 - (1.0 - animation.scale_from) * progress.progress
                                } else {
                                    animation.scale_from
                                        + (1.0 - animation.scale_from) * progress.progress
                                };
                                if animation.closing {
                                    (
                                        1.0 - progress.content_mix.get(),
                                        animation.slide_pixels * progress.progress,
                                        scale,
                                        false,
                                    )
                                } else {
                                    // The open path rises: the frame starts
                                    // `slide_pixels` below its placement and
                                    // settles onto it, with the same curve as
                                    // its opacity.
                                    (
                                        progress.content_mix.get(),
                                        animation.slide_pixels * (1.0 - progress.progress),
                                        scale,
                                        false,
                                    )
                                }
                            }
                        });
                if finished && child_entry.animation.is_some() {
                    finished_animations.push(child_id);
                }
                // A rect tween draws the frame's box in the moving rect and
                // its settled content clipped to it.
                let reshape = child_entry.reshape.as_ref().and_then(|reshape| {
                    let progress = reshape.motion.sample(sample);
                    (!progress.finished).then(|| (&reshape.frame_box, child_entry.drawn_rect(sample)))
                });
                // A gliding selection draws the payload with its band moving.
                let glide = child_entry.glide.as_ref().filter(|glide| !glide.motion.sample(sample).finished);
                child_animation_active |= reshape.is_some() || glide.is_some();
                // A placement drift glides the frame from where the last
                // pass painted it to its placed position. While it runs,
                // the drawn origin is the interpolation; the placed
                // position is where it settles, reached with the speed the
                // popup had when the re-anchor interrupted it.
                let mut drawn_x = child_entry.abs_x;
                let mut drawn_y = child_entry.abs_y;
                if let Some(drift) = child_entry.drift.as_ref() {
                    let progress = drift.motion.sample(sample);
                    if progress.finished {
                        drift_finished = true;
                    } else {
                        child_animation_active = true;
                        drawn_x = drift.from_x + (drawn_x - drift.from_x) * progress.progress;
                        drawn_y = drift.from_y + (drawn_y - drift.from_y) * progress.progress;
                        drift_drawn.push((child_id, drawn_x, drawn_y, progress.rate));
                    }
                }
                let effective_alpha = alpha * child_entry.applied_frame_alpha;
                if effective_alpha <= 0.0 {
                    continue;
                }
                let romacs_display_protocol::PresentedClip::Rect(clip_in_root) =
                    child_entry.clip_in_root
                else {
                    continue;
                };
                (
                    glide.map_or(&child_entry.frame, |glide| &glide.frame),
                    drawn_x,
                    drawn_y,
                    clip_in_root,
                    effective_alpha,
                    offset_y,
                    reshape,
                    scale,
                )
            };
            let size = romacs_renderer_wgpu::SnapshotSize::new(content_size.0, content_size.1)
                .ok_or(super::surface::FrameRenderFailure::WindowNotReady)?;
            let prepare = |frame| {
                romacs_renderer_wgpu::renderer::PreparedChildFrame::new(
                    frame,
                    alpha,
                    size,
                    render.child_opacity_src.as_ref(),
                )
                .map_err(|error| {
                    tracing::error!(
                        ?error,
                        child_id,
                        "child preparation rejected; retrying without present"
                    );
                    super::surface::FrameRenderFailure::WindowNotReady
                })
            };
            let prepared = prepare(child_frame)?;
            // While a rect tween runs: the box at the drawn rect first, then
            // the content inside both its own border and the box's.
            let (boxed, clip_in_root) = match reshape {
                Some((frame_box, rect)) => {
                    let inset = |[x, y, w, h]: [f32; 4], b: f32| {
                        romacs_display_protocol::RootSurfaceRect::new(x + b, y + b + offset_y, (w - 2.0 * b).max(0.0), (h - 2.0 * b).max(0.0)).ok()
                    };
                    let border = child_frame.border_width;
                    let within = |a: Option<romacs_display_protocol::RootSurfaceRect>, b: Option<romacs_display_protocol::RootSurfaceRect>| {
                        a.zip(b).and_then(|(a, b)| a.try_intersection(b).ok().flatten())
                    };
                    // The box may be larger than the placed frame (a layer
                    // shrinking), so the root clips it, not the frame's own
                    // clip; the content stays inside both borders.
                    let root_clip = romacs_display_protocol::RootSurfaceRect::new(0.0, 0.0, frame.width, frame.height).ok();
                    let box_clip = within(inset(rect, 0.0), root_clip);
                    let content_clip = within(
                        within(inset(rect, border), Some(clip_in_root)),
                        inset([base_x, base_y, child_frame.width, child_frame.height], border),
                    );
                    let Some(content_clip) = content_clip else { continue };
                    (box_clip.map(|clip| (prepare(frame_box), rect, clip)), content_clip)
                }
                None => (None, clip_in_root),
            };
            let pointer_selection = pointer_appearance.selection_for(child_frame);
            if let Some(atlas) = render.compositor.glyph_atlas.as_mut() {
                atlas.set_current_frame_fonts(child_frame.font_bindings());
            }
            if dying {
                tracing::debug!(
                    parent_frame_id = render.emacs_frame_id,
                    frame_id = child_id,
                    alpha,
                    scale,
                    "child_frame_lifecycle: render_dying_child_frame"
                );
            } else {
                tracing::debug!(
                    parent_frame_id = render.emacs_frame_id,
                    frame_id = child_id,
                    x = base_x,
                    y = base_y + offset_y,
                    width = child_frame.width,
                    height = child_frame.height,
                    alpha,
                    scale,
                    glyphs = child_frame.glyphs.len(),
                    "child_frame_lifecycle: render_child_frame_start"
                );
            }
            if let Some((frame_box, rect, box_clip)) = boxed {
                renderer.render_child_frame_prepared(
                    surface_view,
                    frame_box?,
                    rect[0],
                    rect[1] + offset_y,
                    box_clip,
                    render.compositor.glyph_atlas.as_mut().unwrap(),
                    false,
                    None,
                    child_frame_style.corner_radius,
                    child_frame_style.shadow_enabled,
                    child_frame_style.shadow_layers,
                    child_frame_style.shadow_offset,
                    child_frame_style.shadow_opacity,
                    None,
                    1.0,
                    [rect[0], rect[1] + offset_y],
                );
            }
            renderer.render_child_frame_prepared(
                surface_view,
                prepared,
                base_x,
                base_y + offset_y,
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
                scale,
                // The scale anchors at the frame's drawn top-left, so the
                // picture grows outward from the point that anchored it.
                [base_x, base_y + offset_y],
            );
            if !dying {
                tracing::debug!(
                    parent_frame_id = render.emacs_frame_id,
                    frame_id = child_id,
                    "child_frame_lifecycle: render_child_frame_done"
                );
            }
        }
        Ok(())
    });
    // Restore the root font bindings even when a later child fails preparation.
    if let Some(atlas) = render.compositor.glyph_atlas.as_mut() {
        atlas.set_current_frame_fonts(frame.font_bindings());
    }
    result?;
    // The pass reports continued animation the only way it may: by marking
    // the frame dirty, so the scheduler asks for another one. Finished dying
    // frames are pruned afterwards, on the same sample they were drawn with.
    if child_animation_active || render.compositor.renderer_effects.needs_redraw() {
        render.mark_dirty();
    }
    for frame_id in finished_animations {
        render
            .compositor
            .child_frames
            .clear_finished_animation(frame_id);
    }
    for (frame_id, x, y, rate) in drift_drawn {
        render
            .compositor
            .child_frames
            .record_drift_drawn(frame_id, x, y, rate);
    }
    if drift_finished && render.compositor.child_frames.clear_finished_drifts(sample) {
        // The popup reached its anchor. The retained texture was frozen
        // mid-drift at an interpolated origin -- bump the generation so the
        // next eligible frame rebuilds it with the popup settled, and one
        // more repaint actually shows that.
        render.compositor.current_scene_generation =
            crate::render_thread::frame_state::next_scene_generation();
        render.mark_dirty();
    }
    if render.compositor.child_frames.has_dying()
        && render.compositor.child_frames.prune_dying(sample)
    {
        // The corpse just left the list, but its last drawn pixels are on
        // screen and the standing demand retracts with it. One more repaint
        // is what actually clears them; without it the dismissed popup's
        // area freezes at whatever the final fade frame showed.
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
