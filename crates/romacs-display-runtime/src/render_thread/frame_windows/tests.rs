use super::*;
use romacs_display_protocol::frame_glyphs::{
    BufferTransitionTarget, ContentTransitionHint, CursorStyle, DisplaySlotId,
    FrameGlyphBuffer, PresentedWindowRegions, WindowCursor,
};
use crate::host_types::GuiFrameGeometryHints;
use crate::render_thread::cursor::CursorTarget;
use romacs_display_protocol::types::Color;

#[test]
fn deferred_gui_native_ready_requires_realized_frame() {
    let mut windows = GuiFrameWindowManager::new();
    windows.await_ready(42, 1);
    assert!(matches!(windows.take_answers()[..], [(1, Err(_))]));
    windows.request_create(43, 320, 200, "deferred".into(), default_geometry_hints());
    windows.await_ready(43, 2);
    assert!(windows.take_answers().is_empty(), "answered once the window is made");
    windows.pending_creates.clear(); // Native constructor failed: no realized window.
    windows.settle_ready_replies();
    assert!(matches!(windows.take_answers()[..], [(2, Err(_))]));
    assert!(windows.ready_replies.is_empty());
}

#[test]
fn deferred_gui_pending_ready_is_cancelled_on_connection_shutdown() {
    let mut windows = GuiFrameWindowManager::new();
    windows.request_create(43, 320, 200, "deferred".into(), default_geometry_hints());
    windows.await_ready(43, 1);
    windows.destroy_all();
    assert!(matches!(windows.take_answers()[..], [(1, Err(_))]), "its waiter hears of it at once");
    assert!(windows.pending_creates.is_empty());
}

// =======================================================================
// Helper: create a FrameGlyphBuffer with specified identity fields
// =======================================================================

fn default_geometry_hints() -> GuiFrameGeometryHints {
    GuiFrameGeometryHints {
        base_width: 24,
        base_height: 16,
        min_width: 24,
        min_height: 16,
        width_inc: 8,
        height_inc: 16,
    }
}

#[test]
fn gui_text_input_policy_enables_native_ime_on_window_creation() {
    let policy = NativeTextInputPolicy::for_gui_frame();

    assert!(policy.ime_allowed_on_create);
    assert_eq!(
        policy.initial_cursor_area,
        ImeCursorArea {
            x: 0,
            y: 0,
            width: 1,
            height: 1,
        }
    );
}


#[test]
fn child_focus_opacity_invalidates_retained_scene_without_new_payload() {
    let mut render = GuiFrameRenderState::new_without_device(
        0x42,
        false,
        romacs_display_protocol::frame_time::observe_platform_now(),
    );
    let root = make_frame(0x42, 0);
    render.set_current_frame(Some(root), Default::default(), Default::default());
    let mut child = FrameGlyphBuffer::with_size(96.0, 64.0);
    child.set_frame_identity(
        romacs_display_protocol::DisplayFrameId::new(0x43),
        romacs_display_protocol::DisplayFrameId::new(0x42),
        0.0,
        0.0,
        1,
        false,
        0.0,
        Color::BLACK,
        false,
        1.0,
    );
    child.frame_alpha = [0.8, 0.4];
    let mut controls = crate::thread_comm::FrameOpacityState::default();
    controls.accept(0x42, [-1.0; 2], 0.2);
    controls.accept(0x43, [0.8, 0.4], 0.2);
    controls.set_redirects(vec![(0x42, Some(0x43))]);
    assert!(render.compositor.child_frames.update_frame(child));
    controls.focus(0x42, true);
    render.apply_frame_opacity(&controls);
    assert_eq!(
        render.compositor.child_frames.frames[&0x43].applied_frame_alpha,
        0.8
    );
    let cached_active_generation = render.compositor.current_scene_generation;
    controls.focus(0x42, false);
    render.apply_frame_opacity(&controls);
    assert_eq!(
        render.compositor.child_frames.frames[&0x43].applied_frame_alpha,
        0.4
    );
    assert_ne!(
        render.compositor.current_scene_generation,
        cached_active_generation
    );
    let inactive_generation = render.compositor.current_scene_generation;
    // The first full repaint and the following compositor-only repaint call
    // the same selector, without replacing the evaluator payload. Neither can
    // validate a retained texture carrying the old active generation.
    controls.focus(0x42, false);
    render.apply_frame_opacity(&controls);
    controls.focus(0x42, false);
    render.apply_frame_opacity(&controls);
    assert_eq!(
        render.compositor.current_scene_generation,
        inactive_generation
    );
    assert_ne!(
        render.compositor.current_scene_generation,
        cached_active_generation
    );
    controls.focus(0x42, true);
    render.apply_frame_opacity(&controls);
    assert_eq!(
        render.compositor.child_frames.frames[&0x43].applied_frame_alpha,
        0.8
    );
    assert_ne!(
        render.compositor.current_scene_generation,
        inactive_generation
    );
    controls.accept(0x43, [-1.0; 2], 0.2);
    let last = render.compositor.current_scene_generation;
    controls.focus(0x42, false);
    render.apply_frame_opacity(&controls);
    controls.focus(0x42, true);
    render.apply_frame_opacity(&controls);
    assert_eq!(
        render.compositor.child_frames.frames[&0x43].applied_frame_alpha,
        0.8
    );
    assert_eq!(render.compositor.current_scene_generation, last);
}

#[test]
fn gnu_frame_alpha_focus_and_nil_retains_last_native_opacity() {
    let mut render = GuiFrameRenderState::new_without_device(
        0x42,
        false,
        romacs_display_protocol::frame_time::observe_platform_now(),
    );
    let mut controls = crate::thread_comm::FrameOpacityState::default();
    controls.accept(0x42, [0.8, 0.4], 0.2);
    controls.focus(0x42, true);
    render.apply_frame_opacity(&controls);
    assert_eq!(render.applied_frame_alpha, 0.8);
    controls.focus(0x42, false);
    render.apply_frame_opacity(&controls);
    assert_eq!(render.applied_frame_alpha, 0.4);
    controls.accept(0x42, [-1.0; 2], 0.2);
    controls.focus(0x42, true);
    render.apply_frame_opacity(&controls);
    assert_eq!(render.applied_frame_alpha, 0.4);
    controls.accept(0x42, [1.0; 2], 0.2);
    controls.focus(0x42, false);
    render.apply_frame_opacity(&controls);
    assert_eq!(render.applied_frame_alpha, 1.0);
}

fn make_frame(frame_id: u64, parent_id: u64) -> FrameGlyphBuffer {
    let mut buf = FrameGlyphBuffer::with_size(800.0, 600.0);
    buf.set_frame_identity(
        romacs_display_protocol::types::DisplayFrameId::new(frame_id),
        romacs_display_protocol::types::DisplayFrameId::new(parent_id),
        0.0,
        0.0,
        0,
        false,
        0.0,
        Color::BLACK,
        false,
        1.0,
    );
    buf
}



