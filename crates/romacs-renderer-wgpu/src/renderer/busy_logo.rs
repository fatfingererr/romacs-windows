//! The mark in the existing lower-right busy overlay.

use super::WgpuRenderer;
use super::layer_media::textured_quad_vertices;
use super::ui_overlays::BadgeLine;
use crate::glyph_atlas::WgpuGlyphAtlas;
use crate::vertex::{GlyphVertex, RectVertex};
use kurbo::Shape as _;
use romacs_display_protocol::{
    Color, FaceId, FrameGlyph, FrameGlyphBuffer, GlyphRowRole, ImageBackgroundPolicy,
    ImageColorContext, Rect,
};
use std::sync::OnceLock;

const MARK_HEIGHT: f32 = 24.0;
const PLATE_PAD: f32 = 2.0;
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
    (width, height): (u32, u32),
    scale: f32,
) -> Option<(Rect, Rect)> {
    let area = frame.busy_logo_text_area?;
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

    let count = 2 + ((random >> 63) & 1) as usize;
    let section = (mark.height / count as f32).floor();
    let mut row = 0.0;
    for band in 0..count {
        let bits = random >> (band * 13);
        let top = band as f32 * section + 1.0 + (bits & 3) as f32;
        let end = (top + 1.0 + ((bits >> 3) & 1) as f32).min(mark.height);
        if top <= row || top >= end {
            continue;
        }
        let shift = if bits & 16 == 0 { -2.0 } else { 2.0 };
        vertices.extend(tile(mark, row, top, 0.0, accent));
        vertices.extend(tile(mark, top, end, shift, accent));
        row = end;
    }
    if row < mark.height {
        vertices.extend(tile(mark, row, mark.height, 0.0, accent));
    }
    vertices
}

fn plate_extension(glyph: &FrameGlyph, area: Rect, plate: Rect, scale: f32) -> Option<Rect> {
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
    let left = (x.max(clip.x) * scale).max(area.x);
    let right = ((x + width).min(clip.right()) * scale).min(area.right());
    let top = y.max(clip.y) * scale;
    let bottom = (y + height).min(clip.bottom()) * scale;
    let crosses = |edge| left < edge && edge < right;
    if !(crosses(plate.x) || crosses(plate.right())) || top >= bottom {
        return None;
    }
    let (top, bottom) = (top.floor().max(plate.y), bottom.ceil().min(plate.bottom()));
    (top < bottom).then(|| Rect::new(left.floor(), top, right.ceil() - left.floor(), bottom - top))
}

/// One raster per renderer. The same white coverage mask serves every theme
/// through the draw's tint; changing scale replaces it at the new pixel extent.
pub(super) struct BusyLogoTexture {
    size: (u32, u32),
    binding: wgpu::BindGroup,
}

impl WgpuRenderer {
    /// Whether this presentation has room for the entire busy mark and plate.
    pub fn busy_logo_fits(frame: &FrameGlyphBuffer, size: (u32, u32), scale: f32) -> bool {
        placement(frame, size, scale).is_some()
    }

    fn busy_plate(
        &self,
        frame: &FrameGlyphBuffer,
        area: Rect,
        plate: Rect,
        color: &Color,
    ) -> Vec<RectVertex> {
        let mut vertices = Vec::new();
        self.add_rect(
            &mut vertices,
            plate.x,
            plate.y,
            plate.width,
            plate.height,
            color,
        );
        // Each row has its own cell boundaries, even in one pane.
        for glyph in &frame.glyphs {
            if let Some(rect) = plate_extension(glyph, area, plate, self.scale_factor) {
                self.add_rect(
                    &mut vertices,
                    rect.x,
                    rect.y,
                    rect.width,
                    rect.height,
                    color,
                );
            }
        }
        vertices
    }

