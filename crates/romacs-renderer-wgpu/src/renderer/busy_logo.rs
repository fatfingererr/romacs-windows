//! The mark in the existing lower-right busy overlay.

use super::WgpuRenderer;
use super::layer_media::textured_quad_vertices;
use super::ui_overlays::BadgeLine;
use crate::glyph_atlas::WgpuGlyphAtlas;
use crate::vertex::{GlyphVertex, RectVertex, RoundedRectVertex};
use kurbo::Shape as _;
use romacs_display_protocol::{
    Color, FaceId, FrameGlyph, FrameGlyphBuffer, GlyphRowRole, ImageBackgroundPolicy,
    ImageColorContext, Rect,
};
use std::sync::OnceLock;

const MARK_HEIGHT: f32 = 24.0;
const PLATE_PAD: f32 = 4.0;
const MASK_SLOTS: usize = 4;
const MAX_TEXTURE_EDGE: u32 = 256;

struct Outline {
    path: &'static str,
    bounds: kurbo::Rect,
}

fn outline() -> Option<&'static Outline> {
    static OUTLINE: OnceLock<Option<Outline>> = OnceLock::new();
    OUTLINE
        .get_or_init(|| {
            let path = romacs_logo::status_icon_path()?;
            let bounds = kurbo::BezPath::from_svg(path).ok()?.bounding_box();
            (bounds.width() > 0.0 && bounds.height() > 0.0).then_some(Outline { path, bounds })
        })
        .as_ref()
}

impl Outline {
    fn extent(&self, scale: f32) -> (u32, u32) {
        let height = (MARK_HEIGHT * scale).round().max(1.0);
        let width = (f64::from(height) * self.bounds.width() / self.bounds.height()).round();
        (width.max(1.0) as u32, height as u32)
    }

    fn svg(&self, (width, height): (u32, u32)) -> String {
        let b = self.bounds;
        format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="{width}" height="{height}" viewBox="{} {} {} {}" preserveAspectRatio="none"><path fill="white" d="{}"/></svg>"#,
            b.x0,
            b.y0,
            b.width(),
            b.height(),
            self.path,
        )
    }
}

/// The text area and fitted mark, in aligned device pixels.
fn placement(
    frame: &FrameGlyphBuffer,
    area: Rect,
    (width, height): (u32, u32),
    scale: f32,
) -> Option<(Rect, Rect)> {
    let (w, h) = outline()?.extent(scale);
    if w.max(h) > MAX_TEXTURE_EDGE {
        return None;
    }
    let left = (area.x * scale).round().max(0.0);
    let top = (area.y * scale).round().max(0.0);
    let right = (area.right() * scale).round().min(width as f32);
    let bottom = (area.bottom() * scale).round().min(height as f32);
    let inset = (frame.char_width * scale).round().max(PLATE_PAD + 1.0);
    let mark = Rect::new(
        right - inset - w as f32,
        bottom - inset - h as f32,
        w as f32,
        h as f32,
    );
    (mark.x - PLATE_PAD >= left && mark.y - PLATE_PAD >= top)
        .then(|| (Rect::new(left, top, right - left, bottom - top), mark))
}

fn tint(ink: Color, other: Color) -> [f32; 4] {
    let mix = |accent: f32, split: f32| 0.55 * accent + 0.45 * split;
    [
        mix(ink.r, other.r),
        mix(ink.g, other.g),
        mix(ink.b, other.b),
        0.78,
    ]
}

fn tile(mark: Rect, top: f32, end: f32, shift: f32, ink: [f32; 4]) -> [GlyphVertex; 6] {
    textured_quad_vertices(
        mark.x + shift,
        mark.y + top,
        mark.width,
        end - top,
        top / mark.height,
        end / mark.height,
    )
    .map(|mut vertex| {
        vertex.color = ink;
        vertex
    })
}

