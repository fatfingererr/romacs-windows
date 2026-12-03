//! Import a DMA-BUF as a Vulkan image with its explicit modifier layout,
//! wrapped as a wgpu texture, and copy it into one of the caller's.

use std::os::fd::{AsRawFd, BorrowedFd, IntoRawFd};
use std::sync::Arc;

use ash::vk;
use wgpu::hal::api::Vulkan;

use crate::barrier::{self, Direction};
use crate::formats::{self, Format};

/// One plane of a buffer: the descriptor its bytes are in, where the plane
/// starts there, and its row pitch.
#[derive(Clone, Copy, Debug)]
pub struct Plane<'a> {
    pub fd: BorrowedFd<'a>,
    pub offset: u64,
    pub stride: u32,
}

/// A buffer WIDTH × HEIGHT in DRM format FOURCC with MODIFIER, in PLANES
/// (each modifier plane in order: one allocation for all, or one each).
#[derive(Clone, Copy, Debug)]
pub struct Dmabuf<'a> {
    pub width: u32,
    pub height: u32,
    pub fourcc: u32,
    pub modifier: u64,
    pub planes: &'a [Plane<'a>],
}

/// An imported image and its memories, destroyed when the last texture
/// holding it goes.
pub(crate) struct Resources {
    pub device: ash::Device,
    pub image: vk::Image,
    pub memories: Vec<vk::DeviceMemory>,
    pub queue_family: u32,
}

impl Drop for Resources {
    fn drop(&mut self) {
        // SAFETY: UNSAFE(destroying Vulkan objects; ash is the only binding in Cargo.lock).
        // This owner made the image and memories on `device` and is their last user: wgpu holds
        // it through the texture's drop callback, which it runs once no submission uses the
        // texture.
        unsafe {
            self.device.destroy_image(self.image, None);
            for memory in self.memories.drain(..) {
                self.device.free_memory(memory, None);
            }
        }
    }
}

/// Copy BUFFER into TARGET, a texture of DEVICE of the buffer's size and
/// [`crate::texture_format`]: take it from its producer, copy it, give it
/// back. The submission's index, for the caller to wait on before the
/// producer may reuse the buffer; the import itself goes once it is done.
///
/// # Errors
/// TARGET does not match the buffer, or DEVICE cannot import it.
pub fn copy_into(device: &wgpu::Device, queue: &wgpu::Queue, buffer: &Dmabuf<'_>, target: &wgpu::Texture) -> Result<wgpu::SubmissionIndex, String> {
    let format = formats::find(buffer.fourcc).ok_or_else(|| format!("DRM format {:#010x} is not imported", buffer.fourcc))?;
    if (target.width(), target.height()) != (buffer.width, buffer.height) || target.format() != format.wgpu {
        return Err(format!("the target is {}x{} {:?}, the buffer {}x{} {:?}", target.width(), target.height(), target.format(), buffer.width, buffer.height, format.wgpu));
    }
    let (source, resources) = import(device, buffer, format)?;
    let acquire = barrier::encode(device, &resources, Direction::Acquire);
    let mut copy = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("Romacs DMA-BUF copy") });
    copy.copy_texture_to_texture(source.as_image_copy(), target.as_image_copy(), source.size());
    // The release below starts from the layout a sampled texture is in.
    let transition = wgpu::TextureTransition { texture: &source, selector: None, state: wgpu::TextureUses::RESOURCE };
    copy.transition_resources(std::iter::empty(), std::iter::once(transition));
    let release = barrier::encode(device, &resources, Direction::Release);
    Ok(queue.submit([acquire, copy.finish(), release]))
}

/// BUFFER as a texture of DEVICE that can be copied from.
fn import(device: &wgpu::Device, buffer: &Dmabuf<'_>, format: &Format) -> Result<(wgpu::Texture, Arc<Resources>), String> {
    if buffer.planes.is_empty() || buffer.planes.len() > 4 || buffer.width == 0 || buffer.height == 0 {
        return Err(format!("a {}x{} buffer of {} planes", buffer.width, buffer.height, buffer.planes.len()));
    }
    if !crate::device_has_interop(device) {
        return Err("the device was not opened with the Vulkan DMA-BUF extensions".to_owned());
    }
    let resources = crate::device::with_hal(device, |hal| image(hal, buffer, format)).ok_or("the device is not Vulkan")??;
    let usage = Usage { wgpu: wgpu::TextureUsages::COPY_SRC, hal: wgpu::TextureUses::RESOURCE | wgpu::TextureUses::COPY_SRC, initial: wgpu::TextureUses::RESOURCE };
    wrap(device, resources, (buffer.width, buffer.height), format.wgpu, usage)
}