#[test]
fn root_present_mapping_refreshes_on_surface_and_presentation_edges() {
    let mut render = GuiFrameRenderState::new_without_device(
        0x42,
        false,
        romacs_display_protocol::frame_time::observe_platform_now(),
    );
    let initial_surface =
        SurfaceState::from_device_size(1162, 1194, DeviceScale::new(1.75).unwrap()).unwrap();
    render.set_surface_state(initial_surface);
    assert!(render.present_mapping().is_none());

    let mut stale = FrameGlyphBuffer::with_size(664.0, 682.0);
    stale.presentation_id = PresentationId::new(5);
    render.set_current_frame(Some(stale), Default::default(), Default::default());
    let initial = render.present_mapping().unwrap();
    assert_eq!(initial.presentation(), PresentationId::new(5));
    assert_eq!(initial.surface_logical_size().width(), 664.0);

    let maximized =
        SurfaceState::from_device_size(3456, 2125, DeviceScale::new(1.75).unwrap()).unwrap();
    render.set_surface_state(maximized);
    let stale_on_maximized = render.present_mapping().unwrap();
    assert_eq!(stale_on_maximized.presentation(), PresentationId::new(5));
    assert!((stale_on_maximized.surface_logical_size().width() - 1974.8572).abs() < 0.001);
    assert_eq!(
        stale_on_maximized.visible_content_rect().unwrap().width(),
        664.0
    );

    let mut fresh = FrameGlyphBuffer::with_size(1974.8572, 1214.2858);
    fresh.presentation_id = PresentationId::new(6);
    render.set_current_frame(Some(fresh), Default::default(), Default::default());
    let fresh_on_maximized = render.present_mapping().unwrap();
    assert_eq!(fresh_on_maximized.presentation(), PresentationId::new(6));
    assert!((fresh_on_maximized.visible_content_rect().unwrap().width() - 1974.8572).abs() < 0.001);
}

#[test]
fn suspended_surface_cannot_retain_a_drawable_present_mapping() {
    let mut render = GuiFrameRenderState::new_without_device(
        0x42,
        false,
        romacs_display_protocol::frame_time::observe_platform_now(),
    );
    let mut frame = FrameGlyphBuffer::with_size(800.0, 600.0);
    frame.presentation_id = PresentationId::new(7);
    render.set_current_frame(Some(frame), Default::default(), Default::default());
    render.set_surface_state(
        SurfaceState::from_device_size(800, 600, DeviceScale::new(1.0).unwrap()).unwrap(),
    );
    assert!(render.present_mapping().is_some());

    render.set_surface_state(
        SurfaceState::from_device_size(0, 600, DeviceScale::new(1.0).unwrap()).unwrap(),
    );
    assert!(render.present_mapping().is_none());
}

#[test]
fn zero_size_observation_stays_suspended_after_scale_refresh() {
    let mut window = GuiFrameWindowState {
        pending_scale_factor: None,
        lifecycle: FrameLifecycle::Pending {
            width: 800,
            height: 600,
            scale_factor: 1.0,
            mouse_hidden_for_typing: false,
            ime_enabled: false,
            last_ime_cursor_area: None,
            chrome: Default::default(),
            geometry_hints: None,
        },
        render: GuiFrameRenderState::new_without_device(
            42,
            false,
            romacs_display_protocol::frame_time::observe_platform_now(),
        ),
    };
    window.render.set_current_frame(
        Some(FrameGlyphBuffer::with_size(800.0, 600.0)),
        Default::default(),
        Default::default(),
    );
    assert!(matches!(
        window.observe_surface_size(800, 600),
        SurfaceState::Drawable(_)
    ));
    assert_eq!(window.observe_surface_size(0, 600), SurfaceState::Suspended);
    assert_eq!(window.lifecycle.native_size(), (0, 600));
    window.set_scale_factor(2.0);
    assert!(window.render.present_mapping().is_none());
    assert!(matches!(
        window.observe_surface_size(800, 600),
        SurfaceState::Drawable(_)
    ));
    assert!(window.render.present_mapping().is_some());
}

fn set_parent_offset(frame: &mut FrameGlyphBuffer, x: f32, y: f32) {
    let placement = frame.frame_placement;
    frame.frame_placement = romacs_display_protocol::PresentedFramePlacement::new(
        placement.frame(),
        placement.presentation(),
        placement.parent(),
        romacs_display_protocol::ParentFrameRect::new(x, y, frame.width, frame.height).unwrap(),
        placement.z_order(),
    );
}

fn install_pointer_region(
    frame: &mut FrameGlyphBuffer,
    interaction: Option<romacs_display_protocol::InteractionId>,
    visual: bool,
) {
    use romacs_display_protocol::{
        FaceId, FrameRect, PointerAppearanceId, PointerDrawMode, PresentedPaintSpan,
        PresentedPointerAppearance, PresentedPointerRegion, PresentedPrimitiveKind,
        PresentedRegionId, PresentedRegionKind,
    };

    let appearance = visual.then(|| {
        let face = FaceId::new(7);
        frame.set_face(
            face,
            Color::WHITE,
            None,
            400,
            false,
            0,
            None,
            0,
            None,
            0,
            None,
        );
        frame.add_char('x', 0.0, 0.0, 10.0, 10.0, 8.0, false);
        PresentedPointerAppearance::new(
            vec![PresentedPaintSpan::new(
                PresentedPrimitiveKind::Glyph,
                0,
                1,
                FrameRect::new(0.0, 0.0, 20.0, 20.0).unwrap(),
            )],
            PointerDrawMode::Face(face),
            PointerDrawMode::Face(face),
        )
    });
    frame
        .install_presented_pointer(
            vec![PresentedPointerRegion::new_owned(
                PresentedRegionId::new(None, PresentedRegionKind::TabBar),
                FrameRect::new(0.0, 0.0, 20.0, 20.0).unwrap(),
                interaction,
                appearance
                    .as_ref()
                    .map(|_| PointerAppearanceId::try_from(0usize).unwrap()),
            )],
            appearance.into_iter().collect(),
        )
        .unwrap();
    frame
        .install_presented_hit_index(
            romacs_display_protocol::PresentedHitIndex::from_parts(
                frame.presentation_id,
                vec![romacs_display_protocol::PresentedHitRegion::new(
                    None,
                    romacs_display_protocol::PresentedRegionKind::TabBar,
                    romacs_display_protocol::FrameRect::new(0.0, 0.0, 20.0, 20.0).unwrap(),
                    0,
                )],
                vec![],
            )
            .unwrap(),
        )
        .unwrap();
}

fn make_test_device() -> Option<wgpu::Device> {
    romacs_renderer_wgpu::gpu_policy::test_gpu::device(&wgpu::DeviceDescriptor {
        label: Some("frame windows test device"),
        ..Default::default()
    })
    .map(|(device, _queue)| device)
}

