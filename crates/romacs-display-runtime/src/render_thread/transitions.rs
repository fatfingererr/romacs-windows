//! Renderer-owned state for snapshot-based window transitions.

use romacs_display_protocol::frame_glyphs::{
    BufferTransitionTarget, ContentTransitionHint, FrameGlyphBuffer,
};
use romacs_display_protocol::{
    DisplayWindowId, Rect, ResolvedTransitionEffect, TransitionEasing,
};
use romacs_renderer_wgpu::{
    BudgetExceeded, CompositionRing, SnapshotLease, SnapshotSize, WgpuRenderer,
};
use std::collections::HashMap;

pub(super) mod policy;
pub(super) use policy::{TransitionPlan, TransitionPolicy};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TransitionSource {
    Buffer,
    Scroll,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum TransitionKey {
    Window(DisplayWindowId),
    Frame,
}

#[derive(Debug, Clone, PartialEq)]
struct PlannedTransition {
    key: TransitionKey,
    source: TransitionSource,
    plan: SynchronizedTransitionPlan,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct TransitionRegionPlan {
    bounds: Rect,
    effect: ResolvedTransitionEffect,
}

/// A statically non-empty set of clips sharing one animation clock.
///
/// Duration and easing live on the group, so split-window regions cannot
/// silently drift apart in release builds.
#[derive(Debug, Clone, PartialEq)]
struct SynchronizedTransitionPlan {
    duration: std::time::Duration,
    easing: TransitionEasing,
    first_region: TransitionRegionPlan,
    additional_regions: Vec<TransitionRegionPlan>,
}

impl SynchronizedTransitionPlan {
    fn try_from_plans(plans: impl IntoIterator<Item = TransitionPlan>) -> Option<Self> {
        let mut plans = plans.into_iter();
        let first = plans.next()?;
        let additional_regions = plans
            .map(|plan| {
                (plan.duration == first.duration && plan.easing == first.easing).then_some(
                    TransitionRegionPlan {
                        bounds: plan.bounds,
                        effect: plan.effect,
                    },
                )
            })
            .collect::<Option<Vec<_>>>()?;
        Some(Self {
            duration: first.duration,
            easing: first.easing,
            first_region: TransitionRegionPlan {
                bounds: first.bounds,
                effect: first.effect,
            },
            additional_regions,
        })
    }

    fn from_single(plan: TransitionPlan) -> Self {
        Self {
            duration: plan.duration,
            easing: plan.easing,
            first_region: TransitionRegionPlan {
                bounds: plan.bounds,
                effect: plan.effect,
            },
            additional_regions: Vec::new(),
        }
    }

    fn regions(&self) -> impl Iterator<Item = TransitionRegionPlan> + '_ {
        std::iter::once(self.first_region).chain(self.additional_regions.iter().copied())
    }

    fn region_count(&self) -> usize {
        1 + self.additional_regions.len()
    }
}

/// Renderer-owned state for any snapshot transition.
pub(super) struct ActiveTransition {
    source: TransitionSource,
    /// When this transition began, dated to the presentation time of the
    /// frame that started it. Progress is measured against the presentation
    /// time of each later frame, so the phase is correct when the pixels
    /// actually appear rather than when they were built.
    pub(super) started: romacs_display_protocol::frame_time::EventTime,
    /// Regions share this transition's one clock and previous-frame snapshot.
    plan: SynchronizedTransitionPlan,
    /// The composition this transition animates away from.
    ///
    /// Holding the lease is what keeps those pixels alive: the pool will not
    /// re-lease a slot anyone still names, so the ring allocates beside it
    /// instead of overwriting it. This used to be a full-frame
    /// `copy_texture_to_texture` into a third texture on every transition
    /// start, which existed only because the flip-flop would otherwise draw
    /// over the picture being faded from.
    old: SnapshotLease,
}

/// Window transition state.
///
/// Groups configuration, the composition ring, and active transition maps.
#[derive(Default)]
pub(crate) struct TransitionState {
    // Configuration
    pub(super) policy: TransitionPolicy,

    /// The pictures of the last two composed frames, leased from the pool.
    /// `None` until the first offscreen frame, and again after a device loss.
    pub(super) compositions: Option<CompositionRing>,

    // Active transitions
    active: HashMap<TransitionKey, ActiveTransition>,
}

impl TransitionState {
    pub(super) fn apply_policy(&mut self, policy: TransitionPolicy) {
        self.active.retain(|_, transition| match transition.source {
            TransitionSource::Buffer => policy.buffer.enabled,
            TransitionSource::Scroll => policy.scroll.enabled,
        });
        self.policy = policy;
    }

    /// A frame-wide crossfade from `old` (tests).
    #[cfg(test)]
    pub(in crate::render_thread) fn start_crossfade_for_test(
        &mut self,
        old: romacs_renderer_wgpu::SnapshotLease,
        spec: romacs_display_protocol::motion_spec::MotionSpec,
        now: romacs_display_protocol::frame_time::EventTime,
    ) {
        let romacs_display_protocol::motion_spec::MotionSpec::Tween(tween) = spec else {
            panic!("a tween");
        };
        let plan = TransitionPlan {
            duration: tween.duration.get(),
            easing: tween.easing,
            bounds: romacs_display_protocol::Rect::new(0.0, 0.0, 80.0, 40.0),
            effect: ResolvedTransitionEffect::Directionless(
                romacs_display_protocol::DirectionlessTransitionEffect::Crossfade,
            ),
        };
        self.active.insert(
            TransitionKey::Frame,
            ActiveTransition {
                source: TransitionSource::Buffer,
                started: now,
                plan: SynchronizedTransitionPlan::from_single(plan),
                old,
            },
        );
    }

    /// Drop every active transition (tests).
    #[cfg(test)]
    pub(in crate::render_thread) fn clear_active_for_test(&mut self) {
        self.active.clear();
    }

    /// Check if any transitions are currently active
    pub(super) fn has_active(&self) -> bool {
        !self.active.is_empty()
    }

    /// Read-only preflight for transitions that can introduce fractional pixels.
    /// Opaque controls do not certify the retained old picture or transformed
    /// coverage. Reuse the real planners without draining hints/continuity or
    /// advancing the ring. A current picture becomes previous on advancement.
    pub(super) fn needs_native_conversion(
        &self,
        frame: &FrameGlyphBuffer,
        sample: romacs_display_protocol::frame_time::FrameSample,
        pending: &crate::render_thread::frame_compositor::PendingContinuity,
        accept_hints: bool,
    ) -> bool {
        if self.active.values().any(|transition| {
            sample
                .presentation_time()
                .saturating_since(transition.started)
                < transition.plan.duration
        }) {
            return true;
        }
        if self.compositions.is_none() {
            return false;
        }
        (accept_hints
            && frame
                .transition_hints
                .iter()
                .any(|hint| plan_transition_hint(&self.policy, hint).is_some()))
            || pending
                .scrolls
                .iter()
                .any(|scroll| plan_scroll(&self.policy, scroll).is_some())
    }

    /// Release finished pictures without consuming observations or publishing placement.
    pub(super) fn reclaim_finished(
        &mut self,
        sample: romacs_display_protocol::frame_time::FrameSample,
    ) {
        self.active.retain(|_, transition| {
            sample
                .presentation_time()
                .saturating_since(transition.started)
                < transition.plan.duration
        });
    }

    pub(super) fn active_count(&self) -> usize {
        self.active.len()
    }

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

fn plan_transition_hint(
    policy: &TransitionPolicy,
    hint: &ContentTransitionHint,
) -> Option<PlannedTransition> {
    match hint {
        ContentTransitionHint::BufferReplaced { target, intent } => {
            let key = match target {
                BufferTransitionTarget::Window { window_id, .. } => {
                    TransitionKey::Window(*window_id)
                }
                BufferTransitionTarget::Frame { .. } => TransitionKey::Frame,
            };
            let plan = SynchronizedTransitionPlan::try_from_plans(
                target
                    .regions()
                    .iter()
                    .map(|region| policy.buffer_plan(region.bounds(), *intent))
                    .collect::<Option<Vec<_>>>()?,
            )?;
            Some(PlannedTransition {
                key,
                source: TransitionSource::Buffer,
                plan,
            })
        }
    }
}

/// Plan a scroll transition from a measured viewport displacement.
///
/// Only an exact measurement animates. An ambiguous or non-overlapping scroll
/// has no honest distance to slide by, and inventing one is what the character
/// count estimate used to do — the previous presentation's pixels would be
/// dragged a distance unrelated to how far the text actually moved.
fn plan_scroll(
    policy: &TransitionPolicy,
    scroll: &crate::render_thread::frame_compositor::continuity::ScrollObservation,
) -> Option<PlannedTransition> {
    let bounds = scroll.transition?.region.bounds();
    if bounds.height < policy::MINIMUM_SCROLL_REGION_HEIGHT_PX {
        return None;
    }
    let pixels = scroll.displacement.exact_pixels()?;
    Some(PlannedTransition {
        key: TransitionKey::Window(scroll.window),
        source: TransitionSource::Scroll,
        plan: SynchronizedTransitionPlan::from_single(policy.scroll_plan(
            bounds,
            scroll.displacement.direction().transition_direction(),
            pixels,
        )?),
    })
}

fn apply_transition_hint(
    transitions: &mut TransitionState,
    hint: &ContentTransitionHint,
    now: romacs_display_protocol::frame_time::EventTime,
) {
    let Some(planned) = plan_transition_hint(&transitions.policy, hint) else {
        return;
    };
    transitions.active.remove(&planned.key);
    start_transition(transitions, planned.key, planned.source, planned.plan, now);
}

fn start_transition(
    transitions: &mut TransitionState,
    transition_key: TransitionKey,
    source: TransitionSource,
    plan: SynchronizedTransitionPlan,
    now: romacs_display_protocol::frame_time::EventTime,
) {
    // No previous composition means there is nothing to animate away from —
    // the first offscreen frame of a window, or the first after a device
    // loss. Starting anyway would crossfade from an empty texture.
    let Some(old) = transitions
        .compositions
        .as_ref()
        .and_then(CompositionRing::previous)
        .cloned()
    else {
        return;
    };
    tracing::debug!(
        ?source,
        ?transition_key,
        effect = ?plan.first_region.effect,
        easing = ?plan.easing,
        region_count = plan.region_count(),
        "starting window transition"
    );
    transitions.active.insert(
        transition_key,
        ActiveTransition {
            source,
            started: now,
            plan,
            old,
        },
    );
}

pub(super) fn detect_frame_transitions(
    renderer: &WgpuRenderer,
    transitions: &mut TransitionState,
    transition_hints: &[romacs_display_protocol::ContentTransitionHint],
    pending: crate::render_thread::frame_compositor::PendingContinuity,
) {
    // One sample for the whole frame: a transition detected and rendered in the
    // same frame starts at progress 0 rather than at whatever the gap between
    // two clock reads happened to be.
    let now = renderer.frame_sample().presentation_time();

    for hint in transition_hints {
        apply_transition_hint(transitions, hint, now);
    }
    // Scroll transitions come from a measurement the compositor made when the
    // presentation was installed, not from anything the producer declared.
    for scroll in &pending.scrolls {
        let Some(planned) = plan_scroll(&transitions.policy, scroll) else {
            continue;
        };
        transitions.active.remove(&planned.key);
        start_transition(transitions, planned.key, planned.source, planned.plan, now);
    }
}

pub(super) fn clear_frame_transition_textures(transitions: &mut TransitionState) {
    transitions.compositions = None;
    transitions.active.clear();
}

pub(super) fn render_frame_transitions(
    renderer: &mut WgpuRenderer,
    transitions: &mut TransitionState,
    surface_view: &wgpu::TextureView,
    width: u32,
    height: u32,
    frame: &FrameGlyphBuffer,
) {
    let now = renderer.frame_sample().presentation_time();
    let Some(compositions) = transitions.compositions.as_ref() else {
        return;
    };
    let current_bg = compositions.current().bind_group().clone();

    let mut completed = Vec::new();
    for (&transition_key, transition) in &transitions.active {
        let elapsed = now.saturating_since(transition.started);
        let raw_t = (elapsed.as_secs_f32() / transition.plan.duration.as_secs_f32()).min(1.0);
        let elapsed_secs = elapsed.as_secs_f32();

        for region in transition.plan.regions() {
            renderer.render_transition_effect(
                surface_view,
                transition.old.bind_group(),
                &current_bg,
                raw_t,
                elapsed_secs,
                &region.bounds,
                region.effect,
                transition.plan.easing,
                width,
                height,
                frame.background,
                frame.background_alpha,
            );
        }

        if raw_t >= 1.0 {
            completed.push(transition_key);
        }
    }
    for transition_key in completed {
        transitions.active.remove(&transition_key);
    }
}

// ==========================================================================
// Tests
// ==========================================================================

#[cfg(test)]
mod tests;
