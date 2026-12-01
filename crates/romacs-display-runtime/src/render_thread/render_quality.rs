//! Render-backend facts and product quality policy.
//!
//! Adapter classification is a fact about the active wgpu device.  Quality is
//! a product decision derived from that fact and the exact configuration the
//! user requested.  Keeping those concepts separate prevents render, asset,
//! and scheduling call sites from inventing their own `DeviceType::Cpu`
//! behavior.

use romacs_display_protocol::motion_spec::{MotionDuration, MotionSpec, TransitionEasing, TweenSpec};
use std::num::NonZeroU16;

use romacs_display_protocol::VisualConfig;

/// Coarse cost class of the active adapter.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum AdapterClass {
    /// No wgpu adapter has been selected yet.
    Pending,
    Hardware,
    /// A software rasterizer reported by wgpu as `DeviceType::Cpu`.
    Software,
}

/// Immutable facts projected from the active renderer backend.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct RenderBackendProfile {
    adapter_class: AdapterClass,
}

impl RenderBackendProfile {
    pub(super) const fn pending() -> Self {
        Self {
            adapter_class: AdapterClass::Pending,
        }
    }

    pub(super) const fn hardware() -> Self {
        Self {
            adapter_class: AdapterClass::Hardware,
        }
    }

    pub(super) const fn software() -> Self {
        Self {
            adapter_class: AdapterClass::Software,
        }
    }

    pub(super) fn from_device_type(device_type: wgpu::DeviceType) -> Self {
        if device_type == wgpu::DeviceType::Cpu {
            Self::software()
        } else {
            Self::hardware()
        }
    }

    pub(super) const fn adapter_class(self) -> AdapterClass {
        self.adapter_class
    }
}

impl Default for RenderBackendProfile {
    fn default() -> Self {
        Self::pending()
    }
}

/// Effective quality mode selected for the active backend.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum QualityMode {
    Full,
    /// Hard compatibility mode for a wgpu software adapter: preserve editor
    /// correctness and static presentation while suppressing the current
    /// GPU/offscreen effect families and their standing demand.
    SoftwareCompatibility,
}

/// Whether an explicitly requested full-frame shader can be installed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum FramePostDisposition {
    Enabled,
    SuppressedByQualityPolicy,
}

impl FramePostDisposition {
    pub(super) const fn is_enabled(self) -> bool {
        matches!(self, Self::Enabled)
    }
}

/// Immutable decisions needed to execute one committed frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct RenderFeaturePlan {
    pub(super) apply_frame_post: bool,
}

/// One negotiated policy is the source of truth for configuration, frame
/// planning, scheduler eligibility, and asset capability.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct RenderQualityPolicy {
    profile: RenderBackendProfile,
    mode: QualityMode,
    effective_visual_config: VisualConfig,
}

impl RenderQualityPolicy {
    pub(super) fn negotiate(profile: RenderBackendProfile, requested: &VisualConfig) -> Self {
        let mode = if profile.adapter_class() == AdapterClass::Software {
            QualityMode::SoftwareCompatibility
        } else {
            QualityMode::Full
        };
        let chosen = match mode {
            QualityMode::Full => requested.clone(),
            QualityMode::SoftwareCompatibility => software_compat_visual_config(requested),
        };
        let effective_visual_config = with_motion(chosen);
        Self {
            profile,
            mode,
            effective_visual_config,
        }
    }

    pub(super) const fn profile(&self) -> RenderBackendProfile {
        self.profile
    }

    pub(super) const fn mode(&self) -> QualityMode {
        self.mode
    }

    pub(super) const fn allows_dynamic_effects(&self) -> bool {
        matches!(self.mode, QualityMode::Full)
    }

    /// Policy-owned scheduler rate for dynamic visual work. `None` is the
    /// software-compatibility bound: no standing animation demand. Keeping
    /// the rate decision here prevents a future retained effect from silently
    /// inheriting full display cadence at an unrelated lifecycle call site.
    pub(super) const fn dynamic_animation_rate(
        &self,
        display_rate: NonZeroU16,
    ) -> Option<NonZeroU16> {
        match self.mode {
            QualityMode::Full => Some(display_rate),
            QualityMode::SoftwareCompatibility => None,
        }
    }