/// What a wrapped image is for, to wgpu.
#[derive(Clone, Copy)]
pub(crate) struct Usage {
    pub wgpu: wgpu::TextureUsages,
    pub hal: wgpu::TextureUses,
    pub initial: wgpu::TextureUses,
}

/// RESOURCES' image as a wgpu texture of DEVICE, which keeps RESOURCES
/// alive as long as it lives.
pub(crate) fn wrap(device: &wgpu::Device, resources: Arc<Resources>, (width, height): (u32, u32), format: wgpu::TextureFormat, usage: Usage) -> Result<(wgpu::Texture, Arc<Resources>), String> {
    let size = wgpu::Extent3d { width, height, depth_or_array_layers: 1 };
    let hal_descriptor = wgpu_hal::TextureDescriptor {
        label: Some("Romacs DMA-BUF"),
        size,
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: usage.hal,
        memory_flags: wgpu_hal::MemoryFlags::empty(),
        view_formats: Vec::new(),
    };
    let descriptor = wgpu::TextureDescriptor {
        label: Some("Romacs DMA-BUF"),
        size,
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: usage.wgpu,
        view_formats: &[],
    };
    let image = resources.image;
    let mut kept = Some(Arc::clone(&resources));
    let drop_callback: wgpu_hal::DropCallback = Box::new(move || drop(kept.take()));
    let hal_texture = crate::device::with_hal(device, |hal| {
        // SAFETY: UNSAFE(wgpu adopts a Vulkan image only through its HAL; no crate in Cargo.lock does it safely).
        // IMAGE is DEVICE's, bound to memory wgpu does not own, and the drop callback keeps both
        // alive until wgpu is done with the texture.
        unsafe { hal.texture_from_raw(image, &hal_descriptor, Some(drop_callback), wgpu_hal::vulkan::TextureMemory::External) }
    });
    let hal_texture = hal_texture.ok_or("the device is not Vulkan")?;
    // SAFETY: UNSAFE(as above). HAL_TEXTURE was made on DEVICE's Vulkan
    // device from DESCRIPTOR's size, format and usage.
    let texture = unsafe { device.create_texture_from_hal::<Vulkan>(hal_texture, &descriptor, usage.initial) };
    Ok((texture, resources))
}

/// What an import calls on the device.
struct Vk<'a> {
    device: &'a ash::Device,
    physical: vk::PhysicalDevice,
    fd: ash::khr::external_memory_fd::Device,
}

/// BUFFER as a Vulkan image bound to its memory.
fn image(hal: &wgpu_hal::vulkan::Device, buffer: &Dmabuf<'_>, format: &Format) -> Result<Arc<Resources>, String> {
    if buffer.modifier == formats::MOD_INVALID {
        return Err("a buffer without an explicit modifier (DRM_FORMAT_MOD_INVALID)".to_owned());
    }
    let (device, instance) = (hal.raw_device(), hal.shared_instance().raw_instance());
    let vk = Vk { device, physical: hal.raw_physical_device(), fd: ash::khr::external_memory_fd::Device::new(instance, device) };
    let entry = formats::modifiers(instance, vk.physical, format.vk)
        .into_iter()
        .find(|entry| entry.drm_format_modifier == buffer.modifier)
        .ok_or_else(|| format!("the device cannot import modifier {:#x} for {:?}", buffer.modifier, format.vk))?;
    if !entry.drm_format_modifier_tiling_features.contains(formats::NEEDED) {
        return Err(format!("the device cannot sample and copy from modifier {:#x} for {:?}", buffer.modifier, format.vk));
    }
    let planes = entry.drm_format_modifier_plane_count as usize;
    if planes == 0 || planes > buffer.planes.len() {
        return Err(format!("modifier {:#x} has {planes} planes; the buffer gave {}", buffer.modifier, buffer.planes.len()));
    }
    let disjoint = disjoint(&buffer.planes[..planes]);
    if disjoint && !entry.drm_format_modifier_tiling_features.contains(vk::FormatFeatureFlags::DISJOINT) {
        return Err(format!("modifier {:#x}'s planes are in separate buffers, and the device cannot bind it disjoint", buffer.modifier));
    }
    let image = create_image(&vk, buffer, format.vk, planes, disjoint)?;
    let bound = if disjoint { bind_disjoint(&vk, image, &buffer.planes[..planes]) } else { bind_one(&vk, image, buffer.planes[0].fd) };
    match bound {
        Ok(memories) => Ok(Arc::new(Resources { device: device.clone(), image, memories, queue_family: hal.queue_family_index() })),
        Err(error) => {
            // SAFETY: UNSAFE(as `Resources::drop`). Nothing else holds IMAGE.
            unsafe { device.destroy_image(image, None) };
            Err(error)
        }
    }
}

