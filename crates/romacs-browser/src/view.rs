//! A page's size as CEF asks for it.
//!
//! The session gives a page's viewport in device pixels with the window's
//! scale. CEF's `GetViewRect` is in CSS pixels (device / scale), and
//! `GetScreenInfo` carries the scale, so the page paints device pixels.
//! A popup widget's rectangle comes in CSS pixels too.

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

/// A popup widget's place in its page's view, in device pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DeviceRect {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

/// The CSS rectangle (x, y, width, height) CEF gives a popup widget, in
/// VIEWPORT's device pixels: each edge scaled and rounded, within `i32`,
/// a negative size as none.
#[must_use]
pub fn device_rect(viewport: Viewport, (x, y, width, height): (i32, i32, i32, i32)) -> DeviceRect {
    let scale = f64::from(scale(viewport));
    let device = |css: i32| {
        let pixels = (f64::from(css) * scale).round().clamp(f64::from(i32::MIN), f64::from(i32::MAX));
        #[expect(clippy::cast_possible_truncation, reason = "clamped to i32's range and rounded")]
        let pixels = pixels as i32;
        pixels
    };
    let size = |at: i32, length: i32| device(at.saturating_add(length.max(0))).saturating_sub(device(at)).max(0).cast_unsigned();
    DeviceRect { x: device(x), y: device(y), width: size(x, width), height: size(y, height) }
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

    #[test]
    fn a_popup_rect_is_scaled_to_device_pixels() {
        let at = |scale| Viewport { width: 800, height: 600, scale };
        assert_eq!(device_rect(at(1.0), (10, 20, 100, 50)), DeviceRect { x: 10, y: 20, width: 100, height: 50 });
        assert_eq!(device_rect(at(1.5), (11, -3, 101, 50)), DeviceRect { x: 17, y: -5, width: 151, height: 76 });
        assert_eq!(device_rect(at(0.0), (4, 4, 8, 8)), DeviceRect { x: 4, y: 4, width: 8, height: 8 }, "a bad scale is 1");
        assert_eq!(device_rect(at(2.0), (0, 0, -5, 3)), DeviceRect { x: 0, y: 0, width: 0, height: 6 });
        let huge = device_rect(at(4.0), (i32::MAX, i32::MIN, i32::MAX, i32::MAX));
        assert_eq!((huge.x, huge.y, huge.width), (i32::MAX, i32::MIN, 0));
    }
}
