//! The draw order for one frame.
//!
//! Owns: the *sequence*, and only the sequence — acquire the surface, pick a
//! composition strategy, draw through it, and return a
//! [`RenderedFrameSurface`] for `present` to hand to the platform. Each phase
//! lives in a submodule with its own charter:
//!
//! - `surface` — getting the swapchain texture, and naming how that fails.
//! - `composition_targets` — the offscreen textures a frame composes through.
//! - `retained_static`, `full_render` — the two composition strategies: the
//!   compositor-only fast path, and the one that runs the glyph pipeline.
//! - `scene` — the editor's own picture: glyphs, child frames, content overlays.
//! - `panes` — owners' pane pictures over the root's glyphs.
//! - `chrome` — the window-level overlays drawn over it.
//! - `present` — handing the result to the platform and publishing what it
//!   says about the screen.
//!
//! Must not: know how any single phase draws. When a body here grows past
//! "call the phase, check the outcome", it belongs in a phase.
//!
//! Two orderings are load-bearing, and each is commented where it happens
//! because the `?` between them is what makes it matter:
//!
//! 1. The frame itself is materialized *after* the surface is acquired.
//!    Acquisition has several early returns, so taking the frame first is work
//!    thrown away outright on any lost, outdated or occluded surface.
//! 2. The continuity drain runs *after* the surface-loss paths — it is in
//!    `full_render::drain_continuity`, below every `?` here. An observation
//!    dropped on one of those returns would be lost with no later chance to
//!    read it.
//!
//! Both are enforced by [`surface::SurfaceAcquired`], which only
//! `surface::acquire_current_texture` can construct and which both phases
//! require. Moving one of them above acquisition does not compile.

pub(in crate::render_thread) mod chrome;
mod composition_targets;
mod full_render;
mod panes;
mod present;
pub(in crate::render_thread) mod retained_static;
mod scene;
pub(in crate::render_thread) mod surface;

use self::surface::FrameRenderFailure;
use super::RenderApp;
use super::frame_windows::{
    FrameLifecycle, GuiFrameNativeWindowState, GuiFrameRenderState, GuiFrameWindowState,
};
use super::state::{ChildFrameStyle, ToolbarResources};
use romacs_display_protocol::types::DisplayFrameId;
use romacs_renderer_wgpu::{SnapshotSize, WgpuRenderer};

/// A frame drawn and ready to present.
struct RenderedFrameSurface {
    output: wgpu::SurfaceTexture,
    frame: std::sync::Arc<romacs_display_protocol::frame_glyphs::FrameGlyphBuffer>,
    /// What the composed picture holds of the native models (design §6.2).
    models: super::models::ModelPicture,
}

/// The inputs one frame's content draw needs that are fixed for the whole
/// frame, whichever composition strategy runs.
///
/// Bundled rather than threaded positionally because two of the fields have
/// the same type and different scope — `root_animated_cursor` is
/// `animated_cursor` filtered to the root frame — and a positional list makes
/// swapping them trivially easy to write and impossible to see. The flag that
/// genuinely differs per call, `cursor_visible`, stays an explicit argument
/// for the same reason: it is the choice, not the context.
struct FrameDrawInputs<'a> {
    present_mapping: romacs_display_protocol::PresentMapping,
    root_animated_cursor: Option<romacs_display_protocol::types::AnimatedCursor>,
    animated_cursor: Option<romacs_display_protocol::types::AnimatedCursor>,
    child_frame_style: &'a ChildFrameStyle,
    scroll_indicators_enabled: bool,
    toolbar: &'a ToolbarResources,
    /// What every native model's texture shows for this frame.
    models: &'a super::models::ModelPicture,
}

