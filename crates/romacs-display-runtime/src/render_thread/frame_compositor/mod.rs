//! Compositor-owned visual state for one top-level GUI frame.
//!
//! The compositor holds the immutable editor scene the render thread is
//! currently presenting, plus every piece of renderer-owned visual state
//! layered over it: retained scene textures, cursor visuals, child-frame
//! presentations, and media surfaces.
//!
//! GNU-compatible editor state stays authoritative and changes atomically;
//! nothing here mutates window geometry or re-runs Lisp. See
//! `tmp/romacs-temporal-presentation-architecture.md` for the target
//! ownership model this module is being grown into.

use std::collections::HashSet;

use super::child_frames::ChildFrameManager;
use romacs_display_protocol::frame_glyphs::FrameGlyphBuffer;
use romacs_renderer_wgpu::{FullFrameTexture, RendererFrameEffects, WgpuGlyphAtlas};

mod child_frames;
mod media;

/// Glyph composition and rendering state for a frame window.
pub(crate) struct FrameCompositor {
    /// The presentation drawn from, shared with the draw that reads it: a
    /// draw copies it only to change it (`take_current_frame_for_render`).
    pub current_frame: Option<std::sync::Arc<FrameGlyphBuffer>>,
    /// Text animations drawn over the current frame at every draw.
    pub(in crate::render_thread) text_animations: super::text_animations::TextAnimations,
    /// Owners' pane pictures drawn over the current frame.
    pub(in crate::render_thread) pane_layers: super::pane_layers::PaneLayers,
    /// Video identities present in the root or any accepted child
    /// presentation. Rebuilt only when editor presentation data changes, so
    /// decoder wakeups do not rescan every glyph at video frame rate.
    /// Unique generation of the composed editor scene. Frame replacement and
    /// renderer-owned terminal replacement both advance it, so face
    /// aggregation and retained-static rendering cannot observe stale state.
    pub current_scene_generation: u64,
    pub child_frames: ChildFrameManager,
    hidden_child_frames: HashSet<u64>,
    pub(super) pending_child_frame_removals_to_present: Vec<u64>,
    pub glyph_atlas: Option<WgpuGlyphAtlas>,
    /// Content of the scene changed: the next frame must repaint layers.
    pub dirty: bool,
    pub renderer_effects: RendererFrameEffects,
    /// Retained cursorless static scene for the compositor-only fast path
    /// (frame scheduling plan, Stage 4). Built lazily from the current frame
    /// and reused across cursor-only frames; invalidated on any full render.
    pub(super) retained_static: Option<RetainedStatic>,
    /// The root glyph pass's cursorless picture, kept up to date by the
    /// rows each frame changes (`romacs_renderer_wgpu::RootPicture`; the
    /// pass decides when a frame is drawn through it, `render_pass::scene`).
    pub(in crate::render_thread) root_picture: Option<romacs_renderer_wgpu::RootPicture>,
    /// The surfaces the last presented picture referenced, root and child
    /// frames, drawn or not: the window to redraw when one is written.
    shown_surfaces: HashSet<u32>,
}

impl FrameCompositor {
    /// Mark the scene dirty while a renderer effect still draws; whether one
    /// does.
    pub(in crate::render_thread) fn mark_active_visuals_dirty(&mut self) -> bool {
        if !self.renderer_effects.needs_redraw() {
            return false;
        }
        self.dirty = true;
        true
    }

    /// Halt or resume the motion of the text animations, the panes' too,
    /// as the window loses or regains focus.
    pub(in crate::render_thread) fn focus_animations(&mut self, focused: bool) {
        self.text_animations.focus(focused);
        self.pane_layers.focus(focused);
    }

    /// The same, as the window is occluded or exposed.
    pub(in crate::render_thread) fn occlude_animations(&mut self, occluded: bool) {
        self.text_animations.occlude(occluded);
        self.pane_layers.occlude(occluded);
    }

    /// A compositor holding no scene yet.
    ///
    /// `glyph_atlas` is `None` before the wgpu device exists (and again after
    /// device loss); every other field starts empty, so this is the single
    /// construction path for both frame-render-state constructors.
    pub(super) fn new(glyph_atlas: Option<WgpuGlyphAtlas>) -> Self {
        Self {
            current_frame: None,
            text_animations: Default::default(),
            pane_layers: Default::default(),
            current_scene_generation: 0,
            child_frames: ChildFrameManager::new(),
            hidden_child_frames: HashSet::new(),
            pending_child_frame_removals_to_present: Vec::new(),
            glyph_atlas,
            dirty: false,
            renderer_effects: RendererFrameEffects::default(),
            retained_static: None,
            root_picture: None,
            shown_surfaces: HashSet::new(),
        }
    }

    /// A frame presented: its glyph passes referenced REFERENCED, and a
    /// retained raster of the same scene, blitted or built, the surfaces it
    /// records.
    pub(in crate::render_thread) fn note_shown_surfaces(&mut self, referenced: HashSet<u32>) {
        let retained = self.retained_static.as_ref().filter(|retained| retained.generation == self.current_scene_generation);
        self.shown_surfaces = referenced.into_iter().chain(retained.into_iter().flat_map(|retained| retained.models.surfaces())).collect();
    }

    /// Whether the last presented picture shows any of SURFACES.
    pub(in crate::render_thread) fn shows_any(&self, surfaces: &HashSet<u32>) -> bool {
        !self.shown_surfaces.is_disjoint(surfaces)
    }
}

/// A cursorless render of the current scene, retained across cursor-only
/// frames so an ambient cursor effect composites over it instead of
/// re-running the glyph pipeline. Validity is keyed on the generation, the
/// size, the snapshot of every native model it pictures and the content
/// revision of every surface it referenced.
pub(crate) struct RetainedStatic {
    /// The scene texture, its GPU-budget category and its cost as one value.
    ///
    /// It used to be a raw `wgpu::Texture` nothing read, kept alive by an
    /// `#[allow(dead_code)]`, beside a `width`/`height` pair the per-frame
    /// census re-derived a byte count from. Three descriptions of one
    /// allocation, any two of which could disagree; now there is one.
    pub(super) texture: FullFrameTexture,
    /// Image-pipeline bind group for blitting the texture to the surface.
    pub(super) bind_group: wgpu::BindGroup,
    /// `current_scene_generation` this was built from; a new scene commit
    /// bumps that stamp and invalidates this.
    pub(super) generation: u64,
    /// The raster's model provenance (every model it composited, root and
    /// child, at the snapshot drawn) and dependencies (every model its
    /// glyphs referenced, drawable or not, as the store had it then).
    pub(super) models: crate::render_thread::render_pass::retained_static::RetainedModels,
}

impl RetainedStatic {
    pub(super) fn new(texture: FullFrameTexture, bind_group: wgpu::BindGroup) -> Self {
        Self {
            texture,
            bind_group,
            // Sentinel: no valid scene captured yet, forcing a build on the
            // first fast-path frame.
            generation: u64::MAX,
            models: Default::default(),
        }
    }
}