    fn busy_logo_texture(&mut self, size: (u32, u32)) -> Option<wgpu::BindGroup> {
        if let Some(logo) = &self.caches.busy_logo
            && logo.size == size
        {
            return Some(logo.binding.clone());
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
        self.caches.busy_logo = Some(BusyLogoTexture {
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
        frame: &FrameGlyphBuffer,
        size: (u32, u32),
        glitch: Option<u64>,
        caption: Option<(&str, &mut WgpuGlyphAtlas)>,
    ) {
        let Some((area, mark)) = placement(frame, size, self.scale_factor) else {
            return;
        };
        let Some(texture) = self.busy_logo_texture((mark.width as u32, mark.height as u32)) else {
            return;
        };
        let screen = [size.0 as f32, size.1 as f32];
        let fg = frame
            .busy_logo_foreground
            .unwrap_or_else(|| frame.resolved_face(FaceId::of_default()).fg);
        let background = Color {
            a: 1.0,
            ..frame.background
        };
        let text = caption.and_then(|(label, atlas)| {
            self.busy_caption(frame, atlas, label, fg, mark, area)
                .map(|(line, origin)| (atlas, line, origin))
        });
        let mut bounds = mark;
        if let Some((_, line, origin)) = &text {
            let top = (origin[1] - line.height() / 2.0).floor().min(mark.y);
            let bottom = (origin[1] + line.height() / 2.0).ceil().max(mark.bottom());
            bounds = Rect::new(origin[0], top, mark.right() - origin[0], bottom - top);
        }
        let pad = PLATE_PAD;
        let plate = Rect::new(
            bounds.x - pad,
            bounds.y - pad,
            bounds.width + 2.0 * pad,
            bounds.height + 2.0 * pad,
        );
        let backing = self.busy_plate(frame, area, plate, &background);
        self.draw_busy_tile(
            view,
            screen,
            &mark_vertices(mark, fg, glitch),
            &backing,
            &texture,
        );
        if let Some((atlas, line, origin)) = text {
            self.draw_badge_line(view, atlas, line, origin, screen);
        }
    }

    fn busy_caption(
        &self,
        frame: &FrameGlyphBuffer,
        atlas: &mut WgpuGlyphAtlas,
        label: &str,
        accent: Color,
        mark: Rect,
        area: Rect,
    ) -> Option<(BadgeLine, [f32; 2])> {
        let (ink, face_id) = frame.busy_caption?;
        let face = frame.faces.get(&face_id)?;
        let (prefix, suffix) = label.split_once(" C-g ")?;
        let gap = (8.0 * self.scale_factor).round();
        let available = mark.x - gap - area.x - PLATE_PAD;
        if available <= 0.0 {
            return None;
        }
        let line =
            self.shape_badge_line(atlas, face, [(prefix, ink), ("C-g", accent), (suffix, ink)])?;
        let (x, y) = (
            (mark.x - gap - line.width).floor(),
            mark.y + mark.height / 2.0,
        );
        let half = (line.height() / 2.0).ceil() + PLATE_PAD;
        (x - PLATE_PAD >= area.x && y - half >= area.y && y + half <= area.bottom())
            .then_some((line, [x, y]))
    }

    fn draw_busy_tile(
        &mut self,
        view: &wgpu::TextureView,
        screen: [f32; 2],
        mark: &[GlyphVertex],
        backing: &[RectVertex],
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
            self.draw_rect_vertex_layer(&mut pass, backing);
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
    fn busy_logo_mask_reuses_one_slot_outside_the_image_cache() {
        let mut renderer = crate::gpu_policy::test_gpu::renderer(96, 64).expect("GPU required");
        let extent = |scale| outline().unwrap().extent(scale);
        let usage = renderer.image_cache_usage();
        let first = renderer.busy_logo_texture(extent(1.0)).unwrap();
        assert_eq!(renderer.busy_logo_texture(extent(1.0)).unwrap(), first);
        let second = renderer.busy_logo_texture(extent(1.25)).unwrap();
        assert_ne!(first, second);
        assert_eq!(renderer.busy_logo_texture(extent(1.25)).unwrap(), second);
        assert_ne!(renderer.busy_logo_texture(extent(1.0)).unwrap(), first);
        assert_eq!(renderer.image_cache_usage(), usage);
        assert!(!renderer.has_pending_images());
    }
}