    pub(super) const fn frame_post_disposition(&self) -> FramePostDisposition {
        match self.mode {
            QualityMode::Full => FramePostDisposition::Enabled,
            QualityMode::SoftwareCompatibility => FramePostDisposition::SuppressedByQualityPolicy,
        }
    }

    /// One predicate owns both execution and continuous scheduler demand for
    /// the installed post shader, so suppression cannot stop drawing while
    /// accidentally leaving its clock alive (or vice versa).
    pub(super) const fn frame_post_active(&self, installed: bool) -> bool {
        self.frame_post_disposition().is_enabled() && installed
    }

    /// A renderer-global post pipeline creates demand only for windows with a
    /// complete retained presentation. Otherwise an `AwaitingContent` result
    /// would be re-requested forever by the standing clock.
    pub(super) const fn frame_post_scheduler_active(
        &self,
        installed: bool,
        window_has_presentation: bool,
    ) -> bool {
        self.frame_post_active(installed) && window_has_presentation
    }

    pub(super) const fn effective_visual_config(&self) -> &VisualConfig {
        &self.effective_visual_config
    }

    /// How a layer's glow rises as it appears: over [`LAYER_GLOW_RISE`],
    /// its content already whole, or at once under reduced motion.
    ///
    /// A software adapter raises none: every display harness, screenshot
    /// oracle and GUI test runs on one (headless compositors), and their
    /// pictures must not depend on when a frame was sampled.
    /// `ROMACS_LAYER_ANIMATION` opts a test in (`layer_animation_forced`).
    pub(super) fn layer_glow_rise(&self) -> MotionSpec {
        let forced = layer_animation_forced();
        if self.effective_visual_config.motion.reduced || (self.mode != QualityMode::Full && forced.is_none()) {
            return MotionSpec::Instant;
        }
        MotionDuration::new(LAYER_GLOW_RISE.mul_f32(forced.unwrap_or(1.0))).map_or(MotionSpec::Instant, |duration| {
            MotionSpec::Tween(TweenSpec { duration, easing: TransitionEasing::EaseOutCubic, bezier: None })
        })
    }

    pub(super) fn plan_frame(&self, frame_post_installed: bool) -> RenderFeaturePlan {
        RenderFeaturePlan {
            apply_frame_post: self.frame_post_active(frame_post_installed),
        }
    }
}

/// How long a layer's glow takes to rise to its settled opacity.
const LAYER_GLOW_RISE: std::time::Duration = std::time::Duration::from_millis(80);

/// What `ROMACS_LAYER_ANIMATION` asks of a layer's glow rise: a number of
/// at least 1 forces it on a software adapter, which otherwise draws none,
/// at that many times its length (the opt-in the animation tests use; a
/// slowed run lets screenshots catch its middle).
fn layer_animation_forced() -> Option<f32> {
    std::env::var("ROMACS_LAYER_ANIMATION").ok()?.parse().ok().filter(|slowdown: &f32| *slowdown >= 1.0)
}

/// CONFIG as the renderer runs it: under reduced motion
/// (`romacs-motion-reduced', or the desktop's), motionless.
pub(super) fn with_motion(config: VisualConfig) -> VisualConfig {
    if config.motion.reduced { motionless(config) } else { config }
}

/// CONFIG with nothing moving: no glide, no morph.
/// Every animation's switch is here, so reduced motion and a software
/// adapter cannot drift apart; a layer's glow rise asks `layer_glow_rise`.
fn motionless(mut config: VisualConfig) -> VisualConfig {
    config.cursor_motion.enabled = false;
    config.cursor_look.morph = std::time::Duration::ZERO;
    config
}

fn software_compat_visual_config(requested: &VisualConfig) -> VisualConfig {
    // A software adapter redraws the whole surface for every frame of a
    // motion.  Disabling it there is the honest setting, and it also costs
    // nothing: the compositor builds no motion at all for a disabled spec.
    motionless(requested.clone())
}

#[cfg(test)]
mod tests;