#[test]
fn secondary_frame_cursor_target_uses_top_level_frame_identity() {
    let mut frame = make_frame(0x42, 0);
    frame.set_phys_cursor(romacs_display_protocol::frame_glyphs::PhysCursor {
        window_id: romacs_display_protocol::types::DisplayWindowId::new(7),
        charpos: 0,
        row: 0,
        col: 0,
        slot_id: romacs_display_protocol::frame_glyphs::DisplaySlotId {
            window_id: romacs_display_protocol::types::DisplayWindowId::new(7),
            row: 0,
            col: 0,
        },
        x: 10.0,
        y: 20.0,
        width: 8.0,
        height: 16.0,
        ascent: 12.0,
        style: CursorStyle::Bar(2.0),
        color: Color::WHITE,
        cursor_fg: Color::BLACK,
    });

    let target = GuiFrameWindowManager::cursor_target_for_frame(0x42, &frame).expect("cursor");

    assert_eq!(target.frame_id, 0x42);
    assert_eq!(target.window_id, 7);
    assert_eq!(target.x, 10.0);
}

#[test]
fn secondary_frame_cursor_state_clears_when_no_target_remains() {
    let mut state = crate::render_thread::cursor::CursorState::new(
        romacs_display_protocol::frame_time::observe_platform_now(),
    );
    state.set_target(
        crate::render_thread::cursor::CursorTarget::new(7, (10.0, 20.0, 8.0, 16.0), CursorStyle::Bar(2.0), 0x42),
        romacs_display_protocol::frame_time::observe_platform_now(),
    );

    state.clear_target();

    assert!(state.target_cloned().is_none());
    assert!(!state.is_animating());
}

#[test]
fn frame_render_state_syncs_visual_cursor_config_from_defaults() {
    let Some(device) = make_test_device() else {
        return;
    };
    let mut render = GuiFrameRenderState::new(
        0x42,
        &device,
        1.0,
        false,
        romacs_display_protocol::frame_time::observe_platform_now(),
    );
    render.compositor.visual_cursors.insert(7, {
        let mut cursor = crate::render_thread::cursor::CursorState::new(
            romacs_display_protocol::frame_time::observe_platform_now(),
        );
        cursor.set_target(
            CursorTarget::new(7, (1.0, 2.0, 3.0, 4.0), CursorStyle::Bar(1.0), 0x42),
            romacs_display_protocol::frame_time::observe_platform_now(),
        );
        cursor
    });
    let mut defaults = crate::render_thread::cursor::CursorState::new(
        romacs_display_protocol::frame_time::observe_platform_now(),
    );
    defaults.anim_enabled = false;
    defaults.trail_size = 17.0;
    defaults.size_transition_enabled = false;

    render.sync_cursor_config(&defaults, true);

    let visual = render
        .compositor
        .visual_cursors
        .get(&7)
        .expect("visual cursor");
    assert!(!render.cursor.anim_enabled);
    assert!(!visual.anim_enabled);
    assert_eq!(visual.trail_size, 17.0);
    assert!(!visual.size_transition_enabled);
    assert!(render.compositor.dirty);
}

#[test]
fn dirty_render_state_without_current_frame_is_not_presentable() {
    let Some(device) = make_test_device() else {
        return;
    };
    let mut render = GuiFrameRenderState::new(
        0x42,
        &device,
        1.0,
        false,
        romacs_display_protocol::frame_time::observe_platform_now(),
    );

    render.mark_dirty();

    assert!(render.compositor.dirty);
    assert!(
        !render.has_presentable_dirty_content(),
        "redraw scheduling must wait until a glyph frame exists"
    );
}

#[test]
fn dirty_render_state_with_current_frame_is_presentable() {
    let Some(device) = make_test_device() else {
        return;
    };
    let mut render = GuiFrameRenderState::new(
        0x42,
        &device,
        1.0,
        false,
        romacs_display_protocol::frame_time::observe_platform_now(),
    );

    render.set_current_frame(
        Some(make_frame(0x42, 0)),
        Default::default(),
        Default::default(),
    );
    render.mark_dirty();

    assert!(render.has_presentable_dirty_content());
}

#[test]
fn beginning_presentable_render_consumes_dirty_content() {
    let Some(device) = make_test_device() else {
        return;
    };
    let mut render = GuiFrameRenderState::new(
        0x42,
        &device,
        1.0,
        false,
        romacs_display_protocol::frame_time::observe_platform_now(),
    );

    render.set_current_frame(
        Some(make_frame(0x42, 0)),
        Default::default(),
        Default::default(),
    );
    render.mark_dirty();

    render.begin_presentable_render();

    assert!(!render.compositor.dirty);
    assert!(!render.has_presentable_dirty_content());

    render.mark_dirty();

    assert!(render.has_presentable_dirty_content());
}

#[test]
fn frame_render_state_applies_visual_cursor_animation_rects() {
    let Some(device) = make_test_device() else {
        return;
    };
    let mut render = GuiFrameRenderState::new(
        0x42,
        &device,
        1.0,
        false,
        romacs_display_protocol::frame_time::observe_platform_now(),
    );
    let mut frame = make_frame(0x42, 0);
    frame.window_cursors.push(WindowCursor {
        window_id: romacs_display_protocol::types::DisplayWindowId::new(-7),
        slot_id: DisplaySlotId::ZERO,
        x: 1.0,
        y: 2.0,
        width: 3.0,
        height: 4.0,
        style: CursorStyle::Hollow,
        color: Color::WHITE,
        cursor_fg: Color::BLACK,
        ascent: 0.0,
        active: false,
    });
    render.compositor.current_frame = Some(std::sync::Arc::new(frame));
    let mut visual = crate::render_thread::cursor::CursorState::new(
        romacs_display_protocol::frame_time::observe_platform_now(),
    );
    visual.set_target(
        CursorTarget::new(-7, (11.0, 12.0, 13.0, 14.0), CursorStyle::Hollow, 0x42),
        romacs_display_protocol::frame_time::observe_platform_now(),
    );
    render.compositor.visual_cursors.insert(-7, visual);

    render.apply_visual_cursor_animations();

    let cursor = &render
        .compositor
        .current_frame
        .as_ref()
        .unwrap()
        .window_cursors[0];
    assert_eq!(cursor.x, 11.0);
    assert_eq!(cursor.y, 12.0);
    assert_eq!(cursor.width, 13.0);
    assert_eq!(cursor.height, 14.0);
}

#[test]
fn frame_render_state_drains_transition_hints_once_and_shares_the_frame() {
    let mut frame = make_frame(0x42, 0);
    let region = PresentedWindowRegions {
        text_body: romacs_display_protocol::types::Rect::new(0.0, 0.0, 80.0, 80.0),
        ..PresentedWindowRegions::default()
    }
    .buffer_viewport()
    .unwrap();
    frame.add_transition_hint(ContentTransitionHint::BufferReplaced {
        target: BufferTransitionTarget::Window {
            window_id: romacs_display_protocol::types::DisplayWindowId::new(7),
            region,
        },
        intent: romacs_display_protocol::ContentTransitionIntent::Replace,
    });

    let mut stored = std::sync::Arc::new(frame);
    let (first, hints) = GuiFrameRenderState::take_frame_for_render(&mut stored);
    assert_eq!(hints.len(), 1);
    assert!(first.transition_hints.is_empty() && stored.transition_hints.is_empty(), "the hints are drained");
    assert!(std::sync::Arc::ptr_eq(&first, &stored), "the frame drawn is the frame held, not a copy");
    drop(first);

    let (second, hints) = GuiFrameRenderState::take_frame_for_render(&mut stored);
    assert!(hints.is_empty());
    assert!(std::sync::Arc::ptr_eq(&second, &stored));
}