#[allow(clippy::too_many_arguments)]
fn render_frame_window_contents(
    renderer: &mut WgpuRenderer,
    native: &GuiFrameNativeWindowState,
    render: &mut GuiFrameRenderState,
    surface_view: &wgpu::TextureView,
    frame: &romacs_display_protocol::frame_glyphs::FrameGlyphBuffer,
    inputs: &FrameDrawInputs<'_>,
    cursor_visible: bool,
) -> Result<(), FrameRenderFailure> {
    scene::render_frame_root_glyphs(
        renderer,
        render,
        surface_view,
        frame,
        inputs.present_mapping,
        cursor_visible,
        inputs.root_animated_cursor,
    );
    // Owners' panes, over the root and under its children and overlays.
    let panes_animating = panes::render_pane_layers(renderer, render, surface_view, frame, native.content_size())?;
    let _non_root = romacs_renderer_wgpu::diagnostics::Span::new(
        romacs_display_protocol::present_trace::Stage::NonRootStart,
        romacs_display_protocol::present_trace::Stage::NonRootEnd,
        render.emacs_frame_id,
        frame.presentation_id,
    );
    let still_active = render.compositor.renderer_effects.needs_redraw() || panes_animating;

    chrome::render_frame_window_overlays_with_toolbar_resources(
        renderer,
        native,
        render,
        surface_view,
        frame,
        cursor_visible,
        inputs.animated_cursor,
        inputs.child_frame_style,
        inputs.scroll_indicators_enabled,
        inputs.toolbar,
    )?;
    if still_active {
        render.mark_dirty();
    }
    Ok(())
}

fn composition_surface(
    render: &mut GuiFrameRenderState,
    surface_state: romacs_display_protocol::SurfaceState,
) -> Result<romacs_display_protocol::DrawableSurface, FrameRenderFailure> {
    // Native readiness precedes editor-content and scratch-admission checks.
    render.set_surface_state(surface_state);
    if matches!(
        surface_state,
        romacs_display_protocol::SurfaceState::Suspended
    ) {
        return Err(FrameRenderFailure::WindowNotReady);
    }
    render
        .present_mapping()
        .map(|mapping| mapping.surface())
        .ok_or(FrameRenderFailure::AwaitingContent)
}

#[allow(clippy::too_many_arguments)]
fn render_frame_window_contents_to_surface(
    renderer: &mut WgpuRenderer,
    window_state: &mut GuiFrameWindowState,
    child_frame_style: &ChildFrameStyle,
    scroll_indicators_enabled: bool,
    toolbar: &ToolbarResources,
    extra_line_spacing: f32,
    extra_letter_spacing: f32,
    compositor_only_hint: bool,
    render_policy: &crate::render_thread::render_quality::RenderQualityPolicy,
    device_lost: &mut crate::render_thread::device_loss::DeviceLossDetector,
    models: &super::models::ModelPicture,
) -> Result<RenderedFrameSurface, FrameRenderFailure> {
    // Reserve interactive child composition before acquiring a swapchain,
    // sampling motion, publishing projections or consuming presentation hints.
    let FrameLifecycle::Active { native, .. } = &window_state.lifecycle else {
        return Err(FrameRenderFailure::WindowNotReady);
    };
    let surface = composition_surface(&mut window_state.render, native.surface_state())?;
    if !window_state.render.has_current_frame() {
        return Err(FrameRenderFailure::AwaitingContent);
    }
    let feature_plan = render_policy.plan_frame(renderer.has_frame_post());
    let targets = composition_targets::prepare_frame_targets_for_scene(
        renderer,
        &mut window_state.render,
        surface,
        &feature_plan,
        compositor_only_hint,
    )?;
    window_state.render.child_opacity_src = targets.picture;
    let result = render_frame_window_contents_reserved(
        renderer,
        window_state,
        child_frame_style,
        scroll_indicators_enabled,
        toolbar,
        extra_line_spacing,
        extra_letter_spacing,
        compositor_only_hint,
        feature_plan,
        device_lost,
        targets.native,
        models,
    );
    window_state.render.child_opacity_src = None;
    result
}

