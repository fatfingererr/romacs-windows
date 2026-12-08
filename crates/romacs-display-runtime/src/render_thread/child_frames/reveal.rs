//! A child frame's reveal: a frame that appears anew eases in over
//! `REVEAL`, its opacity from 0 to 1 and its position from `RISE` pixels
//! below to where it is, a cubic ease-out.  Only a new appearance reveals:
//! an update of a frame already shown (a resize, typing, new content) keeps
//! the state it had.  Where motion is off (a software renderer, reduced
//! motion) a frame shows at once.
//!
//! The loop pass stamps a pending reveal's start and settles one past its
//! end (`RenderApp::reconcile_child_reveals`), asking for frames
//! (`DemandReason::FiniteEffect`) only while one runs; each draw samples the
//! reveal at its frame's expected presentation.  A dismissed frame's
//! ghost fades out with the reveals (`exit`).

use std::num::NonZeroU16;
use std::time::Duration;

use romacs_display_protocol::frame_time::{EventTime, FrameSample};

use super::super::frame_sched::{
    Cadence, Damage, DemandReason, FrameCoordinator, FrameDemand, Invalidation, LayerMask, NativeWindowId, PacingAction,
};

/// How long a reveal takes.
pub(crate) const REVEAL: Duration = Duration::from_millis(120);

/// How far below its place a revealing frame starts, in logical pixels.
const RISE: f32 = 4.0;

/// Where a child frame's reveal is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Reveal {
    /// Shown as it is.
    Settled,
    /// New, its reveal not started: not yet shown.
    Pending,
    /// Revealing since this moment.
    Since(EventTime),
}

/// T (0 to 1) eased out: fast first, settling softly.
pub(super) fn ease_out_cubic(t: f32) -> f32 {
    let u = 1.0 - t.clamp(0.0, 1.0);
    1.0 - u * u * u
}

impl Reveal {
    /// The reveal of a frame appearing anew: pending where MOTION is
    /// allowed, else none.
    pub(crate) fn appearing(motion: bool) -> Self {
        if motion { Self::Pending } else { Self::Settled }
    }

    /// This reveal at NOW: a pending one started, one past its end settled.
    #[must_use]
    pub(crate) fn at(self, now: EventTime) -> Self {
        match self {
            Self::Pending => Self::Since(now),
            Self::Since(start) if now.saturating_since(start) >= REVEAL => Self::Settled,
            other => other,
        }
    }

    /// A reveal at NOW already PROGRESS (0 to 1) of the way in: a frame
    /// shown again picks up where its fading ghost is.
    pub(crate) fn resumed(progress: f32, now: EventTime) -> Self {
        if progress >= 1.0 {
            return Self::Settled;
        }
        if progress <= 0.0 {
            return Self::Pending;
        }
        // The inverse of `ease_out_cubic`.
        let t = 1.0 - (1.0 - progress).cbrt();
        Self::Since(now.minus(REVEAL.mul_f32(t)))
    }

    pub(crate) fn running(self) -> bool {
        self != Self::Settled
    }

    /// How far it has eased in (0 to 1) as SAMPLE's frame is presented.
    pub(crate) fn progress(self, sample: FrameSample) -> f32 {
        match self {
            Self::Settled => 1.0,
            Self::Pending => 0.0,
            Self::Since(start) => {
                ease_out_cubic(sample.since_at_presentation(start).as_secs_f32() / REVEAL.as_secs_f32())
            }
        }
    }

    /// Its opacity factor and downward offset in pixels as SAMPLE's frame
    /// is presented.
    pub(crate) fn look(self, sample: FrameSample) -> (f32, f32) {
        let p = self.progress(sample);
        (p, RISE * (1.0 - p))
    }
}

impl super::ChildFrameManager {
    /// Allow reveals and exits of frames from now on, or, without MOTION,
    /// show every frame at once and drop every ghost.
    pub(crate) fn set_motion(&mut self, motion: bool) {
        self.motion = motion;
        if !motion {
            for entry in self.frames.values_mut() {
                entry.reveal = Reveal::Settled;
            }
            self.exiting.clear();
        }
    }

