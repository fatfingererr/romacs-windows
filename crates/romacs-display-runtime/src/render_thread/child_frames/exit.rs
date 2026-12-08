//! A child frame's exit: a frame dismissed where motion is allowed leaves
//! a ghost, what the render pass last drew of it (its picture with its
//! animations' overlays frozen in it, where and how it was drawn), that
//! fades out over `EXIT` (quicker than its reveal, so a dismissal feels
//! snappy) and sinks `DROP` pixels, a cubic ease-out: never brighter, and
//! never a payload, place or opacity no pass drew.
//!
//! A ghost is only drawn: hit testing, the cursor, presentations and the
//! scene see its frame gone at once (`ChildFrameManager::remove_frame`).
//! A frame its last pass did not draw (its reveal not started, clipped
//! away, transparent) leaves none.  A ghost stays just below what was
//! drawn above it, a frame or another ghost, however the stack is
//! renumbered after (`below`); a frame shown again takes its ghost's place,
//! easing in from the ghost's last drawn look; without motion every ghost
//! vanishes.  The render pass records what it drew once it succeeds
//! (`ChildFrameManager::note_drawn`); the loop pass stamps and ends ghosts
//! with the reveals (`advance_reveals`).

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
    /// The frame as it was last drawn: its picture, place and clip; its
    /// `last_drawn` the ghost's own.
    pub entry: ChildFrameEntry,
    /// The opacity and offset its fade starts from: the frame's last drawn.
    from: Look,
    /// When its fade started; None until the loop's next pass.
    start: Option<EventTime>,
    /// The frame or ghost drawn just above it when it was dismissed, which
    /// it stays below; None when none was.
    below: Option<u64>,
    /// Its place among the ghosts left, in the order they were left.
    seq: u64,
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
    /// The ghost ENTRY leaves below BELOW, numbered SEQ among those left;
    /// None when its last pass did not draw it.
    fn of(entry: ChildFrameEntry, below: Option<u64>, seq: u64) -> Option<Self> {
        let entry = entry.into_drawn()?;
        let drawn = entry.last_drawn.as_ref()?;
        let from = (drawn.alpha, drawn.offset_y);
        if from.0 <= 0.0 || entry.clip_in_root == PresentedClip::Empty {
            return None;
        }
        Some(Self { entry, from, start: None, below, seq })
    }

    /// Its opacity and downward offset as SAMPLE's frame is presented: as
    /// last drawn until its fade starts.
    pub(crate) fn drawn(&self, sample: FrameSample) -> Look {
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
}

impl ChildFrameManager {
    /// Take the frames REMOVED out, leaving a ghost of each drawn where
    /// motion is allowed, bottom first; ghosts kept below one that leaves
    /// none go below what it was below.
    pub(super) fn dismiss(&mut self, removed: &HashSet<u64>) {
        let below = self.drawn_above(removed);
        let bottom_first: Vec<u64> = self.sorted_for_rendering().iter().copied().filter(|id| removed.contains(id)).collect();
        for id in bottom_first {
            let Some(entry) = self.frames.remove(&id) else { continue };
            self.exits += 1;
            let ghost = self.motion.then(|| ExitingChildFrame::of(entry, below[&id], self.exits)).flatten();
            match ghost {
                Some(ghost) => {
                    self.exiting.insert(id, ghost);
                }
                None => self.reanchor(id, below[&id]),
            }
        }
    }

    /// For each live frame of REMOVED, what is drawn just above it that
    /// stays: a live frame or a ghost.
    fn drawn_above(&self, removed: &HashSet<u64>) -> HashMap<u64, Option<u64>> {
        let mut above = None;
        let mut found = HashMap::new();
        for item in self.drawing_order().into_iter().rev() {
            match item {
                ChildDraw::Live(id) if removed.contains(&id) => {
                    found.insert(id, above);
                }
                _ => above = Some(item.id()),
            }
        }
        found
    }

    /// Ghosts kept below GONE, drawn no more, go below what it was: TO.
    fn reanchor(&mut self, gone: u64, to: Option<u64>) {
        for ghost in self.exiting.values_mut().filter(|ghost| ghost.below == Some(gone)) {
            ghost.below = to;
        }
    }

    /// Bring every ghost to NOW, dropping those whose fade has ended;
    /// whether one still fades.
    pub(super) fn advance_exits(&mut self, now: EventTime) -> bool {
        let ended: Vec<u64> = self.exiting.values_mut().filter_map(|ghost| (!ghost.advance(now)).then_some(ghost.entry.frame_id)).collect();
        for id in ended {
            if let Some(ghost) = self.exiting.remove(&id) {
                self.reanchor(id, ghost.below);
            }
        }
        self.fading()
    }

