//! Show the evaluator's busy mark after one long command. A key arms the
//! initial check. The evaluator's completion wakes a visible mark, and the
//! frame coordinator wakes the render thread only for the next burst frame.

use super::frame_sched::{
    Cadence, DemandReason, FrameCoordinator, FrameDemand, Invalidation, LayerMask, NativeWindowId,
    PacingAction,
};
use super::frame_windows::GuiFrameWindowState;
use romacs_display_protocol::busy_logo::BusyLogoSample;
use romacs_display_protocol::frame_time::{EventTime, FrameSample};
use romacs_renderer_wgpu::WgpuRenderer;
use std::sync::atomic::Ordering;
use std::time::Duration;

/// How long the evaluator runs one command before the indicator shows.
pub(super) const SHOW_AFTER: Duration = Duration::from_millis(300);

/// What the indicator says.
pub(crate) const LABEL: &str = "Evaluating\u{2026} C-g to quit";

#[derive(Debug, Default)]
pub(super) struct BusyToast {
    check: Option<EventTime>,
    shown_since: Option<EventTime>,
    paused: bool,
}

impl BusyToast {
    pub(super) fn arm(&mut self, now: EventTime) {
        let at = now.plus(SHOW_AFTER);
        self.check = Some(self.check.map_or(at, |due| due.min(at)));
    }

    fn watching(&self) -> bool {
        self.check.is_some() || self.shown_since.is_some() || self.paused
    }

    fn update(
        &mut self,
        now: EventTime,
        presentable: bool,
        finished: bool,
        busy_for: impl FnOnce() -> Option<Duration>,
    ) {
        if !presentable {
            self.paused = self.watching();
            self.check = None;
            self.shown_since = None;
            return;
        }
        let was_shown = self.shown_since.is_some();
        let recheck = std::mem::take(&mut self.paused) || (was_shown && finished);
        if !recheck && self.check.is_none_or(|due| now < due) {
            return;
        }
        let busy = busy_for();
        let shown = busy.is_some_and(|ran| ran >= SHOW_AFTER);
        self.shown_since = shown.then_some(self.shown_since.filter(|_| !finished).unwrap_or(now));
        self.check = busy
            .filter(|_| !shown)
            .map(|ran| now.plus(SHOW_AFTER - ran));
    }
}

fn drawable(window: &GuiFrameWindowState) -> bool {
    window.lifecycle.native().is_some_and(|native| {
        native.window.is_visible() != Some(false)
            && matches!(
                native.surface_state(),
                romacs_display_protocol::SurfaceState::Drawable(_)
            )
    })
}

fn mark_fits(window: &GuiFrameWindowState) -> bool {
    window
        .render
        .compositor
        .current_frame
        .as_ref()
        .is_some_and(|frame| {
            WgpuRenderer::busy_logo_fits(frame, window.content_size(), window.scale_factor() as f32)
        })
}

fn demand(cadence: Cadence) -> FrameDemand {
    FrameDemand {
        invalidation: Invalidation::CompositeOnly {
            layers: LayerMask::TRANSIENT_OVERLAYS,
        },
        cadence,
        reason: DemandReason::BusyLogo,
    }
}

fn next_burst_frame(
    coordinator: &mut FrameCoordinator,
    id: NativeWindowId,
    start: EventTime,
    sample: FrameSample,
    last_was_glitched: bool,
) -> PacingAction {
    if coordinator.request_pending(id) {
        return PacingAction::Sleep;
    }
    let phase = BusyLogoSample::at(sample.since_at_presentation(start));
    let now = sample.frame_time();
    if last_was_glitched && phase.glitch.is_none() {
        coordinator.retract(id, DemandReason::BusyLogo);
        return coordinator.submit_demand(id, demand(Cadence::NextPresentation), now);
    }
    if coordinator.has_deadline(id, DemandReason::BusyLogo) {
        return PacingAction::Sleep;
    }
    coordinator.submit_demand(id, demand(Cadence::At(now.plus(phase.next))), now)
}

fn reconcile_window(
    coordinator: &mut FrameCoordinator,
    id: NativeWindowId,
    window: &mut GuiFrameWindowState,
    shown: Option<EventTime>,
    sample: FrameSample,
) {
    let drawable = coordinator.is_eligible(id) && drawable(window);
    let desired = shown.filter(|_| drawable && mark_fits(window));
    let overlays = &mut window.render.overlays;
    let action = if std::mem::replace(&mut overlays.busy_since, desired) != desired {
        coordinator.retract(id, DemandReason::BusyLogo);
        overlays.busy_glitched = false;
        if drawable {
            coordinator.submit_demand(id, demand(Cadence::NextPresentation), sample.frame_time())
        } else {
            PacingAction::Sleep
        }
    } else if let Some(start) = desired {
        next_burst_frame(coordinator, id, start, sample, overlays.busy_glitched)
    } else {
        PacingAction::Sleep
    };
    if action == PacingAction::RequestRedraw {
        window.request_redraw();
    }
}

