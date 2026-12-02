//! The mark in the existing lower-right busy overlay.

use super::WgpuRenderer;
use super::layer_media::textured_quad_vertices;
use crate::vertex::{GlyphVertex, RectVertex};
use romacs_display_protocol::{Color, FaceId, FrameGlyphBuffer, Rect};
use std::fmt::Write as _;
use std::time::Duration;

const TILE: f32 = 34.0;
const PERIOD: f64 = 1.8;

fn mark_svg() -> String {
    let mut svg = String::from(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="96" height="96" viewBox="128 96 1024 1024">"#,
    );
    for (_, path) in romacs_logo::mark_paths() {
        let _ = write!(
            svg,
            r#"<path fill="white" fill-rule="evenodd" d="{path}"/>"#
        );
    }
    svg.push_str("</svg>");
    svg
}

fn tile([width, height]: [f32; 2], line_height: f32) -> Option<Rect> {
    let x = width - TILE - 4.0;
    let y = height - TILE - 2.0 * line_height;
    (x >= 0.0 && y >= 0.0).then(|| Rect::new(x, y, TILE, TILE))
}

fn pulse(age: Duration) -> f32 {
    let phase = age.as_secs_f64().rem_euclid(PERIOD) * (std::f64::consts::TAU / PERIOD);
    26.0 - 3.0 * phase.cos() as f32
}

fn logo_vertices(tile: Rect, color: Color, age: Duration) -> [GlyphVertex; 6] {
    let size = pulse(age);
    let inset = (TILE - size) / 2.0;
    textured_quad_vertices(tile.x + inset, tile.y + inset, size, size, 0.0, 1.0).map(
        |mut vertex| {
            vertex.color = [color.r, color.g, color.b, color.a];
            vertex
        },
    )
}

impl WgpuRenderer {
    fn busy_logo_texture(&mut self) -> Option<wgpu::BindGroup> {
        if let Some(texture) = self
            .caches
            .busy_logo
            .and_then(|id| self.caches.image.get(id))
        {
            return Some(texture.bind_group.clone());
        }
        let id = self.caches.image.load_embedded_icon(
            &self.device,
            &self.queue,
            mark_svg().as_bytes(),
        )?;
        self.caches.busy_logo = Some(id);
        self.caches
            .image
            .get(id)
            .map(|texture| texture.bind_group.clone())
    }

    /// Draw the Romacs mark at AGE in its pulse, above the echo area.
    pub fn render_busy_logo(
        &mut self,
        view: &wgpu::TextureView,
        frame: &FrameGlyphBuffer,
        (width, height): (u32, u32),
        age: Duration,
    ) {
        let screen = [
            width as f32 / self.scale_factor,
            height as f32 / self.scale_factor,
        ];
        let Some(tile) = tile(screen, frame.char_height) else {
            return;
        };
        let Some(texture) = self.busy_logo_texture() else {
            return;
        };
        let color = frame
            .busy_logo_foreground
            .unwrap_or_else(|| frame.resolved_face(FaceId::of_default()).fg);
        let mark = logo_vertices(tile, color, age);
        let mut backing = Vec::new();
        // Keep the frame's pane border visible beside the mark.
        let inset = 3.0;
        self.add_rect(
            &mut backing,
            tile.x + inset,
            tile.y + inset,
            TILE - 2.0 * inset,
            TILE - 2.0 * inset,
            &Color {
                a: 0.96,
                ..frame.background
            },
        );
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
