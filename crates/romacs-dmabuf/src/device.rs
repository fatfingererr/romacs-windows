//! The interop device: the renderer's device, opened with the extensions a
//! DMA-BUF import needs, and the one door to its Vulkan handles.

use std::ffi::CStr;

use wgpu::hal::api::Vulkan;

/// The device extensions a DMA-BUF import needs. wgpu enables the first
/// three itself when the adapter has them, but not the fourth, without which
/// no foreign buffer can be taken into the device's queue.
pub const INTEROP_EXTENSIONS: [&CStr; 4] = [
    ash::khr::external_memory_fd::NAME,
    ash::ext::external_memory_dma_buf::NAME,
    ash::ext::image_drm_format_modifier::NAME,
    ash::ext::queue_family_foreign::NAME,
];

/// Whether ADAPTER is a Vulkan adapter with every [`INTEROP_EXTENSIONS`].
#[must_use]
pub fn adapter_has_interop(adapter: &wgpu::Adapter) -> bool {
    // SAFETY: UNSAFE(wgpu exposes the adapter's Vulkan capabilities only through `as_hal`; no crate in Cargo.lock reads them safely).
    // The guard is only read, and dropped before this returns.
    let hal = unsafe { adapter.as_hal::<Vulkan>() };
    hal.is_some_and(|hal| {
        let capabilities = hal.physical_device_capabilities();
        INTEROP_EXTENSIONS.iter().all(|extension| capabilities.supports_extension(extension))
    })
}

/// A device and queue on ADAPTER as DESCRIPTOR asks, with every
/// [`INTEROP_EXTENSIONS`] enabled besides what wgpu enables.
///
/// # Errors
/// ADAPTER is not Vulkan, lacks an extension, lacks a feature DESCRIPTOR
/// requires, allows less than a limit it requires, or refuses the device.
pub fn open_interop_device(adapter: &wgpu::Adapter, descriptor: &wgpu::DeviceDescriptor<'_>) -> Result<(wgpu::Device, wgpu::Queue), String> {
    if !adapter_has_interop(adapter) {
        return Err("the adapter lacks a Vulkan DMA-BUF extension".to_owned());
    }
    // What `create_device_from_hal` requires of its caller, and wgpu checks
    // only on its own `request_device`.
    let missing = descriptor.required_features - adapter.features();
    if !missing.is_empty() {
        return Err(format!("the adapter lacks the features {missing:?}"));
    }
    if !descriptor.required_limits.check_limits(&adapter.limits()) {
        return Err("the device's limits exceed the adapter's".to_owned());
    }
    // SAFETY: UNSAFE(wgpu opens a device with extra extensions only through its HAL; no crate in Cargo.lock does it safely).
    // The guard comes from ADAPTER, the features and limits are within the adapter's (checked
    // above), the callback only adds extensions the adapter supports (checked above) and removes
    // nothing, and the device is handed straight back to the same adapter, which owns it from
    // then on.
    let hal_device = unsafe {
        let hal = adapter.as_hal::<Vulkan>().ok_or("the adapter is not Vulkan")?;
        hal.open_with_callback(
            descriptor.required_features,
            &descriptor.required_limits,
            &descriptor.memory_hints,
            Some(Box::new(|args| {
                for extension in INTEROP_EXTENSIONS {
                    if !args.extensions.contains(&extension) {
                        args.extensions.push(extension);
                    }
                }
            })),
        )
    }
    .map_err(|error| format!("opening the Vulkan interop device: {error:?}"))?;
    // SAFETY: UNSAFE(as above). HAL_DEVICE was opened on this adapter with
    // DESCRIPTOR's features and limits.
    unsafe { adapter.create_device_from_hal(hal_device, descriptor) }
        .map_err(|error| format!("adopting the Vulkan interop device: {error}"))
}

/// Whether DEVICE was opened with every [`INTEROP_EXTENSIONS`].
#[must_use]
pub fn device_has_interop(device: &wgpu::Device) -> bool {
    with_hal(device, |hal| {
        let enabled = hal.enabled_device_extensions();
        INTEROP_EXTENSIONS.iter().all(|extension| enabled.contains(extension))
    })
    .unwrap_or(false)
}

/// BODY with DEVICE's Vulkan device; `None` when DEVICE is not Vulkan.
pub(crate) fn with_hal<R>(device: &wgpu::Device, body: impl FnOnce(&wgpu_hal::vulkan::Device) -> R) -> Option<R> {
    // SAFETY: UNSAFE(wgpu reaches its Vulkan handles only through `as_hal`; no crate in Cargo.lock does it safely).
    // BODY borrows the guard, so no handle it hands out is destroyed while wgpu still owns it.
    let hal = unsafe { device.as_hal::<Vulkan>() }?;
    Some(body(&hal))
}