/// Whether PLANES are in more than one buffer (by inode); for two planes
/// or more, true when one cannot be told. One plane is never disjoint.
pub(crate) fn disjoint(planes: &[Plane<'_>]) -> bool {
    if planes.len() <= 1 {
        return false;
    }
    let inodes: Vec<_> = planes.iter().map(|plane| rustix::fs::fstat(plane.fd).map(|stat| stat.st_ino).ok()).collect();
    inodes.iter().any(|inode| inode.is_none() || *inode != inodes[0])
}

/// An image for BUFFER with its explicit modifier layout, not yet bound.
fn create_image(vk: &Vk<'_>, buffer: &Dmabuf<'_>, format: vk::Format, planes: usize, disjoint: bool) -> Result<vk::Image, String> {
    let layouts: Vec<_> = buffer.planes[..planes]
        .iter()
        .map(|plane| vk::SubresourceLayout { offset: plane.offset, row_pitch: u64::from(plane.stride), ..Default::default() })
        .collect();
    let mut modifier = vk::ImageDrmFormatModifierExplicitCreateInfoEXT::default().drm_format_modifier(buffer.modifier).plane_layouts(&layouts);
    let mut external = vk::ExternalMemoryImageCreateInfo::default().handle_types(vk::ExternalMemoryHandleTypeFlags::DMA_BUF_EXT);
    let info = vk::ImageCreateInfo::default()
        .push_next(&mut external)
        .push_next(&mut modifier)
        .flags(if disjoint { vk::ImageCreateFlags::DISJOINT } else { vk::ImageCreateFlags::empty() })
        .image_type(vk::ImageType::TYPE_2D)
        .format(format)
        .extent(vk::Extent3D { width: buffer.width, height: buffer.height, depth: 1 })
        .mip_levels(1)
        .array_layers(1)
        .samples(vk::SampleCountFlags::TYPE_1)
        .tiling(vk::ImageTiling::DRM_FORMAT_MODIFIER_EXT)
        .usage(vk::ImageUsageFlags::SAMPLED | vk::ImageUsageFlags::TRANSFER_SRC)
        .sharing_mode(vk::SharingMode::EXCLUSIVE)
        .initial_layout(vk::ImageLayout::UNDEFINED);
    // SAFETY: UNSAFE(a Vulkan call; ash is the only binding in Cargo.lock).
    // The chain points at locals alive across the call.
    unsafe { vk.device.create_image(&info, None) }.map_err(|error| format!("vkCreateImage for a DMA-BUF: {error:?}"))
}

/// Import FD for all of IMAGE and bind it.
fn bind_one(vk: &Vk<'_>, image: vk::Image, fd: BorrowedFd<'_>) -> Result<Vec<vk::DeviceMemory>, String> {
    // SAFETY: UNSAFE(a Vulkan call; ash is the only binding in Cargo.lock).
    // IMAGE is the device's, with nothing bound.
    let requirements = unsafe { vk.device.get_image_memory_requirements(image) };
    let memory = import_memory(vk, Some(image), fd, requirements)?;
    // SAFETY: UNSAFE(as above). MEMORY was allocated for IMAGE.
    if let Err(error) = unsafe { vk.device.bind_image_memory(image, memory, 0) } {
        // SAFETY: UNSAFE(as above). The binding failed: nothing uses MEMORY.
        unsafe { vk.device.free_memory(memory, None) };
        return Err(format!("binding DMA-BUF memory: {error:?}"));
    }
    Ok(vec![memory])
}

/// Import each of PLANES' descriptors for its memory plane of IMAGE, made
/// disjoint, and bind them.
fn bind_disjoint(vk: &Vk<'_>, image: vk::Image, planes: &[Plane<'_>]) -> Result<Vec<vk::DeviceMemory>, String> {
    let mut memories = Vec::with_capacity(planes.len());
    let mut aspects: Vec<_> = (0..planes.len()).map(|plane| vk::BindImagePlaneMemoryInfo::default().plane_aspect(plane_aspect(plane))).collect();
    let imported = planes.iter().enumerate().try_for_each(|(index, plane)| {
        // A disjoint image takes no dedicated allocation
        // (VUID-VkMemoryDedicatedAllocateInfo-image-01797).
        let memory = import_memory(vk, None, plane.fd, plane_requirements(vk, image, plane_aspect(index)))?;
        memories.push(memory);
        Ok::<(), String>(())
    });
    let bound = imported.and_then(|()| {
        let bindings: Vec<_> = memories.iter().zip(&mut aspects).map(|(memory, aspect)| vk::BindImageMemoryInfo::default().push_next(aspect).image(image).memory(*memory)).collect();
        // SAFETY: UNSAFE(a Vulkan call; ash is the only binding in Cargo.lock).
        // Each binding's chain points at `aspects`, alive across the call, and names memory
        // allocated for IMAGE's plane.
        unsafe { vk.device.bind_image_memory2(&bindings) }.map_err(|error| format!("binding disjoint DMA-BUF planes: {error:?}"))
    });
    if let Err(error) = bound {
        for memory in memories {
            // SAFETY: UNSAFE(as above). Unbound: nothing uses it.
            unsafe { vk.device.free_memory(memory, None) };
        }
        return Err(error);
    }
    Ok(memories)
}

