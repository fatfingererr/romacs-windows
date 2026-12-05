//! A character's ink past its text area: it draws under its own ink clip,
//! while its row's face paint (a box) keeps the text area's clip; and a
//! rounded layer's content never touches its rim or the corners outside it.
//! Past the text area a character's ink blends over what is there, never
//! over its face's background.

use super::*;
use romacs_display_protocol::types::Rect;

/// The text area of the frames here: from x 16.
const AREA: Rect = Rect { x: 16.0, y: 0.0, width: 64.0, height: 64.0 };
/// The room its characters may ink in: from x 8.
const INK: Rect = Rect { x: 8.0, y: 0.0, width: 80.0, height: 64.0 };
/// The target's size, `W` by `H`, in logical pixels.
const SIZE: (f32, f32) = (96.0, 64.0);

/// A pixel-wide stretch at the text area's left edge, boxed 8 pixels in on
/// its sides in green; below it an `M` whose cell starts 6 pixels left of
/// the text area, inking under INK.
fn overhang_frame() -> FrameGlyphBuffer {
    let mut frame = FrameGlyphBuffer::with_size(SIZE.0, SIZE.1);
    frame.background = Color::BLACK;
    let (boxed, text) = (FaceId::new(31), FaceId::new(32));
    // The last face set is the one characters take.
    for face in [boxed, text] {
        frame.set_face(face, Color::WHITE, Some(Color::BLACK), 400, false, 0, None, 0, None, 0, None);
    }
    let face = frame.faces.get_mut(&boxed).unwrap();
    face.attributes |= FaceAttributes::BOX;
    face.box_type = BoxType::Line;
    face.box_color = Some(Color::GREEN);
    face.box_line_width = (-1).into();
    face.box_vertical_line_width = Some((-8).into());
    frame.set_draw_context(DisplayWindowId::new(1), GlyphRowRole::Text, Some(AREA));
    frame.add_stretch(16.0, 4.0, 1.0, 16.0, Color::BLACK, boxed, false);
    frame.add_char('M', 10.0, 34.0, 10.0, 18.0, 14.0, false);
    if let Some(FrameGlyph::Char { ink_clip, .. }) = frame.glyphs.last_mut() { *ink_clip = Some(INK); }
    frame
}

fn green(p: [u8; 4]) -> bool { p[1] > 120 && p[1] > p[0].saturating_add(60) && p[1] > p[2].saturating_add(60) }
fn lit(p: [u8; 4]) -> bool { p[0] > 100 && p[1] > 100 && p[2] > 100 }

/// Where PIXELS show the box and the `M`: green left of the text area, any
/// green, white between the ink clip and the text area, white left of it.
fn overhang_seen(pixels: &[u8]) -> (bool, bool, bool, bool) {
    let any = |xs: std::ops::Range<u32>, ys: std::ops::Range<u32>, f: fn([u8; 4]) -> bool|
        xs.clone().any(|x| ys.clone().any(|y| f(px(pixels, x, y))));
    (any(0..16, 0..24, green), any(16..30, 0..24, green), any(8..16, 30..56, lit), any(0..8, 30..56, lit))
}

#[test]
fn a_character_inks_past_the_text_area_where_its_box_does_not() {
    let Some(mut h) = try_harness() else {
        eprintln!("SKIP: no GPU adapter");
        return;
    };
    let frame = overhang_frame();
    h.renderer.render_frame_glyphs(&h.view, &frame, &mut h.atlas, mapping_for(&frame, W, H), false, None);
    assert_eq!(overhang_seen(&read_back(&h)), (false, true, true, false), "root frame");
    clear(&mut h, Color::BLACK);
    h.renderer.render_frame_content(&h.view, &frame, &mut h.atlas, W, H, 0.0, 0.0, false, 0.0, None, 1.0);
    assert_eq!(overhang_seen(&read_back(&h)), (false, true, true, false), "child frame content");
}

/// Paint the whole target COLOR.
fn clear(h: &mut Harness, color: Color) {
    let mut frame = FrameGlyphBuffer::with_size(SIZE.0, SIZE.1);
    frame.background = color;
    h.renderer.render_frame_glyphs(&h.view, &frame, &mut h.atlas, mapping_for(&frame, W, H), false, None);
}

/// A `W` on a bright blue highlight whose cell starts 6 pixels left of the
/// text area, over a dark gray fringe, inking under INK.
fn highlighted_frame() -> FrameGlyphBuffer {
    let mut frame = FrameGlyphBuffer::with_size(SIZE.0, SIZE.1);
    frame.background = Color::rgb(0.2, 0.2, 0.2);
    frame.set_face(FaceId::new(33), Color::WHITE, Some(Color::rgb(0.0, 0.3, 1.0)), 400, false, 0, None, 0, None, 0, None);
    frame.set_draw_context(DisplayWindowId::new(1), GlyphRowRole::Text, Some(AREA));
    frame.add_char('W', 10.0, 34.0, 10.0, 18.0, 14.0, false);
    if let Some(FrameGlyph::Char { ink_clip, .. }) = frame.glyphs.last_mut() { *ink_clip = Some(INK); }
    frame
}

fn blue(p: [u8; 4]) -> bool { p[2] > p[0].saturating_add(24) }

/// The pixels of columns XS in PIXELS.
fn columns(pixels: &[u8], xs: std::ops::Range<u32>) -> Vec<[u8; 4]> {
    xs.flat_map(|x| (0..64).map(move |y| px(pixels, x, y))).collect()
}

