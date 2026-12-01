//! The frame's composition ring: the pictures of its last two composed
//! frames, kept for the window layout animation to read the one before.

use romacs_renderer_wgpu::{
    BudgetExceeded, CompositionRing, SnapshotLease, SnapshotSize, WgpuRenderer,
};

/// The composition ring of one frame window.
#[derive(Default)]
pub(crate) struct TransitionState {
    /// The pictures of the last two composed frames, leased from the pool.
    /// `None` until the first offscreen frame, and again after a device loss.
    pub(super) compositions: Option<CompositionRing>,
}

impl TransitionState {
    /// Rotate this frame window's composition ring and hand back the slot the
    /// frame should compose into.
    ///
    /// A ring cut for a surface size that no longer exists is rebuilt rather
    /// than advanced, and is dropped *before* the new lease is asked for so
    /// the pool can re-cut those slots at the new size instead of allocating
    /// beside them. That also retires the unwritten contract the old
    /// `ensure_frame_offscreen_textures` depended on: it never checked the
    /// size of an existing texture, so correctness rested entirely on an
    /// external resize hook clearing it.
    pub(super) fn advance_compositions(
        &mut self,
        renderer: &mut WgpuRenderer,
        size: SnapshotSize,
    ) -> Result<SnapshotLease, BudgetExceeded> {
        match self.compositions.take() {
            Some(mut ring) if ring.size() == size => {
                let advanced = ring.advance(|| renderer.acquire_snapshot(size));
                let current = ring.current().clone();
                self.compositions = Some(ring);
                advanced.map(|()| current)
            }
            _ => {
                let ring = CompositionRing::new(renderer.acquire_snapshot(size)?);
                let current = ring.current().clone();
                self.compositions = Some(ring);
                Ok(current)
            }
        }
    }

    /// The composition before the current one, if the ring has one yet.
    ///
    /// A pane the destination no longer contains has pixels only here, so this
    /// is what a departing pane fades out of. `None` on the first frame a
    /// window ever composes, which is why a departing pane with no previous
    /// composition is dropped rather than faded from an unwritten texture.
    pub(super) fn previous_composition(&self) -> Option<&SnapshotLease> {
        self.compositions
            .as_ref()
            .and_then(CompositionRing::previous)
    }
}

pub(super) fn clear_frame_transition_textures(transitions: &mut TransitionState) {
    transitions.compositions = None;
}
