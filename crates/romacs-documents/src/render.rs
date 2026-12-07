//! Rendering a page, or an area of it, to opaque RGBA at a requested width.

use mupdf::{Colorspace, Device, Matrix, Page, Pixmap};

use crate::geometry::{clip, from_rect};
use crate::oklab::Inverter;
use crate::{Error, Pixels, Rect};

/// Renders `crop` of the page (all of it when None) on white at the
/// requested width, fitting both edges to the limit when given.
pub(crate) fn render(
    page: &Page,
    crop: Option<Rect>,
    width: u32,
    max_edge: Option<u32>,
    invert: bool,
) -> Result<Pixels, Error> {
    let area = drawn_area(from_rect(page.bounds()?), crop)?;
    let (area_width, area_height) = (area[2] - area[0], area[3] - area[1]);
    let (width, height) = pixel_size(width, max_edge, area_width, area_height)?;
    let mut pixmap = Pixmap::new_with_w_h(&Colorspace::device_rgb(), to_i32(width)?, to_i32(height)?, false)?;
    pixmap.clear_with(255)?;
    let mut ctm = Matrix::new_translate(-area[0], -area[1]);
    ctm.concat(Matrix::new_scale(scale(width, area_width), scale(height, area_height)));
    draw(page, &pixmap, &ctm)?;
    let layout = Layout {
        width: width as usize,
        height: height as usize,
        stride: usize::try_from(pixmap.stride()).unwrap_or(0),
        components: usize::from(pixmap.n()),
    };
    Ok(Pixels { width, height, rgba: to_rgba(pixmap.samples(), layout, invert)?, area })
}

/// The area of a page with `bounds` a render draws: `crop` within it, or all.
fn drawn_area(bounds: Rect, crop: Option<Rect>) -> Result<Rect, Error> {
    match crop {
        None => Ok(bounds),
        Some(rect) => clip(rect, bounds).ok_or(Error::EmptyRender),
    }
}

/// Runs the page into `pixmap`; the device closes when it drops, here.
fn draw(page: &Page, pixmap: &Pixmap, ctm: &Matrix) -> Result<(), Error> {
    let device = Device::from_pixmap(pixmap)?;
    page.run(&device, ctm)?;
    Ok(())
}

/// Pixels per point.
#[expect(
    clippy::cast_precision_loss,
    reason = "pixel sizes stay far below f32's exact 2^24"
)]
fn scale(pixels: u32, points: f32) -> f32 {
    pixels as f32 / points
}

fn to_i32(value: u32) -> Result<i32, Error> {
    i32::try_from(value).map_err(|_| Error::EmptyRender)
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "pixel dimensions are rounded, positive and checked before allocation"
)]
fn pixel_size(width: u32, max_edge: Option<u32>, page_width: f32, page_height: f32) -> Result<(u32, u32), Error> {
    let usable = |value: f32| value.is_finite() && value > 0.0;
    if width == 0 || max_edge == Some(0) || !usable(page_width) || !usable(page_height) {
        return Err(Error::EmptyRender);
    }
    let (w, h) = (f64::from(page_width), f64::from(page_height));
    let width = f64::from(width);
    let width = max_edge.map_or(width, |edge| width.min(f64::from(edge)).min(f64::from(edge) * w / h));
    let height = (width * h / w).round();
    if height >= f64::from(i32::MAX) {
        return Err(Error::EmptyRender);
    }
    Ok(((width.round() as u32).max(1), (height as u32).max(1)))
}

/// How `MuPDF` laid out a pixmap's samples.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Layout {
    pub(crate) width: usize,
    pub(crate) height: usize,
    pub(crate) stride: usize,
    pub(crate) components: usize,
}

/// Packs RGB(A) samples, rows `stride` bytes apart, into opaque RGBA8,
/// inverting each pixel's lightness when `invert`.
pub(crate) fn to_rgba(samples: &[u8], layout: Layout, invert: bool) -> Result<Vec<u8>, Error> {
    let row_bytes = layout.width * layout.components;
    let short = layout.components < 3
        || layout.stride < row_bytes
        || samples.len() < layout.stride * layout.height.saturating_sub(1) + row_bytes;
    if short {
        return Err(Error::MuPdf("the rendered pixmap is smaller than its size".into()));
    }
    let inverter = invert.then(Inverter::new);
    let mut rgba = Vec::with_capacity(layout.width * layout.height * 4);
    for row in samples.chunks(layout.stride).take(layout.height) {
        for pixel in row[..row_bytes].chunks_exact(layout.components) {
            let rgb = [pixel[0], pixel[1], pixel[2]];
            let [r, g, b] = inverter.as_ref().map_or(rgb, |inverter| inverter.pixel(rgb));
            rgba.extend([r, g, b, 0xff]);
        }
    }
    Ok(rgba)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn height_follows_the_aspect() {
        assert_eq!(pixel_size(306, None, 612.0, 792.0), Ok((306, 396)));
        assert_eq!(pixel_size(1000, None, 1000.0, 0.1), Ok((1000, 1)));
        assert_eq!(pixel_size(0, None, 612.0, 792.0), Err(Error::EmptyRender));
        assert_eq!(pixel_size(10, None, 0.0, 792.0), Err(Error::EmptyRender));
    }

    #[test]
    fn estimated_width_fits_both_edges_of_the_loaded_page() {
        let limit = Some(8192);
        assert_eq!(pixel_size(8192, limit, 80.0, 2400.0), Ok((273, 8192)));
        assert_eq!(pixel_size(8192, limit, 1.0, 24000.0), Ok((1, 8192)));
        assert_eq!(pixel_size(16000, limit, 600.0, 200.0), Ok((8192, 2731)));
    }

    #[test]
    fn packs_padded_rgb_rows_into_opaque_rgba() {
        let layout = Layout {
            width: 1,
            height: 2,
            stride: 4,
            components: 3,
        };
        let samples = [10, 20, 30, 99, 40, 50, 60];
        assert_eq!(
            to_rgba(&samples, layout, false),
            Ok(vec![10, 20, 30, 255, 40, 50, 60, 255])
        );
        let inverter = Inverter::new();
        let (first, second) = (inverter.pixel([10, 20, 30]), inverter.pixel([40, 50, 60]));
        let expected: Vec<u8> = [first, second].iter().flat_map(|rgb| [rgb[0], rgb[1], rgb[2], 255]).collect();
        assert_eq!(to_rgba(&samples, layout, true), Ok(expected));
        let light = |rgb: [u8; 3]| rgb.iter().map(|&v| u16::from(v)).sum::<u16>() > 450;
        assert!(light(first) && light(second), "dark pixels turn light: {first:?}, {second:?}");
    }

    #[test]
    fn a_crop_draws_only_its_part_of_the_page() {
        let page = [0.0, 0.0, 612.0, 792.0];
        assert_eq!(drawn_area(page, None), Ok(page));
        assert_eq!(drawn_area(page, Some([100.0, 700.0, 300.0, 900.0])), Ok([100.0, 700.0, 300.0, 792.0]));
        assert_eq!(drawn_area(page, Some([700.0, 0.0, 800.0, 10.0])), Err(Error::EmptyRender));
        // A 200x92 point area at 1000 pixels: far finer than the page at the edge limit.
        assert_eq!(pixel_size(1000, Some(8192), 200.0, 92.0), Ok((1000, 460)));
    }

    #[test]
    fn short_samples_are_an_error() {
        let layout = Layout {
            width: 2,
            height: 2,
            stride: 6,
            components: 3,
        };
        assert!(to_rgba(&[0; 8], layout, false).is_err());
    }
}
