//! A producer's side, for tests: a DMA-BUF exported from a device, filled
//! with one colour and handed to the foreign queue family, as the browser
//! helper's GPU process hands Romacs its paints.

use std::os::fd::{FromRawFd, OwnedFd};
use std::sync::Arc;

use ash::vk;

use crate::barrier::{self, Direction};
use crate::formats::{self, Format};
use crate::import::{self, Resources, Usage};
use crate::{Dmabuf, Plane};

/// Which modifier the exported image takes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tiling {
    /// `DRM_FORMAT_MOD_LINEAR`.
    Linear,
    /// Whichever the driver picks among those it can sample and copy: a
    /// compressed one where it has one, as a GPU process would get.
    Driver,
    /// A modifier of two planes or more, each plane in an allocation and a
    /// descriptor of its own (a disjoint image), where the driver has one.
    Disjoint,
}

/// An exported buffer: one descriptor per memory plane and their layouts.
/// The exporting device's image lives as long as this does.
pub struct Exported {
    _texture: wgpu::Texture,
    pub fds: Vec<OwnedFd>,
    /// Each plane's offset and row pitch.
    pub layouts: Vec<(u64, u32)>,
    pub width: u32,
    pub height: u32,
    pub fourcc: u32,
    pub modifier: u64,
}

impl Exported {
    /// The planes, borrowing the descriptors.
    #[must_use]
    pub fn planes(&self) -> Vec<Plane<'_>> {
        self.fds.iter().zip(&self.layouts).map(|(fd, &(offset, stride))| Plane { fd: std::os::fd::AsFd::as_fd(fd), offset, stride }).collect()
    }

    /// The buffer over PLANES (from [`Self::planes`]).
    #[must_use]
    pub fn dmabuf<'a>(&self, planes: &'a [Plane<'a>]) -> Dmabuf<'a> {
        Dmabuf { width: self.width, height: self.height, fourcc: self.fourcc, modifier: self.modifier, planes }
    }
}

/// A WIDTH × HEIGHT buffer of FOURCC exported from DEVICE (an interop
/// device), every pixel COLOUR's four bytes, released to the foreign queue
/// family.
///
/// # Errors
/// DEVICE cannot make or export such an image.
pub fn export(device: &wgpu::Device, queue: &wgpu::Queue, (width, height): (u32, u32), fourcc: u32, tiling: Tiling, colour: [u8; 4]) -> Result<Exported, String> {
    let format = formats::find(fourcc).ok_or("a fourcc the import does not take")?;
    let made = crate::device::with_hal(device, |hal| make(hal, (width, height), format, tiling)).ok_or("the device is not Vulkan")??;
    let (resources, fds, layouts, modifier) = made;
    let usage = Usage { wgpu: wgpu::TextureUsages::COPY_DST, hal: wgpu::TextureUses::COPY_DST | wgpu::TextureUses::RESOURCE, initial: wgpu::TextureUses::UNINITIALIZED };
    let (texture, resources) = import::wrap(device, resources, (width, height), format.wgpu, usage)?;
    fill(device, queue, &texture, &resources, colour)?;
    Ok(Exported { _texture: texture, fds, layouts, width, height, fourcc, modifier })
}

type Made = (Arc<Resources>, Vec<OwnedFd>, Vec<(u64, u32)>, u64);

