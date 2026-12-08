use super::*;
use romacs_display_protocol::Rect;
use romacs_display_protocol::text_animation::{MotionOverlay, TextAnimationKind};

/// A still rule overlay in COLOUR over RECT (its frame's pixels), rows 8 px tall.
fn rule(rect: Rect, colour: [u8; 3]) -> MotionOverlay {
    MotionOverlay { kind: TextAnimationKind::RuleSweep { epoch: 1, colour, accent: colour, looping: false },
                    rect, clip: None, row_height: 8.0, moved: 10.0, still: true }
}

/// The columns of row Y whose pixel is FILL.
fn columns(data: &[u8], y: u32, fill: [u8; 4]) -> Vec<u32> {
    (0..W).filter(|&x| px(data, x, y) == fill).collect()
}

/// The root's overlays are drawn over its glyphs, a child frame's over its
/// own at its origin and cut to its clip, each in its own pass.
#[test]
fn overlays_draw_over_the_root_and_a_child_frame_at_its_origin_and_clip() {
    let mut renderer = romacs_renderer_wgpu::gpu_policy::test_gpu::renderer(W, H).expect("GPU required for overlays");
    let mut render = GuiFrameRenderState::new(42, renderer.device(), 1.0, false);
    let mut root = FrameGlyphBuffer::with_size(96.0, 64.0);
    root.set_frame_identity(DisplayFrameId::new(42), DisplayFrameId::new(0), 0.0, 0.0, 0, false, 0.0, Color::BLACK, false, 1.0);
    root.motion_overlays.push(rule(Rect::new(0.0, 56.0, 40.0, 8.0), [255, 0, 0]));
    render.set_current_frame(Some(root.clone()));
    let mut child = picture(43, 42, 64.0);
    // Under the child's stretch (12..28 across), and one running past its right edge.
    child.motion_overlays.push(rule(Rect::new(12.0, 30.0, 16.0, 8.0), [0, 0, 255]));
    child.motion_overlays.push(rule(Rect::new(40.0, 40.0, 60.0, 8.0), [255, 0, 255]));
    assert!(render.update_child_frame(child));
    let style = ChildFrameStyle { corner_radius: 0.0, shadow_enabled: false, shadow_layers: 0, shadow_offset: 0.0, shadow_opacity: 0.0 };
    let target = target(&renderer);
    let view = target.create_view(&wgpu::TextureViewDescriptor::default());
    draw_root(&mut renderer, &mut render, &view, &root);
    render_frame_content_overlays(&mut renderer, (W, H), &mut render, &view, &root, false, &style).unwrap();
    let data = pixels(&renderer, &target);
    assert_eq!(columns(&data, 60, [255, 0, 0, 255]), (0..40).collect::<Vec<_>>(), "the root's rule on its row's middle");
    // The child's green background shows its left edge; its rule starts
    // 12 px in, where its glyphs' x 12 lands.
    let left = (0..H).find_map(|y| columns(&data, y, [0, 255, 0, 255]).first().copied()).expect("the child's background");
    let blue: Vec<u32> = (0..H).flat_map(|y| columns(&data, y, [0, 0, 255, 255])).collect();
    assert_eq!(blue, (left + 12..left + 28).collect::<Vec<_>>(), "the child's overlay at the child's origin");
    let magenta: Vec<u32> = (0..H).flat_map(|y| columns(&data, y, [255, 0, 255, 255])).collect();
    assert_eq!(magenta.first().copied(), Some(left + 40), "both of the child's overlays drew");
    assert!(magenta.iter().all(|&x| x < left + 64), "cut to the child's clip: {magenta:?}");
}

