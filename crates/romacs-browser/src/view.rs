//! A page's size as CEF asks for it.
//!
//! The session gives a page's viewport in device pixels with the window's
//! scale. CEF's `GetViewRect` is in CSS pixels (device / scale), and
//! `GetScreenInfo` carries the scale, so the page paints device pixels.

use romacs_browser_proto::Viewport;

/// The scale of VIEWPORT, 1 when it is not a positive number.
#[must_use]
pub fn scale(viewport: Viewport) -> f32 {
    if viewport.scale.is_finite() && viewport.scale > 0.0 { viewport.scale } else { 1.0 }
}

/// VIEWPORT's width and height in CSS pixels, at least 1 each.
#[must_use]
pub fn css_size(viewport: Viewport) -> (i32, i32) {
    let css = |device: u32| {
        let pixels = (f64::from(device) / f64::from(scale(viewport))).round();
        // Within i32 by the clamp, and whole by the round.
        #[expect(clippy::cast_possible_truncation, reason = "clamped to i32's range and rounded")]
        let pixels = pixels.clamp(1.0, f64::from(i32::MAX)) as i32;
        pixels
    };
    (css(viewport.width), css(viewport.height))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn css_pixels_are_device_pixels_over_the_scale() {
        assert_eq!(css_size(Viewport { width: 1920, height: 1080, scale: 1.5 }), (1280, 720));
        assert_eq!(css_size(Viewport { width: 0, height: 7, scale: 2.0 }), (1, 4));
        assert_eq!(css_size(Viewport { width: 100, height: 50, scale: f32::NAN }), (100, 50));
    }
}