fn make(hal: &wgpu_hal::vulkan::Device, size: (u32, u32), format: &Format, tiling: Tiling) -> Result<Made, String> {
    let (device, instance, physical) = (hal.raw_device(), hal.shared_instance().raw_instance(), hal.raw_physical_device());
    let listed = formats::modifiers(instance, physical, format.vk);
    let usable = usable_modifiers(&listed, tiling);
    if usable.is_empty() {
        return Err(format!("no {tiling:?} modifier for {:?} here", format.vk));
    }
    let disjoint = tiling == Tiling::Disjoint;
    let image = exportable_image(device, size, format.vk, &usable, disjoint)?;
    let memories = if disjoint {
        let planes = listed.iter().filter(|e| usable.contains(&e.drm_format_modifier)).map(|e| e.drm_format_modifier_plane_count as usize).max().unwrap_or(1);
        export_plane_memories(device, instance, physical, image, planes)
    } else {
        export_memory(device, instance, physical, image).map(|memory| vec![memory])
    };
    let memories = match memories {
        Ok(memories) => memories,
        Err(error) => {
            // SAFETY: UNSAFE(a Vulkan call; ash is the only binding in Cargo.lock). Nothing holds IMAGE.
            unsafe { device.destroy_image(image, None) };
            return Err(error);
        }
    };
    let resources = Arc::new(Resources { device: device.clone(), image, memories, queue_family: hal.queue_family_index() });
    let modifiers = ash::ext::image_drm_format_modifier::Device::new(instance, device);
    let mut properties = vk::ImageDrmFormatModifierPropertiesEXT::default();
    // SAFETY: UNSAFE(as above). IMAGE was made with a modifier list.
    unsafe { modifiers.get_image_drm_format_modifier_properties(image, &mut properties) }.map_err(|e| format!("the image's modifier: {e:?}"))?;
    let modifier = properties.drm_format_modifier;
    let planes = listed.iter().find(|e| e.drm_format_modifier == modifier).map_or(1, |e| e.drm_format_modifier_plane_count as usize);
    let layouts = (0..planes)
        .map(|plane| {
            let subresource = vk::ImageSubresource { aspect_mask: import::plane_aspect(plane), mip_level: 0, array_layer: 0 };
            // SAFETY: UNSAFE(as above). The plane is one the modifier has.
            let layout = unsafe { device.get_image_subresource_layout(image, subresource) };
            (layout.offset, u32::try_from(layout.row_pitch).unwrap_or(u32::MAX))
        })
        .collect();
    let fds = if disjoint {
        resources.memories.iter().map(|&memory| memory_fd(device, instance, memory)).collect::<Result<_, _>>()?
    } else {
        let fd = memory_fd(device, instance, resources.memories[0])?;
        (0..planes).map(|_| fd.try_clone().map_err(|e| e.to_string())).collect::<Result<_, _>>()?
    };
    Ok((resources, fds, layouts, modifier))
}

/// The modifiers of LISTED an export with TILING may take.
fn usable_modifiers(listed: &[vk::DrmFormatModifierPropertiesEXT], tiling: Tiling) -> Vec<u64> {
    let needed = vk::FormatFeatureFlags::SAMPLED_IMAGE | vk::FormatFeatureFlags::TRANSFER_SRC | vk::FormatFeatureFlags::TRANSFER_DST;
    let explicit = |e: &&vk::DrmFormatModifierPropertiesEXT| e.drm_format_modifier != formats::MOD_INVALID && e.drm_format_modifier_tiling_features.contains(needed);
    match tiling {
        Tiling::Linear => vec![0],
        Tiling::Driver => listed.iter().filter(explicit).map(|e| e.drm_format_modifier).collect(),
        Tiling::Disjoint => listed
            .iter()
            .filter(explicit)
            .filter(|e| e.drm_format_modifier_plane_count > 1 && e.drm_format_modifier_tiling_features.contains(vk::FormatFeatureFlags::DISJOINT))
            .map(|e| e.drm_format_modifier)
            .collect(),
    }
}

/// Exportable memory for each of disjoint IMAGE's PLANES, bound.
fn export_plane_memories(device: &ash::Device, instance: &ash::Instance, physical: vk::PhysicalDevice, image: vk::Image, planes: usize) -> Result<Vec<vk::DeviceMemory>, String> {
    let mut memories = Vec::new();
    let mut aspects: Vec<_> = (0..planes).map(|plane| vk::BindImagePlaneMemoryInfo::default().plane_aspect(import::plane_aspect(plane))).collect();
    let allocated = (0..planes).try_for_each(|plane| {
        let requirements = import::plane_memory_requirements(device, image, import::plane_aspect(plane));
        memories.push(allocate_exportable(device, instance, physical, requirements, None)?);
        Ok::<(), String>(())
    });
    let bound = allocated.and_then(|()| {
        let bindings: Vec<_> = memories.iter().zip(&mut aspects).map(|(memory, aspect)| vk::BindImageMemoryInfo::default().push_next(aspect).image(image).memory(*memory)).collect();
        // SAFETY: UNSAFE(a Vulkan call; ash is the only binding in Cargo.lock). Each chain points at `aspects`, alive across the call.
        unsafe { device.bind_image_memory2(&bindings) }.map_err(|e| format!("binding disjoint exportable memory: {e:?}"))
    });
    if let Err(error) = bound {
        for memory in memories {
            // SAFETY: UNSAFE(as above). Unbound: nothing uses it.
            unsafe { device.free_memory(memory, None) };
        }
        return Err(error);
    }
    Ok(memories)
}

