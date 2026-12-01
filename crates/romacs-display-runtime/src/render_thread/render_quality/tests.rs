use super::*;

#[test]
fn backend_profile_projects_wgpu_device_cost_class_once() {
    assert_eq!(
        RenderBackendProfile::from_device_type(wgpu::DeviceType::Cpu).adapter_class(),
        AdapterClass::Software
    );
    for device_type in [
        wgpu::DeviceType::Other,
        wgpu::DeviceType::IntegratedGpu,
        wgpu::DeviceType::DiscreteGpu,
        wgpu::DeviceType::VirtualGpu,
    ] {
        assert_eq!(
            RenderBackendProfile::from_device_type(device_type).adapter_class(),
            AdapterClass::Hardware
        );
    }
}

#[test]
fn software_compat_policy_preserves_request_and_owns_every_feature_decision() {
    let mut requested = VisualConfig::default();
    requested.cursor_motion.enabled = true;
    requested.cursor_look.morph = std::time::Duration::from_millis(90);
    requested.buffer_transition.enabled = true;
    requested.scroll_transition.enabled = true;

    let policy = RenderQualityPolicy::negotiate(RenderBackendProfile::software(), &requested);

    assert_eq!(policy.mode(), QualityMode::SoftwareCompatibility);
    assert_eq!(
        policy.dynamic_animation_rate(NonZeroU16::new(144).unwrap()),
        None,
        "software compatibility has a hard zero-cadence bound"
    );
    assert!(!policy.effective_visual_config().cursor_motion.enabled);
    assert!(requested.cursor_motion.enabled);
    assert_eq!(
        policy.frame_post_disposition(),
        FramePostDisposition::SuppressedByQualityPolicy
    );
    assert!(!policy.frame_post_scheduler_active(true, true));
    assert_eq!(
        policy.plan_frame(true, true),
        RenderFeaturePlan {
            compose_offscreen: false,
            accept_transition_hints: false,
            accept_derived_effects: false,
            apply_frame_post: false,
        }
    );
}

#[test]
fn full_policy_preserves_requested_features() {
    let requested = VisualConfig::default();
    let policy = RenderQualityPolicy::negotiate(RenderBackendProfile::hardware(), &requested);

    assert_eq!(policy.mode(), QualityMode::Full);
    assert_eq!(policy.effective_visual_config(), &with_motion(requested.clone()));
    assert_eq!(
        policy.frame_post_disposition(),
        FramePostDisposition::Enabled
    );
    assert!(policy.frame_post_scheduler_active(true, true));
    assert!(
        !policy.frame_post_scheduler_active(true, false),
        "an awaiting-content window must not inherit global shader demand"
    );
    assert_eq!(
        policy.dynamic_animation_rate(NonZeroU16::new(144).unwrap()),
        NonZeroU16::new(144)
    );
}

/// A layer's glow rises over at most 80ms on hardware; never on a
/// software adapter (unless a test opts in) or under reduced motion.
#[test]
fn a_layer_glow_rises_within_80ms_on_hardware_only() {
    let requested = VisualConfig::default();
    let rise = RenderQualityPolicy::negotiate(RenderBackendProfile::hardware(), &requested).layer_glow_rise();
    if std::env::var_os("ROMACS_LAYER_ANIMATION").is_none() {
        let MotionSpec::Tween(tween) = rise else { panic!("a glow rise tweens: {rise:?}") };
        assert!(tween.duration.get() <= std::time::Duration::from_millis(80));
        // Screenshots and parity under a software adapter must not depend
        // on when a frame was sampled.
        let software = RenderQualityPolicy::negotiate(RenderBackendProfile::software(), &requested);
        assert!(software.layer_glow_rise().is_instant());
    }
    let mut reduced = requested;
    reduced.motion.reduced = true;
    assert!(RenderQualityPolicy::negotiate(RenderBackendProfile::hardware(), &reduced).layer_glow_rise().is_instant());
}

#[test]
fn reduced_motion_turns_every_animation_off() {
    let mut requested = VisualConfig::default();
    requested.buffer_transition.enabled = true;
    requested.motion.reduced = true;
    let effective = with_motion(requested);
    assert!(!effective.cursor_motion.enabled);
    assert!(effective.cursor_look.morph.is_zero());
    assert!(!effective.buffer_transition.enabled && !effective.scroll_transition.enabled);
    assert!(effective.window_animations.off);
}
