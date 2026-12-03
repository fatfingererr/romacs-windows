//! What the display side sends in `Request::Display`: a render node and the
//! DMA-BUF (fourcc, modifier) pairs its GPU can sample, asked of Vulkan as
//! a display runtime asks. Test-only: the helper runs no GPU code.

use std::os::unix::fs::MetadataExt;

use ash::{Entry, Instance, vk};

/// DRM fourccs and the Vulkan formats with their memory layout.
const FORMATS: [(&[u8; 4], vk::Format); 4] =
    [(b"AR24", vk::Format::B8G8R8A8_UNORM), (b"XR24", vk::Format::B8G8R8A8_UNORM), (b"AB24", vk::Format::R8G8B8A8_UNORM), (b"XB24", vk::Format::R8G8B8A8_UNORM)];

/// `DRM_FORMAT_MOD_INVALID`: "the driver picks", which the display refuses.
pub const MOD_INVALID: u64 = 0x00ff_ffff_ffff_ffff;

/// The first render node Vulkan can sample DMA-BUFs on, as (`dev_t`,
/// formats); `None` without one, or without Vulkan.
pub fn display() -> Option<(u64, Vec<(u32, u64)>)> {
    let mut nodes: Vec<_> = std::fs::read_dir("/dev/dri").ok()?.filter_map(Result::ok)
        .filter(|entry| entry.file_name().to_string_lossy().starts_with("renderD")).map(|entry| entry.path()).collect();
    nodes.sort();
    // SAFETY: UNSAFE(ash loads the Vulkan loader, which no safe crate in the lock wraps)
    // The entry outlives the instance, destroyed below, and every query
    // runs on this thread.
    unsafe {
        let entry = Entry::load().ok()?;
        let app = vk::ApplicationInfo::default().api_version(vk::API_VERSION_1_1);
        let instance = entry.create_instance(&vk::InstanceCreateInfo::default().application_info(&app), None).ok()?;
        let found = nodes.iter().filter_map(|node| std::fs::metadata(node).ok().map(|meta| meta.rdev()))
            .find_map(|dev| Some((dev, sampleable(&instance, physical(&instance, dev)?))).filter(|(_, formats)| !formats.is_empty()));
        instance.destroy_instance(None);
        found
    }
}

/// The physical device whose render node is DEV.
fn physical(instance: &Instance, dev: u64) -> Option<vk::PhysicalDevice> {
    // SAFETY: UNSAFE(ash's queries are raw Vulkan calls, which no safe crate in the lock wraps)
    // INSTANCE is live, and each query's chain is built here and outlives it.
    unsafe {
        instance.enumerate_physical_devices().ok()?.into_iter().find(|candidate| {
            let mut drm = vk::PhysicalDeviceDrmPropertiesEXT::default();
            let mut props = vk::PhysicalDeviceProperties2::default().push_next(&mut drm);
            instance.get_physical_device_properties2(*candidate, &mut props);
            drm.has_render == vk::TRUE && drm.render_major == i64::from(rustix::fs::major(dev)) && drm.render_minor == i64::from(rustix::fs::minor(dev))
        })
    }
}

/// What DEVICE can sample, by explicit modifier.
fn sampleable(instance: &Instance, device: vk::PhysicalDevice) -> Vec<(u32, u64)> {
    FORMATS.iter().flat_map(|(fourcc, format)| modifiers(instance, device, *format).into_iter().map(|modifier| (u32::from_le_bytes(**fourcc), modifier)))
        .collect()
}

fn modifiers(instance: &Instance, device: vk::PhysicalDevice, format: vk::Format) -> Vec<u64> {
    let mut list = vk::DrmFormatModifierPropertiesListEXT::default();
    let mut values = Vec::new();
    // SAFETY: UNSAFE(ash's queries are raw Vulkan calls, which no safe crate in the lock wraps)
    // INSTANCE and DEVICE are live; the second query writes into VALUES,
    // sized by the first.
    unsafe {
        instance.get_physical_device_format_properties2(device, format, &mut vk::FormatProperties2::default().push_next(&mut list));
        values.resize(list.drm_format_modifier_count as usize, vk::DrmFormatModifierPropertiesEXT::default());
        let mut list = vk::DrmFormatModifierPropertiesListEXT::default().drm_format_modifier_properties(&mut values);
        instance.get_physical_device_format_properties2(device, format, &mut vk::FormatProperties2::default().push_next(&mut list));
    }
    values.iter()
        .filter(|value| value.drm_format_modifier_tiling_features.contains(vk::FormatFeatureFlags::SAMPLED_IMAGE))
        .map(|value| value.drm_format_modifier)
        .filter(|modifier| *modifier != MOD_INVALID)
        .collect()
}
