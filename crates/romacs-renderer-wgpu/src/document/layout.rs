//! Where pages lie in a document view: one column, top to bottom, each page
//! centred, a gap between them. Pure geometry in logical pixels; the store
//! scales to device pixels when it draws.

use romacs_display_protocol::document::DocumentFit;

/// Logical pixels between two pages and around the column.
pub const GAP: f32 = 12.0;

/// The column of a document at one scale: each page's top and size.
#[derive(Debug, Clone, PartialEq)]
pub struct Column {
    /// Logical pixels per point.
    pub scale: f32,
    /// Each page's top, from the column's top.
    pub tops: Vec<f32>,
    /// Each page's size in logical pixels.
    pub sizes: Vec<(f32, f32)>,
    /// The column's height.
    pub height: f32,
    /// The surface's width the pages are centred in.
    pub width: f32,
}

/// The scale FIT gives pages of SIZES (points) in a surface of SURFACE
/// logical pixels.
#[must_use]
pub fn fit_scale(fit: DocumentFit, sizes: &[(f32, f32)], surface: (f32, f32)) -> f32 {
    let widest = sizes.iter().map(|s| s.0).fold(1.0f32, f32::max);
    let tallest = sizes.iter().map(|s| s.1).fold(1.0f32, f32::max);
    let room = ((surface.0 - 2.0 * GAP).max(16.0), (surface.1 - 2.0 * GAP).max(16.0));
    match fit {
        DocumentFit::Width => room.0 / widest,
        DocumentFit::Page => (room.0 / widest).min(room.1 / tallest),
        DocumentFit::Scale(scale) => scale.clamp(0.05, 16.0),
    }
}

/// SIZES (points) laid out at SCALE in a surface WIDTH wide.
#[must_use]
pub fn column(sizes: &[(f32, f32)], scale: f32, width: f32) -> Column {
    let sizes: Vec<(f32, f32)> = sizes.iter().map(|&(w, h)| (w * scale, h * scale)).collect();
    let mut tops = Vec::with_capacity(sizes.len());
    let mut at = GAP;
    for &(_, h) in &sizes {
        tops.push(at);
        at += h + GAP;
    }
    Column { scale, tops, sizes, height: at, width }
}

impl Column {
    /// Page I's (zero-based) left edge.
    #[must_use]
    pub fn left(&self, i: usize) -> f32 {
        ((self.width - self.sizes[i].0) / 2.0).max(GAP)
    }

    /// The widest a page is, plus the gaps: how wide the column is.
    #[must_use]
    pub fn span(&self) -> f32 {
        self.sizes.iter().map(|s| s.0).fold(0.0, f32::max) + 2.0 * GAP
    }

    /// The zero-based pages any part of which lies between TOP and BOTTOM.
    #[must_use]
    pub fn visible(&self, top: f32, bottom: f32) -> std::ops::Range<usize> {
        let first = self.tops.partition_point(|&t| t < top).saturating_sub(1);
        let first = (first..self.tops.len()).find(|&i| self.tops[i] + self.sizes[i].1 > top).unwrap_or(self.tops.len());
        let end = self.tops.partition_point(|&t| t < bottom);
        first..end.max(first)
    }

    /// The zero-based page at column height Y, and Y's height down it in
    /// points; the nearest page when Y is in a gap.
    #[must_use]
    pub fn page_at(&self, y: f32) -> Option<(usize, f32)> {
        if self.tops.is_empty() {
            return None;
        }
        let i = self.tops.partition_point(|&t| t <= y).saturating_sub(1);
        Some((i, ((y - self.tops[i]) / self.scale).clamp(0.0, self.sizes[i].1 / self.scale)))
    }

    /// The column height of point Y down zero-based page I.
    #[must_use]
    pub fn height_of(&self, i: usize, y: f32) -> f32 {
        self.tops.get(i).map_or(0.0, |top| top + y * self.scale)
    }

    /// The highest the view's top may be in a surface HEIGHT high.
    #[must_use]
    pub fn most(&self, height: f32) -> f32 {
        (self.height - height).max(0.0)
    }
}

#[cfg(test)]
#[expect(clippy::float_cmp, reason = "exact fixture geometry")]
mod tests {
    use super::*;

    fn book() -> Column {
        column(&[(100.0, 200.0), (100.0, 200.0), (200.0, 100.0)], 2.0, 500.0)
    }

    #[test]
    fn pages_stack_with_gaps() {
        let c = book();
        assert_eq!(c.tops, vec![GAP, GAP * 2.0 + 400.0, GAP * 3.0 + 800.0]);
        assert_eq!(c.height, GAP * 4.0 + 1000.0);
        assert_eq!(c.left(0), 150.0);
        assert_eq!(c.left(2), 50.0);
    }

    #[test]
    fn visible_pages_are_those_crossing_the_window() {
        let c = book();
        assert_eq!(c.visible(0.0, 100.0), 0..1);
        assert_eq!(c.visible(300.0, 500.0), 0..2);
        assert_eq!(c.visible(420.0, 430.0), 1..2);
        assert_eq!(c.visible(2000.0, 3000.0), 3..3);
    }

    #[test]
    fn a_height_maps_to_a_page_point_and_back() {
        let c = book();
        let (page, y) = c.page_at(c.height_of(1, 50.0)).unwrap();
        assert_eq!((page, y), (1, 50.0));
        assert_eq!(c.page_at(0.0), Some((0, 0.0)));
    }

    #[test]
    fn fits_take_the_widest_and_tallest_page() {
        let sizes = [(100.0, 200.0), (200.0, 100.0)];
        let width = fit_scale(DocumentFit::Width, &sizes, (424.0, 300.0));
        assert_eq!(width, 2.0);
        let page = fit_scale(DocumentFit::Page, &sizes, (424.0, 224.0));
        assert_eq!(page, 1.0);
        assert_eq!(fit_scale(DocumentFit::Scale(100.0), &sizes, (1.0, 1.0)), 16.0);
    }
}
