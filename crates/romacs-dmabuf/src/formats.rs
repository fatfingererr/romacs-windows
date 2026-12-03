//! The DRM formats an import takes, and what the device can sample of them.
//!
//! One table serves both the import and what a producer is told, so the
//! device never advertises a format the import then refuses.

use ash::vk;

/// A packed DRM format: its fourcc and the Vulkan and wgpu formats its
/// bytes are, sRGB-encoded as a page's are.
pub(crate) struct Format {
    pub fourcc: u32,
    pub vk: vk::Format,
    pub wgpu: wgpu::TextureFormat,
}

const fn fourcc(code: [u8; 4]) -> u32 { u32::from_le_bytes(code) }

/// The X formats' fourth byte is padding, copied as it comes: a producer
/// that leaves it unset draws translucent.
pub(crate) const FORMATS: [Format; 4] = [
    Format { fourcc: fourcc(*b"AR24"), vk: vk::Format::B8G8R8A8_SRGB, wgpu: wgpu::TextureFormat::Bgra8UnormSrgb },
    Format { fourcc: fourcc(*b"XR24"), vk: vk::Format::B8G8R8A8_SRGB, wgpu: wgpu::TextureFormat::Bgra8UnormSrgb },
    Format { fourcc: fourcc(*b"AB24"), vk: vk::Format::R8G8B8A8_SRGB, wgpu: wgpu::TextureFormat::Rgba8UnormSrgb },
    Format { fourcc: fourcc(*b"XB24"), vk: vk::Format::R8G8B8A8_SRGB, wgpu: wgpu::TextureFormat::Rgba8UnormSrgb },
];

/// `DRM_FORMAT_MOD_INVALID`: no modifier at all, never importable.
pub(crate) const MOD_INVALID: u64 = 0x00ff_ffff_ffff_ffff;

pub(crate) fn find(fourcc: u32) -> Option<&'static Format> { FORMATS.iter().find(|format| format.fourcc == fourcc) }

/// The texture format a buffer of FOURCC copies into; `None` for a fourcc
/// the import does not take.
#[must_use]
pub fn texture_format(fourcc: u32) -> Option<wgpu::TextureFormat> { find(fourcc).map(|format| format.wgpu) }

/// The display a producer renders for: the device's DRM render node (its
/// `dev_t`) and the (fourcc, modifier) pairs it can import.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Display {
    pub render_node: u64,
    pub formats: Vec<(u32, u64)>,
}

/// What an image needs of a modifier for the import: it is sampled and
/// copied out.
pub(crate) const NEEDED: vk::FormatFeatureFlags = vk::FormatFeatureFlags::from_raw(
    vk::FormatFeatureFlags::SAMPLED_IMAGE.as_raw() | vk::FormatFeatureFlags::TRANSFER_SRC.as_raw(),
);

/// DEVICE's display; `None` when it is not a Vulkan interop device or has
/// no render node.
#[must_use]
pub fn display(device: &wgpu::Device) -> Option<Display> {
    if !crate::device_has_interop(device) {
        return None;
    }
    crate::device::with_hal(device, |hal| {
        let instance = hal.shared_instance().raw_instance();
        let physical = hal.raw_physical_device();
        let render_node = render_node(instance, physical)?;
        let formats = FORMATS
            .iter()
            .flat_map(|format| {
                modifiers(instance, physical, format.vk)
                    .into_iter()
                    .filter(|entry| entry.drm_format_modifier != MOD_INVALID && entry.drm_format_modifier_tiling_features.contains(NEEDED))
                    .map(|entry| (format.fourcc, entry.drm_format_modifier))
            })
            .collect();
        Some(Display { render_node, formats })
    })
    .flatten()
}

/// PHYSICAL's render node as a `dev_t`, when it has one and says so.
fn render_node(instance: &ash::Instance, physical: vk::PhysicalDevice) -> Option<u64> {
    // SAFETY: UNSAFE(a Vulkan query; ash is the only binding in Cargo.lock).
    // PHYSICAL is one of INSTANCE's, alive while wgpu's device is.
    let extensions = unsafe { instance.enumerate_device_extension_properties(physical) }.ok()?;
    let named = |name: &vk::ExtensionProperties| name.extension_name_as_c_str() == Ok(ash::ext::physical_device_drm::NAME);
    if !extensions.iter().any(named) {
        return None;
    }
    let mut drm = vk::PhysicalDeviceDrmPropertiesEXT::default();
    let mut properties = vk::PhysicalDeviceProperties2::default().push_next(&mut drm);
    // SAFETY: UNSAFE(as above). The chain points at the live local `drm`,
    // whose extension PHYSICAL supports.
    unsafe { instance.get_physical_device_properties2(physical, &mut properties) };
    let (major, minor) = (u32::try_from(drm.render_major).ok()?, u32::try_from(drm.render_minor).ok()?);
    (drm.has_render == vk::TRUE).then(|| rustix::fs::makedev(major, minor))
}

/// Every DRM modifier PHYSICAL lists for FORMAT, with its features and
/// memory-plane count.
pub(crate) fn modifiers(instance: &ash::Instance, physical: vk::PhysicalDevice, format: vk::Format) -> Vec<vk::DrmFormatModifierPropertiesEXT> {
    let mut list = vk::DrmFormatModifierPropertiesListEXT::default();
    let mut properties = vk::FormatProperties2::default().push_next(&mut list);
    // SAFETY: UNSAFE(a Vulkan query; ash is the only binding in Cargo.lock).
    // PHYSICAL is one of INSTANCE's; the chain points at the live local
    // `list`, whose array is null, so Vulkan writes only the count.
    unsafe { instance.get_physical_device_format_properties2(physical, format, &mut properties) };
    if list.drm_format_modifier_count == 0 {
        // No second call with an empty array: Vulkan would get a dangling
        // non-null pointer for it.
        return Vec::new();
    }
    let mut entries = vec![vk::DrmFormatModifierPropertiesEXT::default(); list.drm_format_modifier_count as usize];
    let mut list = vk::DrmFormatModifierPropertiesListEXT::default().drm_format_modifier_properties(&mut entries);
    let mut properties = vk::FormatProperties2::default().push_next(&mut list);
    // SAFETY: UNSAFE(as above). `list` now points at `entries`, which has
    // room for the count Vulkan gave.
    unsafe { instance.get_physical_device_format_properties2(physical, format, &mut properties) };
    let count = list.drm_format_modifier_count as usize;
    entries.truncate(count);
    entries
}