fn mark_vertices(mark: Rect, ink: Color, glitch: Option<u64>) -> Vec<GlyphVertex> {
    let accent = [ink.r, ink.g, ink.b, 1.0];
    let Some(seed) = glitch else {
        return tile(mark, 0.0, mark.height, 0.0, accent).into();
    };
    let random = seed.wrapping_mul(0x9e37_79b9_7f4a_7c15);
    let offset = 1.0 + ((random >> 61) & 1) as f32;
    let mut vertices = Vec::with_capacity(9 * 6);
    vertices.extend(tile(
        mark,
        0.0,
        mark.height,
        -offset,
        tint(ink, Color::rgb(1.0, 0.0, 0.0)),
    ));
    vertices.extend(tile(
        mark,
        0.0,
        mark.height,
        offset,
        tint(ink, Color::rgb(0.0, 1.0, 1.0)),
    ));

    let section = (mark.height / 2.0).floor();
    let mut row = 0.0;
    for band in 0..2 {
        let bits = random >> (band * 13);
        let top = band as f32 * section + 1.0 + (bits & 3) as f32;
        let end = (top + 1.0 + ((bits >> 3) & 1) as f32).min(mark.height);
        if top <= row || top >= end {
            continue;
        }
        let shift = (3.0 + ((bits >> 5) & 1) as f32) * if bits & 16 == 0 { -1.0 } else { 1.0 };
        vertices.extend(tile(mark, row, top, 0.0, accent));
        vertices.extend(tile(mark, top, end, shift, accent));
        row = end;
    }
    if row < mark.height {
        vertices.extend(tile(mark, row, mark.height, 0.0, accent));
    }
    vertices
}

fn plate_extension(
    glyph: &FrameGlyph,
    ink: Option<Rect>,
    area: Rect,
    plate: Rect,
    scale: f32,
) -> Option<Rect> {
    let FrameGlyph::Char {
        x,
        y,
        width,
        height,
        clip_rect,
        row_role: GlyphRowRole::Text,
        ..
    } = *glyph
    else {
        return None;
    };
    let clip = clip_rect.unwrap_or_else(|| Rect::new(x, y, width, height));
    let cell = Rect::new(
        x.max(clip.x),
        y.max(clip.y),
        (x + width).min(clip.right()) - x.max(clip.x),
        (y + height).min(clip.bottom()) - y.max(clip.y),
    );
    let (left, top, right, bottom) =
        ink.map_or((cell.x, cell.y, cell.right(), cell.bottom()), |ink| {
            (
                ink.x.min(cell.x),
                ink.y.min(cell.y),
                ink.right().max(cell.right()),
                ink.bottom().max(cell.bottom()),
            )
        });
    let (left, right) = (
        (left * scale).max(area.x),
        (right * scale).min(area.right()),
    );
    let (top, bottom) = (
        (top * scale).floor().max(plate.y),
        (bottom * scale).ceil().min(plate.bottom()),
    );
    let crosses = |edge| left < edge && edge < right;
    if top >= bottom || !(crosses(plate.x) || crosses(plate.right())) {
        return None;
    }
    Some(Rect::new(
        left.floor(),
        top,
        right.ceil() - left.floor(),
        bottom - top,
    ))
}

/// One small mask per device extent. Every theme tints the same mask.
pub(super) struct BusyLogoTexture {
    size: (u32, u32),
    binding: wgpu::BindGroup,
}

#[derive(Clone, Copy, PartialEq)]
struct PlateKey {
    presentation: romacs_display_protocol::PresentationId,
    layout: u64,
    scale: f32,
    area: Rect,
    bounds: Rect,
    font_ink: bool,
}

/// Snapped plate geometry for one native window's retained presentation.
#[derive(Default)]
pub struct BusyPlateCache {
    plate: Option<(PlateKey, Vec<Rect>)>,
}

