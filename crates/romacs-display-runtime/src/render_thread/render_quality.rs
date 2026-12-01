//! Render-backend facts and product quality policy.
//!
//! Adapter classification is a fact about the active wgpu device.  Quality is
//! a product decision derived from that fact and the exact configuration the
//! user requested.  Keeping those concepts separate prevents render, asset,
//! and scheduling call sites from inventing their own `DeviceType::Cpu`
//! behavior.

use romacs_display_protocol::motion_spec::MotionSpec;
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
    pub(super) accept_derived_effects: bool,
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

    /// How child frames travel under this policy, one spec per lifecycle role.
    ///
    /// A software adapter draws none: every display harness, screenshot
    /// oracle and GUI test runs on one (headless compositors), and their
    /// pictures and parity must not depend on when a frame was sampled;
    /// a software frame also costs several times the 4ms an animation
    /// frame may take. `ROMACS_LAYER_ANIMATION=1` opts a test in
    /// (`layer_animation_forced`).
    pub(super) fn child_frame_motion(&self) -> ChildFrameMotionSpecs {
        let forced = layer_animation_forced();
        if self.mode != QualityMode::Full && forced.is_none() {
            return ChildFrameMotionSpecs::INSTANT;
        }
        let config = &self.effective_visual_config;
        let mut globals = config.child_frame_animations;
        globals.slowdown *= forced.unwrap_or(1.0);
        ChildFrameMotionSpecs {
            open: config.child_frame_open.motion(globals),
            open_slide: config.child_frame_open.slide_pixels,
            open_scale_from: config.child_frame_open.scale_from,
            close: config.child_frame_close.motion(globals),
            close_slide: config.child_frame_close.slide_pixels,
            close_scale_from: config.child_frame_close.scale_from,
            movement: config.child_frame_movement.motion(globals),
            resize: config.child_frame_resize.motion(globals),
            selection: config.child_frame_selection.motion(globals),
        }
    }

    pub(super) fn plan_frame(&self, frame_post_installed: bool) -> RenderFeaturePlan {
        let full = self.mode == QualityMode::Full;
        RenderFeaturePlan {
            accept_derived_effects: full,
            apply_frame_post: self.frame_post_active(frame_post_installed),
        }
    }
}

/// The lifecycle motion specs a child frame may need, resolved from config
/// for one frame.
///
/// They travel together because a
/// frame is installed, updated and deleted through the same ingest paths, and
/// splitting the four answers into separate lookups creates the chance to
/// pass one from a stale policy snapshot. The slide distances travel with
/// them because the displacement shares the slot's own curve.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct ChildFrameMotionSpecs {
    /// Opacity of a child frame that is appearing.
    pub(super) open: MotionSpec,
    /// Vertical displacement of an appearing frame, in logical pixels.
    pub(super) open_slide: f32,
    /// The scale an appearing frame grows from; 1.0 scales nothing.
    pub(super) open_scale_from: f32,
    /// Opacity of a child frame that is going away.
    pub(super) close: MotionSpec,
    /// Vertical displacement of a departing frame, in logical pixels.
    pub(super) close_slide: f32,
    /// The scale a departing frame shrinks toward; 1.0 scales nothing.
    pub(super) close_scale_from: f32,
    /// Placement drift toward a re-anchored frame.
    pub(super) movement: MotionSpec,
    /// The rect tween of a frame whose size changed.
    pub(super) resize: MotionSpec,
    /// A layer's selection band gliding between rows.
    pub(super) selection: MotionSpec,
}

impl ChildFrameMotionSpecs {
    /// Every lifecycle event is instant: no animation state is built.
    pub(super) const INSTANT: Self = Self {
        open: MotionSpec::Instant,
        open_slide: 0.0,
        open_scale_from: 1.0,
        close: MotionSpec::Instant,
        close_slide: 0.0,
        close_scale_from: 1.0,
        movement: MotionSpec::Instant,
        resize: MotionSpec::Instant,
        selection: MotionSpec::Instant,
    };

    /// The specs a frame whose layer animation is ANIMATION gets: all of
    /// them, the open and close fades alone without slide or scale, or none.
    pub(super) fn for_layer(self, animation: romacs_display_protocol::LayerAnimation) -> Self {
        use romacs_display_protocol::LayerAnimation;
        match animation {
            LayerAnimation::Full => self,
            LayerAnimation::Reduced => Self { open: self.open, close: self.close, ..Self::INSTANT },
            LayerAnimation::Off => Self::INSTANT,
        }
    }
}

/// What `ROMACS_LAYER_ANIMATION` asks of child-frame animation: a number
/// of at least 1 forces it on a software adapter, which otherwise draws
/// none, at that many times its length (the opt-in the animation tests
/// use; a slowed run lets screenshots catch its middle).
fn layer_animation_forced() -> Option<f32> {
    std::env::var("ROMACS_LAYER_ANIMATION").ok()?.parse().ok().filter(|slowdown: &f32| *slowdown >= 1.0)
}

/// CONFIG as the renderer runs it: under reduced motion
/// (`romacs-motion-reduced', or the desktop's), motionless.
pub(super) fn with_motion(config: VisualConfig) -> VisualConfig {
    if config.motion.reduced { motionless(config) } else { config }
}

/// CONFIG with nothing moving: no glide, no morph, no layer animation.
/// Every animation's switch is here, so reduced motion and a software
/// adapter cannot drift apart.
fn motionless(mut config: VisualConfig) -> VisualConfig {
    config.cursor_motion.enabled = false;
    config.cursor_look.morph = std::time::Duration::ZERO;
    config.child_frame_animations.off = true;
    config
}

fn software_compat_visual_config(requested: &VisualConfig) -> VisualConfig {
    // A software adapter redraws the whole surface for every frame of a
    // motion.  Disabling it there is the honest setting, and it also costs
    // nothing: the compositor builds no motion at all for a disabled spec.
    // Layers keep their own opt-in (`ROMACS_LAYER_ANIMATION').
    let layers = requested.child_frame_animations.off;
    let mut effective = motionless(requested.clone());
    effective.child_frame_animations.off = layers;
    effective
}

#[cfg(test)]
mod tests;
