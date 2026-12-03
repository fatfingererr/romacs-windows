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

/// A buffer whose planes are each in an allocation of their own: imported
/// as a disjoint image, its memories not dedicated
/// (VUID-VkMemoryDedicatedAllocateInfo-image-01797), its colour intact.
#[test]
fn a_disjoint_buffer_copies_its_planted_colour() {
    let Some(((producer, producer_queue), (device, queue))) = device().zip(device()) else { return };
    let colour = [0x40, 0x90, 0xc0, 0xff];
    let exported = match export(&producer, &producer_queue, (64, 48), AR24, Tiling::Disjoint, colour) {
        Ok(exported) => exported,
        Err(error) => {
            let _ = std::io::Write::write_all(&mut std::io::stderr(), format!("skipped: no disjoint export here ({error})\n").as_bytes());
            return;
        }
    };
    println!("exported disjoint: modifier {:#x}, {} planes {:?}", exported.modifier, exported.fds.len(), exported.layouts);
    let planes = exported.planes();
    assert!(crate::import::disjoint(&planes), "each plane in a file of its own");
    let texture = target(&device, (64, 48), wgpu::TextureFormat::Bgra8UnormSrgb);
    let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
    let submission = crate::copy_into(&device, &queue, &exported.dmabuf(&planes), &texture).expect("copied");
    assert!(pollster::block_on(scope.pop()).is_none(), "no validation error");
    device.poll(wgpu::PollType::Wait { submission_index: Some(submission), timeout: None }).expect("the copy finished");
    assert!(verdict("disjoint AR24", colour, &read_back(&device, &queue, &texture).expect("read back")));
}

/// Planes of a multi-plane modifier taken from two separate buffers, built
/// here from two exports: disjoint, so either imported as a disjoint image
/// (when the modifier allows it) or refused with a reason, never bound with
/// a dedicated allocation.
#[test]
fn planes_from_separate_allocations_are_imported_disjoint_or_refused() {
    let Some(((producer, producer_queue), (device, queue))) = device().zip(device()) else { return };
    let first = export(&producer, &producer_queue, (64, 48), AR24, Tiling::Driver, [1, 2, 3, 0xff]).expect("exported");
    if first.fds.len() < 2 {
        let _ = std::io::Write::write_all(&mut std::io::stderr(), b"skipped: the driver's modifier here has one plane\n");
        return;
    }
    let second = export(&producer, &producer_queue, (64, 48), AR24, Tiling::Driver, [1, 2, 3, 0xff]).expect("exported");
    assert_eq!(first.modifier, second.modifier);
    let mut planes = first.planes();
    planes[1] = second.planes()[1];
    assert!(crate::import::disjoint(&planes));
    let texture = target(&device, (64, 48), wgpu::TextureFormat::Bgra8UnormSrgb);
    let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
    let copied = crate::copy_into(&device, &queue, &first.dmabuf(&planes), &texture);
    assert!(pollster::block_on(scope.pop()).is_none(), "no validation error");
    match copied {
        Ok(submission) => {
            device.poll(wgpu::PollType::Wait { submission_index: Some(submission), timeout: None }).expect("the copy finished");
            println!("imported disjoint from two buffers");
        }
        Err(error) => {
            println!("refused: {error}");
            assert!(error.contains("disjoint"), "{error}");
        }
    }
}

/// One plane is never disjoint, whatever its descriptor; two planes are
/// when their files differ.
#[test]
fn one_plane_is_never_disjoint() {
    let dir = std::env::temp_dir();
    let (a, b) = (tempfile(&dir, "a"), tempfile(&dir, "b"));
    let (pa, pb) = (plane(&a), plane(&b));
    assert!(!crate::import::disjoint(&[pa]));
    assert!(!crate::import::disjoint(&[pa, pa]));
    assert!(crate::import::disjoint(&[pa, pb]));
}

fn plane(file: &std::fs::File) -> crate::Plane<'_> { crate::Plane { fd: std::os::fd::AsFd::as_fd(file), offset: 0, stride: 4 } }

fn tempfile(dir: &std::path::Path, name: &str) -> std::fs::File {
    let path = dir.join(format!("romacs-dmabuf-{}-{name}", std::process::id()));
    let file = std::fs::File::create(&path).expect("a file");
    let _ = std::fs::remove_file(&path);
    file
}

/// S2: the interop device refuses a feature the adapter lacks and a limit
/// above the adapter's, as `create_device_from_hal` requires of its caller.
#[test]
fn the_interop_device_refuses_what_the_adapter_lacks() {
    let Some(adapter) = adapter() else {
        println!("skipped: no Vulkan adapter with the DMA-BUF extensions");
        return;
    };
    let missing = wgpu::Features::all() - adapter.features();
    if let Some(feature) = missing.iter().next() {
        let error = crate::open_interop_device(adapter, &wgpu::DeviceDescriptor { required_features: feature, ..Default::default() }).expect_err("refused");
        assert!(error.contains("lacks the features"), "{error}");
    }
    let mut limits = adapter.limits();
    limits.max_texture_dimension_2d += 1;
    let error = crate::open_interop_device(adapter, &wgpu::DeviceDescriptor { required_limits: limits, ..Default::default() }).expect_err("refused");
    assert!(error.contains("limits"), "{error}");
}

/// S2: a buffer claiming `DRM_FORMAT_MOD_INVALID` is refused before Vulkan
/// sees it.
#[test]
fn a_buffer_without_an_explicit_modifier_is_refused() {
    let Some((device, queue)) = device() else { return };
    let exported = export(&device, &queue, (16, 16), AR24, Tiling::Linear, [0; 4]).expect("exported");
    let planes = exported.planes();
    let buffer = crate::Dmabuf { modifier: crate::formats::MOD_INVALID, ..exported.dmabuf(&planes) };
    let texture = target(&device, (16, 16), wgpu::TextureFormat::Bgra8UnormSrgb);
    let error = crate::copy_into(&device, &queue, &buffer, &texture).expect_err("refused");
    assert!(error.contains("MOD_INVALID"), "{error}");
}

/// S2: a modifier the device lists without sampling and copying from it
/// is refused before Vulkan sees it.
#[test]
fn a_modifier_the_device_cannot_sample_is_refused() {
    let Some((device, queue)) = device() else { return };
    let format = crate::formats::find(AR24).expect("AR24");
    let listed = crate::device::with_hal(&device, |hal| crate::formats::modifiers(hal.shared_instance().raw_instance(), hal.raw_physical_device(), format.vk)).expect("Vulkan");
    let Some(unusable) = listed.iter().find(|entry| !entry.drm_format_modifier_tiling_features.contains(crate::formats::NEEDED)) else {
        let _ = std::io::Write::write_all(&mut std::io::stderr(), b"skipped: every AR24 modifier here can be sampled and copied\n");
        return;
    };
    let exported = export(&device, &queue, (16, 16), AR24, Tiling::Linear, [0; 4]).expect("exported");
    let planes = exported.planes();
    let buffer = crate::Dmabuf { modifier: unusable.drm_format_modifier, ..exported.dmabuf(&planes) };
    let texture = target(&device, (16, 16), wgpu::TextureFormat::Bgra8UnormSrgb);
    let error = crate::copy_into(&device, &queue, &buffer, &texture).expect_err("refused");
    assert!(error.contains("sample and copy"), "{error}");
}