fn plane_requirements(vk: &Vk<'_>, image: vk::Image, aspect: vk::ImageAspectFlags) -> vk::MemoryRequirements {
    plane_memory_requirements(vk.device, image, aspect)
}

/// What memory plane ASPECT of disjoint IMAGE needs.
pub(crate) fn plane_memory_requirements(device: &ash::Device, image: vk::Image, aspect: vk::ImageAspectFlags) -> vk::MemoryRequirements {
    let mut plane = vk::ImagePlaneMemoryRequirementsInfo::default().plane_aspect(aspect);
    let info = vk::ImageMemoryRequirementsInfo2::default().push_next(&mut plane).image(image);
    let mut requirements = vk::MemoryRequirements2::default();
    // SAFETY: UNSAFE(a Vulkan call; ash is the only binding in Cargo.lock).
    // IMAGE is the device's and disjoint; the chain points at a live local.
    unsafe { device.get_image_memory_requirements2(&info, &mut requirements) };
    requirements.memory_requirements
}

/// Memory importing a duplicate of FD, dedicated to IMAGE when one is given
/// (never for a disjoint image).
fn import_memory(vk: &Vk<'_>, dedicated: Option<vk::Image>, fd: BorrowedFd<'_>, requirements: vk::MemoryRequirements) -> Result<vk::DeviceMemory, String> {
    let mut properties = vk::MemoryFdPropertiesKHR::default();
    // SAFETY: UNSAFE(a Vulkan call; ash is the only binding in Cargo.lock).
    // FD is open for the borrow and only inspected.
    unsafe { vk.fd.get_memory_fd_properties(vk::ExternalMemoryHandleTypeFlags::DMA_BUF_EXT, fd.as_raw_fd(), &mut properties) }
        .map_err(|error| format!("the DMA-BUF's Vulkan memory types: {error:?}"))?;
    let types = requirements.memory_type_bits & properties.memory_type_bits;
    let memory_type = (0..32).find(|index| types & (1 << index) != 0).ok_or("no Vulkan memory type takes the DMA-BUF")?;
    let owned = fd.try_clone_to_owned().map_err(|error| format!("duplicating the DMA-BUF: {error}"))?;
    let mut import = vk::ImportMemoryFdInfoKHR::default().handle_type(vk::ExternalMemoryHandleTypeFlags::DMA_BUF_EXT).fd(owned.as_raw_fd());
    let mut dedicated_info = vk::MemoryDedicatedAllocateInfo::default();
    let mut allocate = vk::MemoryAllocateInfo::default().push_next(&mut import).allocation_size(requirements.size).memory_type_index(memory_type);
    if let Some(image) = dedicated {
        dedicated_info = dedicated_info.image(image);
        allocate = allocate.push_next(&mut dedicated_info);
    }
    // SAFETY: UNSAFE(as above). The chain points at locals alive across the
    // call. On success Vulkan owns the duplicate; on failure `owned` closes it.
    let memory = unsafe { vk.device.allocate_memory(&allocate, None) }.map_err(|error| format!("importing DMA-BUF memory: {error:?}"))?;
    let _ = owned.into_raw_fd();
    Ok(memory)
}

pub(crate) fn plane_aspect(plane: usize) -> vk::ImageAspectFlags {
    match plane {
        0 => vk::ImageAspectFlags::MEMORY_PLANE_0_EXT,
        1 => vk::ImageAspectFlags::MEMORY_PLANE_1_EXT,
        2 => vk::ImageAspectFlags::MEMORY_PLANE_2_EXT,
        _ => vk::ImageAspectFlags::MEMORY_PLANE_3_EXT,
    }
}
