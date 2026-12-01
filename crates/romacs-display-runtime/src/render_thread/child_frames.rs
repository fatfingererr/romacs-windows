//! Child frame management for the render thread.
//!
//! Manages child frames (posframe, which-key-posframe, etc.) as floating
//! overlays composited on top of the parent frame within a single winit window.
//!
//! A child frame is drawn whole, in place and opaque from the frame it
//! arrives on, and is gone on the frame after its removal. A Romacs layer
//! (one that glows) has the one motion left: its glow rises to its settled
//! opacity over [`ChildFrameEntry::glow_rise`], after its content already
//! shows.

use std::collections::HashMap;

use romacs_display_protocol::frame_time::{EventTime, FrameSample};
use romacs_display_protocol::motion_spec::MotionSpec;

use romacs_display_protocol::frame_glyphs::FrameGlyphBuffer;
use crate::render_thread::frame_compositor::motion::Motion;
use romacs_display_protocol::{
    PlaceChildQuery, PresentedClip, PresentedFramePlacement, PresentedFrameScene,
};

/// State for one child frame.
pub(crate) struct ChildFrameEntry {
    pub frame_id: u64,
    pub frame: FrameGlyphBuffer,
    /// Last applied native opacity; GNU nil retains this across payloads.
    pub applied_frame_alpha: f32,
    /// Computed absolute position on screen (from parent_x/parent_y)
    pub abs_x: f32,
    pub abs_y: f32,
    pub clip_in_root: PresentedClip,
    pub z_path: Vec<i32>,
    /// Frame counter when this entry was last updated
    pub last_updated: u64,
    /// Unique per-install stamp; the face aggregation signature uses it to
    /// detect that this entry's frame payload was replaced.
    pub ingest_seq: u64,
    /// A layer's glow rising from nothing as it appears, while it rises.
    pub(in crate::render_thread) glow_rise: Option<Motion>,
}

impl ChildFrameEntry {
    /// The fraction of its settled opacity SAMPLE draws the frame's glow at.
    pub(crate) fn glow(&self, sample: FrameSample) -> f32 {
        self.glow_rise.map_or(1.0, |rise| {
            let progress = rise.sample(sample);
            if progress.finished { 1.0 } else { progress.content_mix.get() }
        })
    }
}

/// Manages all child frames for the render thread.
pub(crate) struct ChildFrameManager {
    pub frames: HashMap<u64, ChildFrameEntry>,
    /// Frame IDs sorted by z_order for rendering (lowest first = back-most)
    render_order: Vec<u64>,
    /// Monotonic counter incremented once per render-loop wake
    frame_counter: u64,
    root: Option<PresentedFramePlacement>,
}

impl ChildFrameManager {
    pub fn new() -> Self {
        Self {
            frames: HashMap::new(),
            render_order: Vec::new(),
            frame_counter: 0,
            root: None,
        }
    }

    pub(crate) fn set_root_frame(&mut self, root: Option<&FrameGlyphBuffer>) {
        self.root = root.map(|root| root.frame_placement);
        self.rebuild_presented_scene();
    }

    /// Increment the frame counter. Call once per render-loop wake.
    pub fn tick(&mut self) {
        self.frame_counter += 1;
    }

    /// Raise `frame_id`'s glow on SPEC from ORIGIN, when it is a layer
    /// that glows.
    ///
    /// The caller decides "fresh" (it sees the map before the install);
    /// re-delivering an existing frame must not restart the rise.
    pub(crate) fn begin_glow_rise(&mut self, frame_id: u64, spec: MotionSpec, origin: EventTime) {
        if let Some(entry) = self.frames.get_mut(&frame_id)
            && entry.frame.layer.glow.is_some()
        {
            entry.glow_rise = Motion::start(spec, origin);
        }
    }

    /// Drop each glow rise finished at SAMPLE. Returns whether any was, so
    /// the caller repaints the settled glow once more.
    pub(crate) fn settle_finished_glows(&mut self, sample: FrameSample) -> bool {
        let mut changed = false;
        for entry in self.frames.values_mut() {
            if entry.glow_rise.is_some_and(|rise| rise.sample(sample).finished) {
                entry.glow_rise = None;
                changed = true;
            }
        }
        changed
    }

    /// End every glow rise at once, as a key does. Returns whether any ran.
    pub(crate) fn finish_animations(&mut self) -> bool {
        let mut changed = false;
        for entry in self.frames.values_mut() {
            changed |= entry.glow_rise.take().is_some();
        }
        changed
    }