#[test]
fn frame_render_state_remove_child_frame_marks_dirty_when_removed() {
    let Some(device) = make_test_device() else {
        return;
    };
    let mut render = GuiFrameRenderState::new(
        0x42,
        &device,
        1.0,
        false,
        romacs_display_protocol::frame_time::observe_platform_now(),
    );
    render.set_current_frame(
        Some(make_frame(0x42, 0)),
        Default::default(),
        Default::default(),
    );
    let mut child = make_frame(0x99, 0x42);
    set_parent_offset(&mut child, 10.0, 20.0);
    render.compositor.child_frames.update_frame(child);

    assert!(render.remove_child_frame(0x99));

    assert!(render.compositor.child_frames.frames.is_empty());
    assert!(render.compositor.dirty);
}

#[test]
fn displayed_presentations_include_root_and_children_for_atomic_retirement() {
    let Some(device) = make_test_device() else {
        return;
    };
    let mut render = GuiFrameRenderState::new(
        0x42,
        &device,
        1.0,
        false,
        romacs_display_protocol::frame_time::observe_platform_now(),
    );
    let mut root = make_frame(0x42, 0);
    root.presentation_id = romacs_display_protocol::frame_chrome::PresentationId::new(7);
    render.set_current_frame(Some(root), Default::default(), Default::default());
    let mut child = make_frame(0x99, 0x42);
    child.presentation_id = romacs_display_protocol::frame_chrome::PresentationId::new(8);
    render.compositor.child_frames.update_frame(child);

    assert_eq!(
        render.displayed_presentations(),
        std::collections::HashSet::from([7, 8])
    );
    assert_eq!(render.child_presentation(0x99), Some(8));
}

#[test]
fn presented_pointer_hit_selects_the_displayed_root_or_child_map_in_local_coordinates() {
    use romacs_display_protocol::{
        InteractionId, PointerAppearanceId, frame_chrome::PresentationId,
    };

    let mut render = GuiFrameRenderState::new_without_device(
        0x42,
        false,
        romacs_display_protocol::frame_time::observe_platform_now(),
    );
    let mut root = make_frame(0x42, 0);
    root.presentation_id = PresentationId::new(21);
    install_pointer_region(&mut root, None, true);
    render.set_current_frame(Some(root), Default::default(), Default::default());

    let mut child = make_frame(0x99, 0x42);
    child.presentation_id = PresentationId::new(22);
    set_parent_offset(&mut child, 100.0, 80.0);
    install_pointer_region(&mut child, Some(InteractionId::new(5)), false);
    assert!(render.update_child_frame(child));

    let root_hit = render
        .presented_pointer_hit(0x42, 5.0, 5.0)
        .unwrap()
        .expect("root visual-only hit");
    assert_eq!(root_hit.presentation(), PresentationId::new(21));
    assert_eq!(root_hit.interaction(), None);
    assert_eq!(
        root_hit.appearance_key().map(|key| key.appearance()),
        Some(PointerAppearanceId::try_from(0usize).unwrap())
    );

    let child_hit = render
        .presented_pointer_hit(0x99, 5.0, 5.0)
        .unwrap()
        .expect("child click-only local hit");
    assert_eq!(child_hit.presentation(), PresentationId::new(22));
    assert_eq!(child_hit.interaction(), Some(InteractionId::new(5)));
    assert_eq!(child_hit.appearance_key(), None);
    assert!(
        render
            .presented_pointer_hit(0x99, 105.0, 85.0)
            .unwrap()
            .is_none()
    );
}

#[test]
fn replacing_a_frame_clears_pointer_appearance_from_the_retired_presentation() {
    use crate::render_thread::state::{
        PresentedAppearanceKey, PresentedInteractionKey, PresentedPressCapture,
    };
    use romacs_display_protocol::{
        InteractionId, PointerAppearanceId, frame_chrome::PresentationId,
    };

    let mut render = GuiFrameRenderState::new_without_device(
        0x42,
        false,
        romacs_display_protocol::frame_time::observe_platform_now(),
    );
    let mut old = make_frame(0x42, 0);
    old.presentation_id = PresentationId::new(7);
    render.set_current_frame(Some(old), Default::default(), Default::default());
    render
        .pointer_appearance
        .hover(Some(PresentedAppearanceKey::new(
            PresentationId::new(7),
            PointerAppearanceId::try_from(2usize).unwrap(),
        )));
    render.pointer_appearance.press();
    let captured = PresentedInteractionKey::new(PresentationId::new(7), InteractionId::new(42));
    render.capture_presented(Some(captured));

    let mut replacement = make_frame(0x42, 0);
    replacement.presentation_id = PresentationId::new(8);
    render.set_current_frame(
        Some(replacement),
        Default::default(),
        Default::default(),
    );

    assert_eq!(render.pointer_appearance.active(), None);
    assert_eq!(render.pointer_appearance.pressed(), None);
    assert_eq!(
        render.presented_capture(),
        Some(PresentedPressCapture::new(Some(captured))),
        "frame replacement retires visual state but keeps input capture until release"
    );
}

#[test]
fn replacing_or_removing_a_child_clears_only_its_pointer_appearance() {
    use crate::render_thread::state::PresentedAppearanceKey;
    use romacs_display_protocol::{PointerAppearanceId, frame_chrome::PresentationId};

    let mut render = GuiFrameRenderState::new_without_device(
        0x42,
        false,
        romacs_display_protocol::frame_time::observe_platform_now(),
    );
    let mut root = make_frame(0x42, 0);
    root.presentation_id = PresentationId::new(7);
    render.set_current_frame(Some(root), Default::default(), Default::default());
    let mut child = make_frame(0x99, 0x42);
    child.presentation_id = PresentationId::new(17);
    assert!(render.update_child_frame(child));
    render
        .pointer_appearance
        .hover(Some(PresentedAppearanceKey::new(
            PresentationId::new(17),
            PointerAppearanceId::try_from(1usize).unwrap(),
        )));

    let mut root_replacement = make_frame(0x42, 0);
    root_replacement.presentation_id = PresentationId::new(8);
    render.set_current_frame(
        Some(root_replacement),
        Default::default(),
        Default::default(),
    );
    assert_eq!(
        render.pointer_appearance.active().unwrap().presentation(),
        PresentationId::new(17),
        "retiring the root must not clear a child presentation's appearance"
    );

    let mut replacement = make_frame(0x99, 0x42);
    replacement.presentation_id = PresentationId::new(18);
    assert!(render.update_child_frame(replacement));
    assert_eq!(render.pointer_appearance.active(), None);

    render
        .pointer_appearance
        .hover(Some(PresentedAppearanceKey::new(
            PresentationId::new(18),
            PointerAppearanceId::try_from(1usize).unwrap(),
        )));
    assert!(render.remove_child_frame(0x99));
    assert_eq!(render.pointer_appearance.active(), None);
}

