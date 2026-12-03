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
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

/// Give work finishing just past 300 ms time to complete before showing a badge.
const SHOW_AFTER: Duration = Duration::from_millis(350);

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
        let continued = self.shown_since.filter(|&start| busy.is_some_and(|age| age >= now.saturating_since(start)));
        self.shown_since = shown.then_some(continued.unwrap_or(now));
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

fn mark_fits(window: &GuiFrameWindowState, owners: &[u64]) -> bool {
    window
        .render
        .compositor
        .current_frame
        .as_ref()
        .is_some_and(|frame| {
            WgpuRenderer::busy_logo_fits(frame, window.content_size(), window.scale_factor() as f32, owners)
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
    now: EventTime,
    last_was_glitched: bool,
    motion: bool,
    interval: impl FnOnce() -> Duration,
) -> PacingAction {
    if !motion {
        coordinator.retract(id, DemandReason::BusyLogo);
        return if last_was_glitched {
            coordinator.submit_demand(id, demand(Cadence::NextPresentation), now)
        } else {
            PacingAction::Sleep
        };
    }
    if coordinator.request_pending(id) || coordinator.has_deadline(id, DemandReason::BusyLogo) {
        return PacingAction::Sleep;
    }
    let sample = FrameSample::new(now, interval());
    let phase = BusyLogoSample::at(sample.since_at_presentation(start));
    if last_was_glitched && phase.glitch.is_none() {
        coordinator.retract(id, DemandReason::BusyLogo);
        return coordinator.submit_demand(id, demand(Cadence::NextPresentation), now);
    }
    coordinator.submit_demand(id, demand(Cadence::At(now.plus(phase.next))), now)
}

fn reconcile_window(
    coordinator: &mut FrameCoordinator,
    id: NativeWindowId,
    window: &mut GuiFrameWindowState,
    shown: (Option<EventTime>, &[u64]),
    now: EventTime,
    motion: bool,
) {
    let drawable = coordinator.is_eligible(id) && drawable(window);
    let (shown, owners) = shown;
    let desired = shown.filter(|_| drawable && mark_fits(window, owners));
    let overlays = &mut window.render.overlays;
    overlays.busy_motion = motion;
    let owners = if desired.is_some() { owners } else { &[] };
    let moved = overlays.busy_owners != owners;
    if moved {
        overlays.busy_owners.clear();
        overlays.busy_owners.extend_from_slice(owners);
    }
    let action = if std::mem::replace(&mut overlays.busy_since, desired) != desired || moved {
        coordinator.retract(id, DemandReason::BusyLogo);
        overlays.busy_glitched = false;
        if drawable {
            coordinator.submit_demand(id, demand(Cadence::NextPresentation), now)
        } else {
            PacingAction::Sleep
        }
    } else if let Some(start) = desired {
        next_burst_frame(
            coordinator,
            id,
            start,
            now,
            overlays.busy_glitched,
            motion,
            || {
                Duration::from_secs_f64(
                    1.0 / f64::from(super::RenderApp::window_max_rate(window).get()),
                )
            },
        )
    } else {
        PacingAction::Sleep
    };
    if action == PacingAction::RequestRedraw {
        window.request_redraw();
    }
}

fn watch_busy<T>(watch: &AtomicBool, sample: impl FnOnce() -> T) -> T {
    // The evaluator publishes idle before looking at WATCH. Both sides
    // order their store before their load so they cannot both miss it.
    watch.store(true, Ordering::SeqCst);
    sample()
}

impl super::RenderApp {
    pub(super) fn update_busy_toast(&mut self, now: EventTime) {
        if !self.busy_toast.watching()
            || (!self.busy_toast.paused
                && self.busy_toast.shown_since.is_none()
                && self.busy_toast.check.is_some_and(|at| now < at))
        {
            return;
        }
        let owners = self.comms.evaluator_busy_owners();
        let presentable = self.renderer.is_some()
            && self.frame_windows.windows.iter().any(|(key, window)| {
                self.frame_coordinator.is_eligible(key.native_id())
                    && drawable(window)
                    && mark_fits(window, &owners)
            });
        let watch = &self.comms.busy_completion_watch;
        let finished = !watch.load(Ordering::SeqCst);
        self.busy_toast.update(now, presentable, finished, || {
            watch_busy(watch, || self.comms.evaluator_busy_for(now))
        });
        let shown = self.busy_toast.shown_since;
        if shown.is_none() {
            watch.store(false, Ordering::SeqCst);
        }
        let motion = self.render_policy.allows_dynamic_effects()
            && !self.requested_visual_config.motion.reduced;
        for (key, window) in &mut self.frame_windows.windows {
            reconcile_window(
                &mut self.frame_coordinator,
                key.native_id(),
                window,
                (shown, &owners),
                now,
                motion,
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
        let due = due.plus(SHOW_AFTER - ms(20));
        assert_eq!(toast.check, Some(due));
        toast.update(due, true, false, || Some(SHOW_AFTER));
        assert_eq!(toast.shown_since, Some(due));
        assert_eq!(toast.check, None, "completion wakes the renderer");
        toast.update(due.plus(ms(50)), true, false, || panic!("holding"));
        toast.update(due.plus(ms(100)), true, true, || None);
        assert!(!toast.watching());
    }

    #[test]
    fn busy_logo_does_not_flash_for_a_command_ending_just_past_300_ms() {
        let start = romacs_display_protocol::frame_time::observe_platform_now();
        let mut toast = BusyToast::default();
        toast.arm(start);
        toast.update(start.plus(ms(301)), true, false, || panic!("still in the show delay"));
        assert!(toast.shown_since.is_none());
        toast.update(start.plus(SHOW_AFTER), true, true, || None);
        assert!(!toast.watching());
    }

    #[test]
    fn busy_logo_completion_at_the_show_deadline_is_seen_or_wakes_the_renderer() {
        use crate::paint_host::take_busy_completion_watch;
        use std::sync::{Barrier, atomic::Ordering::SeqCst};
        const ROUNDS: usize = 4096;
        let busy = AtomicBool::new(true);
        let watch = AtomicBool::new(false);
        let wake = AtomicBool::new(false);
        let start = Barrier::new(2);
        let end = Barrier::new(2);
        let at = romacs_display_protocol::frame_time::observe_platform_now();
        std::thread::scope(|scope| {
            scope.spawn(|| {
                for _ in 0..ROUNDS {
                    start.wait();
                    busy.store(false, SeqCst);
                    wake.store(take_busy_completion_watch(&watch), SeqCst);
                    end.wait();
                }
            });
            let mut missed = 0;
            for _ in 0..ROUNDS {
                watch.store(false, SeqCst);
                busy.store(true, SeqCst);
                let mut toast = BusyToast::default();
                toast.arm(at);
                start.wait();
                let due = at.plus(SHOW_AFTER);
                toast.update(due, true, false, || watch_busy(&watch, || busy.load(SeqCst).then_some(SHOW_AFTER)));
                end.wait();
                if wake.load(SeqCst) {
                    toast.update(due, true, true, || None);
                }
                missed += usize::from(toast.shown_since.is_some());
            }
            assert_eq!(missed, 0, "a completed evaluation left a visible badge");
        });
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
            let immediate =
                next_burst_frame(&mut coordinator, id, start, now, glitched, true, || {
                    Duration::ZERO
                });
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

    #[test]
    fn busy_logo_only_reads_cadence_when_it_needs_a_deadline() {
        let start = romacs_display_protocol::frame_time::observe_platform_now();
        let id = NativeWindowId(1);
        let mut coordinator = FrameCoordinator::new();
        next_burst_frame(&mut coordinator, id, start, start, false, true, || ms(16));
        next_burst_frame(&mut coordinator, id, start, start, false, true, || {
            panic!("hold already armed")
        });
        let now = start.plus(ms(1600));
        assert_eq!(coordinator.service_deadlines(now).redraw, vec![id]);
        next_burst_frame(&mut coordinator, id, start, now, false, true, || {
            panic!("redraw pending")
        });
    }

    #[test]
    fn busy_logo_reduced_motion_retracts_bursts_without_polling_the_monitor() {
        let start = romacs_display_protocol::frame_time::observe_platform_now();
        let id = NativeWindowId(1);
        let mut coordinator = FrameCoordinator::new();
        next_burst_frame(&mut coordinator, id, start, start, false, true, || ms(16));
        assert_eq!(
            next_burst_frame(&mut coordinator, id, start, start, false, false, || panic!(
                "motion off"
            )),
            PacingAction::Sleep
        );
        assert_eq!(
            coordinator.service_deadlines(start.plus(ms(3200))).wake,
            LoopWake::Idle
        );
        assert_eq!(
            next_burst_frame(&mut coordinator, id, start, start, true, false, || panic!(
                "only clear the last glitch"
            )),
            PacingAction::RequestRedraw
        );
    }
}