    /// Whether any glow is rising.
    ///
    /// Conservative by design: it reads state, not sampled progress, so it
    /// stays true until a finished rise is settled. The retained-static path
    /// consults it to stay ineligible: its texture is rebuilt only on a
    /// scene-generation change, so blitting it would freeze the glow at
    /// whatever it was when the texture was built.
    pub(crate) fn has_animation_activity(&self) -> bool {
        self.frames.values().any(|entry| entry.glow_rise.is_some())
    }

    /// Whether any glow is still rising at SAMPLE and needs another frame.
    pub(crate) fn has_active_animation(&self, sample: FrameSample) -> bool {
        self.frames
            .values()
            .any(|entry| entry.glow_rise.is_some_and(|rise| !rise.sample(sample).finished))
    }

    /// Insert or update a child frame, recompute absolute position, rebuild render order.
    ///
    /// Returns true only when the rendered payload changed. Repeated delivery of
    /// an identical child-frame snapshot still refreshes liveness, but it must
    /// not look like a new frame install to face-cache and dirty-redraw logic.
    pub(crate) fn update_frame(&mut self, buf: FrameGlyphBuffer) -> bool {
        let frame_id = buf.frame_placement.frame();
        let outer = buf.frame_placement.outer_in_parent();
        let abs_x = outer.x();
        let abs_y = outer.y();
        let z_order = buf.frame_placement.z_order();
        // Taken before the payload below replaces the entry wholesale: a
        // rising glow belongs to the layer, not to one payload.
        let previous_glow_rise = self
            .frames
            .get(&frame_id.get())
            .and_then(|entry| entry.glow_rise);
        let existing = self.frames.get_mut(&frame_id.get());

        let glyph_count = buf.glyphs.len();
        if let Some(entry) = existing
            && entry.frame == buf
        {
            entry.last_updated = self.frame_counter;
            tracing::debug!(
                frame_id = frame_id.get(),
                abs_x,
                abs_y,
                width = buf.width,
                height = buf.height,
                z_order,
                glyphs = glyph_count,
                "child_frame_lifecycle: render_thread_child_buffer_unchanged"
            );
            return false;
        }

        let Ok(scene) = self.scene_with_replacement(&buf) else {
            tracing::error!(
                frame_id = frame_id.get(),
                "rejecting incoherent child-frame ancestry update"
            );
            return false;
        };
        let Ok(placed) = scene.place(PlaceChildQuery::new(
            buf.frame_placement.frame(),
            buf.frame_placement.presentation(),
        )) else {
            tracing::error!(
                frame_id = frame_id.get(),
                "rejecting child frame with invalid derived placement"
            );
            return false;
        };

        let existed = self.frames.contains_key(&frame_id.get());
        tracing::debug!(
            frame_id = frame_id.get(),
            abs_x,
            abs_y,
            width = buf.width,
            height = buf.height,
            z_order,
            glyphs = glyph_count,
            existed,
            "child_frame_lifecycle: render_thread_child_buffer"
        );

        let applied_frame_alpha = self
            .frames
            .get(&frame_id.get())
            .map_or(1.0, |entry| entry.applied_frame_alpha);
        self.frames.insert(
            frame_id.get(),
            ChildFrameEntry {
                frame_id: frame_id.get(),
                frame: buf,
                applied_frame_alpha,
                abs_x: placed.root_relative().x(),
                abs_y: placed.root_relative().y(),
                clip_in_root: placed.clip_in_root(),
                z_path: placed.z_path().to_vec(),
                last_updated: self.frame_counter,
                ingest_seq: super::frame_state::next_scene_generation(),
                // A payload refresh mid-rise continues it: restarting the
                // glow on every keystroke would read as flicker.
                glow_rise: previous_glow_rise,
            },
        );

        self.apply_presented_scene(&scene);
        true
    }

    /// Remove a child frame by ID.
    pub fn remove_frame(&mut self, frame_id: u64) -> bool {
        if self.frames.contains_key(&frame_id) {
            let removed = self.subtree_frame_ids(frame_id);
            self.frames.retain(|id, _| !removed.contains(id));
            self.rebuild_presented_scene();
            tracing::info!(
                frame_id,
                "child_frame_lifecycle: render_thread_child_removed"
            );
            true
        } else {
            tracing::debug!(
                frame_id,
                "child_frame_lifecycle: render_thread_child_remove_missing"
            );
            false
        }
    }

    pub(crate) fn subtree_frame_ids(&self, frame_id: u64) -> std::collections::HashSet<u64> {
        let mut subtree = std::collections::HashSet::from([frame_id]);
        loop {
            let before = subtree.len();
            for (&id, entry) in &self.frames {
                if entry
                    .frame
                    .frame_placement
                    .parent()
                    .is_some_and(|parent| subtree.contains(&parent.get()))
                {
                    subtree.insert(id);
                }
            }
            if subtree.len() == before {
                return subtree;
            }
        }
    }

