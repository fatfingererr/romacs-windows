//! Inline media draw phases of `render_frame_glyphs` (z-order step 7):
//! images and shader surfaces.

use romacs_display_protocol::frame_glyphs::{FrameGlyph, FrameGlyphBuffer};
use romacs_display_protocol::surface_fit::{SurfaceFilter, SurfaceFit, SurfacePlacement, surface_clip, surface_place};

use crate::shader_surface_cache::{CachedShaderSurface, ShaderSurfaceCache};

use super::super::vertex::GlyphVertex;
use super::WgpuRenderer;
use super::frame_pass::FramePassCtx;

/// A textured quad gathered for a batched arena draw: the cache id to bind
/// plus its six vertices. All quads of a phase upload as one arena region;
/// each draws its own range so the draw sequence matches the gather order.
pub(super) struct MediaQuad<Id> {
    pub(super) id: Id,
    pub(super) vertices: [GlyphVertex; 6],
}

/// The quads of FRAME's surface glyphs that SURFACES holds, `offset` past
/// their places (a child frame's origin), each placed as its presentation
/// fits its texture (`surface_place`, which the hit test shares) and
/// clipped to its clip rect, at `scale` device pixels per logical one,
/// with the filter it samples through. Every visible glyph's surface is
/// noted referenced, and every one drawn stamped drawn; the root and
/// child-frame paths both gather here, so they cannot place a surface
/// differently.
pub(super) fn surface_quads(
    surfaces: &mut ShaderSurfaceCache,
    frame: &FrameGlyphBuffer,
    (offset_x, offset_y): (f32, f32),
    scale: f32,
) -> Vec<MediaQuad<(u32, SurfaceFilter)>> {
    let mut quads = Vec::new();
    for glyph in frame.rows.glyphs_where(|flags| flags.surfaces) {
        let FrameGlyph::Surface { surface_id, presentation, x, y, width, height, clip_rect, .. } = &*glyph else {
            continue;
        };
        let id = surface_id.get();
        let geometry = surfaces.get(id).map(CachedShaderSurface::geometry);
        // A surface not held yet is placed as a stretched one, to tell
        // whether it would show.
        let (fit, texture) = geometry.unwrap_or((SurfaceFit::Fill, (1, 1)));
        let placed = surface_place(*presentation, fit, (*x, *y, *width, *height), texture, scale);
        let Some(SurfacePlacement { rect, uv: (u_min, v_min, u_max, v_max) }) = placed.and_then(|p| surface_clip(p, clip_rect.as_ref())) else {
            continue;
        };
        surfaces.note_referenced(id);
        if geometry.is_none() {
            tracing::warn!("shader surface {id} not found in cache");
            continue;
        }
        surfaces.mark_drawn(id);
        let vertices = textured_quad_vertices_uv(rect.x + offset_x, rect.y + offset_y, rect.width, rect.height, u_min, u_max, v_min, v_max);
        quads.push(MediaQuad { id: (id, presentation.filter), vertices });
    }
    quads
}

/// Untinted (white) textured quad spanning the full u range and the given
/// (possibly clip-trimmed) v range.
// Default features use this only from test and feature-gated video/WebKit paths.
pub(super) fn textured_quad_vertices(
    x: f32,
    y: f32,
    width: f32,
    height: f32,
    tex_v_min: f32,
    tex_v_max: f32,
) -> [GlyphVertex; 6] {
    textured_quad_vertices_uv(x, y, width, height, 0.0, 1.0, tex_v_min, tex_v_max)
}