    /// Bring every reveal and ghost to NOW (`Reveal::at`, `exit`); whether
    /// one still runs.
    pub(crate) fn advance_reveals(&mut self, now: EventTime) -> bool {
        self.clock = Some(now);
        let mut running = false;
        for entry in self.frames.values_mut() {
            entry.reveal = entry.reveal.at(now);
            running |= entry.reveal.running();
        }
        let fading = self.advance_exits(now);
        running || fading
    }

    /// Whether any child frame is revealing or any ghost fading.
    pub(crate) fn animating(&self) -> bool {
        self.fading() || self.frames.values().any(|entry| entry.reveal.running())
    }

    /// What frame ID's new payload keeps of its entry: its applied opacity
    /// and its reveal; a frame appearing anew is opaque and reveals, or
    /// resumes its ghost's.
    pub(super) fn carried(&mut self, id: u64) -> (f32, Reveal) {
        if let Some(entry) = self.frames.get(&id) {
            return (entry.applied_frame_alpha, entry.reveal);
        }
        (1.0, self.take_ghost_reveal(id).unwrap_or(Reveal::appearing(self.motion)))
    }
}

impl super::ChildFrameEntry {
    /// Its opacity and downward offset as SAMPLE's frame is presented: its
    /// own opacity times its reveal's.
    pub(crate) fn drawn(&self, sample: FrameSample) -> (f32, f32) {
        let (alpha, dy) = self.reveal.look(sample);
        (self.applied_frame_alpha * alpha, dy)
    }

    /// Its clip in the root risen DY with its reveal; None when it has no
    /// rect to draw in.
    pub(crate) fn risen_clip(&self, dy: f32) -> Option<romacs_display_protocol::RootSurfaceRect> {
        let romacs_display_protocol::PresentedClip::Rect(clip) = self.clip_in_root else { return None };
        Some(romacs_display_protocol::RootSurfaceRect::new(clip.x(), clip.y() + dy, clip.width(), clip.height()).unwrap_or(clip))
    }
}

impl super::super::RenderApp {
    /// The loop's finite overlay motions at NOW: the busy mark, and every
    /// window's child-frame reveals.
    pub(in crate::render_thread) fn update_overlay_motion(&mut self, now: EventTime) {
        self.update_busy_toast(now);
        self.reconcile_child_reveals(now);
    }

    /// Bring every window's child-frame reveals and exits to NOW, motion
    /// allowed where the renderer and the desktop allow it; ask for frames
    /// at the window's rate while one runs, and for none once all have
    /// settled, but for one last frame without the ghosts just gone.
    fn reconcile_child_reveals(&mut self, now: EventTime) {
        let motion = self.render_policy.allows_dynamic_effects() && !self.requested_visual_config.motion.reduced;
        for (key, window) in &mut self.frame_windows.windows {
            let frames = &mut window.render.compositor.child_frames;
            let had_ghosts = frames.fading();
            frames.set_motion(motion);
            let running = frames.advance_reveals(now);
            let ghosts_gone = had_ghosts && !frames.fading();
            if ghosts_gone {
                window.render.note_child_scene_change();
            }
            let rate = Self::window_max_rate(window);
            let action = reveal_demand(&mut self.frame_coordinator, key.native_id(), running.then_some(rate), now);
            if action == PacingAction::RequestRedraw || ghosts_gone {
                window.request_redraw();
            }
        }
    }
}

/// Ask COORDINATOR for window ID's frames at RATE while a reveal runs (RATE
/// given), and retract the demand once none does.
fn reveal_demand(coordinator: &mut FrameCoordinator, id: NativeWindowId, rate: Option<NonZeroU16>, now: EventTime) -> PacingAction {
    let Some(rate) = rate else {
        coordinator.retract(id, DemandReason::FiniteEffect);
        return PacingAction::Sleep;
    };
    let demand = FrameDemand {
        invalidation: Invalidation::RepaintLayers { layers: LayerMask::all(), damage: Damage::FullLayer },
        cadence: Cadence::MaxRate(rate),
        reason: DemandReason::FiniteEffect,
    };
    coordinator.submit_demand(id, demand, now)
}

#[cfg(test)]
#[path = "reveal_test.rs"]
mod tests;
