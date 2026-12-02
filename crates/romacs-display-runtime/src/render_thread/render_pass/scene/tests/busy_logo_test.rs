use super::*;
use crate::render_thread::render_pass::chrome::transient_overlays::draw_busy;
use romacs_display_protocol::{Pane, Rect};

fn capture(
    renderer: &mut WgpuRenderer,
    render: &GuiFrameRenderState,
    frame: &FrameGlyphBuffer,
    sample: FrameSample,
) -> Vec<u8> {
    renderer.set_frame_sample(sample);
    let target = target(renderer);
    let view = target.create_view(&Default::default());
    draw_busy(renderer, render, &view, frame, (W, H));
    pixels(renderer, &target)
}

fn ink(picture: &[u8]) -> Vec<(u32, u32)> {
    picture
        .chunks_exact(4)
        .enumerate()
        .filter(|(_, bgra)| bgra[0] > 0 && bgra[1] > 0 && bgra[2] == 0)
        .map(|(i, _)| (i as u32 % W, i as u32 / W))
        .collect()
}

#[test]
fn busy_logo_keeps_its_pixels_and_pulses_only_in_opacity() {
    let mut renderer = romacs_renderer_wgpu::gpu_policy::test_gpu::renderer(W, H)
        .expect("GPU required for the busy logo");
    let mut render = GuiFrameRenderState::new_without_device(42, false);
    let mut frame = FrameGlyphBuffer::with_size(W as f32, H as f32);
    frame.char_width = 8.0;
    frame.background = Color::BLACK;
    frame.busy_logo_foreground = Some(Color::rgb(0.0, 1.0, 1.0));
    frame.panes.push(Pane {
        bounds: Rect::new(4.0, 4.0, 68.0, 44.0),
        radius: 5.0,
        edge: None,
        dim: 0.0,
    });
    let start = observe_platform_now();
    let first = FrameSample::new(start, Duration::ZERO);
    let crest = FrameSample::new(start, Duration::from_millis(900));
    for scale in [1.0, 1.25, 1.0] {
        renderer.set_scale_factor(scale);
        let hidden = capture(&mut renderer, &render, &frame, first);
        assert!(hidden.iter().all(|&channel| channel == 0));
        render.overlays.busy_since = Some(start);
        let dim = capture(&mut renderer, &render, &frame, first);
        let bright = capture(&mut renderer, &render, &frame, crest);
        let painted = ink(&bright);
        assert!(painted.len() > 25, "the logo has theme-colored ink");
        assert_eq!(
            ink(&dim),
            painted,
            "the pulse keeps the same pixel coverage"
        );
        let peak = |picture: &[u8]| picture.chunks_exact(4).map(|p| p[0]).max().unwrap();
        assert!(peak(&dim) < peak(&bright));
        let right = painted.iter().map(|&(x, _)| x).max().unwrap() + 1;
        let bottom = painted.iter().map(|&(_, y)| y).max().unwrap() + 1;
        let inset = (8.0 * scale).round() as u32;
        assert_eq!(
            (right, bottom),
            ((72.0 * scale) as u32 - inset, (48.0 * scale) as u32 - inset)
        );
        render.overlays.busy_since = None;
        assert_eq!(capture(&mut renderer, &render, &frame, first), hidden);
    }
}

fn contrast(pixel: &[u8], background: u32) -> f32 {
    let light = |color: Color| 0.2126 * color.r + 0.7152 * color.g + 0.0722 * color.b + 0.05;
    let mark = light(Color::from_pixel(u32::from_be_bytes([
        255, pixel[2], pixel[1], pixel[0],
    ])));
    let back = light(Color::from_pixel(background));
    mark.max(back) / mark.min(back)
}

#[test]
fn busy_logo_preserves_readback_contrast_on_an_opaque_backing() {
    let mut renderer = romacs_renderer_wgpu::gpu_policy::test_gpu::renderer(W, H)
        .expect("GPU required for the busy logo");
    let mut render = GuiFrameRenderState::new_without_device(42, false);
    let mut frame = FrameGlyphBuffer::with_size(W as f32, H as f32);
    frame.char_width = 8.0;
    frame.panes.push(Pane {
        bounds: Rect::new(4.0, 4.0, 68.0, 44.0),
        radius: 5.0,
        edge: None,
        dim: 0.0,
    });
    let start = observe_platform_now();
    render.overlays.busy_since = Some(start);
    let first = FrameSample::new(start, Duration::ZERO);
    let crest = FrameSample::new(start, Duration::from_millis(900));
    for (foreground, background, can_dim) in [
        (0x88_39_ef, 0xef_f1_f5, true),
        (0x26_8b_d2, 0x00_2b_36, true),
        (0xbb_bb_bb, 0xff_ff_ff, false),
    ] {
        frame.background = Color::from_pixel(background);
        frame.busy_logo_foreground = Some(Color::from_pixel(foreground));
        let dim = capture(&mut renderer, &render, &frame, first);
        let bright = capture(&mut renderer, &render, &frame, crest);
        let plate = ((14 * W + 36) * 4) as usize;
        let [_, r, g, b] = background.to_be_bytes();
        assert_eq!(&dim[plate..plate + 4], &[b, g, r, 255]);
        if can_dim {
            let trough = dim
                .chunks_exact(4)
                .filter(|pixel| pixel[3] == 255)
                .map(|pixel| contrast(pixel, background))
                .fold(1.0, f32::max);
            assert!(
                trough >= 3.0,
                "readback contrast for {foreground:06x}: {trough}"
            );
            assert_ne!(dim, bright);
        } else {
            assert_eq!(dim, bright, "a face below 3:1 stays at full strength");
        }
    }
}

#[test]
fn busy_logo_plate_covers_each_cut_cell_to_its_own_start() {
    let mut renderer = romacs_renderer_wgpu::gpu_policy::test_gpu::renderer(W, H)
        .expect("GPU required for the busy logo");
    let mut render = GuiFrameRenderState::new_without_device(42, false);
    let mut frame = FrameGlyphBuffer::with_size(W as f32, H as f32);
    frame.char_width = 8.0;
    frame.background = Color::BLACK;
    frame.busy_logo_foreground = Some(Color::rgb(0.0, 1.0, 1.0));
    frame.panes.push(Pane {
        bounds: Rect::new(4.0, 4.0, 68.0, 44.0),
        radius: 5.0,
        edge: None,
        dim: 0.0,
    });
    let start = observe_platform_now();
    render.overlays.busy_since = Some(start);
    let sample = FrameSample::new(start, Duration::ZERO);
    let empty = capture(&mut renderer, &render, &frame, sample);
    frame.add_char('q', 32.0, 14.0, 8.0, 14.0, 11.0, false);
    frame.add_char('界', 24.0, 28.0, 16.0, 14.0, 11.0, false);
    let with_text = capture(&mut renderer, &render, &frame, sample);
    let alpha = |x, y| with_text[((y * W + x) * 4 + 3) as usize];
    assert_eq!((alpha(31, 20), alpha(32, 20)), (0, 255));
    assert_eq!((alpha(23, 36), alpha(24, 36)), (0, 255));
    assert_eq!(ink(&empty), ink(&with_text));
}
