//! Rendering a page to opaque RGBA at an exact width.

use mupdf::{Colorspace, Device, Matrix, Page, Pixmap};

use crate::{Error, Pixels};

/// Renders `page` exactly `width` pixels wide, the height by its aspect, on
/// white, anti-aliased; `invert` flips every colour for dark reading.
pub(crate) fn render(page: &Page, width: u32, invert: bool) -> Result<Pixels, Error> {
    let bounds = page.bounds()?;
    let height = scaled_height(width, bounds.width(), bounds.height())?;
    let (w, h) = (to_i32(width)?, to_i32(height)?);
    let mut pixmap = Pixmap::new_with_w_h(&Colorspace::device_rgb(), w, h, false)?;
    pixmap.clear_with(255)?;
    let mut ctm = Matrix::new_translate(-bounds.x0, -bounds.y0);
    ctm.concat(Matrix::new_scale(
        scale(width, bounds.width()),
        scale(height, bounds.height()),
    ));
    draw(page, &pixmap, &ctm)?;
    let layout = Layout {
        width: width as usize,
        height: height as usize,
        stride: usize::try_from(pixmap.stride()).unwrap_or(0),
        components: usize::from(pixmap.n()),
    };
    Ok(Pixels {
        width,
        height,
        rgba: to_rgba(pixmap.samples(), layout, invert)?,
    })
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

/// The height, in whole pixels, of a page `page_width` x `page_height`
/// rendered `width` pixels wide: at least one.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "the height is rounded, positive and checked below i32::MAX"
)]
pub(crate) fn scaled_height(width: u32, page_width: f32, page_height: f32) -> Result<u32, Error> {
    let usable = |value: f32| value.is_finite() && value > 0.0;
    if width == 0 || !usable(page_width) || !usable(page_height) {
        return Err(Error::EmptyRender);
    }
    let height = (f64::from(width) * f64::from(page_height) / f64::from(page_width)).round();
    if height >= f64::from(i32::MAX) {
        return Err(Error::EmptyRender);
    }
    Ok((height as u32).max(1))
}

/// How `MuPDF` laid out a pixmap's samples.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Layout {
    pub(crate) width: usize,
    pub(crate) height: usize,
    pub(crate) stride: usize,
    pub(crate) components: usize,
}

/// Packs RGB(A) samples, rows `stride` bytes apart, into opaque RGBA8.
pub(crate) fn to_rgba(samples: &[u8], layout: Layout, invert: bool) -> Result<Vec<u8>, Error> {
    let row_bytes = layout.width * layout.components;
    let short = layout.components < 3
        || layout.stride < row_bytes
        || samples.len() < layout.stride * layout.height.saturating_sub(1) + row_bytes;
    if short {
        return Err(Error::MuPdf("the rendered pixmap is smaller than its size".into()));
    }
    let flip = if invert { 0xff } else { 0 };
    let mut rgba = Vec::with_capacity(layout.width * layout.height * 4);
    for row in samples.chunks(layout.stride).take(layout.height) {
        for pixel in row[..row_bytes].chunks_exact(layout.components) {
            rgba.extend([pixel[0] ^ flip, pixel[1] ^ flip, pixel[2] ^ flip, 0xff]);
        }
    }
    Ok(rgba)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn height_follows_the_aspect() {
        assert_eq!(scaled_height(306, 612.0, 792.0), Ok(396));
        assert_eq!(scaled_height(1000, 1000.0, 0.1), Ok(1));
        assert_eq!(scaled_height(0, 612.0, 792.0), Err(Error::EmptyRender));
        assert_eq!(scaled_height(10, 0.0, 792.0), Err(Error::EmptyRender));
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
        assert_eq!(
            to_rgba(&samples, layout, true),
            Ok(vec![245, 235, 225, 255, 215, 205, 195, 255])
        );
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
