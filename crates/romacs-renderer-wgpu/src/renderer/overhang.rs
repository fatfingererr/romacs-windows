//! Coverage glyph quads, and a character's ink past its row's text area.
//!
//! An opaque coverage quad paints the text over its face's background. That
//! is right inside the text area, but past it (in a fringe or a layer's
//! padding) the face's background must not show: there the quad is cut off
//! and drawn apart, its coverage blended over what is already there.

use romacs_display_protocol::types::Rect;

use super::super::glyph_atlas::{AnyAtlasEntry, WgpuGlyphAtlas};
use super::super::vertex::CoverageGlyphVertex;
use super::GlyphRenderStats;
use super::clip::clip_subpixel_quad;
use super::dynamic_buffer::FrameVertexArena;

/// A coverage quad and the atlas entry it samples.
pub(super) type CoverageQuad = (AnyAtlasEntry, [CoverageGlyphVertex; 6]);

/// Push QUAD to OPAQUE under STRICT, the text area its face paints, and
/// whatever of it INK, the room its character inks in, lets past STRICT on
/// either side to OVERHANG.
pub(super) fn push_coverage(
    (entry, quad): CoverageQuad,
    (strict, ink): (Option<Rect>, Option<Rect>),
    opaque: &mut Vec<CoverageQuad>,
    overhang: &mut Vec<CoverageQuad>,
) {
    opaque.extend(clip_subpixel_quad(quad, strict.as_ref()).map(|q| (entry, q)));
    let (Some(strict), Some(ink)) = (strict, ink) else { return };
    if ink == strict {
        return;
    }
    let xs = quad.map(|v| v.position[0]);
    let (left, right) = (xs.into_iter().fold(f32::INFINITY, f32::min), xs.into_iter().fold(f32::NEG_INFINITY, f32::max));
    let end = strict.x + strict.width;
    if left >= strict.x && right <= end {
        return;
    }
    let strips = [
        Rect::new(ink.x, strict.y, strict.x - ink.x, strict.height),
        Rect::new(end, strict.y, ink.x + ink.width - end, strict.height),
    ];
    for strip in strips.iter().filter(|strip| strip.width > 0.0) {
        overhang.extend(clip_subpixel_quad(quad, Some(strip)).map(|q| (entry, q)));
    }
}

/// Draw QUADS through PIPELINE from ARENA, one draw per run of quads on one
/// atlas page; the pass's bind group 0 is the caller's.
pub(super) fn draw_coverage(
    pass: &mut wgpu::RenderPass<'_>,
    pipeline: &wgpu::RenderPipeline,
    quads: &[CoverageQuad],
    (device, queue, arena): (&wgpu::Device, &wgpu::Queue, &mut FrameVertexArena<CoverageGlyphVertex>),
    atlas: &WgpuGlyphAtlas,
    stats: &mut GlyphRenderStats,
) {
    let vertices: Vec<CoverageGlyphVertex> = quads.iter().flat_map(|(_, quad)| quad.iter().copied()).collect();
    let Some(upload) = arena.upload(device, queue, &vertices) else { return };
    stats.glyph_vertex_buffer_creations += 1;
    pass.set_pipeline(pipeline);
    pass.set_vertex_buffer(0, arena.slice(&upload));
    let vertex = |quad: usize| u32::try_from(quad * 6).unwrap_or(u32::MAX);
    let mut start = 0;
    for run in quads.chunk_by(|a, b| a.0.binding_id_value() == b.0.binding_id_value()) {
        let end = start + run.len();
        match atlas.atlas_bind_group(run[0].0) {
            Ok(group) => {
                pass.set_bind_group(1, group, &[]);
                stats.glyph_bind_group_changes += 1;
                pass.draw(vertex(start)..vertex(end), 0..1);
                stats.glyph_draw_calls += 1;
            }
            Err(err) => tracing::warn!(?err, "skipping stale coverage glyph batch"),
        }
        start = end;
    }
}
