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
    let requested = VisualConfig::default();

    let policy = RenderQualityPolicy::negotiate(RenderBackendProfile::software(), &requested);

    assert_eq!(policy.mode(), QualityMode::SoftwareCompatibility);
    assert_eq!(
        policy.dynamic_animation_rate(NonZeroU16::new(144).unwrap()),
        None,
        "software compatibility has a hard zero-cadence bound"
    );
    assert_eq!(policy.effective_visual_config(), &requested, "the request stands as made");
    assert_eq!(
        policy.frame_post_disposition(),
        FramePostDisposition::SuppressedByQualityPolicy
    );
    assert!(!policy.frame_post_scheduler_active(true, true));
    assert_eq!(
        policy.plan_frame(true),
        RenderFeaturePlan {
            apply_frame_post: false,
        }
    );
}

#[test]
fn full_policy_preserves_requested_features() {
    let requested = VisualConfig::default();
    let policy = RenderQualityPolicy::negotiate(RenderBackendProfile::hardware(), &requested);

    assert_eq!(policy.mode(), QualityMode::Full);
    assert_eq!(policy.effective_visual_config(), &requested);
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

