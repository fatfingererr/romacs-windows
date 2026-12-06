//! Coherent cursor paint: the one seam between GNU-compatible resolved
//! cursor paint and what the renderer draws, the box and the glyph it
//! covers in inverse video.

use romacs_display_protocol::frame_glyphs::{FrameGlyph, WindowCursor};
use romacs_display_protocol::types::Color;

/// GNU-compatible paint resolved by layout from the cursor face, glyph face,
/// and frame cursor colors.  Visual effects cannot construct this type from a
/// post-effect color accidentally.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct ResolvedCursorPaint {
    box_background: Color,
    glyph_foreground: Color,
}

impl ResolvedCursorPaint {
    pub(super) const fn new(box_background: Color, glyph_foreground: Color) -> Self {
        Self {
            box_background,
            glyph_foreground,
        }
    }
}

/// Cursor paint as presented. Keeping the box and glyph colors together prevents renderer passes from
/// independently re-resolving half of the inverse-video pair.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct PresentedCursorPaint {
    pub(super) body_background: Color,
    pub(super) glyph_foreground: Color,
}

impl PresentedCursorPaint {
    pub(super) const fn resolve(resolved: ResolvedCursorPaint) -> Self {
        Self {
            body_background: resolved.box_background,
            glyph_foreground: resolved.glyph_foreground,
        }
    }
}

/// The filled box whose covered characters draw in its inverse video.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct InverseVideoCell {
    pub(super) cursor: WindowCursor,
    pub(super) paint: PresentedCursorPaint,
}

impl InverseVideoCell {
    /// Whether GLYPH draws in the inverse video (`WindowCursor::covers`).
    pub(super) fn covers(&self, glyph: &FrameGlyph) -> bool {
        self.cursor.covers(glyph)
    }
}
