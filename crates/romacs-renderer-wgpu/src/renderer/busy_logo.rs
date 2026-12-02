//! The mark in the existing lower-right busy overlay.

use super::WgpuRenderer;
use super::layer_media::textured_quad_vertices;
use crate::vertex::{GlyphVertex, RectVertex};
use kurbo::Shape as _;
use romacs_display_protocol::{Color, FaceId, FrameGlyph, FrameGlyphBuffer, Rect};
use std::sync::OnceLock;
use std::time::Duration;

const MARK_HEIGHT: f32 = 24.0;
const PERIOD: f64 = 1.8;
const MIN_OPACITY: f32 = 0.55;
const MIN_CONTRAST: f32 = 3.0;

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

fn mark_rect(
    frame: &FrameGlyphBuffer,
    screen: [f32; 2],
    scale: f32,
    (w, h): (u32, u32),
) -> Option<Rect> {
    let edge = |b: Rect| (b.y + b.height, b.x + b.width);
    let pane = frame.panes.iter().map(|pane| pane.bounds).max_by(|&a, &b| {
        let ((bottom_a, right_a), (bottom_b, right_b)) = (edge(a), edge(b));
        bottom_a
            .total_cmp(&bottom_b)
            .then_with(|| right_a.total_cmp(&right_b))
    });
    let [width, height] = screen;
    let pane = pane.unwrap_or_else(|| {
        Rect::new(
            0.0,
            0.0,
            width / scale,
            height / scale - 2.0 * frame.char_height,
        )
    });
    let bottom = ((pane.y + pane.height) * scale).round().min(height);
    let right = ((pane.x + pane.width) * scale).round().min(width);
    let inset = (frame.char_width * scale).round().max(3.0);
    let (w, h) = (w as f32, h as f32);
    let (x, y) = (right - inset - w, bottom - inset - h);
    (x >= pane.x * scale && y >= pane.y * scale).then(|| Rect::new(x, y, w, h))
}

fn luminance(color: Color) -> f32 {
    0.2126 * color.r + 0.7152 * color.g + 0.0722 * color.b
}

fn displayed_luminance(fg: Color, bg: Color, opacity: f32) -> f32 {
    let blend = |fg: f32, bg: f32| Color::linear_component_to_srgb_u8((fg - bg) * opacity + bg);
    let pixel = u32::from_be_bytes([255, blend(fg.r, bg.r), blend(fg.g, bg.g), blend(fg.b, bg.b)]);
    luminance(Color::from_pixel(pixel))
}

fn minimum_opacity(fg: Color, bg: Color) -> f32 {
    let (fore, back) = (luminance(fg), luminance(bg));
    let target = if fore >= back {
        MIN_CONTRAST * (back + 0.05) - 0.05
    } else {
        (back + 0.05) / MIN_CONTRAST - 0.05
    };
    // Both the blend and relative luminance are linear in the renderer's RGB space.
    let floor = ((target - back) / (fore - back)).clamp(MIN_OPACITY, 1.0);
    let meets_floor = |opacity| {
        let shown = displayed_luminance(fg, bg, opacity);
        (shown.max(back) + 0.05) >= MIN_CONTRAST * (shown.min(back) + 0.05)
    };
    if floor == 1.0 || meets_floor(floor) {
        return floor;
    }
    // A blend at exactly 3:1 may round toward the plate in the sRGB target.
    let first = (floor * 255.0).ceil() as u8;
    (first..255)
        .map(|step| f32::from(step) / 255.0)
        .find(|&opacity| meets_floor(opacity))
        .unwrap_or(1.0)
}

fn opacity(age: Duration, minimum: f32) -> f32 {
    let phase = age.as_secs_f64().rem_euclid(PERIOD) * (std::f64::consts::TAU / PERIOD);
    minimum + (1.0 - minimum) * (1.0 - phase.cos() as f32) * 0.5
}

