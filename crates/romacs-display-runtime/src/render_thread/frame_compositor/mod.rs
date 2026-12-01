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

use std::collections::{HashMap, HashSet};

use super::child_frames::ChildFrameManager;
use super::cursor::CursorState;
use romacs_display_protocol::frame_glyphs::FrameGlyphBuffer;
use romacs_renderer_wgpu::{FullFrameTexture, RendererFrameEffects, WgpuGlyphAtlas};

mod child_frames;
mod cursor;
mod media;
pub(in crate::render_thread) mod motion;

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
    /// Only the cursor layer changed (a motion step). The composite fast
    /// path reproduces such a frame from the retained scene, so this asks for
    /// a cursor-only frame rather than a repaint. Kept separate from `dirty`
    /// because anything that sets `dirty` outranks it in the demand model.
    pub(super) cursor_dirty: bool,
    pub(super) visual_cursors: HashMap<i64, CursorState>,
    pub renderer_effects: RendererFrameEffects,
    /// Retained cursorless static scene for the compositor-only fast path
    /// (frame scheduling plan, Stage 4). Built lazily from the current frame
    /// and reused across cursor-only frames; invalidated on any full render.
    pub(super) retained_static: Option<RetainedStatic>,
    /// The root glyph pass's cursorless picture, kept up to date by the
    /// rows each frame changes (`romacs_renderer_wgpu::RootPicture`; the
    /// pass decides when a frame is drawn through it, `render_pass::scene`).
    pub(in crate::render_thread) root_picture: Option<romacs_renderer_wgpu::RootPicture>,
    /// How child frames live and die, from the current quality policy.
    pub(super) child_frame_motion: crate::render_thread::render_quality::ChildFrameMotionSpecs,
}

impl FrameCompositor {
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
            cursor_dirty: false,
            visual_cursors: HashMap::new(),
            renderer_effects: RendererFrameEffects::default(),
            retained_static: None,
            root_picture: None,
            child_frame_motion:
                crate::render_thread::render_quality::ChildFrameMotionSpecs::INSTANT,
        }
    }
}

/// A cursorless render of the current scene, retained across cursor-only
/// frames so an ambient cursor effect composites over it instead of
/// re-running the glyph pipeline. Validity is keyed on the generation, the
/// size and the snapshot of every native model it pictures.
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
