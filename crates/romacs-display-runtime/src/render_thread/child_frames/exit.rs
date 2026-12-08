//! A child frame's exit: a frame dismissed where motion is allowed leaves
//! a ghost, the picture it last showed, that fades out over `EXIT` (quicker
//! than its reveal, so a dismissal feels snappy) and sinks `DROP` pixels,
//! a cubic ease-out from the look it had when dismissed.
//!
//! A ghost is only drawn: hit testing, the cursor, presentations and the
//! scene see its frame gone at once (`ChildFrameManager::remove_frame`).
//! A frame never seen (its reveal not started, clipped away, transparent)
//! leaves none; a frame shown again takes its ghost's place, resuming its
//! reveal from the ghost's opacity; without motion every ghost vanishes.
//! The loop pass stamps and ends ghosts with the reveals
//! (`ChildFrameManager::advance_reveals`).

use std::time::Duration;

use romacs_display_protocol::PresentedClip;
use romacs_display_protocol::frame_time::{EventTime, FrameSample};

use super::reveal::{Reveal, ease_out_cubic};
use super::{ChildFrameEntry, ChildFrameManager};

/// How long an exit takes.
pub(crate) const EXIT: Duration = Duration::from_millis(90);

/// How far below its place an exiting frame ends, in logical pixels.
const DROP: f32 = 3.0;

/// Where a ghost's fade is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Exit {
    /// Dismissed, its fade not started: drawn as its reveal left it.
    Pending,
    /// Fading since START from opacity factor and downward offset FROM.
    Since { start: EventTime, from: (f32, f32) },
}

/// A dismissed child frame fading out: drawn, never hit or focused.
pub(crate) struct ExitingChildFrame {
    /// The frame as it was last shown.
    pub entry: ChildFrameEntry,
    pub exit: Exit,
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

/// A frame drawn at NOW and presented at once.
fn at_once(now: EventTime) -> FrameSample {
    FrameSample::new(now, Duration::ZERO)
}

impl ExitingChildFrame {
    /// The ghost ENTRY leaves, or None when it was never seen.
    fn of(entry: ChildFrameEntry) -> Option<Self> {
        let seen = entry.reveal != Reveal::Pending
            && entry.applied_frame_alpha > 0.0
            && entry.clip_in_root != PresentedClip::Empty;
        seen.then_some(Self { entry, exit: Exit::Pending })
    }

    /// Its fade's opacity factor and downward offset as SAMPLE's frame is
    /// presented.
    fn look(&self, sample: FrameSample) -> (f32, f32) {
        match self.exit {
            Exit::Pending => self.entry.reveal.look(sample),
            Exit::Since { start, from: (alpha, dy) } => {
                let t = ease_out_cubic(sample.since_at_presentation(start).as_secs_f32() / EXIT.as_secs_f32());
                (alpha * (1.0 - t), dy + DROP * t)
            }
        }
    }

    /// Bring it to NOW: a pending fade starts from its look at NOW.
    /// Whether it still shows.
    fn advance(&mut self, now: EventTime) -> bool {
        match self.exit {
            Exit::Pending => {
                let from = self.entry.reveal.look(at_once(now));
                self.exit = Exit::Since { start: now, from };
                from.0 > 0.0
            }
            Exit::Since { start, .. } => now.saturating_since(start) < EXIT,
        }
    }

    /// Its opacity and downward offset as SAMPLE's frame is presented: its
    /// frame's own opacity times its fade's.
    pub(crate) fn drawn(&self, sample: FrameSample) -> (f32, f32) {
        let (alpha, dy) = self.look(sample);
        (self.entry.applied_frame_alpha * alpha, dy)
    }
}

impl ChildFrameManager {
    /// Leave a ghost of each of GONE, frames just removed, where motion
    /// is allowed.
    pub(super) fn dismiss(&mut self, gone: Vec<ChildFrameEntry>) {
        if !self.motion {
            return;
        }
        for ghost in gone.into_iter().filter_map(ExitingChildFrame::of) {
            self.exiting.insert(ghost.entry.frame_id, ghost);
        }
    }

    /// Bring every ghost to NOW, dropping those whose fade has ended;
    /// whether one still fades.
    pub(super) fn advance_exits(&mut self, now: EventTime) -> bool {
        self.exiting.retain(|_, ghost| ghost.advance(now));
        self.fading()
    }

    /// The reveal of frame ID shown again while its ghost fades, taking
    /// the ghost's place: resumed from the ghost's opacity at the loop's
    /// last pass.  None when it has no ghost.
    pub(super) fn take_ghost_reveal(&mut self, id: u64) -> Option<Reveal> {
        let ghost = self.exiting.remove(&id)?;
        let Some(now) = self.clock else { return Some(Reveal::appearing(self.motion)) };
        Some(Reveal::resumed(ghost.look(at_once(now)).0, now))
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
    /// below a live frame at its depth.
    pub(crate) fn drawing_order(&self) -> Vec<ChildDraw> {
        let live = self.frames.values().map(|entry| (entry, ChildDraw::Live(entry.frame_id)));
        let ghosts = self.exiting.values().map(|ghost| (&ghost.entry, ChildDraw::Exiting(ghost.entry.frame_id)));
        let mut order: Vec<_> = live.chain(ghosts).collect();
        order.sort_by(|(a, da), (b, db)| a.z_path.cmp(&b.z_path).then(da.cmp(db)));
        order.into_iter().map(|(_, draw)| draw).collect()
    }

    /// ITEM's frame and its opacity and downward offset as SAMPLE's frame
    /// is presented; None when it is gone.
    pub(crate) fn drawn(&self, item: ChildDraw, sample: FrameSample) -> Option<(&ChildFrameEntry, (f32, f32))> {
        match item {
            ChildDraw::Live(id) => self.frames.get(&id).map(|entry| (entry, entry.drawn(sample))),
            ChildDraw::Exiting(id) => self.exiting.get(&id).map(|ghost| (&ghost.entry, ghost.drawn(sample))),
        }
    }

    /// Every live frame and ghost with its opacity and offset as SAMPLE's
    /// frame is presented, in no order.
    pub(crate) fn all_drawn(&self, sample: FrameSample) -> impl Iterator<Item = (&ChildFrameEntry, (f32, f32))> {
        let live = self.frames.values().map(move |entry| (entry, entry.drawn(sample)));
        live.chain(self.exiting.values().map(move |ghost| (&ghost.entry, ghost.drawn(sample))))
    }
}

#[cfg(test)]
#[path = "exit_test.rs"]
mod tests;