fn plate_extension(glyph: &FrameGlyph, plate: Rect, scale: f32) -> Option<Rect> {
    let FrameGlyph::Char {
        x,
        y,
        width,
        height,
        clip_rect,
        ..
    } = *glyph
    else {
        return None;
    };
    let clip = clip_rect.unwrap_or_else(|| Rect::new(x, y, width, height));
    let left = x.max(clip.x) * scale;
    let right = (x + width).min(clip.right()) * scale;
    let top = y.max(clip.y) * scale;
    let bottom = (y + height).min(clip.bottom()) * scale;
    if !(left < plate.x && plate.x < right && top < bottom) {
        return None;
    }
    let (left, top, bottom) = (
        left.floor(),
        top.floor().max(plate.y),
        bottom.ceil().min(plate.bottom()),
    );
    (top < bottom).then(|| Rect::new(left, top, plate.x - left, bottom - top))
}

impl WgpuRenderer {
    fn busy_plate(&self, frame: &FrameGlyphBuffer, mark: Rect, color: &Color) -> Vec<RectVertex> {
        let plate = Rect::new(mark.x - 2.0, mark.y - 2.0, mark.width + 4.0, mark.height + 4.0);
        let mut vertices = Vec::new();
        self.add_rect(
            &mut vertices,
            plate.x,
            plate.y,
            plate.width,
            plate.height,
            color,
        );
        // Different rows can have different cell boundaries, even in one pane.
        for glyph in &frame.glyphs {
            if let Some(rect) = plate_extension(glyph, plate, self.scale_factor) {
                self.add_rect(&mut vertices, rect.x, rect.y, rect.width, rect.height, color);
            }
        }
        vertices
    }

    fn busy_logo_texture(
        &mut self,
        outline: &Outline,
        size: (u32, u32),
    ) -> Option<wgpu::BindGroup> {
        if let Some(texture) = self
            .caches
            .busy_logo
            .get(&size)
            .and_then(|&id| self.caches.image.get(id))
        {
            return Some(texture.bind_group.clone());
        }
        let image = &mut self.caches.image;
        self.caches.busy_logo.retain(|_, id| image.is_ready(*id));
        let id =
            image.load_embedded_icon(&self.device, &self.queue, outline.svg(size).as_bytes())?;
        self.caches.busy_logo.insert(size, id);
        image.get(id).map(|texture| texture.bind_group.clone())
    }

    /// Draw a device-pixel-aligned Romacs mark at AGE in its opacity pulse.
    pub fn render_busy_logo(
        &mut self,
        view: &wgpu::TextureView,
        frame: &FrameGlyphBuffer,
        (width, height): (u32, u32),
        age: Duration,
    ) {
        let screen = [width as f32, height as f32];
        let Some(outline) = outline() else { return };
        let size = outline.extent(self.scale_factor);
        let Some(rect) = mark_rect(frame, screen, self.scale_factor, size) else {
            return;
        };
        let Some(texture) = self.busy_logo_texture(outline, size) else {
            return;
        };
        let fg = frame
            .busy_logo_foreground
            .unwrap_or_else(|| frame.resolved_face(FaceId::of_default()).fg);
        let background = Color {
            a: 1.0,
            ..frame.background
        };
        let tint = [
            fg.r,
            fg.g,
            fg.b,
            opacity(age, minimum_opacity(fg, background)),
        ];
        let mark = textured_quad_vertices(rect.x, rect.y, rect.width, rect.height, 0.0, 1.0).map(
            |mut vertex| {
                vertex.color = tint;
                vertex
            },
        );
        let backing = self.busy_plate(frame, rect, &background);
        self.draw_busy_tile(view, screen, &mark, &backing, &texture);
    }

    fn draw_busy_tile(
        &mut self,
        view: &wgpu::TextureView,
        screen: [f32; 2],
        mark: &[GlyphVertex; 6],
        backing: &[RectVertex],
        texture: &wgpu::BindGroup,
    ) {
        let draw = self.parameters(screen, 0.0);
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
            pass.draw(0..6, 0..1);
        }
        self.submit_commands(Some(encoder.finish()));
    }
}
