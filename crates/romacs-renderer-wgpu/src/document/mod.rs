//! Native document views. `store` is the render-thread state of every
//! document surface (view, scroll animation, page jobs, pointer), over
//! [`DocumentGpuHost`]; the renderer implements the host in
//! `renderer/documents.rs`, drawing page textures into a surface texture it
//! installs in the shader-surface cache, as models do.

pub mod layout;
pub mod store;

pub use store::{DocumentStore, Message, Opened, Opening, PageSource, Pending, Picture, Ticked};



/// A page picture the host holds: one page at one width in device pixels,
/// inverted or not.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct PageKey {
    pub page: u32,
    pub width: u32,
    pub invert: bool,
}

/// One page picture placed in the surface, in device pixels from the
/// surface's top-left: x0 y0 x1 y1, which may run past the surface (clipped).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PlacedPage {
    pub key: PageKey,
    pub rect: [f32; 4],
}

/// A tinted rectangle drawn over the pages, device pixels; colour is sRGB
/// with straight alpha, blended over the page as a highlighter is.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Tint {
    pub rect: [f32; 4],
    pub color: [f32; 4],
}

/// One drawing of a document surface: the background (opaque sRGB), the
/// pages (drawn in order) and the tints over them.
#[derive(Debug, Clone, PartialEq)]
pub struct DocumentDraw {
    pub background: [f32; 3],
    pub pages: Vec<PlacedPage>,
    pub tints: Vec<Tint>,
}

/// What a document surface needs of the renderer.
pub trait DocumentGpuHost {
    /// Make (or remake at a new size) surface `id`'s target: `logical` size
    /// in logical pixels at `scale`, installed in the shader-surface cache
    /// for compositing. Answers its size in device pixels.
    ///
    /// # Errors
    /// Returns an error if the target texture cannot be created.
    fn document_target(&mut self, id: u32, logical: (u32, u32), scale: f32) -> Result<(u32, u32), String>;
    /// Upload a page picture of surface `id`: `rgba` is opaque RGBA8,
    /// `width` by `height`, row-major without padding.
    ///
    /// # Errors
    /// Returns an error if the buffer size does not match `width * height * 4`.
    fn document_page_upload(&mut self, id: u32, key: PageKey, width: u32, height: u32, rgba: &[u8]) -> Result<(), String>;
    /// Forget a page picture of surface `id`. Idempotent.
    fn document_page_drop(&mut self, id: u32, key: PageKey);
    /// Draw surface `id`'s target as `draw` says. A page `draw` names that
    /// was never uploaded is left out.
    ///
    /// # Errors
    /// Returns an error if surface `id` has no target or the draw batch fails.
    fn document_draw(&mut self, id: u32, draw: &DocumentDraw) -> Result<(), String>;
    /// Release every GPU resource of surface `id`. Idempotent.
    fn document_free(&mut self, id: u32);
}
