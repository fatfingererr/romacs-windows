use super::*;
use crate::render_thread::frame_windows::GuiFrameRenderState;
use romacs_display_protocol::frame_glyphs::FrameGlyphBuffer;
use romacs_display_protocol::{
    PresentationId, SurfaceId,
    types::{Color, DisplayFrameId},
};

const FRAME: u64 = 0x42;
/// A surface away from the pointer.
const POINTED_AT: u32 = 1;
/// The surface sitting at the pointer's coordinates.
const AT_RAW_COORDINATES: u32 = 2;

fn frame_with_two_surfaces(presentation: PresentationId) -> FrameGlyphBuffer {
    let mut frame = FrameGlyphBuffer::with_size(800.0, 600.0);
    frame.set_frame_identity(
        DisplayFrameId::new(FRAME),
        DisplayFrameId::new(0),
        0.0,
        0.0,
        0,
        false,
        0.0,
        Color::BLACK,
        false,
        1.0,
    );
    frame.presentation_id = presentation;
    frame.add_surface(SurfaceId::new(POINTED_AT), 40.0, 20.0, 40.0, 40.0);
    frame.add_surface(SurfaceId::new(AT_RAW_COORDINATES), 240.0, 20.0, 80.0, 40.0);
    frame
}

fn render_showing_two_surfaces(presentation: PresentationId) -> GuiFrameRenderState {
    let mut render = GuiFrameRenderState::new_without_device(
        FRAME,
        false,
        romacs_display_protocol::frame_time::observe_platform_now(),
    );
    render.set_current_frame(
        Some(frame_with_two_surfaces(presentation)),
        Default::default(),
        Default::default(),
    );
    render
}

#[test]
fn a_frame_reaches_the_shader_surface_at_the_pointers_own_coordinates() {
    let render = render_showing_two_surfaces(PresentationId::new(11));

    assert_eq!(
        RenderApp::surface_target_for_frame_window(&render, FRAME, 260.0, 40.0),
        Some((AT_RAW_COORDINATES, 0.25, 0.5)),
        "the pointer is over the surface its own coordinates name"
    );
}