impl super::RenderApp {
    pub(super) fn update_busy_toast(&mut self, now: EventTime) {
        if !self.busy_toast.watching() {
            return;
        }
        let presentable = self.renderer.is_some()
            && self.frame_windows.windows.iter().any(|(key, window)| {
                self.frame_coordinator.is_eligible(key.native_id())
                    && drawable(window)
                    && mark_fits(window)
            });
        let watch = &self.comms.busy_completion_watch;
        let finished = !watch.load(Ordering::Acquire);
        self.busy_toast.update(now, presentable, finished, || {
            // Arm before reading busy, so a completion cannot fall between
            // sampling the evaluator and subscribing to its wake.
            watch.store(true, Ordering::Release);
            self.comms.evaluator_busy_for()
        });
        let shown = self.busy_toast.shown_since;
        if shown.is_none() {
            watch.store(false, Ordering::Release);
        }
        for (key, window) in &mut self.frame_windows.windows {
            let interval =
                Duration::from_secs_f64(1.0 / f64::from(Self::window_max_rate(window).get()));
            reconcile_window(
                &mut self.frame_coordinator,
                key.native_id(),
                window,
                shown,
                FrameSample::new(now, interval),
            );
        }
    }

    pub(super) fn busy_toast_deadline(&self) -> Option<EventTime> {
        self.busy_toast.check
    }
}

#[cfg(test)]
mod tests {
    use super::super::frame_sched::{ClockSource, FrameTick, LoopWake};
    use super::*;

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    #[test]
    fn busy_logo_waits_for_one_long_command_and_clears_on_completion() {
        let start = romacs_display_protocol::frame_time::observe_platform_now();
        let mut toast = BusyToast::default();
        toast.arm(start);
        let due = start.plus(SHOW_AFTER);
        assert_eq!(toast.check, Some(due));
        toast.update(start.plus(ms(100)), true, false, || panic!("not due"));
        toast.update(due, true, false, || Some(ms(20)));
        assert_eq!(toast.shown_since, None);
        let due = due.plus(ms(280));
        assert_eq!(toast.check, Some(due));
        toast.update(due, true, false, || Some(SHOW_AFTER));
        assert_eq!(toast.shown_since, Some(due));
        assert_eq!(toast.check, None, "completion wakes the renderer");
        toast.update(due.plus(ms(50)), true, false, || panic!("holding"));
        toast.update(due.plus(ms(100)), true, true, || None);
        assert!(!toast.watching());
    }

    #[test]
    fn busy_logo_pauses_without_a_visible_fitting_window_and_rechecks_after_exposure() {
        let start = romacs_display_protocol::frame_time::observe_platform_now();
        let mut toast = BusyToast::default();
        toast.arm(start);
        toast.update(start.plus(SHOW_AFTER), false, false, || {
            panic!("nowhere to draw")
        });
        assert_eq!((toast.shown_since, toast.check), (None, None));
        let exposed = start.plus(ms(1000));
        toast.update(exposed, true, false, || Some(ms(1000)));
        assert_eq!(toast.shown_since, Some(exposed));
        toast.update(exposed, false, false, || panic!("occluded"));
        assert_eq!((toast.shown_since, toast.check), (None, None));
    }

    #[test]
    fn busy_logo_requests_only_burst_frames_and_the_clean_end_frame() {
        let start = romacs_display_protocol::frame_time::observe_platform_now();
        let id = NativeWindowId(1);
        let mut coordinator = FrameCoordinator::new();
        let mut now = start;
        let mut times = Vec::new();
        let mut glitched = false;
        for _ in 0..64 {
            let sample = FrameSample::new(now, Duration::ZERO);
            let immediate = next_burst_frame(&mut coordinator, id, start, sample, glitched);
            let service = coordinator.service_deadlines(now);
            if immediate == PacingAction::RequestRedraw || service.redraw.contains(&id) {
                let elapsed = now.saturating_since(start);
                glitched = BusyLogoSample::at(elapsed).glitch.is_some();
                times.push((elapsed, glitched));
                coordinator.begin_frame(
                    id,
                    FrameTick {
                        frame_time: now,
                        target_presentation_time: now,
                        estimated_interval: ms(16),
                        source: ClockSource::Synthetic,
                    },
                );
                if times.len() == 11 {
                    break;
                }
            }
            if let LoopWake::At(deadline) = service.wake {
                now = deadline.event_time();
            }
        }
        assert_eq!(times.len(), 11);
        assert_eq!(times[0], (ms(1600), true));
        assert!(
            times[..9]
                .iter()
                .all(|(at, active)| *active && *at < ms(1750))
        );
        assert_eq!(times[9], (ms(1750), false));
        assert_eq!(times[10], (ms(3200), true));
    }
}