/// A child frame faded in (a reveal, or its own opacity) fades its
/// overlays in step with its text: they are drawn into its picture before
/// it is composited, never over the faded picture at its opacity again.
#[test]
fn a_faded_childs_overlays_fade_with_it_once() {
    let mut renderer = romacs_renderer_wgpu::gpu_policy::test_gpu::renderer(W, H).expect("GPU required for overlays");
    let mut render = GuiFrameRenderState::new(42, renderer.device(), 1.0, false);
    let mut root = FrameGlyphBuffer::with_size(96.0, 64.0);
    root.set_frame_identity(DisplayFrameId::new(42), DisplayFrameId::new(0), 0.0, 0.0, 0, false, 0.0, Color::BLACK, false, 1.0);
    render.set_current_frame(Some(root.clone()));
    let mut child = picture(43, 42, 64.0);
    child.motion_overlays.push(rule(Rect::new(4.0, 30.0, 40.0, 8.0), [0, 0, 255]));
    assert!(render.update_child_frame(child));
    render.compositor.child_frames.frames.get_mut(&43).unwrap().applied_frame_alpha = 0.5;
    render.child_opacity_src = super::super::super::composition_targets::prepare_child_targets(
        &mut renderer, &mut render, romacs_renderer_wgpu::SnapshotSize::new(W, H).unwrap()).unwrap();
    let style = ChildFrameStyle { corner_radius: 0.0, shadow_enabled: false, shadow_layers: 0, shadow_offset: 0.0, shadow_opacity: 0.0 };
    let target = target(&renderer);
    let view = target.create_view(&wgpu::TextureViewDescriptor::default());
    draw_root(&mut renderer, &mut render, &view, &root);
    render_frame_content_overlays(&mut renderer, (W, H), &mut render, &view, &root, false, &style).unwrap();
    let data = pixels(&renderer, &target);
    // The rule, past the child's stippled stretch: half blue over the black root.
    let rule = (0..H).map(|y| px(&data, 48, y)).find(|p| p[2] > 100).expect("the rule drew");
    assert!(rule[1] < 24, "no faded green under it shows through: {rule:?}");
    assert!(rule[2].abs_diff(188) <= 8, "blue at half strength, once: {rule:?}");
}

/// A dismissed child frame's ghost draws its last picture, overlays and
/// all, at its fading opacity, through the opacity picture; once its fade
/// ends nothing of it is drawn.
#[test]
fn a_dismissed_childs_ghost_fades_with_its_overlays_then_draws_nothing() {
    use romacs_display_protocol::frame_time::{FrameSample, observe_platform_now};
    use std::time::Duration;
    let mut renderer = romacs_renderer_wgpu::gpu_policy::test_gpu::renderer(W, H).expect("GPU required for overlays");
    let mut render = GuiFrameRenderState::new(42, renderer.device(), 1.0, false);
    let mut root = FrameGlyphBuffer::with_size(96.0, 64.0);
    root.set_frame_identity(DisplayFrameId::new(42), DisplayFrameId::new(0), 0.0, 0.0, 0, false, 0.0, Color::BLACK, false, 1.0);
    render.set_current_frame(Some(root.clone()));
    let mut child = picture(43, 42, 64.0);
    child.motion_overlays.push(rule(Rect::new(4.0, 30.0, 40.0, 8.0), [0, 0, 255]));
    render.compositor.child_frames.set_motion(true);
    assert!(render.update_child_frame(child));
    let start = observe_platform_now();
    render.compositor.child_frames.advance_reveals(start);
    let dismissed = start.plus(Duration::from_millis(200));
    assert!(!render.compositor.child_frames.advance_reveals(dismissed), "shown whole");
    assert!(render.remove_child_frame(43));
    assert!(render.compositor.child_frames.advance_reveals(dismissed), "its ghost fades");
    let style = ChildFrameStyle { corner_radius: 0.0, shadow_enabled: false, shadow_layers: 0, shadow_offset: 0.0, shadow_opacity: 0.0 };
    let size = romacs_renderer_wgpu::SnapshotSize::new(W, H).unwrap();
    let draw_at = |renderer: &mut WgpuRenderer, render: &mut GuiFrameRenderState, at| {
        renderer.set_frame_sample(FrameSample::new(at, Duration::ZERO));
        render.child_opacity_src = super::super::super::composition_targets::prepare_child_targets(renderer, render, size).unwrap();
        let target = target(renderer);
        let view = target.create_view(&wgpu::TextureViewDescriptor::default());
        draw_root(renderer, render, &view, &root);
        render_frame_content_overlays(renderer, (W, H), render, &view, &root, false, &style).unwrap();
        pixels(renderer, &target)
    };
    let data = draw_at(&mut renderer, &mut render, dismissed.plus(Duration::from_millis(10)));
    assert!(render.child_opacity_src.is_some(), "a ghost composites through the opacity picture");
    let blue = (0..H).map(|y| px(&data, 48, y)[2]).max().unwrap_or(0);
    assert!(blue > 60 && blue < 245, "its overlay drew, faded: {blue}");
    let ended = dismissed.plus(Duration::from_millis(100));
    assert!(!render.compositor.child_frames.advance_reveals(ended));
    let data = draw_at(&mut renderer, &mut render, ended);
    assert!((0..H).all(|y| (0..W).all(|x| px(&data, x, y)[..3] == [0, 0, 0])), "nothing of it is left");
}