    /// The ghost of frame ID, shown again, taken out: its frame as it was
    /// last drawn.  None when it has none.
    pub(super) fn take_ghost(&mut self, id: u64) -> Option<ChildFrameEntry> {
        self.exiting.remove(&id).map(|ghost| ghost.entry)
    }

    /// ITEM was drawn at SAMPLE by a pass that succeeded, PAINTED the
    /// picture drawn where its animations painted over a copy of its
    /// frame: keep what was drawn of it.
    pub(crate) fn note_drawn(&mut self, item: ChildDraw, sample: FrameSample, painted: Option<FrameGlyphBuffer>) {
        match item {
            ChildDraw::Live(id) => {
                if let Some(entry) = self.frames.get_mut(&id) {
                    entry.last_drawn = Some(entry.snapshot(entry.drawn(sample), painted));
                }
            }
            ChildDraw::Exiting(id) => {
                if let Some(ghost) = self.exiting.get_mut(&id) {
                    ghost.entry.last_drawn = Some(ghost.entry.snapshot(ghost.drawn(sample), None));
                }
            }
        }
    }

    /// What a pass that succeeded drew at SAMPLE (`note_drawn`) and did
    /// not (`note_unseen`).
    pub(crate) fn note_pass(&mut self, sample: FrameSample, drawn: Vec<(ChildDraw, Option<FrameGlyphBuffer>)>, unseen: &[ChildDraw]) {
        for &item in unseen {
            self.note_unseen(item);
        }
        for (item, painted) in drawn {
            self.note_drawn(item, sample, painted);
        }
    }

    /// ITEM was not drawn by a pass that succeeded (clipped away, faded
    /// out, off the target, stale): it shows nothing to fade or resume from.
    pub(crate) fn note_unseen(&mut self, item: ChildDraw) {
        let entry = match item {
            ChildDraw::Live(id) => self.frames.get_mut(&id),
            ChildDraw::Exiting(id) => self.exiting.get_mut(&id).map(|ghost| &mut ghost.entry),
        };
        if let Some(entry) = entry {
            entry.last_drawn = None;
        }
    }

    /// Whether any ghost fades.
    pub(crate) fn fading(&self) -> bool {
        !self.exiting.is_empty()
    }

    /// Every picture a pass may draw, whose images stay resident: each
    /// live frame's, what was last drawn of it, and each ghost's.
    pub(crate) fn drawable_frames(&self) -> impl Iterator<Item = &FrameGlyphBuffer> {
        let drawn = self.frames.values().filter_map(|entry| entry.last_drawn.as_ref()?.frame.as_ref());
        let ghosts = self.exiting.values().map(|ghost| &ghost.entry.frame);
        self.frames.values().map(|entry| &entry.frame).chain(drawn).chain(ghosts)
    }

    /// Every live frame and ghost, back-most first: by depth, a ghost
    /// below a live frame at its depth, but one dismissed below what is
    /// still drawn (`below`) just under it, the later dismissed nearer.
    pub(crate) fn drawing_order(&self) -> Vec<ChildDraw> {
        let drawn = |id: u64| self.frames.contains_key(&id) || self.exiting.contains_key(&id);
        let (mut pending, loose): (Vec<_>, Vec<_>) = self.exiting.values().partition(|ghost| ghost.below.is_some_and(drawn));
        let live = self.frames.values().map(|entry| ((entry.z_path.as_slice(), true), ChildDraw::Live(entry.frame_id)));
        let loose = loose.into_iter().map(|ghost| ((ghost.entry.z_path.as_slice(), false), ChildDraw::Exiting(ghost.entry.frame_id)));
        let mut keyed: Vec<_> = live.chain(loose).collect();
        keyed.sort_by(|(a, da), (b, db)| a.cmp(b).then(da.id().cmp(&db.id())));
        let mut order: Vec<ChildDraw> = keyed.into_iter().map(|(_, draw)| draw).collect();
        pending.sort_by_key(|ghost| ghost.seq);
        loop {
            let placed = |ghost: &&ExitingChildFrame| order.iter().any(|draw| Some(draw.id()) == ghost.below);
            let (ready, rest): (Vec<_>, Vec<_>) = pending.into_iter().partition(placed);
            pending = rest;
            if ready.is_empty() {
                break;
            }
            for ghost in ready {
                let at = order.iter().position(|draw| Some(draw.id()) == ghost.below).unwrap_or(order.len());
                order.insert(at, ChildDraw::Exiting(ghost.entry.frame_id));
            }
        }
        order.extend(pending.iter().map(|ghost| ChildDraw::Exiting(ghost.entry.frame_id)));
        order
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
