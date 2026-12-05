use romacs_display_protocol::types::Rect;

use super::{ClippedMediaRect, clipped_surface_rect};

/// A rect as `(draw_x, draw_y, draw_w, draw_h, u0, u1, v0, v1)`.
fn parts(rect: ClippedMediaRect) -> [f32; 8] {
    [rect.draw_x, rect.draw_y, rect.draw_width, rect.draw_height, rect.u_min, rect.u_max, rect.v_min, rect.v_max]
}

fn assert_close(got: Option<ClippedMediaRect>, want: [f32; 8]) {
    let got = parts(got.expect("a drawn rect"));
    assert!(got.iter().zip(want).all(|(g, w)| (g - w).abs() < 1e-4), "got {got:?}, want {want:?}");
}

const GLYPH: (f32, f32, f32, f32) = (10.0, 20.0, 100.0, 50.0);

/// A shader, document or model surface stretches over its whole glyph.
#[test]
fn a_stretched_surface_spans_its_glyph() {
    assert_close(clipped_surface_rect(GLYPH, None, None, 1.0), [10.0, 20.0, 100.0, 50.0, 0.0, 1.0, 0.0, 1.0]);
}

/// A page painted larger than its glyph shows its top-left, 1:1.
#[test]
fn a_larger_native_texture_crops_from_its_top_left() {
    assert_close(
        clipped_surface_rect(GLYPH, None, Some((200.0, 100.0)), 1.0),
        [10.0, 20.0, 100.0, 50.0, 0.0, 0.5, 0.0, 0.5],
    );
}

/// A page painted smaller than its glyph draws short, 1:1, not stretched.
#[test]
fn a_smaller_native_texture_draws_short_from_its_top_left() {
    assert_close(
        clipped_surface_rect(GLYPH, None, Some((50.0, 25.0)), 1.0),
        [10.0, 20.0, 50.0, 25.0, 0.0, 1.0, 0.0, 1.0],
    );
}

/// At a fractional scale a texture within one device pixel of the glyph
/// (a rounded device size) spans the glyph exactly: no seam, whole UVs.
#[test]
fn a_texture_within_a_device_pixel_spans_the_glyph() {
    let scale = 1.25;
    let rounded = (100.5, 49.6);
    assert_close(clipped_surface_rect(GLYPH, None, Some(rounded), scale), [10.0, 20.0, 100.0, 50.0, 0.0, 1.0, 0.0, 1.0]);
    let beyond = (100.0 + 1.0 / scale + 0.01, 50.0);
    let rect = parts(clipped_surface_rect(GLYPH, None, Some(beyond), scale).expect("a drawn rect"));
    assert!(rect[5] < 1.0, "a texture past the tolerance crops: {rect:?}");
}

/// A clip on all four edges trims the drawn rect and the texture span it
/// shows together, the texture staying 1:1.
#[test]
fn a_clip_on_every_edge_trims_place_and_texture() {
    let clip = Rect { x: 20.0, y: 30.0, width: 60.0, height: 20.0 };
    assert_close(
        clipped_surface_rect(GLYPH, Some(&clip), Some((200.0, 100.0)), 1.0),
        [20.0, 30.0, 60.0, 20.0, 0.05, 0.35, 0.1, 0.3],
    );
    assert_close(
        clipped_surface_rect(GLYPH, Some(&clip), None, 1.0),
        [20.0, 30.0, 60.0, 20.0, 0.1, 0.7, 0.2, 0.6],
    );
}

/// A clip that covers the drawn part of a short texture leaves it whole;
/// one beside the drawn part leaves nothing.
#[test]
fn a_clip_meets_only_the_drawn_part() {
    let wide = Rect { x: 0.0, y: 0.0, width: 500.0, height: 500.0 };
    assert_close(
        clipped_surface_rect(GLYPH, Some(&wide), Some((50.0, 25.0)), 1.0),
        [10.0, 20.0, 50.0, 25.0, 0.0, 1.0, 0.0, 1.0],
    );
    let past_short = Rect { x: 70.0, y: 20.0, width: 40.0, height: 50.0 };
    assert!(clipped_surface_rect(GLYPH, Some(&past_short), Some((50.0, 25.0)), 1.0).is_none());
}

/// An empty glyph draws nothing, clipped or not.
#[test]
fn an_empty_glyph_draws_nothing() {
    assert!(clipped_surface_rect((10.0, 20.0, 0.0, 50.0), None, None, 1.0).is_none());
    assert!(clipped_surface_rect((10.0, 20.0, 100.0, 0.0), None, Some((8.0, 8.0)), 1.0).is_none());
}

/// A clip that misses the glyph draws nothing.
#[test]
fn a_clip_outside_the_glyph_draws_nothing() {
    let clip = Rect { x: 200.0, y: 0.0, width: 10.0, height: 10.0 };
    assert!(clipped_surface_rect(GLYPH, Some(&clip), None, 1.0).is_none());
    assert!(clipped_surface_rect(GLYPH, Some(&clip), Some((200.0, 100.0)), 1.0).is_none());
}