fn exportable_image(device: &ash::Device, (width, height): (u32, u32), format: vk::Format, modifiers: &[u64], disjoint: bool) -> Result<vk::Image, String> {
    let mut list = vk::ImageDrmFormatModifierListCreateInfoEXT::default().drm_format_modifiers(modifiers);
    let mut external = vk::ExternalMemoryImageCreateInfo::default().handle_types(vk::ExternalMemoryHandleTypeFlags::DMA_BUF_EXT);
    let info = vk::ImageCreateInfo::default()
        .push_next(&mut external)
        .push_next(&mut list)
        .flags(if disjoint { vk::ImageCreateFlags::DISJOINT } else { vk::ImageCreateFlags::empty() })
        .image_type(vk::ImageType::TYPE_2D)
        .format(format)
        .extent(vk::Extent3D { width, height, depth: 1 })
        .mip_levels(1)
        .array_layers(1)
        .samples(vk::SampleCountFlags::TYPE_1)
        .tiling(vk::ImageTiling::DRM_FORMAT_MODIFIER_EXT)
        .usage(vk::ImageUsageFlags::SAMPLED | vk::ImageUsageFlags::TRANSFER_SRC | vk::ImageUsageFlags::TRANSFER_DST)
        .sharing_mode(vk::SharingMode::EXCLUSIVE)
        .initial_layout(vk::ImageLayout::UNDEFINED);
    // SAFETY: UNSAFE(a Vulkan call; ash is the only binding in Cargo.lock). The chain points at live locals.
    unsafe { device.create_image(&info, None) }.map_err(|e| format!("vkCreateImage to export: {e:?}"))
}

/// Exportable device-local memory bound to IMAGE.
fn export_memory(device: &ash::Device, instance: &ash::Instance, physical: vk::PhysicalDevice, image: vk::Image) -> Result<vk::DeviceMemory, String> {
    // SAFETY: UNSAFE(a Vulkan call; ash is the only binding in Cargo.lock). IMAGE is DEVICE's, unbound.
    let requirements = unsafe { device.get_image_memory_requirements(image) };
    let memory = allocate_exportable(device, instance, physical, requirements, Some(image))?;
    // SAFETY: UNSAFE(as above). MEMORY was allocated for IMAGE.
    if let Err(error) = unsafe { device.bind_image_memory(image, memory, 0) } {
        // SAFETY: UNSAFE(as above). Unbound: nothing uses it.
        unsafe { device.free_memory(memory, None) };
        return Err(format!("binding exportable memory: {error:?}"));
    }
    Ok(memory)
}

/// Exportable memory as REQUIREMENTS asks, device-local where it can be,
/// dedicated to DEDICATED when given.
fn allocate_exportable(device: &ash::Device, instance: &ash::Instance, physical: vk::PhysicalDevice, requirements: vk::MemoryRequirements, dedicated: Option<vk::Image>) -> Result<vk::DeviceMemory, String> {
    // SAFETY: UNSAFE(a Vulkan call; ash is the only binding in Cargo.lock). A query of a live physical device.
    let types = unsafe { instance.get_physical_device_memory_properties(physical) };
    let allowed = |index: u32| requirements.memory_type_bits & (1 << index) != 0;
    let local = |index: u32| types.memory_types[index as usize].property_flags.contains(vk::MemoryPropertyFlags::DEVICE_LOCAL);
    let index = (0..types.memory_type_count).find(|&i| allowed(i) && local(i)).or_else(|| (0..types.memory_type_count).find(|&i| allowed(i))).ok_or("no memory type")?;
    let mut export = vk::ExportMemoryAllocateInfo::default().handle_types(vk::ExternalMemoryHandleTypeFlags::DMA_BUF_EXT);
    let mut dedicated_info = vk::MemoryDedicatedAllocateInfo::default();
    let mut allocate = vk::MemoryAllocateInfo::default().push_next(&mut export).allocation_size(requirements.size).memory_type_index(index);
    if let Some(image) = dedicated {
        dedicated_info = dedicated_info.image(image);
        allocate = allocate.push_next(&mut dedicated_info);
    }
    // SAFETY: UNSAFE(as above). The chain points at live locals.
    unsafe { device.allocate_memory(&allocate, None) }.map_err(|e| format!("exportable memory: {e:?}"))
}

