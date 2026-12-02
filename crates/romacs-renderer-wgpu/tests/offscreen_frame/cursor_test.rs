//! The cursor as drawn on its first frame after a move: its look's light
//! where it stands.
use super::*;
use romacs_display_protocol::frame_glyphs::WindowCursor;

/// A bar cursor of window ID at X, 20: the selected window's when ACTIVE.
fn bar(id: i64, x: f32, active: bool) -> WindowCursor {
    let window_id = DisplayWindowId::new(id);
    WindowCursor {
        window_id,
        slot_id: DisplaySlotId { window_id, row: 0, col: 0 },
        x,
        y: 20.0,
        width: 8.0,
        height: 16.0,
        style: CursorStyle::Bar(2.0),
        color: Color::WHITE,
        cursor_fg: Color::BLACK,
        ascent: 12.0,
        active,
    }
}

fn draw(h: &mut Harness, frame: &FrameGlyphBuffer, label: &str) -> Vec<u8> {
    let (texture, view) = make_tex(&h.renderer, label);
    h.renderer.render_frame_glyphs(&view, frame, &mut h.atlas, mapping_for(frame, W, H), true, None, None);
    read_tex(&h.renderer, &texture)
}

/// After a window switch (C-x o), with a bar and the `soft' look, the first
/// frame lights the selected window's cursor where it is and nothing else:
/// the window it left shows a ghost without light, and nothing lies between.
#[test]
fn after_a_window_switch_the_glow_sits_on_the_selected_cursor_only() {
    let Some(mut h) = try_harness() else {
        return;
    };
    let mut frame = FrameGlyphBuffer::with_size(W as f32, H as f32);
    frame.window_cursors.push(bar(1, 10.0, false));
    frame.window_cursors.push(bar(2, 70.0, true));
    h.renderer.cursor_focused = true;
    let drawn = draw(&mut h, &frame, "window-switch");
    let background = pxb(&drawn, 50, 4);
    assert_ne!(pxb(&drawn, 75, 28), background, "the selected bar is lit round it");
    assert_eq!(pxb(&drawn, 15, 28), background, "the window it left has no light");
    for x in 20..62 {
        assert_eq!(pxb(&drawn, x, 28), background, "nothing between the two windows at x {x}");
    }
}