#[allow(clippy::too_many_arguments)]
fn render_frame_window_contents_reserved(
    renderer: &mut WgpuRenderer,
    window_state: &mut GuiFrameWindowState,
    child_frame_style: &ChildFrameStyle,
    scroll_indicators_enabled: bool,
    toolbar: &ToolbarResources,
    extra_line_spacing: f32,
    extra_letter_spacing: f32,
    compositor_only_hint: bool,
    feature_plan: crate::render_thread::render_quality::RenderFeaturePlan,
    device_lost: &mut crate::render_thread::device_loss::DeviceLossDetector,
    native_content: Option<romacs_renderer_wgpu::SnapshotLease>,
    models: &super::models::ModelPicture,
) -> Result<RenderedFrameSurface, FrameRenderFailure> {
    let render = &mut window_state.render;
    let native = match &mut window_state.lifecycle {
        FrameLifecycle::Active { native, .. } => native,
        _ => return Err(FrameRenderFailure::WindowNotReady),
    };
    let surface_state = native.surface_state();
    render.set_surface_state(surface_state);
    if matches!(
        surface_state,
        romacs_display_protocol::SurfaceState::Suspended
    ) {
        return Err(FrameRenderFailure::WindowNotReady);
    }
    RenderApp::begin_fps_cpu_span(&mut render.overlays.fps);
    RenderApp::update_fps_counter(&mut render.overlays.fps, renderer.frame_sample());

    // A blinked-off cursor keeps its target (the IME's anchor) but paints
    // nothing, effects included.
    let animated_cursor = render.cursor.animated_cursor().filter(|_| !RenderApp::cursor_blinked_off(render));
    let root_animated_cursor = animated_cursor.filter(|cursor| {
        cursor.frame_id == DisplayFrameId::new(render.emacs_frame_id)
    });
    // The slide animation is composed at draw time: emit_cursor_visual reads
    // the interpolated rect from animated_cursor for the active window's
    // cursor. The frame's stored cursor geometry is no longer mutated here,
    // so the materialized frame stays a pure function of the layout snapshot.

    // Targets were admitted without draining the retained frame or continuity.
    // Validate geometry before acquisition; obscured content is not drawable.
    let native_mapping = render
        .present_mapping()
        .ok_or(FrameRenderFailure::AwaitingContent)?;
    let content_surface = native_mapping
        .surface()
        .content_surface()
        .ok_or(FrameRenderFailure::WindowNotReady)?;

    let present_mapping = romacs_display_protocol::PresentMapping::top_left_clip(
        content_surface,
        romacs_display_protocol::PresentationExtent::new(
            native_mapping.presentation(),
            native_mapping.content_logical_size(),
        ),
    );
    let surface = native
        .surface
        .as_ref()
        .ok_or(FrameRenderFailure::WindowNotReady)?;
    let surface::AcquiredSurface { output, acquired } = {
        let _acquire = romacs_renderer_wgpu::diagnostics::Span::new(
            romacs_display_protocol::present_trace::Stage::AcquireStart,
            romacs_display_protocol::present_trace::Stage::AcquireEnd,
            render.emacs_frame_id,
            present_mapping.presentation(),
        );
        romacs_display_protocol::meter::spent(crate::render_thread::frame_cost::ACQUIRE, || {
            surface::acquire_current_texture(surface, device_lost, render.emacs_frame_id)
        })?
    };

    let mut frame = render
        .take_current_frame_for_render(&acquired)
        .ok_or(FrameRenderFailure::AwaitingContent)?;
    romacs_display_protocol::present_trace::record(
        romacs_display_protocol::present_trace::Stage::RenderStart,
        render.emacs_frame_id,
        frame.presentation_id,
    );
    render.begin_presentable_render();
    if extra_line_spacing != 0.0 || extra_letter_spacing != 0.0 {
        let frame = std::sync::Arc::make_mut(&mut frame);
        // Moved glyphs are no longer the layout's (see `layout_identity`).
        frame.layout_identity = 0;
        RenderApp::apply_extra_spacing(
            &mut frame.glyphs,
            &mut frame.window_cursors,
            extra_line_spacing,
            extra_letter_spacing,
        );
    }

    let native_surface_view = output
        .texture
        .create_view(&wgpu::TextureViewDescriptor::default());
    let surface_view = native_content
        .as_ref()
        .map_or_else(|| native_surface_view.clone(), |lease| lease.view().clone());
    let native_placement = native_content
        .as_ref()
        .map(|content| {
            romacs_renderer_wgpu::renderer::NativeContentPlacement::new(
                romacs_renderer_wgpu::renderer::RenderTarget::new(
                    &native_surface_view,
                    native_mapping.surface(),
                ),
                content,
            )
        })
        .transpose()
        .map_err(|error| {
            tracing::error!(?error, "native content placement rejected");
            FrameRenderFailure::WindowNotReady
        })?;
    // Full-frame post shader: compose the ENTIRE frame (content,
    // overlays, cursor) into an intermediate texture and
    // shade it into the swapchain as the LAST step, so every present is
    // uniformly post-processed (Ghostty semantics — cursor included) and
    // partial-damage frames cannot mix shaded and unshaded regions.
    let surface_size = SnapshotSize::new(native.content_size().0, native.content_size().1);
    let frame_post_src = feature_plan
        .apply_frame_post
        .then(|| {
            surface_size
                .and_then(|size| composition_targets::ensure_frame_post_src(renderer, render, size))
        })
        .flatten();
    let frame_post_active = frame_post_src.is_some();
    let composition_view = frame_post_src.unwrap_or_else(|| surface_view.clone());
    let old_scale_factor = renderer.scale_factor();
    let old_width = renderer.width();
    let old_height = renderer.height();
    renderer.set_scale_factor(native.scale_factor as f32);
    renderer.resize(native.content_size().0, native.content_size().1);
    composition_targets::report_unpooled_gpu_textures(renderer, render);

    let inputs = FrameDrawInputs {
        present_mapping,
        root_animated_cursor,
        animated_cursor,
        child_frame_style,
        scroll_indicators_enabled,
        toolbar,
        models,
    };

    // The retained-static fast path is a whole composition strategy; it
    // owns its own eligibility rule and its own draw. What the draw order
    // keeps is the decision to take it and the tail every strategy shares.
    // Read once, so the composite and the frame-post step provably see one
    // value.
    let mouse_pos = render
        .root_frame_point_from_surface(render.mouse_pos.0, render.mouse_pos.1)
        .unwrap_or((-1.0, -1.0));
    if retained_static::is_eligible(compositor_only_hint, render) {
        let hovered_scroll_bar = render.hovered_scroll_bar(&frame);
        let draw_result = retained_static::draw(
            renderer,
            native,
            render,
            &composition_view,
            &frame,
            &inputs,
            hovered_scroll_bar,
        );
        let models = match draw_result {
            Ok(models) => models,
            Err(error) => {
                // Submit what was drawn into `output` before it is dropped.
                renderer.flush_frame_submission();
                renderer.set_scale_factor(old_scale_factor);
                renderer.resize(old_width, old_height);
                render.mark_dirty();
                return Err(error);
            }
        };
        let _non_root = romacs_renderer_wgpu::diagnostics::Span::new(
            romacs_display_protocol::present_trace::Stage::NonRootStart,
            romacs_display_protocol::present_trace::Stage::NonRootEnd,
            render.emacs_frame_id,
            frame.presentation_id,
        );
        if frame_post_active {
            renderer.frame_post_to_view(
                &composition_view,
                &surface_view,
                native.content_size().0,
                native.content_size().1,
                mouse_pos,
            );
        }
        render.finish_pointer_paint_render();
        if let Some(placement) = native_placement {
            renderer.place_native_content_with_opacity(
                placement,
                frame.background,
                render.applied_frame_alpha,
            );
        }
        renderer.set_scale_factor(old_scale_factor);
        renderer.resize(old_width, old_height);
        return Ok(RenderedFrameSurface { output, frame, models });
    }

    let draw_result = full_render::onto_target(
        &acquired,
        renderer,
        native,
        render,
        &composition_view,
        &frame,
        &inputs,
        feature_plan.accept_derived_effects,
    );
    if let Err(error) = draw_result {
        // Submit what was drawn into `output` before it is dropped.
        renderer.flush_frame_submission();
        renderer.set_scale_factor(old_scale_factor);
        renderer.resize(old_width, old_height);
        render.mark_dirty();
        return Err(error);
    }

    // A full composition replaces the whole picture: it holds exactly the
    // models its glyph passes (root and child frames) composited now, so a
    // fully clipped glyph pictures nothing.
    let models = super::models::picture_of(renderer.take_drawn_surfaces(), models);

    let _non_root = romacs_renderer_wgpu::diagnostics::Span::new(
        romacs_display_protocol::present_trace::Stage::NonRootStart,
        romacs_display_protocol::present_trace::Stage::NonRootEnd,
        render.emacs_frame_id,
        frame.presentation_id,
    );
    if frame_post_active {
        renderer.frame_post_to_view(
            &composition_view,
            &surface_view,
            native.content_size().0,
            native.content_size().1,
            mouse_pos,
        );
    }
    render.finish_pointer_paint_render();
    if let Some(placement) = native_placement {
        renderer.place_native_content_with_opacity(
            placement,
            frame.background,
            render.applied_frame_alpha,
        );
    }
    renderer.set_scale_factor(old_scale_factor);
    renderer.resize(old_width, old_height);
    Ok(RenderedFrameSurface { output, frame, models })
}

#[cfg(test)]
#[path = "tests/render_pass_test.rs"]
mod tests;
