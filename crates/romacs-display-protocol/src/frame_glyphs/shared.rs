//! A frame's glyphs, shared by every copy of the frame until one of them
//! changes its glyphs: copying a frame copies a count, and the copy that
//! edits its glyphs takes them for its own then (copy on write). A layout
//! engine keeps the frame it sends to the renderer, for a blink or a moved
//! cursor; neither copy pays for the thousands of glyphs it shares.
use super::FrameGlyph;
use std::sync::Arc;

/// The glyphs of a `FrameGlyphBuffer`, read and printed as a `Vec`; any
/// mutable use copies them first when another frame shares them.
#[derive(Default, Clone)]
pub struct Glyphs(Arc<Vec<FrameGlyph>>);

impl Glyphs {
    /// No glyphs, with room for CAPACITY.
    #[must_use]
    pub fn with_capacity(capacity: usize) -> Self {
        Self(Arc::new(Vec::with_capacity(capacity)))
    }

    /// Whether these are OTHER's very glyphs, not a copy.
    #[must_use]
    pub fn shares(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl std::fmt::Debug for Glyphs {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(f)
    }
}

impl std::ops::Deref for Glyphs {
    type Target = Vec<FrameGlyph>;
    fn deref(&self) -> &Vec<FrameGlyph> {
        &self.0
    }
}

impl std::ops::DerefMut for Glyphs {
    fn deref_mut(&mut self) -> &mut Vec<FrameGlyph> {
        Arc::make_mut(&mut self.0)
    }
}

impl PartialEq for Glyphs {
    fn eq(&self, other: &Self) -> bool {
        self.shares(other) || *self.0 == *other.0
    }
}

impl From<Vec<FrameGlyph>> for Glyphs {
    fn from(glyphs: Vec<FrameGlyph>) -> Self {
        Self(Arc::new(glyphs))
    }
}

impl<'a> IntoIterator for &'a Glyphs {
    type Item = &'a FrameGlyph;
    type IntoIter = std::slice::Iter<'a, FrameGlyph>;
    fn into_iter(self) -> Self::IntoIter {
        self.0.iter()
    }
}

impl<'a> IntoIterator for &'a mut Glyphs {
    type Item = &'a mut FrameGlyph;
    type IntoIter = std::slice::IterMut<'a, FrameGlyph>;
    fn into_iter(self) -> Self::IntoIter {
        Arc::make_mut(&mut self.0).iter_mut()
    }
}

impl PartialEq<Glyphs> for Vec<FrameGlyph> {
    fn eq(&self, other: &Glyphs) -> bool {
        *self == *other.0
    }
}