#[test]
fn runtime_semantic_hit_query_uses_target_frame_presentation_and_rejects_stale_ids() {
    use romacs_display_protocol::{
        DisplayWindowId, FrameRect, PresentedHitError, PresentedHitIndex, PresentedHitRegion,
        PresentedRegionKind, PresentedTextPosition, frame_chrome::PresentationId,
    };

    let mut render = GuiFrameRenderState::new_without_device(
        0x42,
        false,
        romacs_display_protocol::frame_time::observe_platform_now(),
    );
    let presentation = PresentationId::new(7);
    let window = DisplayWindowId::new(9);
    let mut root = make_frame(0x42, 0);
    root.presentation_id = presentation;
    root.install_presented_hit_index(
        PresentedHitIndex::from_parts(
            presentation,
            vec![PresentedHitRegion::new(
                Some(window),
                PresentedRegionKind::TextBody,
                FrameRect::new(10.0, 20.0, 80.0, 40.0).unwrap(),
                0,
            )],
            vec![PresentedTextPosition::new(
                window,
                FrameRect::new(10.0, 20.0, 8.0, 16.0).unwrap(),
                55,
                0,
                0,
            )],
        )
        .unwrap(),
    )
    .unwrap();
    render.set_current_frame(Some(root), Default::default(), Default::default());

    let hit = render
        .presented_region_hit(0x42, presentation, 12.0, 22.0)
        .unwrap()
        .unwrap();
    assert_eq!(hit.region().kind(), PresentedRegionKind::TextBody);
    assert_eq!(hit.text_position().unwrap().buffer_position(), 55);
    assert_eq!(
        render.presented_region_hit(0x42, PresentationId::new(6), 12.0, 22.0),
        Err(PresentedHitError::StalePresentation {
            expected: presentation,
            requested: PresentationId::new(6),
        })
    );
}

#[test]
fn frame_render_state_remove_child_frame_ignores_late_stale_update() {
    let Some(device) = make_test_device() else {
        return;
    };
    let mut render = GuiFrameRenderState::new(
        0x42,
        &device,
        1.0,
        false,
        romacs_display_protocol::frame_time::observe_platform_now(),
    );
    render.set_current_frame(
        Some(make_frame(0x42, 0)),
        Default::default(),
        Default::default(),
    );
    let mut child = make_frame(0x99, 0x42);
    set_parent_offset(&mut child, 10.0, 20.0);

    render.update_child_frame(child.clone());
    assert!(render.compositor.child_frames.frames.contains_key(&0x99));

    assert!(render.remove_child_frame(0x99));
    assert!(render.compositor.child_frames.frames.is_empty());

    render.update_child_frame(child);

    assert!(
        render.compositor.child_frames.frames.is_empty(),
        "a child frame buffer queued before explicit removal must not re-add the hidden overlay"
    );
}

#[test]
fn frame_render_state_show_child_frame_allows_fresh_update_after_removal() {
    let Some(device) = make_test_device() else {
        return;
    };
    let mut render = GuiFrameRenderState::new(
        0x42,
        &device,
        1.0,
        false,
        romacs_display_protocol::frame_time::observe_platform_now(),
    );
    render.set_current_frame(
        Some(make_frame(0x42, 0)),
        Default::default(),
        Default::default(),
    );
    let mut child = make_frame(0x99, 0x42);
    set_parent_offset(&mut child, 10.0, 20.0);

    render.update_child_frame(child.clone());
    assert!(render.remove_child_frame(0x99));
    render.show_child_frame(0x99);
    render.update_child_frame(child);

    assert!(
        render.compositor.child_frames.frames.contains_key(&0x99),
        "a fresh child frame update after explicit visibility restore must be accepted"
    );
}

#[test]
fn frame_render_state_ignores_identical_child_frame_update() {
    let Some(device) = make_test_device() else {
        return;
    };
    let mut render = GuiFrameRenderState::new(
        0x42,
        &device,
        1.0,
        false,
        romacs_display_protocol::frame_time::observe_platform_now(),
    );
    render.set_current_frame(
        Some(make_frame(0x42, 0)),
        Default::default(),
        Default::default(),
    );
    let mut child = make_frame(0x99, 0x42);
    set_parent_offset(&mut child, 10.0, 20.0);

    assert!(render.update_child_frame(child.clone()));
    render.set_dirty(false);

    assert!(
        !render.update_child_frame(child),
        "an identical child frame packet should not dirty the compositor"
    );
    assert!(!render.compositor.dirty);
}

#[test]
fn frame_render_state_remove_child_cursor_clears_preedit() {
    let Some(device) = make_test_device() else {
        return;
    };
    let mut render = GuiFrameRenderState::new(
        0x42,
        &device,
        1.0,
        false,
        romacs_display_protocol::frame_time::observe_platform_now(),
    );
    render.cursor.set_target(
        CursorTarget::new(7, (1.0, 2.0, 3.0, 4.0), CursorStyle::Bar(1.0), 0x99),
        romacs_display_protocol::frame_time::observe_platform_now(),
    );
    render.set_ime_preedit("preedit".to_string(), Some((7, 7)));

    assert!(render.remove_child_frame(0x99));

    assert!(render.cursor.target_cloned().is_none());
    assert!(render.input_method.preedit().is_none());
    assert!(render.compositor.dirty);
}

#[test]
fn frame_render_state_preedit_update_replaces_composition_and_preserves_cursor() {
    let Some(device) = make_test_device() else {
        return;
    };
    let mut render = GuiFrameRenderState::new(
        0x42,
        &device,
        1.0,
        false,
        romacs_display_protocol::frame_time::observe_platform_now(),
    );

    render.set_ime_preedit("ni".to_string(), Some((2, 2)));
    render.set_ime_preedit("你".to_string(), Some((3, 3)));

    let preedit = render
        .input_method
        .preedit()
        .expect("a non-empty preedit update must be active");
    assert_eq!(preedit.text, "你");
    assert_eq!(preedit.cursor_range, Some((3, 3)));

    render.set_ime_preedit(String::new(), None);
    assert!(
        render.input_method.preedit().is_none(),
        "winit defines an empty preedit update as clearing the composition"
    );
}

// =======================================================================
// GuiFrameWindowManager::new() — initial state
// =======================================================================

#[test]
fn new_manager_is_empty() {
    let mgr = GuiFrameWindowManager::new();
    assert!(mgr.windows.is_empty());
    assert!(mgr.winit_to_emacs.is_empty());
    assert!(mgr.pending_creates.is_empty());
    assert!(mgr.pending_destroys.is_empty());
}

#[test]
fn new_manager_count_is_zero() {
    let mgr = GuiFrameWindowManager::new();
    assert_eq!(mgr.count(), 0);
}

#[test]
fn clear_primary_mapping_removes_adopted_primary_identity() {
    let mut mgr = GuiFrameWindowManager::new();
    mgr.adopt_primary_frame_id(0x1000);
    mgr.clear_primary_mapping();

    assert_eq!(mgr.primary_frame_id(), None);
    assert_eq!(mgr.primary_event_frame_id(), 0);
    assert_eq!(mgr.primary_winit_id, None);
    assert!(mgr.winit_to_emacs.is_empty());
}

