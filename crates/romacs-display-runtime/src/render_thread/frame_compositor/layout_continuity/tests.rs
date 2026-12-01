use super::*;

use romacs_display_protocol::frame_glyphs::WindowInfo;
use romacs_display_protocol::presentation_origin::{
    BufferModiff, InteractionSessionId, PresentationOrigin,
};
use romacs_display_protocol::types::{Color, DisplayWindowId, Rect};

use crate::render_thread::frame_compositor::MeasurementBaseline;

fn now() -> romacs_display_protocol::frame_time::EventTime {
    romacs_display_protocol::frame_time::observe_platform_now()
}

fn window(id: i64, bounds: Rect) -> WindowInfo {
    WindowInfo {
        window_id: DisplayWindowId::new(id),
        buffer_id: id as u64 + 100,
        window_start: 1,
        window_end: 100,
        buffer_size: 1000,
        buffer_modiff: BufferModiff::new(1),
        bounds,
        geometry: romacs_display_protocol::PresentedWindowGeometry::default(),
        mode_line_height: 20.0,
        header_line_height: 0.0,
        tab_line_height: 0.0,
        selected: false,
        is_minibuffer: false,
        char_height: 16.0,
        buffer_name: String::from("scratch"),
    }
}

/// A frame whose single window occupies `bounds`, produced by `origin`.
fn frame_of(presentation: u64, bounds: Rect, origin: PresentationOrigin) -> FrameGlyphBuffer {
    let mut frame = FrameGlyphBuffer::new();
    frame.presentation_id =
        romacs_display_protocol::frame_chrome::PresentationId::new(presentation);
    frame.origin = origin;
    frame.background = Color::BLACK;
    frame.window_infos.push(window(1, bounds));
    frame
}

fn during_a_drag() -> PresentationOrigin {
    PresentationOrigin::InteractiveResize {
        session: InteractionSessionId::FIRST,
    }
}

/// A compositor showing one window 200px tall, ready to be measured against.
fn showing_a_window(render: &mut GuiFrameRenderState) {
    render.compositor.baseline = Some(MeasurementBaseline {
        presentation: romacs_display_protocol::frame_chrome::PresentationId::new(1),
        window_infos: vec![window(1, Rect::new(0.0, 0.0, 400.0, 200.0))],
    });
}

fn render_state() -> GuiFrameRenderState {
    GuiFrameRenderState::new_without_device(0x42, false, now())
}

/// The window is 100px shorter than the baseline's, so its pane moved and its
/// viewport shows different text — the two facts a mode-line drag produces.
fn resized(origin: PresentationOrigin) -> FrameGlyphBuffer {
    let mut frame = frame_of(2, Rect::new(0.0, 0.0, 400.0, 100.0), origin);
    frame.window_infos[0].window_start = 400;
    frame
}

fn install(render: &mut GuiFrameRenderState, frame: FrameGlyphBuffer) {
    render.set_current_frame(Some(frame), Default::default(), Default::default());
}

#[test]
fn a_presentation_composed_during_a_drag_arms_no_scroll_reflow_or_shown_text() {
    // A mode-line drag re-wraps the window it shrinks, so a gate that covered
    // only pane motion would still animate the text sliding inside the pane
    // while the pane itself snapped.
    let mut render = render_state();
    showing_a_window(&mut render);
    install(&mut render, resized(during_a_drag()));
    assert!(render.compositor.pending.scrolls.is_empty());
    assert!(render.compositor.pending.shown_text_replaced.is_empty());
    assert!(render.compositor.pending.reflows.is_empty());
}

#[test]
fn a_drag_discards_layout_motion_an_earlier_install_had_already_armed() {
    // Observations survive an install that no frame drew. Skipping the
    // measurement without clearing would animate the drag with the previous
    // commit's motion.
    let mut render = render_state();
    showing_a_window(&mut render);
    install(&mut render, resized(PresentationOrigin::Ordinary));
    assert!(!render.compositor.pending.shown_text_replaced.is_empty());

    install(&mut render, resized(during_a_drag()));
    assert!(render.compositor.pending.shown_text_replaced.is_empty());
}
