//! Inline media draw phases of `render_frame_glyphs` (z-order step 7):
//! images, videos, and WebKit xwidget views.

use romacs_display_protocol::frame_glyphs::FrameGlyph;
use romacs_display_protocol::types::Rect;

use super::super::vertex::{GlyphVertex, RectVertex};
use super::WgpuRenderer;
use super::frame_pass::FramePassCtx;

/// A textured quad gathered for a batched arena draw: the cache id to bind
/// plus its six vertices. All quads of a phase upload as one arena region;
/// each draws its own range so the draw sequence matches the gather order.
pub(super) struct MediaQuad<Id> {
    pub(super) id: Id,
    pub(super) vertices: [GlyphVertex; 6],
}



pub(super) struct ClippedMediaRect {
    pub(super) draw_x: f32,
    pub(super) draw_y: f32,
    pub(super) draw_width: f32,
    pub(super) draw_height: f32,
    pub(super) u_min: f32,
    pub(super) u_max: f32,
    pub(super) v_min: f32,
    pub(super) v_max: f32,
}

pub(super) fn clipped_media_rect(
    x: f32,
    y: f32,
    width: f32,
    height: f32,
    clip: Option<&Rect>,
) -> Option<ClippedMediaRect> {
    let Some(clip) = clip else {
        return Some(ClippedMediaRect {
            draw_x: x,
            draw_y: y,
            draw_width: width,
            draw_height: height,
            u_min: 0.0,
            u_max: 1.0,
            v_min: 0.0,
            v_max: 1.0,
        });
    };
    let left = x.max(clip.x);
    let top = y.max(clip.y);
    let right = (x + width).min(clip.x + clip.width);
    let bottom = (y + height).min(clip.y + clip.height);
    let draw_width = right - left;
    let draw_height = bottom - top;
    if draw_width <= 0.0 || draw_height <= 0.0 || width <= 0.0 || height <= 0.0 {
        return None;
    }
    Some(ClippedMediaRect {
        draw_x: left,
        draw_y: top,
        draw_width,
        draw_height,
        u_min: (left - x) / width,
        u_max: (right - x) / width,
        v_min: (top - y) / height,
        v_max: (bottom - y) / height,
    })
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


/// Resolve scene geometry and native sampling metadata together from one
/// immutable preparation. Root and child-frame paths share this operation so
/// neither re-queries video state between vertex generation and binding.

/// One canonical preparation for root and child inline-video passes. It owns
/// ID discovery, generation-checked frame preparation, clipping, and native
/// sampling transforms so the two render targets cannot drift.

impl WgpuRenderer {
    /// Draw inline images on top of text.
    pub(super) fn draw_inline_images(&mut self, ctx: &mut FramePassCtx<'_, '_>) {
        let frame_glyphs = ctx.params.frame_glyphs;
        // Gather quads for images with a ready texture (same skip logic the
        // per-quad draw used), then upload once and draw per-image ranges.
        let mut quads = Vec::new();
        let mut relief_vertices: Vec<RectVertex> = Vec::new();

        for (glyph_index, glyph) in frame_glyphs.glyphs.iter().enumerate() {
            if let FrameGlyph::Image {
                image_id,
                source_rect,
                x,
                y,
                width,
                height,
                clip_rect,
                ..
            } = glyph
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
                let Some(cached) = self.caches.image.get(*image_id) else {
                    continue;
                };
                let (tex_u_min, tex_v_min) = source_rect.map_uv(tex_u_min, tex_v_min);
                let (tex_u_max, tex_v_max) = source_rect.map_uv(tex_u_max, tex_v_max);
                // A decode that is still arriving has only part of its texture
                // written; draw that part and no more.
                let Some((tex_v_max, clipped_height)) =
                    cached
                        .filled
                        .clip_span(tex_v_min, tex_v_max, clipped_height)
                else {
                    continue;
                };

                tracing::debug!(
                    "Rendering image {} at ({}, {}) size {}x{} (clipped to {})",
                    image_id,
                    x,
                    y,
                    width,
                    height,
                    clipped_height
                );
                self.media_budget
                    .touch(crate::media_budget::MediaType::Image, image_id.get());
                // Create vertices for image quad (white color = no tinting)
                quads.push(MediaQuad {
                    id: *image_id,
                    vertices: textured_quad_vertices_uv(
                        draw_x,
                        draw_y,
                        clipped_width,
                        clipped_height,
                        tex_u_min,
                        tex_u_max,
                        tex_v_min,
                        tex_v_max,
                    ),
                });
                if let Some(override_paint) =
                    ctx.params.pointer_override.image_override(glyph_index)
                    && let romacs_display_protocol::PointerDrawMode::ImageRelief(relief) =
                        override_paint.mode()
                {
                    let relief_clip = ctx
                        .params
                        .pointer_override
                        .image_clip(glyph_index, clip_rect.as_ref());
                    super::pointer_override::append_clipped_relief(
                        &mut relief_vertices,
                        *x,
                        *y,
                        *width,
                        *height,
                        relief,
                        relief_clip.as_ref(),
                    );
                }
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

        // Pipeline + uniforms are set even with zero images: the inline-video
        // phase that follows inherits this pipeline state.
        let render_pass = &mut ctx.pass;
        render_pass.set_pipeline(&self.pipelines.image);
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
        self.draw_rect_vertex_layer(&mut ctx.pass, &relief_vertices);
        // Feature-gated video rendering intentionally inherits the image
        // pipeline from this phase, so restore it after relief edges.
        ctx.pass.set_pipeline(&self.pipelines.image);
    }

    /// Draw inline videos (inherits the image pipeline set by the inline
    /// image phase).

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
        let frame_glyphs = ctx.params.frame_glyphs;
        let mut quads = Vec::new();
        for glyph in &frame_glyphs.glyphs {
            if let FrameGlyph::Surface {
                surface_id,
                x,
                y,
                width,
                height,
                clip_rect,
                ..
            } = glyph
            {
                let (draw_x, draw_y, clipped_width, clipped_height, u0, u1, v0, v1) =
                    if let Some(clip) = clip_rect {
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

                if clipped_width <= 0.0 || clipped_height <= 0.0 {
                    continue;
                }

                self.caches.surface.note_referenced(surface_id.get());
                if self.caches.surface.get(surface_id.get()).is_some() {
                    self.caches.surface.mark_drawn(surface_id.get());
                    self.media_budget
                        .touch(crate::media_budget::MediaType::Surface, surface_id.get());
                    quads.push(MediaQuad {
                        id: surface_id.get(),
                        vertices: textured_quad_vertices_uv(
                            draw_x,
                            draw_y,
                            clipped_width,
                            clipped_height,
                            u0,
                            u1,
                            v0,
                            v1,
                        ),
                    });
                } else {
                    tracing::warn!("shader surface {} not found in cache", surface_id);
                }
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
        for (i, quad) in quads.iter().enumerate() {
            if let Some(cached) = self.caches.surface.get(quad.id) {
                render_pass.set_pipeline(if cached.premultiplied {
                    &self.pipelines.composition
                } else {
                    &self.pipelines.image
                });
                render_pass.set_bind_group(1, &cached.composite_bind_group, &[]);
                render_pass.draw((i * 6) as u32..(i * 6 + 6) as u32, 0..1);
            }
        }
    }
}