    pub(crate) fn subtree_presentations(&self, frame_id: u64) -> Vec<u64> {
        let mut presentations = self
            .subtree_frame_ids(frame_id)
            .into_iter()
            .filter_map(|id| self.frames.get(&id))
            .map(|entry| entry.frame.presentation_id.get())
            .filter(|presentation| *presentation != 0)
            .collect::<Vec<_>>();
        presentations.sort_unstable();
        presentations.dedup();
        presentations
    }

    /// Remove child frames not updated in the last `max_age` poll cycles.
    #[cfg(test)]
    pub(crate) fn prune_stale(&mut self, max_age: u64) {
        let threshold = self.frame_counter.saturating_sub(max_age);
        let before = self.frames.len();
        self.frames
            .retain(|_, entry| entry.last_updated >= threshold);
        if self.frames.len() != before {
            self.rebuild_presented_scene();
        }
    }

    /// Get the z_order-sorted list of frame IDs for rendering.
    pub(crate) fn sorted_for_rendering(&self) -> &[u64] {
        &self.render_order
    }

    /// Hit test: find the topmost child frame at the given point.
    /// Returns (frame_id: frame_id.get(), local_x, local_y) if hit, None otherwise.
    /// Iterates in reverse render order (topmost first).
    pub fn hit_test(&self, x: f32, y: f32) -> Option<(u64, f32, f32)> {
        for &frame_id in self.render_order.iter().rev() {
            if let Some(entry) = self.frames.get(&frame_id) {
                let local_x = x - entry.abs_x;
                let local_y = y - entry.abs_y;
                if local_x >= 0.0
                    && local_y >= 0.0
                    && local_x < entry.frame.width
                    && local_y < entry.frame.height
                    && match entry.clip_in_root {
                        PresentedClip::Empty => false,
                        PresentedClip::Rect(clip) => {
                            x >= clip.x()
                                && y >= clip.y()
                                && x < clip.x() + clip.width()
                                && y < clip.y() + clip.height()
                        }
                    }
                {
                    return Some((frame_id, local_x, local_y));
                }
            }
        }
        None
    }

    /// Whether there are any child frames.
    #[cfg(test)]
    pub fn is_empty(&self) -> bool {
        self.frames.is_empty()
    }

    /// Rebuild the render order from z_order values.
    fn rebuild_render_order(&mut self) {
        self.render_order.clear();
        self.render_order.extend(self.frames.keys());
        // Sort by z_order ascending (lowest z = rendered first = behind)
        self.render_order.sort_by(|a, b| {
            let za = self
                .frames
                .get(a)
                .map(|e| e.z_path.as_slice())
                .unwrap_or(&[]);
            let zb = self
                .frames
                .get(b)
                .map(|e| e.z_path.as_slice())
                .unwrap_or(&[]);
            za.cmp(zb).then(a.cmp(b))
        });
    }

    fn rebuild_presented_scene(&mut self) {
        let mut placements = self.root.into_iter().collect::<Vec<_>>();
        placements.extend(
            self.frames
                .values()
                .map(|entry| entry.frame.frame_placement),
        );
        let Ok(scene) = PresentedFrameScene::from_placements(placements) else {
            tracing::error!("rejecting incoherent child-frame ancestry");
            return;
        };
        self.apply_presented_scene(&scene);
    }

    fn scene_with_replacement(
        &self,
        replacement: &FrameGlyphBuffer,
    ) -> Result<PresentedFrameScene, romacs_display_protocol::PlaceChildError> {
        let replacement_id = replacement.frame_placement.frame().get();
        let mut placements = self.root.into_iter().collect::<Vec<_>>();
        placements.extend(
            self.frames
                .iter()
                .filter(|(id, _)| **id != replacement_id)
                .map(|(_, entry)| entry.frame.frame_placement),
        );
        placements.push(replacement.frame_placement);
        PresentedFrameScene::from_placements(placements)
    }

    fn apply_presented_scene(&mut self, scene: &PresentedFrameScene) {
        for entry in self.frames.values_mut() {
            let Ok(placed) = scene.place(PlaceChildQuery::new(
                entry.frame.frame_placement.frame(),
                entry.frame.frame_placement.presentation(),
            )) else {
                continue;
            };
            entry.abs_x = placed.root_relative().x();
            entry.abs_y = placed.root_relative().y();
            entry.clip_in_root = placed.clip_in_root();
            entry.z_path = placed.z_path().to_vec();
        }
        self.rebuild_render_order();
    }
}

#[cfg(test)]
mod tests;
