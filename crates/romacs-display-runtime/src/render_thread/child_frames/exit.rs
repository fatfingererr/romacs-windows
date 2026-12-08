//! A child frame's exit: a frame dismissed where motion is allowed leaves
//! a ghost, the picture it was last drawn with (its animations' overlays
//! frozen in it), that fades out over `EXIT` (quicker than its reveal, so a
//! dismissal feels snappy) and sinks `DROP` pixels, a cubic ease-out from
//! the look it was last drawn with: never brighter than it was seen.
//!
//! A ghost is only drawn: hit testing, the cursor, presentations and the
//! scene see its frame gone at once (`ChildFrameManager::remove_frame`).
//! A frame its last pass did not draw (its reveal not started, clipped
//! away, transparent) leaves none.  A ghost stays below the live frames
//! that were drawn above it, however the stack is renumbered after; a frame
//! shown again takes its ghost's place, easing in from the ghost's last
//! look; without motion every ghost vanishes.  The render pass records
//! each look it draws (`ChildFrameManager::note_drawn`); the loop pass
//! stamps and ends ghosts with the reveals (`advance_reveals`).

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use romacs_display_protocol::PresentedClip;
use romacs_display_protocol::frame_glyphs::FrameGlyphBuffer;
use romacs_display_protocol::frame_time::{EventTime, FrameSample};

use super::reveal::{Look, ease_out_cubic};
use super::{ChildFrameEntry, ChildFrameManager};

/// How long an exit takes.
pub(crate) const EXIT: Duration = Duration::from_millis(90);

/// How far below its place an exiting frame ends, in logical pixels.
const DROP: f32 = 3.0;

/// A dismissed child frame fading out: drawn, never hit or focused.
pub(crate) struct ExitingChildFrame {
    /// The frame as it was last drawn, its painted picture its frame; its
    /// `last_drawn` the ghost's own.
    pub entry: ChildFrameEntry,
    /// The look its fade starts from: the frame's last drawn.
    from: Look,
    /// When its fade started; None until the loop's next pass.
    start: Option<EventTime>,
    /// The lowest live frame drawn above it when it was dismissed, which
    /// it stays below; None when none was.
    below: Option<u64>,
}

/// What the render pass draws over the root, in order (`drawing_order`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum ChildDraw {
    /// The ghost of a dismissed frame; below a live frame at its depth.
    Exiting(u64),
    /// A live child frame.
    Live(u64),
}

impl ChildDraw {
    /// Its frame's ID.
    pub(crate) fn id(self) -> u64 {
        match self {
            Self::Exiting(id) | Self::Live(id) => id,
        }
    }
}

impl ExitingChildFrame {
    /// The ghost ENTRY leaves below frame BELOW, or None when its last pass
    /// did not draw it.
    fn of(mut entry: ChildFrameEntry, below: Option<u64>) -> Option<Self> {
        let from = entry.last_drawn.filter(|&(alpha, _)| alpha > 0.0)?;
        if entry.applied_frame_alpha <= 0.0 || entry.clip_in_root == PresentedClip::Empty {
            return None;
        }
        if let Some(painted) = entry.painted.take() {
            entry.frame = painted;
        }
        Some(Self { entry, from, start: None, below })
    }

    /// Its fade's opacity factor and downward offset as SAMPLE's frame is
    /// presented: its last look until its fade starts.
    fn look(&self, sample: FrameSample) -> Look {
        let (alpha, dy) = self.from;
        let Some(start) = self.start else { return self.from };
        let t = ease_out_cubic(sample.since_at_presentation(start).as_secs_f32() / EXIT.as_secs_f32());
        (alpha * (1.0 - t), dy + DROP * t)
    }

    /// Bring it to NOW, starting its fade if pending; whether it still shows.
    fn advance(&mut self, now: EventTime) -> bool {
        let start = *self.start.get_or_insert(now);
        now.saturating_since(start) < EXIT
    }

    /// Its opacity and downward offset as SAMPLE's frame is presented: its
    /// frame's own opacity times its fade's.
    pub(crate) fn drawn(&self, sample: FrameSample) -> Look {
        let (alpha, dy) = self.look(sample);
        (self.entry.applied_frame_alpha * alpha, dy)
    }
}

impl ChildFrameManager {
    /// Take the frames REMOVED out, leaving a ghost of each drawn where
    /// motion is allowed; ghosts kept below one of them go below what it
    /// was kept below.
    pub(super) fn dismiss(&mut self, removed: &HashSet<u64>) {
        let below = self.survivors_above(removed);
        for ghost in self.exiting.values_mut() {
            if let Some(id) = ghost.below.filter(|id| removed.contains(id)) {
                ghost.below = below.get(&id).copied().flatten();
            }
        }
        for id in removed {
            let Some(entry) = self.frames.remove(id) else { continue };
            let ghost = self.motion.then(|| ExitingChildFrame::of(entry, below.get(id).copied().flatten()));
            if let Some(ghost) = ghost.flatten() {
                self.exiting.insert(*id, ghost);
            }
        }
    }