// =======================================================================
// request_create() — pending create queue
// =======================================================================

#[test]
fn request_create_adds_to_pending() {
    let mut mgr = GuiFrameWindowManager::new();
    mgr.request_create(
        1,
        800,
        600,
        "Test Window".to_string(),
        default_geometry_hints(),
    );

    assert_eq!(mgr.pending_creates.len(), 1);
    assert_eq!(mgr.pending_creates[0].emacs_frame_id, 1);
    assert_eq!(mgr.pending_creates[0].width, 800);
    assert_eq!(mgr.pending_creates[0].height, 600);
    assert_eq!(mgr.pending_creates[0].title, "Test Window");
}

#[test]
fn request_create_multiple_preserves_order() {
    let mut mgr = GuiFrameWindowManager::new();
    mgr.request_create(
        1,
        800,
        600,
        "Window 1".to_string(),
        default_geometry_hints(),
    );
    mgr.request_create(
        2,
        1024,
        768,
        "Window 2".to_string(),
        default_geometry_hints(),
    );
    mgr.request_create(
        3,
        1920,
        1080,
        "Window 3".to_string(),
        default_geometry_hints(),
    );

    assert_eq!(mgr.pending_creates.len(), 3);
    assert_eq!(mgr.pending_creates[0].emacs_frame_id, 1);
    assert_eq!(mgr.pending_creates[1].emacs_frame_id, 2);
    assert_eq!(mgr.pending_creates[2].emacs_frame_id, 3);
}

#[test]
fn request_create_does_not_modify_windows_map() {
    let mut mgr = GuiFrameWindowManager::new();
    mgr.request_create(1, 800, 600, "Test".to_string(), default_geometry_hints());

    // The window should NOT be in the windows map yet —
    // only in the pending queue until process_creates runs
    assert!(mgr.windows.is_empty());
    assert_eq!(mgr.count(), 0);
}

#[test]
fn request_create_allows_duplicate_frame_ids() {
    let mut mgr = GuiFrameWindowManager::new();
    mgr.request_create(1, 800, 600, "First".to_string(), default_geometry_hints());
    mgr.request_create(
        1,
        1024,
        768,
        "Duplicate".to_string(),
        default_geometry_hints(),
    );

    // Both are queued (process_creates will skip duplicates)
    assert_eq!(mgr.pending_creates.len(), 2);
}

#[test]
fn request_create_zero_dimensions() {
    let mut mgr = GuiFrameWindowManager::new();
    mgr.request_create(1, 0, 0, "Zero".to_string(), default_geometry_hints());

    assert_eq!(mgr.pending_creates.len(), 1);
    assert_eq!(mgr.pending_creates[0].width, 0);
    assert_eq!(mgr.pending_creates[0].height, 0);
}

#[test]
fn request_create_empty_title() {
    let mut mgr = GuiFrameWindowManager::new();
    mgr.request_create(1, 800, 600, String::new(), default_geometry_hints());

    assert_eq!(mgr.pending_creates[0].title, "");
}

#[test]
fn request_create_large_frame_id() {
    let mut mgr = GuiFrameWindowManager::new();
    let large_id = u64::MAX;
    mgr.request_create(
        large_id,
        800,
        600,
        "Max ID".to_string(),
        default_geometry_hints(),
    );

    assert_eq!(mgr.pending_creates[0].emacs_frame_id, large_id);
}

// =======================================================================
// request_destroy() — pending destroy queue
// =======================================================================

#[test]
fn request_destroy_adds_to_pending() {
    let mut mgr = GuiFrameWindowManager::new();
    mgr.request_destroy(42);

    assert_eq!(mgr.pending_destroys.len(), 1);
    assert_eq!(mgr.pending_destroys[0], 42);
}

#[test]
fn request_destroy_multiple_preserves_order() {
    let mut mgr = GuiFrameWindowManager::new();
    mgr.request_destroy(1);
    mgr.request_destroy(2);
    mgr.request_destroy(3);

    assert_eq!(mgr.pending_destroys.len(), 3);
    assert_eq!(mgr.pending_destroys, vec![1, 2, 3]);
}

#[test]
fn request_destroy_does_not_modify_windows_map() {
    let mut mgr = GuiFrameWindowManager::new();
    mgr.request_destroy(99);

    // Nothing should change in the actual windows map
    assert!(mgr.windows.is_empty());
    assert_eq!(mgr.count(), 0);
}

#[test]
fn request_destroy_nonexistent_frame_id_is_accepted() {
    let mut mgr = GuiFrameWindowManager::new();
    // No windows exist, but we can still queue a destroy
    mgr.request_destroy(999);
    assert_eq!(mgr.pending_destroys.len(), 1);
}

#[test]
fn request_destroy_duplicate_frame_ids_are_queued() {
    let mut mgr = GuiFrameWindowManager::new();
    mgr.request_destroy(1);
    mgr.request_destroy(1);

    assert_eq!(mgr.pending_destroys.len(), 2);
    assert_eq!(mgr.pending_destroys[0], 1);
    assert_eq!(mgr.pending_destroys[1], 1);
}

// =======================================================================
// process_destroys() — drain pending destroy queue
// =======================================================================

#[test]
fn process_destroys_drains_pending_queue() {
    let mut mgr = GuiFrameWindowManager::new();
    mgr.request_destroy(1);
    mgr.request_destroy(2);

    mgr.process_destroys();

    assert!(mgr.pending_destroys.is_empty());
}

#[test]
fn process_destroys_on_empty_queue_is_noop() {
    let mut mgr = GuiFrameWindowManager::new();
    mgr.process_destroys();
    assert!(mgr.pending_destroys.is_empty());
    assert!(mgr.windows.is_empty());
}

#[test]
fn process_destroys_nonexistent_frame_ids_does_not_panic() {
    let mut mgr = GuiFrameWindowManager::new();
    mgr.request_destroy(999);
    mgr.request_destroy(1000);

    // Should not panic even though these frame IDs don't exist in windows
    mgr.process_destroys();

    assert!(mgr.pending_destroys.is_empty());
}

// =======================================================================
// get() / get_mut() — lookup by emacs frame_id (empty manager)
// =======================================================================

#[test]
fn get_returns_none_for_empty_manager() {
    let mgr = GuiFrameWindowManager::new();
    assert!(mgr.get(1).is_none());
    assert!(mgr.get(0).is_none());
    assert!(mgr.get(u64::MAX).is_none());
}

#[test]
fn get_mut_returns_none_for_empty_manager() {
    let mut mgr = GuiFrameWindowManager::new();
    assert!(mgr.get_mut(1).is_none());
}

// =======================================================================
// emacs_frame_for_winit() — reverse lookup (empty manager)
// =======================================================================

// Note: We cannot construct winit::window::WindowId in tests
// (it's opaque), so we can only test the empty-map case indirectly
// by verifying the map is empty.

#[test]
fn winit_to_emacs_map_is_empty_initially() {
    let mgr = GuiFrameWindowManager::new();
    assert!(mgr.winit_to_emacs.is_empty());
}