pub(super) fn textured_quad_vertices_uv(
    x: f32,
    y: f32,
    width: f32,
    height: f32,
    tex_u_min: f32,
    tex_u_max: f32,
    tex_v_min: f32,
    tex_v_max: f32,
) -> [GlyphVertex; 6] {
    let white = [1.0, 1.0, 1.0, 1.0];
    [
        GlyphVertex {
            position: [x, y],
            tex_coords: [tex_u_min, tex_v_min],
            color: white,
        },
        GlyphVertex {
            position: [x + width, y],
            tex_coords: [tex_u_max, tex_v_min],
            color: white,
        },
        GlyphVertex {
            position: [x + width, y + height],
            tex_coords: [tex_u_max, tex_v_max],
            color: white,
        },
        GlyphVertex {
            position: [x, y],
            tex_coords: [tex_u_min, tex_v_min],
            color: white,
        },
        GlyphVertex {
            position: [x + width, y + height],
            tex_coords: [tex_u_max, tex_v_max],
            color: white,
        },
        GlyphVertex {
            position: [x, y + height],
            tex_coords: [tex_u_min, tex_v_max],
            color: white,
        },
    ]
}

impl WgpuRenderer {
    /// The buffer's inline media over its text and under chrome (a
    /// floating pane header's pill shows over a browser or a document):
    /// its images, then its shader surfaces.
    pub(super) fn draw_buffer_media(&mut self, ctx: &mut FramePassCtx<'_, '_>) {
        // A frame without images is not looked through.
        if ctx.params.frame_glyphs.has_images() { self.draw_inline_images(ctx, false); }
        self.draw_inline_surfaces(ctx);
    }

    /// Draw inline images on top of text: chrome rows' (CHROME) over
    /// chrome backgrounds, or the others'.
    pub(super) fn draw_inline_images(&mut self, ctx: &mut FramePassCtx<'_, '_>, chrome: bool) {
        let (frame_glyphs, (dx, dy)) = (ctx.params.frame_glyphs, ctx.params.offset);
        // Gather quads for images with a ready texture (same skip logic the
        // per-quad draw used), then upload once and draw per-image ranges.
        let mut quads = Vec::new();

        for glyph in frame_glyphs.rows.glyphs_where(|flags| flags.images) {
            if let FrameGlyph::Image {
                row_role, image_id,
                source_rect,
                x,
                y,
                width,
                height,
                clip_rect,
                ..
            } = &*glyph && row_role.is_chrome() == chrome
            {
                let effective_clip = *clip_rect;
                let (
                    draw_x,
                    draw_y,
                    clipped_width,
                    clipped_height,
                    tex_u_min,
                    tex_u_max,
                    tex_v_min,
                    tex_v_max,
                ) = if let Some(clip) = &effective_clip {
                    let mut x0 = *x;
                    let mut y0 = *y;
                    let mut w0 = *width;
                    let mut h0 = *height;
                    let mut u0 = 0.0_f32;
                    let mut u1 = 1.0_f32;
                    let mut v0 = 0.0_f32;
                    let mut v1 = 1.0_f32;
                    let left = clip.x;
                    let right = clip.x + clip.width;
                    let top = clip.y;
                    let bottom = clip.y + clip.height;
                    if x0 < left {
                        let cut = left - x0;
                        if cut >= w0 {
                            continue;
                        }
                        x0 = left;
                        w0 -= cut;
                        if *width > 0.0 {
                            u0 += cut / *width;
                        }
                    }
                    if x0 + w0 > right {
                        let cut = (x0 + w0) - right;
                        if cut >= w0 {
                            continue;
                        }
                        w0 -= cut;
                        if *width > 0.0 {
                            u1 -= cut / *width;
                        }
                    }
                    if y0 < top {
                        let cut = top - y0;
                        if cut >= h0 {
                            continue;
                        }
                        y0 = top;
                        h0 -= cut;
                        if *height > 0.0 {
                            v0 += cut / *height;
                        }
                    }
                    if y0 + h0 > bottom {
                        let cut = (y0 + h0) - bottom;
                        if cut >= h0 {
                            continue;
                        }
                        h0 -= cut;
                        if *height > 0.0 {
                            v1 -= cut / *height;
                        }
                    }
                    (x0, y0, w0, h0, u0, u1, v0, v1)
                } else {
                    (*x, *y, *width, *height, 0.0, 1.0, 0.0, 1.0)
                };

                // Skip if fully clipped
                if clipped_width <= 0.0 || clipped_height <= 0.0 {
                    continue;
                }
                // Check if image texture is ready
                if self.caches.image.get(*image_id).is_none() {
                    continue;
                }
                let (tex_u_min, tex_v_min) = source_rect.map_uv(tex_u_min, tex_v_min);
                let (tex_u_max, tex_v_max) = source_rect.map_uv(tex_u_max, tex_v_max);
                if tex_v_max <= tex_v_min {
                    continue;
                }

                tracing::debug!(
                    "Rendering image {} at ({}, {}) size {}x{} (clipped to {})",
                    image_id,
                    x,
                    y,
                    width,
                    height,
                    clipped_height
                );
                // Create vertices for image quad (white color = no tinting)
                quads.push(MediaQuad {
                    id: *image_id,
                    vertices: textured_quad_vertices_uv(
                        draw_x + dx,
                        draw_y + dy,
                        clipped_width,
                        clipped_height,
                        tex_u_min,
                        tex_u_max,
                        tex_v_min,
                        tex_v_max,
                    ),
                });
            }
        }

        let all_vertices: Vec<GlyphVertex> = quads
            .iter()
            .flat_map(|quad| quad.vertices.iter().copied())
            .collect();
        let upload = self
            .arenas
            .image
            .upload(&self.device, &self.queue, &all_vertices);

        // Pipeline + uniforms are set even with zero images: the surface
        // phase that follows inherits this pipeline state.
        let render_pass = &mut ctx.pass;
        render_pass.set_pipeline(ctx.pipes.image());
        let Some(upload) = upload else {
            return;
        };
        render_pass.set_vertex_buffer(0, upload.buffer_slice());
        for (i, quad) in quads.iter().enumerate() {
            if let Some(cached) = self.caches.image.get(quad.id) {
                render_pass.set_bind_group(1, &cached.bind_group, &[]);
                render_pass.draw((i * 6) as u32..(i * 6 + 6) as u32, 0..1);
            }
        }
    }