fn memory_fd(device: &ash::Device, instance: &ash::Instance, memory: vk::DeviceMemory) -> Result<OwnedFd, String> {
    let external = ash::khr::external_memory_fd::Device::new(instance, device);
    let info = vk::MemoryGetFdInfoKHR::default().memory(memory).handle_type(vk::ExternalMemoryHandleTypeFlags::DMA_BUF_EXT);
    // SAFETY: UNSAFE(a Vulkan call; ash is the only binding in Cargo.lock). MEMORY was allocated exportable.
    let raw = unsafe { external.get_memory_fd(&info) }.map_err(|e| format!("exporting the DMA-BUF: {e:?}"))?;
    // SAFETY: UNSAFE(adopting a descriptor Vulkan just made for this process; no crate in Cargo.lock adopts one by number safely).
    // Vulkan gives up RAW to the caller, and nothing else holds it.
    Ok(unsafe { OwnedFd::from_raw_fd(raw) })
}

fn fill(device: &wgpu::Device, queue: &wgpu::Queue, texture: &wgpu::Texture, resources: &Resources, colour: [u8; 4]) -> Result<(), String> {
    let (width, height) = (texture.width(), texture.height());
    let pixels: Vec<u8> = colour.iter().copied().cycle().take(width as usize * height as usize * 4).collect();
    let layout = wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(width * 4), rows_per_image: Some(height) };
    queue.write_texture(texture.as_image_copy(), &pixels, layout, texture.size());
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
    let transition = wgpu::TextureTransition { texture, selector: None, state: wgpu::TextureUses::RESOURCE };
    encoder.transition_resources(std::iter::empty(), std::iter::once(transition));
    let release = barrier::encode(device, resources, Direction::Release);
    let submission = queue.submit([encoder.finish(), release]);
    device.poll(wgpu::PollType::Wait { submission_index: Some(submission), timeout: None }).map(drop).map_err(|e| e.to_string())
}

/// TEXTURE's pixels (4 bytes each, rows packed), read back on DEVICE.
///
/// # Errors
/// The copy or the map failed.
pub fn read_back(device: &wgpu::Device, queue: &wgpu::Queue, texture: &wgpu::Texture) -> Result<Vec<u8>, String> {
    let (width, height) = (texture.width(), texture.height());
    let row = (width * 4).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
    let buffer = device.create_buffer(&wgpu::BufferDescriptor { label: None, size: u64::from(row * height), usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ, mapped_at_creation: false });
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
    let layout = wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(row), rows_per_image: Some(height) };
    encoder.copy_texture_to_buffer(texture.as_image_copy(), wgpu::TexelCopyBufferInfo { buffer: &buffer, layout }, texture.size());
    let submission = queue.submit([encoder.finish()]);
    buffer.slice(..).map_async(wgpu::MapMode::Read, |_| {});
    device.poll(wgpu::PollType::Wait { submission_index: Some(submission), timeout: None }).map_err(|e| e.to_string())?;
    let mapped = buffer.slice(..).get_mapped_range().map_err(|e| e.to_string())?;
    Ok(mapped.chunks(row as usize).flat_map(|line| &line[..width as usize * 4]).copied().collect())
}

/// Whether every pixel of PIXELS is EXPECTED, printed as `PASS` or `FAIL`
/// with the first pixel that differs.
#[must_use]
pub fn verdict(what: &str, expected: [u8; 4], pixels: &[u8]) -> bool {
    match pixels.chunks(4).position(|pixel| pixel != expected) {
        None if !pixels.is_empty() => {
            println!("{what}: PASS ({} pixels of {expected:?})", pixels.len() / 4);
            true
        }
        None => {
            println!("{what}: FAIL (no pixels)");
            false
        }
        Some(at) => {
            println!("{what}: FAIL (pixel {at} is {:?}, expected {expected:?})", &pixels[at * 4..at * 4 + 4]);
            false
        }
    }
}