impl BusyPlateCache {
    fn snapped(&mut self, key: PlateKey, build: impl FnOnce() -> Vec<Rect>) -> &[Rect] {
        if self
            .plate
            .as_ref()
            .is_none_or(|(previous, _)| *previous != key)
        {
            self.plate = Some((key, build()));
        }
        self.plate
            .as_ref()
            .map_or(&[], |(_, rects)| rects.as_slice())
    }
}

fn caption_contrast(ink: Color, plate: Color) -> f32 {
    let luminance = |color: Color| {
        let channel = Color::linear_component_to_srgb_u8;
        let color = Color::from_pixel(u32::from_be_bytes([
            255,
            channel(color.r),
            channel(color.g),
            channel(color.b),
        ]));
        0.2126 * color.r + 0.7152 * color.g + 0.0722 * color.b + 0.05
    };
    let (ink, plate) = (luminance(ink), luminance(plate));
    ink.max(plate) / ink.min(plate)
}

fn contrasting_ink(dim: Color, foreground: Color, plate: Color) -> Color {
    if caption_contrast(dim, plate) >= 4.5 {
        return dim;
    }
    let end = if caption_contrast(foreground, plate) >= 4.5 {
        foreground
    } else if caption_contrast(Color::BLACK, plate) > caption_contrast(Color::WHITE, plate) {
        Color::BLACK
    } else {
        Color::WHITE
    };
    let mix = |n: u8| {
        let t = f32::from(n) / 255.0;
        Color::rgb(
            dim.r + (end.r - dim.r) * t,
            dim.g + (end.g - dim.g) * t,
            dim.b + (end.b - dim.b) * t,
        )
    };
    let (mut lo, mut hi) = (0, 255);
    while lo < hi {
        let mid = lo + (hi - lo) / 2;
        if caption_contrast(mix(mid), plate) >= 4.5 {
            hi = mid;
        } else {
            lo = mid + 1;
        }
    }
    mix(lo)
}

struct BadgeGeometry {
    mark: Rect,
    plate: Rect,
    /// The caption's left edge and baseline, in device pixels.
    text: Option<[f32; 2]>,
}

impl BadgeGeometry {
    fn new(mark: Rect, area: Rect, line: Option<&BadgeLine>, cell: f32) -> Self {
        line.and_then(|line| Self::with_caption(mark, area, line, cell))
            .unwrap_or_else(|| {
                let pad = PLATE_PAD;
                Self {
                    mark,
                    plate: Rect::new(
                        mark.x - pad,
                        mark.y - pad,
                        mark.width + 2.0 * pad,
                        mark.height + 2.0 * pad,
                    ),
                    text: None,
                }
            })
    }

    fn with_caption(mut mark: Rect, area: Rect, line: &BadgeLine, cell: f32) -> Option<Self> {
        let x = (mark.x - cell - line.width).floor();
        let left = x - cell.max(PLATE_PAD);
        let center = mark.bottom() + line.center_from_baseline();
        let half = (center - mark.y)
            .max(mark.bottom() - center)
            .max(line.height() / 2.0)
            .ceil()
            + PLATE_PAD;
        let bottom = area.bottom() - PLATE_PAD;
        if left < area.x || 2.0 * half > bottom - area.y {
            return None;
        }
        let top = (center - half).floor().clamp(area.y, bottom - 2.0 * half);
        mark.y += top - (center - half).floor();
        let plate = Rect::new(left, top, mark.right() + PLATE_PAD - left, 2.0 * half);
        Some(Self {
            mark,
            plate,
            text: Some([x, mark.bottom()]),
        })
    }
}

impl WgpuRenderer {
    /// Whether this presentation has room for the entire busy mark and plate.
    pub fn busy_logo_fits(frame: &FrameGlyphBuffer, size: (u32, u32), scale: f32, owners: &[u64]) -> bool {
        frame.busy_logo_areas(owners).any(|area| placement(frame, area, size, scale).is_some())
    }

