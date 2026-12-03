//! On this machine's GPU when it has the extensions; each test says
//! `skipped:` otherwise.

use std::sync::OnceLock;

use crate::testing::{Tiling, export, read_back, verdict};

const AR24: u32 = u32::from_le_bytes(*b"AR24");
const AB24: u32 = u32::from_le_bytes(*b"AB24");

fn adapter() -> Option<&'static wgpu::Adapter> {
    static ADAPTER: OnceLock<Option<wgpu::Adapter>> = OnceLock::new();
    ADAPTER
        .get_or_init(|| {
            let instance = wgpu::Instance::new(wgpu::InstanceDescriptor { backends: wgpu::Backends::VULKAN, ..wgpu::InstanceDescriptor::new_without_display_handle_from_env() });
            let options = wgpu::RequestAdapterOptions { power_preference: wgpu::PowerPreference::HighPerformance, ..Default::default() };
            pollster::block_on(instance.request_adapter(&options)).ok().filter(crate::adapter_has_interop)
        })
        .as_ref()
}

fn device() -> Option<(wgpu::Device, wgpu::Queue)> {
    let Some(adapter) = adapter() else {
        println!("skipped: no Vulkan adapter with the DMA-BUF extensions");
        return None;
    };
    Some(crate::open_interop_device(adapter, &wgpu::DeviceDescriptor::default()).expect("the interop device opens"))
}

fn target(device: &wgpu::Device, (width, height): (u32, u32), format: wgpu::TextureFormat) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: None,
        size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::COPY_DST | wgpu::TextureUsages::COPY_SRC | wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
    })
}

/// Export COLOUR from one device, copy it into a texture of another, and
/// read it back.
fn round_trip(fourcc: u32, tiling: Tiling, colour: [u8; 4]) -> Option<Vec<u8>> {
    let ((producer, producer_queue), (device, queue)) = (device()?, device()?);
    let exported = export(&producer, &producer_queue, (64, 48), fourcc, tiling, colour).expect("exported");
    println!("exported {tiling:?}: modifier {:#x}, {} planes {:?}", exported.modifier, exported.fds.len(), exported.layouts);
    let planes = exported.planes();
    let texture = target(&device, (64, 48), crate::texture_format(fourcc).expect("a format"));
    let submission = crate::copy_into(&device, &queue, &exported.dmabuf(&planes), &texture).expect("copied");
    device.poll(wgpu::PollType::Wait { submission_index: Some(submission), timeout: None }).expect("the copy finished");
    Some(read_back(&device, &queue, &texture).expect("read back"))
}

#[test]
fn the_interop_device_has_queue_family_foreign() {
    let Some((device, _)) = device() else { return };
    assert!(crate::device_has_interop(&device));
    let (plain, _) = pollster::block_on(adapter().expect("an adapter").request_device(&wgpu::DeviceDescriptor::default())).expect("a plain device");
    assert!(!crate::device_has_interop(&plain), "wgpu alone does not enable VK_EXT_queue_family_foreign");
}

#[test]
fn a_linear_buffer_copies_its_planted_colour() {
    let colour = [0x20, 0x80, 0xe0, 0xff];
    let Some(pixels) = round_trip(AR24, Tiling::Linear, colour) else { return };
    assert!(verdict("linear AR24", colour, &pixels));
}

#[test]
fn a_driver_tiled_buffer_copies_its_planted_colour() {
    let colour = [0x11, 0x22, 0x33, 0xff];
    let Some(pixels) = round_trip(AB24, Tiling::Driver, colour) else { return };
    assert!(verdict("driver-tiled AB24", colour, &pixels));
}

#[test]
fn a_wrong_colour_fails() {
    let Some(pixels) = round_trip(AR24, Tiling::Linear, [0xff, 0, 0, 0xff]) else { return };
    assert!(!verdict("planted red, expected blue", [0, 0, 0xff, 0xff], &pixels));
}

#[test]
fn a_mismatched_target_is_refused_before_any_gpu_work() {
    let Some((device, queue)) = device() else { return };
    let exported = export(&device, &queue, (16, 16), AR24, Tiling::Linear, [0; 4]).expect("exported");
    let planes = exported.planes();
    let wrong = target(&device, (8, 16), wgpu::TextureFormat::Bgra8UnormSrgb);
    let error = crate::copy_into(&device, &queue, &exported.dmabuf(&planes), &wrong).expect_err("refused");
    assert!(error.contains("8x16"), "{error}");
}

#[test]
fn the_display_offers_ar24_linear_and_a_render_node() {
    let Some((device, _)) = device() else { return };
    let display = crate::display(&device).expect("a display");
    println!("render node {:#x}, {} formats", display.render_node, display.formats.len());
    assert!(display.formats.contains(&(AR24, 0)), "{:?}", display.formats);
    assert_ne!(display.render_node, 0);
}
