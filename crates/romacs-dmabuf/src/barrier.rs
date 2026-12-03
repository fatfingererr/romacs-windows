//! Moving an imported image between its producer and the device's queue.
//!
//! A DMA-BUF belongs to the foreign queue family while its producer has it.
//! The device takes it before reading it and gives it back after, each a
//! barrier in a command buffer of its own, so wgpu's own barriers for the
//! copy fall between them.

use ash::vk;
use wgpu::hal::api::Vulkan;

use crate::import::Resources;

#[derive(Clone, Copy)]
pub(crate) enum Direction {
    /// From the producer, before the device reads the image.
    Acquire,
    /// Back to the producer, from the layout a sampled texture is in.
    Release,
}

/// A command buffer of DEVICE moving RESOURCES' image in DIRECTION.
pub(crate) fn encode(device: &wgpu::Device, resources: &Resources, direction: Direction) -> wgpu::CommandBuffer {
    let ours = resources.queue_family;
    let barrier = vk::ImageMemoryBarrier::default().image(resources.image).subresource_range(color());
    let (barrier, stages) = match direction {
        Direction::Acquire => (
            barrier
                .src_access_mask(vk::AccessFlags::MEMORY_WRITE)
                .dst_access_mask(vk::AccessFlags::SHADER_READ | vk::AccessFlags::TRANSFER_READ)
                .old_layout(vk::ImageLayout::GENERAL)
                .new_layout(vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL)
                .src_queue_family_index(vk::QUEUE_FAMILY_FOREIGN_EXT)
                .dst_queue_family_index(ours),
            (vk::PipelineStageFlags::ALL_COMMANDS, vk::PipelineStageFlags::ALL_COMMANDS),
        ),
        Direction::Release => (
            barrier
                .src_access_mask(vk::AccessFlags::SHADER_READ | vk::AccessFlags::TRANSFER_READ)
                .dst_access_mask(vk::AccessFlags::empty())
                .old_layout(vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL)
                .new_layout(vk::ImageLayout::GENERAL)
                .src_queue_family_index(ours)
                .dst_queue_family_index(vk::QUEUE_FAMILY_FOREIGN_EXT),
            (vk::PipelineStageFlags::ALL_COMMANDS, vk::PipelineStageFlags::BOTTOM_OF_PIPE),
        ),
    };
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("Romacs DMA-BUF ownership") });
    // SAFETY: UNSAFE(wgpu records a raw Vulkan barrier only through its HAL; no crate in Cargo.lock does it safely).
    // The closure records one barrier into the encoder's own open command buffer, on an image
    // RESOURCES keeps alive while the texture wrapping it is in a submission; it neither ends nor
    // submits the buffer.
    unsafe {
        encoder.as_hal_mut::<Vulkan, _, _>(|hal| {
            if let Some(hal) = hal {
                resources.device.cmd_pipeline_barrier(hal.raw_handle(), stages.0, stages.1, vk::DependencyFlags::empty(), &[], &[], &[barrier]);
            }
        });
    }
    encoder.finish()
}

const fn color() -> vk::ImageSubresourceRange {
    vk::ImageSubresourceRange { aspect_mask: vk::ImageAspectFlags::COLOR, base_mip_level: 0, level_count: 1, base_array_layer: 0, layer_count: 1 }
}