    fn snap_plate(
        &self,
        frame: &FrameGlyphBuffer,
        atlas: Option<&mut WgpuGlyphAtlas>,
        key: PlateKey,
    ) -> Vec<Rect> {
        let area = key.area;
        let bounds = key.bounds;
        let scale = key.scale;
        let region = Rect::new(
            area.x / scale,
            bounds.y / scale,
            area.width / scale,
            bounds.height / scale,
        );
        let inks = atlas.map_or_else(Vec::new, |atlas| self.busy_text_ink(frame, atlas, region));
        frame
            .glyphs
            .iter()
            .enumerate()
            .filter_map(|(index, glyph)| {
                plate_extension(
                    glyph,
                    inks.get(index).copied().flatten(),
                    area,
                    bounds,
                    scale,
                )
            })
            .collect()
    }

    fn busy_logo_texture(&mut self, size: (u32, u32)) -> Option<wgpu::BindGroup> {
        let masks = &mut self.caches.busy_logo;
        if let Some(index) = masks.iter().position(|logo| logo.size == size) {
            let logo = masks.remove(index)?;
            let binding = logo.binding.clone();
            masks.push_front(logo);
            return Some(binding);
        }
        let colors =
            ImageColorContext::default().with_background_policy(ImageBackgroundPolicy::Transparent);
        let pixels = romacs_imaging::svg::decode(
            outline()?.svg(size).as_bytes(),
            Default::default(),
            romacs_display_protocol::ImageRotation::None,
            Default::default(),
            colors,
            crate::svg::SvgResourceContext::Isolated,
        )?;
        let binding = self.upload_busy_logo(size, &pixels.rgba);
        let masks = &mut self.caches.busy_logo;
        if masks.len() == MASK_SLOTS {
            masks.pop_back();
        }
        masks.push_front(BusyLogoTexture {
            size,
            binding: binding.clone(),
        });
        Some(binding)
    }

    fn upload_busy_logo(&self, (width, height): (u32, u32), pixels: &[u8]) -> wgpu::BindGroup {
        let texture = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("Busy logo mask"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8UnormSrgb,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        self.queue.write_texture(
            texture.as_image_copy(),
            pixels,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(width * 4),
                rows_per_image: Some(height),
            },
            texture.size(),
        );
        self.create_texture_bind_group(&texture.create_view(&Default::default()))
    }

    /// Draw the busy mark and its optional badge text on the pane backing.
    pub fn render_busy_logo(
        &mut self,
        view: &wgpu::TextureView,
        target: (&FrameGlyphBuffer, Rect),
        size: (u32, u32),
        glitch: Option<u64>,
        caption: Option<(&str, &mut WgpuGlyphAtlas)>,
        cache: &mut BusyPlateCache,
    ) {
        let (frame, area) = target;
        let scale = self.scale_factor;
        let Some((area, mark)) = placement(frame, area, size, scale) else {
            return;
        };
        let Some(texture) = self.busy_logo_texture((mark.width as u32, mark.height as u32)) else {
            return;
        };
        let screen = [size.0 as f32, size.1 as f32];
        let foreground = frame.resolved_face(FaceId::of_default()).fg;
        let (mut color, radius) = frame.busy_plate.unwrap_or((frame.background, 0.0));
        color.a = 1.0;
        let accent = contrasting_ink(frame.busy_logo_foreground.unwrap_or(foreground), foreground, color);
        let (label, mut atlas) = caption.map_or(("", None), |(label, atlas)| (label, Some(atlas)));
        let line = atlas
            .as_deref_mut()
            .and_then(|atlas| self.busy_caption(frame, atlas, label, accent, color));
        let badge =
            BadgeGeometry::new(mark, area, line.as_ref(), (frame.char_width * scale).ceil());
        let key = PlateKey {
            presentation: frame.presentation_id,
            layout: frame.layout_identity,
            scale,
            area,
            bounds: badge.plate,
            font_ink: atlas.is_some(),
        };
        let snapped = cache.snapped(key, || self.snap_plate(frame, atlas.as_deref_mut(), key));
        let (rounded, rects) = self.plate_vertices(badge.plate, snapped, color, radius * scale);
        self.draw_busy_tile(
            view,
            screen,
            &mark_vertices(badge.mark, accent, glitch),
            (&rounded, &rects),
            &texture,
        );
        if let (Some(atlas), Some(line), Some(origin)) = (atlas, line, badge.text) {
            self.draw_badge_line(view, atlas, line, origin, screen);
        }
    }

