use super::*;
use crate::render_thread::render_pass::chrome::transient_overlays::draw_busy;

#[test]
fn busy_logo_draws_only_when_visible_and_pulses_with_frame_time() {
    let mut renderer = romacs_renderer_wgpu::gpu_policy::test_gpu::renderer(W, H)
        .expect("GPU required for the busy logo");
    let mut render = GuiFrameRenderState::new_without_device(42, false);
    let mut frame = FrameGlyphBuffer::with_size(W as f32, H as f32);
    frame.char_height = 8.0;
    frame.background = Color::BLACK;
    frame.busy_logo_foreground = Some(Color::rgb(0.0, 1.0, 1.0));
    let start = observe_platform_now();
    let mut draw = |render: &GuiFrameRenderState, sample| {
        renderer.set_frame_sample(sample);
        let target = target(&renderer);
        let view = target.create_view(&Default::default());
        draw_busy(&mut renderer, render, &view, &frame, (W, H));
        pixels(&renderer, &target)
    };
    let first = FrameSample::new(start, Duration::ZERO);
    let hidden = draw(&render, first);
    assert!(hidden.iter().all(|&channel| channel == 0));
    render.overlays.busy_since = Some(start);
    let small = draw(&render, first);
    let large = draw(&render, FrameSample::new(start, Duration::from_millis(900)));
    let ink = |picture: &[u8]| {
        picture
            .chunks_exact(4)
            .enumerate()
            .filter(|(_, bgra)| bgra[0] > 170 && bgra[1] > 170 && bgra[2] == 0)
            .map(|(index, _)| (index as u32 % W, index as u32 / W))
            .collect::<Vec<_>>()
    };
    let (small, large) = (ink(&small), ink(&large));
    assert!(small.len() > 25, "the logo has theme-colored ink");
    assert!(
        large.len() > small.len(),
        "a later presentation phase grows the mark"
    );
    assert!(
        large
            .iter()
            .all(|&(x, y)| x >= W - 38 && x < W - 4 && y >= H - 50 && y < H - 16)
    );
    render.overlays.busy_since = None;
    assert_eq!(draw(&render, first), hidden);
}