/// What PIXELS show of the highlighted `W`: blue past the text area, the
/// glyph lit there (over a fringe 124 bright), blue in the text area.
fn highlight_seen(pixels: &[u8]) -> (bool, bool, bool) {
    let (past, inside) = (columns(pixels, 8..16), columns(pixels, 16..26));
    (past.iter().any(|&p| blue(p)), past.iter().any(|p| p[0] > 180), inside.iter().any(|&p| blue(p)))
}

/// Whether PIXELS left of INK are all the fringe's.
fn fringe_untouched(pixels: &[u8]) -> bool {
    columns(pixels, 0..8).iter().all(|&p| p == px(pixels, 0, 0))
}

#[test]
fn a_characters_ink_past_the_text_area_blends_over_the_fringe_not_its_highlight() {
    let Some(mut h) = try_harness() else {
        eprintln!("SKIP: no GPU adapter");
        return;
    };
    let frame = highlighted_frame();
    h.renderer.render_frame_glyphs(&h.view, &frame, &mut h.atlas, mapping_for(&frame, W, H), false, None);
    let pixels = read_back(&h);
    assert_eq!((highlight_seen(&pixels), fringe_untouched(&pixels)), ((false, true, true), true), "root frame");
    clear(&mut h, frame.background);
    h.renderer.render_frame_content(&h.view, &frame, &mut h.atlas, W, H, 0.0, 0.0, false, 0.0, None, 1.0);
    let pixels = read_back(&h);
    assert_eq!((highlight_seen(&pixels), fringe_untouched(&pixels)), ((false, true, true), true), "child frame content");
}

/// The same in a rounded layer, its content drawn under a stencil: the ink
/// past the text area blends over the layer's padding.
#[test]
fn a_rounded_layers_ink_past_the_text_area_blends_over_its_padding() {
    let Some(mut h) = try_harness() else {
        eprintln!("SKIP: no GPU adapter");
        return;
    };
    clear(&mut h, Color::BLACK);
    let mut child = highlighted_frame();
    child.layer.radius = 24.0;
    child.layer.outline = Some(Color::RED);
    h.renderer.render_child_frame(&h.view, &child, 0.0, 0.0,
        romacs_display_protocol::RootSurfaceRect::new(0.0, 0.0, SIZE.0, SIZE.1).unwrap(),
        &mut h.atlas, W, H, false, 0.0, false, 0, 0.0, 0.0, 1.0).expect("child picture admitted");
    assert_eq!(highlight_seen(&read_back(&h)), (false, true, true));
}

/// The signed distance from pixel (X, Y)'s centre to the target's box
/// inset by INSET, its corners RADIUS less INSET round.
fn rounded_distance(x: u16, y: u16, inset: f32, radius: f32) -> f32 {
    let (half_w, half_h) = (SIZE.0 / 2.0 - inset, SIZE.1 / 2.0 - inset);
    let r = (radius - inset).max(0.0);
    let qx = (f32::from(x) + 0.5 - SIZE.0 / 2.0).abs() - half_w + r;
    let qy = (f32::from(y) + 0.5 - SIZE.1 / 2.0).abs() - half_h + r;
    (qx.max(0.0).hypot(qy.max(0.0))) + qx.max(qy).min(0.0) - r
}

/// A glass layer the whole target, corners 24 round and a red hairline
/// round it, under white `M`s everywhere when INKED, unclipped.
fn glass(h: &mut Harness, inked: bool) -> Vec<u8> {
    clear(h, Color::BLACK);
    let mut child = FrameGlyphBuffer::with_size(SIZE.0, SIZE.1);
    child.background = Color::rgb(0.1, 0.1, 0.3);
    child.layer.radius = 24.0;
    child.layer.outline = Some(Color::RED);
    child.set_face(FaceId::new(0), Color::WHITE, None, 400, false, 0, None, 0, None, 0, None);
    child.set_draw_context(DisplayWindowId::new(1), GlyphRowRole::Text, None);
    for row in 0..8u8 {
        for col in 0..14u8 {
            if inked { child.add_char('M', f32::from(col) * 7.0 - 4.0, f32::from(row) * 9.0 - 6.0, 8.0, 18.0, 14.0, false); }
        }
    }
    h.renderer.render_child_frame(&h.view, &child, 0.0, 0.0,
        romacs_display_protocol::RootSurfaceRect::new(0.0, 0.0, SIZE.0, SIZE.1).unwrap(),
        &mut h.atlas, W, H, false, 0.0, false, 0, 0.0, 0.0, 1.0).expect("child picture admitted");
    read_back(h)
}

#[test]
fn a_rounded_layers_content_leaves_its_rim_and_corners_alone() {
    let Some(mut h) = try_harness() else {
        eprintln!("SKIP: no GPU adapter");
        return;
    };
    assert_eq!((W, H), (96, 64), "SIZE is the target's");
    let (bare, inked) = (glass(&mut h, false), glass(&mut h, true));
    let (mut rim, mut inside) = (0, 0);
    for y in 0..64u16 {
        for x in 0..96u16 {
            let (at_x, at_y) = (u32::from(x), u32::from(y));
            // Inside the hairline by half a pixel, nothing of it shows.
            if rounded_distance(x, y, 1.0, 24.0) > -0.5 {
                rim += 1;
                assert_eq!(px(&inked, at_x, at_y), px(&bare, at_x, at_y), "content touched the rim or a corner at {x}, {y}");
            } else if px(&inked, at_x, at_y) != px(&bare, at_x, at_y) {
                inside += 1;
            }
        }
    }
    assert!(rim > 0 && inside > 0, "rim {rim}, inked inside {inside}");
}