    /// For each of REMOVED, the lowest live frame drawn above it that stays.
    fn survivors_above(&self, removed: &HashSet<u64>) -> HashMap<u64, Option<u64>> {
        let mut above = None;
        let mut found = HashMap::new();
        for &id in self.sorted_for_rendering().iter().rev() {
            if removed.contains(&id) {
                found.insert(id, above);
            } else {
                above = Some(id);
            }
        }
        found
    }

    /// Bring every ghost to NOW, dropping those whose fade has ended;
    /// whether one still fades.
    pub(super) fn advance_exits(&mut self, now: EventTime) -> bool {
        self.exiting.retain(|_, ghost| ghost.advance(now));
        self.fading()
    }

    /// The ghost of frame ID, shown again, taken out: its frame as it was
    /// last drawn.  None when it has none.
    pub(super) fn take_ghost(&mut self, id: u64) -> Option<ChildFrameEntry> {
        self.exiting.remove(&id).map(|ghost| ghost.entry)
    }

    /// ITEM was just drawn at SAMPLE, PAINTED its picture where its
    /// animations painted over a copy of its frame: keep its look, and its
    /// picture for a ghost.
    pub(crate) fn note_drawn(&mut self, item: ChildDraw, sample: FrameSample, painted: Option<FrameGlyphBuffer>) {
        match item {
            ChildDraw::Live(id) => {
                if let Some(entry) = self.frames.get_mut(&id) {
                    entry.last_drawn = Some(entry.reveal.look(sample));
                    entry.painted = painted;
                }
            }
            ChildDraw::Exiting(id) => {
                if let Some(ghost) = self.exiting.get_mut(&id) {
                    ghost.entry.last_drawn = Some(ghost.look(sample));
                }
            }
        }
    }

    /// ITEM was not drawn this pass (clipped away, faded out, stale): it
    /// shows nothing to fade or resume from.
    pub(crate) fn note_unseen(&mut self, item: ChildDraw) {
        let entry = match item {
            ChildDraw::Live(id) => self.frames.get_mut(&id),
            ChildDraw::Exiting(id) => self.exiting.get_mut(&id).map(|ghost| &mut ghost.entry),
        };
        if let Some(entry) = entry {
            entry.last_drawn = None;
            entry.painted = None;
        }
    }

    /// Whether any ghost fades.
    pub(crate) fn fading(&self) -> bool {
        !self.exiting.is_empty()
    }

    /// Every ghost's frame as it was last shown.
    pub(crate) fn exiting_entries(&self) -> impl Iterator<Item = &ChildFrameEntry> {
        self.exiting.values().map(|ghost| &ghost.entry)
    }

    /// Every live frame and ghost, back-most first: by depth, a ghost
    /// just below the live frame it was dismissed below (`below`), else
    /// below a live frame at its own depth.
    pub(crate) fn drawing_order(&self) -> Vec<ChildDraw> {
        let live = self.frames.values().map(|entry| ((entry.z_path.as_slice(), true, entry.z_path.as_slice()), ChildDraw::Live(entry.frame_id)));
        let ghosts = self.exiting.values().map(|ghost| {
            let place = ghost.below.and_then(|id| self.frames.get(&id)).unwrap_or(&ghost.entry);
            ((place.z_path.as_slice(), false, ghost.entry.z_path.as_slice()), ChildDraw::Exiting(ghost.entry.frame_id))
        });
        let mut order: Vec<_> = live.chain(ghosts).collect();
        order.sort_by(|(a, da), (b, db)| a.cmp(b).then(da.id().cmp(&db.id())));
        order.into_iter().map(|(_, draw)| draw).collect()
    }

    /// ITEM's frame and its opacity and downward offset as SAMPLE's frame
    /// is presented; None when it is gone.
    pub(crate) fn drawn(&self, item: ChildDraw, sample: FrameSample) -> Option<(&ChildFrameEntry, Look)> {
        match item {
            ChildDraw::Live(id) => self.frames.get(&id).map(|entry| (entry, entry.drawn(sample))),
            ChildDraw::Exiting(id) => self.exiting.get(&id).map(|ghost| (&ghost.entry, ghost.drawn(sample))),
        }
    }

    /// Every live frame and ghost with its opacity and offset as SAMPLE's
    /// frame is presented, in no order.
    pub(crate) fn all_drawn(&self, sample: FrameSample) -> impl Iterator<Item = (&ChildFrameEntry, Look)> {
        let live = self.frames.values().map(move |entry| (entry, entry.drawn(sample)));
        live.chain(self.exiting.values().map(move |ghost| (&ghost.entry, ghost.drawn(sample))))
    }
}

#[cfg(test)]
#[path = "exit_test.rs"]
mod tests;