// =======================================================================
// PendingWindow struct
// =======================================================================

#[test]
fn pending_window_stores_all_fields() {
    let pw = PendingWindow {
        emacs_frame_id: 123,
        width: 1920,
        height: 1080,
        title: "My Emacs Frame".to_string(),
        geometry_hints: default_geometry_hints(),
    };

    assert_eq!(pw.emacs_frame_id, 123);
    assert_eq!(pw.width, 1920);
    assert_eq!(pw.height, 1080);
    assert_eq!(pw.title, "My Emacs Frame");
}

#[test]
fn pending_window_unicode_title() {
    let pw = PendingWindow {
        emacs_frame_id: 1,
        width: 800,
        height: 600,
        title: "Emacs \u{2014} \u{1F680} Romacs".to_string(),
        geometry_hints: default_geometry_hints(),
    };

    assert!(pw.title.contains('\u{2014}')); // em dash
    assert!(pw.title.contains('\u{1F680}')); // rocket emoji
}

// =======================================================================
// Mixed create/destroy queue operations
// =======================================================================

#[test]
fn create_and_destroy_queues_are_independent() {
    let mut mgr = GuiFrameWindowManager::new();

    mgr.request_create(1, 800, 600, "Win1".to_string(), default_geometry_hints());
    mgr.request_create(2, 1024, 768, "Win2".to_string(), default_geometry_hints());
    mgr.request_destroy(3);
    mgr.request_destroy(4);

    assert_eq!(mgr.pending_creates.len(), 2);
    assert_eq!(mgr.pending_destroys.len(), 2);

    // Processing destroys should not affect creates
    mgr.process_destroys();
    assert!(mgr.pending_destroys.is_empty());
    assert_eq!(mgr.pending_creates.len(), 2);
}

#[test]
fn process_destroys_called_twice_is_safe() {
    let mut mgr = GuiFrameWindowManager::new();
    mgr.request_destroy(1);

    mgr.process_destroys();
    assert!(mgr.pending_destroys.is_empty());

    // Second call should be a no-op
    mgr.process_destroys();
    assert!(mgr.pending_destroys.is_empty());
}

// =======================================================================
// count() — empty manager
// =======================================================================

#[test]
fn count_on_empty_manager() {
    let mgr = GuiFrameWindowManager::new();
    assert_eq!(mgr.count(), 0);
}

// =======================================================================
// Queue draining semantics: request + process + request again
// =======================================================================

#[test]
fn destroy_queue_refill_after_process() {
    let mut mgr = GuiFrameWindowManager::new();

    mgr.request_destroy(1);
    mgr.request_destroy(2);
    mgr.process_destroys();
    assert!(mgr.pending_destroys.is_empty());

    // Queue new destroys after processing
    mgr.request_destroy(3);
    mgr.request_destroy(4);
    assert_eq!(mgr.pending_destroys.len(), 2);
    assert_eq!(mgr.pending_destroys[0], 3);
    assert_eq!(mgr.pending_destroys[1], 4);
}

// =======================================================================
// WindowState struct fields (verify field existence/types)
// =======================================================================

// Note: WindowState cannot be constructed in tests because it requires
// Arc<dyn Window>, wgpu::Surface, and wgpu::SurfaceConfiguration.
// The following test just verifies the struct's field count and layout
// by testing that the manager maps are properly typed.

#[test]
fn windows_map_key_is_frame_key() {
    let mgr = GuiFrameWindowManager::new();
    assert!(!mgr.windows.contains_key(&FrameKey::Pending));
    assert!(!mgr.windows.contains_key(&FrameKey::Adopted(0x1000)));
}

// =======================================================================
// Stress: many pending operations
// =======================================================================

#[test]
fn many_pending_creates() {
    let mut mgr = GuiFrameWindowManager::new();
    for i in 0..1000 {
        mgr.request_create(
            i,
            800,
            600,
            format!("Window {}", i),
            default_geometry_hints(),
        );
    }
    assert_eq!(mgr.pending_creates.len(), 1000);
    assert_eq!(mgr.pending_creates[0].emacs_frame_id, 0);
    assert_eq!(mgr.pending_creates[999].emacs_frame_id, 999);
}

#[test]
fn many_pending_destroys_processed() {
    let mut mgr = GuiFrameWindowManager::new();
    for i in 0..1000 {
        mgr.request_destroy(i);
    }
    assert_eq!(mgr.pending_destroys.len(), 1000);

    mgr.process_destroys();
    assert!(mgr.pending_destroys.is_empty());
}

#[test]
fn content_change_outranks_a_pending_cursor_change() {
    let Some(device) = make_test_device() else {
        return;
    };
    let mut render = GuiFrameRenderState::new(
        0x42,
        &device,
        1.0,
        false,
        romacs_display_protocol::frame_time::observe_platform_now(),
    );
    render.set_current_frame(
        Some(make_frame(0x42, 0)),
        Default::default(),
        Default::default(),
    );
    render.compositor.cursor_dirty = true;
    render.mark_dirty();

    assert!(render.has_presentable_dirty_content());
    assert!(render.has_presentable_cursor_change());
    // The demand model merges strongest-invalidation-wins, so the repaint the
    // content owes covers the cursor layer too.
    render.begin_presentable_render();
    assert!(!render.has_presentable_dirty_content());
    assert!(!render.has_presentable_cursor_change());
}

// =======================================================================
// Observation state: creation is not an event that already happened
// =======================================================================

#[test]
fn a_new_window_has_never_had_its_titlebar_clicked() {
    // Seeding this with the creation time made the first click within the
    // double-click interval of opening a window maximize it instead of
    // starting a drag. "Never clicked" is a distinct state, so it gets one.
    let chrome = crate::render_thread::state::WindowChrome::default();
    assert!(chrome.last_titlebar_click.is_none());
}