    fn busy_caption(
        &self,
        frame: &FrameGlyphBuffer,
        atlas: &mut WgpuGlyphAtlas,
        label: &str,
        accent: Color,
        plate: Color,
    ) -> Option<BadgeLine> {
        let (ink, face_id) = frame.busy_caption?;
        let face = frame.faces.get(&face_id)?;
        let (prefix, suffix) = label.split_once(" C-g ")?;
        let foreground = frame.resolved_face(FaceId::of_default()).fg;
        let ink = contrasting_ink(ink, foreground, plate);
        self.shape_badge_line(atlas, face, [(prefix, ink), ("C-g", accent), (suffix, ink)])
    }

    fn plate_vertices(
        &self,
        plate: Rect,
        snapped: &[Rect],
        color: Color,
        radius: f32,
    ) -> (Vec<RoundedRectVertex>, Vec<RectVertex>) {
        let mut rounded = Vec::new();
        let mut rects = Vec::new();
        let radius = radius.min(0.5 * plate.width.min(plate.height));
        if radius > 0.0 {
            self.add_rounded_rect(
                &mut rounded,
                plate.x,
                plate.y,
                plate.width,
                plate.height,
                0.0,
                radius,
                &color,
            );
        } else {
            self.add_rect(
                &mut rects,
                plate.x,
                plate.y,
                plate.width,
                plate.height,
                &color,
            );
        }
        for r in snapped {
            self.add_rect(&mut rects, r.x, r.y, r.width, r.height, &color);
        }
        (rounded, rects)
    }

