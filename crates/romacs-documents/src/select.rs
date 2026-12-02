//! Text selection between two points, as a PDF viewer drags it: pure.
//!
//! Each point picks the character nearest it, preferring the nearest line
//! and then the nearest character on that line. Everything between the two
//! characters, in reading order, is selected.

use crate::geometry::{distance, union};
use crate::{Rect, Selection};

/// A character of a page, its box, and the index of its line in reading order.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Glyph {
    pub(crate) ch: char,
    pub(crate) rect: Rect,
    pub(crate) line: usize,
}

pub(crate) fn select(glyphs: &[Glyph], from: (f32, f32), to: (f32, f32)) -> Selection {
    let (Some(a), Some(b)) = (nearest(glyphs, from), nearest(glyphs, to)) else {
        return Selection::default();
    };
    let chosen = &glyphs[a.min(b)..=a.max(b)];
    Selection {
        text: text(chosen),
        rects: line_rects(chosen),
    }
}

/// The index of the glyph nearest `point`: the nearest line wins, then the
/// nearest character on it, then the earlier one.
fn nearest(glyphs: &[Glyph], point: (f32, f32)) -> Option<usize> {
    glyphs
        .iter()
        .enumerate()
        .map(|(index, glyph)| {
            let (dx, dy) = distance(glyph.rect, point);
            (dy, dx, index)
        })
        .min_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal))
        .map(|(_, _, index)| index)
}

fn text(glyphs: &[Glyph]) -> String {
    let mut text = String::new();
    for (index, glyph) in glyphs.iter().enumerate() {
        if index > 0 && glyphs[index - 1].line != glyph.line {
            text.push('\n');
        }
        text.push(glyph.ch);
    }
    text
}

fn line_rects(glyphs: &[Glyph]) -> Vec<Rect> {
    glyphs
        .chunk_by(|a, b| a.line == b.line)
        .map(|line| line.iter().map(|glyph| glyph.rect).reduce(union).unwrap_or_default())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two lines of 10-point-wide characters: "ab" at y 0..10, "cd" at y 20..30.
    fn page() -> Vec<Glyph> {
        let glyph = |ch, x: f32, y: f32, line| Glyph {
            ch,
            rect: [x, y, x + 10.0, y + 10.0],
            line,
        };
        vec![
            glyph('a', 0.0, 0.0, 0),
            glyph('b', 10.0, 0.0, 0),
            glyph('c', 0.0, 20.0, 1),
            glyph('d', 10.0, 20.0, 1),
        ]
    }

    #[test]
    fn selects_across_lines_with_one_rect_per_line() {
        let selection = select(&page(), (15.0, 5.0), (5.0, 25.0));
        assert_eq!(selection.text, "b\nc");
        assert_eq!(
            selection.rects,
            [[10.0, 0.0, 20.0, 10.0], [0.0, 20.0, 10.0, 30.0]]
        );
    }

    #[test]
    fn a_backward_drag_selects_the_same_text() {
        let forward = select(&page(), (1.0, 1.0), (19.0, 29.0));
        let backward = select(&page(), (19.0, 29.0), (1.0, 1.0));
        assert_eq!(forward, backward);
        assert_eq!(forward.text, "ab\ncd");
    }

    #[test]
    fn a_point_beside_a_line_picks_that_lines_nearest_character() {
        let selection = select(&page(), (100.0, 22.0), (100.0, 22.0));
        assert_eq!(selection.text, "d");
    }

    #[test]
    fn an_empty_page_selects_nothing() {
        assert_eq!(select(&[], (0.0, 0.0), (1.0, 1.0)), Selection::default());
    }
}