#[test]
fn a_hit_test_goes_through_the_projection_rather_than_the_raw_surface_point() {
    use romacs_display_protocol::{
        DisplayWindowId, FrameRect, PresentedHitIndex, PresentedHitRegion, PresentedRegionKind,
        PresentedTextPosition, frame_chrome::PresentationId,
    };

    // The guard for the whole reason `inverse_map` exists. If a future change
    // resolved hits straight from the surface coordinates again, every other
    // test would still pass — they all run against a settled frame, where the
    // projection is the identity — and only a click landing mid-`split-window`
    // would show it, by selecting the wrong position.
    let mut render = GuiFrameRenderState::new_without_device(
        0x42,
        false,
        romacs_display_protocol::frame_time::observe_platform_now(),
    );
    let presentation = PresentationId::new(11);
    let window = DisplayWindowId::new(4);
    let mut root = make_frame(0x42, 0);
    root.presentation_id = presentation;
    root.install_presented_hit_index(
        PresentedHitIndex::from_parts(
            presentation,
            vec![PresentedHitRegion::new(
                Some(window),
                PresentedRegionKind::TextBody,
                FrameRect::new(0.0, 0.0, 400.0, 600.0).unwrap(),
                0,
            )],
            vec![PresentedTextPosition::new(
                window,
                FrameRect::new(60.0, 30.0, 8.0, 16.0).unwrap(),
                <PhantomBufferPosition>::POSITION,
                0,
                0,
            )],
        )
        .unwrap(),
    )
    .unwrap();
    render.set_current_frame(Some(root), Default::default(), Default::default());

    // The pane is drawn 200px right of where its content belongs: mid-morph of
    // a horizontal split. A click at surface x=260 is 60px into the content.
    let pane = romacs_display_protocol::PaneProjection::new(
        romacs_display_protocol::LiveDisplayWindowId::try_from(window).unwrap(),
        romacs_display_protocol::GeometryRect::<
            romacs_display_protocol::RootSurfaceSpace,
            romacs_display_protocol::LogicalPixels,
        >::new(200.0, 0.0, 400.0, 600.0)
        .unwrap(),
        romacs_display_protocol::GeometryPoint::<
            romacs_display_protocol::PresentationFrameSpace,
            romacs_display_protocol::LogicalPixels,
        >::from_px(0.0, 0.0)
        .unwrap(),
    )
    .unwrap();
    render.compositor.interaction = Some(romacs_display_protocol::InteractionProjection::new(
        presentation,
        vec![pane],
    ));

    let hit = render
        .presented_region_hit(0x42, presentation, 260.0, 30.0)
        .unwrap()
        .expect("the moving pane still covers the point");
    assert_eq!(
        hit.text_position().unwrap().buffer_position(),
        <PhantomBufferPosition>::POSITION,
        "the raw surface x would have missed the glyph at content x=60 entirely"
    );
}

/// The buffer position the projection test's single glyph carries.
struct PhantomBufferPosition;
impl PhantomBufferPosition {
    const POSITION: i64 = 77;
}

// =======================================================================
// Scroll-bar hover: which bar the pointer is over during a pane morph
// =======================================================================

/// The window whose scroll bar is drawn under the pointer.
const SCROLL_BAR_POINTED_AT: i64 = 1;
/// The window whose scroll bar sits at the pointer's *unprojected* position.
const SCROLL_BAR_AT_RAW_COORDINATES: i64 = 2;

/// A frame with one vertical scroll bar per window, far enough apart that no
/// point is inside both.
fn frame_with_two_scroll_bars(
    presentation: romacs_display_protocol::PresentationId,
) -> FrameGlyphBuffer {
    use romacs_display_protocol::frame_glyphs::GlyphRowRole;
    use romacs_display_protocol::types::DisplayWindowId;

    let mut frame = make_frame(0x42, 0);
    frame.presentation_id = presentation;
    for (window, x, width) in [
        (SCROLL_BAR_POINTED_AT, 40.0, 20.0),
        (SCROLL_BAR_AT_RAW_COORDINATES, 240.0, 80.0),
    ] {
        frame.set_draw_context(DisplayWindowId::new(window), GlyphRowRole::Text, None);
        frame.add_scroll_bar(
            false,
            x,
            20.0,
            width,
            400.0,
            0,
            40,
            400,
            0.0,
            40.0,
            Color::BLACK,
            Color::WHITE,
        );
    }
    frame
}

/// A pane drawn 200px right of where its content belongs, as one is partway
/// through a horizontal `split-window`.
fn scroll_bar_pane_displaced_by_200px(
    presentation: romacs_display_protocol::PresentationId,
) -> romacs_display_protocol::InteractionProjection {
    use romacs_display_protocol::{
        GeometryPoint, GeometryRect, InteractionProjection, LiveDisplayWindowId, LogicalPixels,
        PaneProjection, PresentationFrameSpace, RootSurfaceSpace,
    };

    let pane = PaneProjection::new(
        LiveDisplayWindowId::try_from(romacs_display_protocol::types::DisplayWindowId::new(4))
            .expect("a non-zero window id is live"),
        GeometryRect::<RootSurfaceSpace, LogicalPixels>::new(200.0, 0.0, 400.0, 600.0)
            .expect("a fixture's pane rect is valid geometry"),
        GeometryPoint::<PresentationFrameSpace, LogicalPixels>::from_px(0.0, 0.0)
            .expect("the frame origin is a valid content origin"),
    )
    .expect("a 200px translation is representable");
    InteractionProjection::new(presentation, vec![pane])
}

fn render_at_pointer(frame: &FrameGlyphBuffer, x: f32, y: f32) -> GuiFrameRenderState {
    let mut render = GuiFrameRenderState::new_without_device(
        0x42,
        false,
        romacs_display_protocol::frame_time::observe_platform_now(),
    );
    render.set_mouse_pos((x, y));
    render.set_surface_state(
        SurfaceState::from_device_size(800, 600, DeviceScale::new(1.0).unwrap()).unwrap(),
    );
    render.set_current_frame(
        Some(frame.clone()),
        Default::default(),
        Default::default(),
    );
    render
}

#[test]
fn the_scroll_bar_a_pointer_highlights_is_the_one_drawn_under_it_while_its_pane_moves() {
    // If `hovered_scroll_bar` stopped projecting the pointer, a hover
    // mid-`split-window` would brighten the thumb of whichever bar sits at the
    // pointer's raw coordinates instead of the one under the pointer — and
    // every other hover test would still pass, because they run against
    // settled frames where the projection is the identity.
    let presentation = romacs_display_protocol::PresentationId::new(11);
    let frame = frame_with_two_scroll_bars(presentation);
    let mut render = render_at_pointer(&frame, 250.0, 40.0);
    render.compositor.interaction = Some(scroll_bar_pane_displaced_by_200px(presentation));

    assert_eq!(
        render.hovered_scroll_bar(&frame),
        Some(romacs_display_protocol::ScrollBarIdentity::new(
            romacs_display_protocol::types::DisplayWindowId::new(SCROLL_BAR_POINTED_AT),
            false,
        )),
        "surface x=250 is 50px into the destination, inside the first window's bar"
    );
}

#[test]
fn a_settled_frame_highlights_the_scroll_bar_at_the_pointers_own_coordinates() {
    // The other half of the claim: projecting must displace nothing while
    // nothing is moving, which is every frame outside a layout morph.
    let presentation = romacs_display_protocol::PresentationId::new(11);
    let frame = frame_with_two_scroll_bars(presentation);
    let render = render_at_pointer(&frame, 250.0, 40.0);

    assert_eq!(
        render.hovered_scroll_bar(&frame),
        Some(romacs_display_protocol::ScrollBarIdentity::new(
            romacs_display_protocol::types::DisplayWindowId::new(SCROLL_BAR_AT_RAW_COORDINATES),
            false,
        )),
        "with no pane in motion the pointer is over the bar its own coordinates name"
    );
}

#[test]
fn a_pointer_outside_every_scroll_bar_highlights_none_of_them() {
    // Guards the `None` the draw site needs: without it every thumb in the
    // frame would match a "no bar" answer and light up at once.
    let presentation = romacs_display_protocol::PresentationId::new(11);
    let frame = frame_with_two_scroll_bars(presentation);
    let render = render_at_pointer(&frame, 150.0, 40.0);

    assert_eq!(render.hovered_scroll_bar(&frame), None);
}