    /// Draw inline shader surfaces (image pipeline, alpha blended; a
    /// premultiplied surface through the composition pipeline). Also
    /// stamps each composited surface as recently drawn so its animation
    /// demand and iTime clock stay live only while visible.
    ///
    /// `iMouse` is not touched here. Deciding which surface the pointer is over
    /// is a hit test against the presentation; the compositor resolves it and
    /// calls `surface_mouse_hover`.
    pub(super) fn draw_inline_surfaces(&mut self, ctx: &mut FramePassCtx<'_, '_>) {
        self.caches.surface.note_composite();
        let quads = surface_quads(&mut self.caches.surface, ctx.params.frame_glyphs, ctx.params.offset, self.scale_factor);
        let image = &self.caches.image;
        for &MediaQuad { id: (id, filter), .. } in &quads {
            self.caches.surface.charges.touch(id);
            if filter == SurfaceFilter::Nearest {
                self.caches.surface.ensure_nearest(id, &self.device, image.bind_group_layout(), image.nearest_sampler());
            }
        }

        let all_vertices: Vec<GlyphVertex> = quads
            .iter()
            .flat_map(|quad| quad.vertices.iter().copied())
            .collect();
        let Some(upload) = self
            .arenas
            .image
            .upload(&self.device, &self.queue, &all_vertices)
        else {
            return;
        };

        let render_pass = &mut ctx.pass;
        render_pass.set_vertex_buffer(0, upload.buffer_slice());
        for (i, &MediaQuad { id: (id, filter), .. }) in quads.iter().enumerate() {
            if let Some(cached) = self.caches.surface.get(id) {
                render_pass.set_pipeline(if cached.premultiplied {
                    ctx.pipes.composition()
                } else {
                    ctx.pipes.image()
                });
                render_pass.set_bind_group(1, cached.bind_group_for(filter), &[]);
                render_pass.draw((i * 6) as u32..(i * 6 + 6) as u32, 0..1);
            }
        }
    }
}