    fn draw_busy_tile(
        &mut self,
        view: &wgpu::TextureView,
        screen: [f32; 2],
        mark: &[GlyphVertex],
        (rounded, rects): (&[RoundedRectVertex], &[RectVertex]),
        texture: &wgpu::BindGroup,
    ) {
        let draw = self.parameters(screen, 0.0);
        let count = mark.len() as u32;
        let Some(mark) = self.arenas.image.upload(&self.device, &self.queue, mark) else {
            return;
        };
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("Busy Logo Encoder"),
            });
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("Busy Logo Pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view,
                    resolve_target: None,
                    depth_slice: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Load,
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
            pass.set_bind_group(0, draw.binding(), &[]);
            if let Some(upload) = self
                .arenas
                .rounded
                .upload(&self.device, &self.queue, rounded)
            {
                pass.set_pipeline(&self.pipelines.rounded_rect);
                pass.set_vertex_buffer(0, upload.buffer_slice());
                pass.draw(0..rounded.len() as u32, 0..1);
            }
            self.draw_rect_vertex_layer(&mut pass, rects);
            pass.set_pipeline(&self.pipelines.image);
            pass.set_bind_group(1, texture, &[]);
            pass.set_vertex_buffer(0, mark.buffer_slice());
            pass.draw(0..count, 0..1);
        }
        self.submit_commands(Some(encoder.finish()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn busy_logo_keeps_four_masks_outside_the_image_cache() {
        let mut renderer = crate::gpu_policy::test_gpu::renderer(96, 64).expect("GPU required");
        let extent = |scale| outline().unwrap().extent(scale);
        let usage = renderer.image_cache_usage();
        let first = renderer.busy_logo_texture(extent(1.0)).unwrap();
        assert_eq!(renderer.busy_logo_texture(extent(1.0)).unwrap(), first);
        let second = renderer.busy_logo_texture(extent(1.25)).unwrap();
        assert_ne!(first, second);
        assert_eq!(renderer.busy_logo_texture(extent(1.25)).unwrap(), second);
        assert_eq!(renderer.busy_logo_texture(extent(1.0)).unwrap(), first);
        for scale in [1.5, 1.75, 2.0] {
            renderer.busy_logo_texture(extent(scale)).unwrap();
        }
        assert_eq!(renderer.caches.busy_logo.len(), MASK_SLOTS);
        assert_eq!(renderer.busy_logo_texture(extent(1.0)).unwrap(), first);
        assert_ne!(renderer.busy_logo_texture(extent(1.25)).unwrap(), second);
        assert_eq!(renderer.image_cache_usage(), usage);
        assert!(!renderer.has_pending_images());
    }

    #[test]
    fn busy_logo_plate_clamps_the_radius_to_fit_either_dimension() {
        let renderer = crate::gpu_policy::test_gpu::renderer(96, 64).expect("GPU required");
        for (width, height) in [(56.0, 32.0), (12.0, 32.0)] {
            let plate = Rect::new(0.0, 0.0, width, height);
            let (rounded, _) = renderer.plate_vertices(plate, &[], Color::BLACK, 128.0);
            assert!(!rounded.is_empty());
            assert!(rounded.iter().all(|v| v.params[1] == width.min(height) / 2.0));
        }
    }

    #[test]
    fn busy_logo_plate_reuses_even_empty_geometry_until_its_inputs_change() {
        let mut cache = BusyPlateCache::default();
        let key = PlateKey {
            presentation: romacs_display_protocol::PresentationId::new(1),
            layout: 1,
            scale: 1.0,
            area: Rect::new(0.0, 0.0, 100.0, 50.0),
            bounds: Rect::new(30.0, 10.0, 50.0, 30.0),
            font_ink: true,
        };
        assert!(cache.snapped(key, Vec::new).is_empty());
        assert!(cache.snapped(key, || panic!("still cached")).is_empty());
        for changed in [
            PlateKey { scale: 1.25, ..key },
            PlateKey {
                bounds: Rect::new(10.0, 10.0, 70.0, 30.0),
                ..key
            },
            PlateKey {
                presentation: romacs_display_protocol::PresentationId::new(2),
                ..key
            },
        ] {
            assert_eq!(cache.snapped(changed, || vec![key.bounds]), &[key.bounds]);
        }
    }

    #[test]
    fn busy_logo_snap_includes_ink_past_the_cell() {
        let mut frame = FrameGlyphBuffer::with_size(100.0, 50.0);
        frame.add_char('f', 55.0, 15.0, 8.0, 14.0, 11.0, false);
        let glyph = frame.glyphs.iter().last().unwrap();
        let area = Rect::new(0.0, 0.0, 100.0, 50.0);
        let plate = Rect::new(30.0, 10.0, 35.0, 30.0);
        assert_eq!(plate_extension(glyph, None, area, plate, 1.0), None);
        let ink = Rect::new(55.0, 16.0, 13.0, 13.0);
        assert_eq!(
            plate_extension(glyph, Some(ink), area, plate, 1.0)
                .unwrap()
                .right(),
            68.0
        );
    }

    #[test]
    fn busy_logo_ink_meets_the_contrast_floor_on_light_and_dark_plates() {
        for (ink, fg, plate) in [
            (0x56_5f_89, 0xc0_ca_f5, 0x24_28_3b),
            (0x8c_8f_a1, 0x4c_4f_69, 0xe6_e9_ef),
            (0xff_99_40, 0x57_5f_66, 0xfa_fa_fa),
            (0xc4_c7_c9, 0x57_5f_66, 0xfa_fa_fa),
        ] {
            let [ink, fg, plate] = [ink, fg, plate].map(Color::from_pixel);
            assert!(caption_contrast(ink, plate) < 4.5);
            assert!(caption_contrast(contrasting_ink(ink, fg, plate), plate) >= 4.5);
        }
    }
}
