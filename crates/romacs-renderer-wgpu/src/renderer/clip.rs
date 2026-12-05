//! Paint clipping shared by every renderer layer: a primitive's face paint
//! over its domain, and clipping of newly appended vertices to a rectangle.

use super::super::vertex::{CoverageGlyphVertex, GlyphVertex, RectVertex, RoundedRectVertex};
use romacs_display_protocol::FaceId;
use romacs_display_protocol::types::Rect;

/// One face paint of a primitive: the face, the immutable domain its
/// gradient or stipple is anchored to, and the clip it is drawn under.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct FacePaint {
    face_id: FaceId,
    domain: Rect,
    output_clip: Option<Rect>,
}

impl FacePaint {
    pub(super) const fn new(face_id: FaceId, domain: Rect, output_clip: Option<Rect>) -> Self {
        Self {
            face_id,
            domain,
            output_clip,
        }
    }

    pub(super) const fn face_id(self) -> FaceId {
        self.face_id
    }

    pub(super) const fn clip(self) -> Option<Rect> {
        self.output_clip
    }

    pub(super) const fn domain(self) -> Rect {
        self.domain
    }
}

pub(super) fn clip_geometry(
    x: f32,
    y: f32,
    width: f32,
    height: f32,
    clip: Option<&Rect>,
) -> Option<(f32, f32, f32, f32)> {
    let Some(clip) = clip else {
        return Some((x, y, width, height));
    };
    let draw_x = x.max(clip.x);
    let draw_y = y.max(clip.y);
    let right = (x + width).min(clip.x + clip.width);
    let bottom = (y + height).min(clip.y + clip.height);
    (right > draw_x && bottom > draw_y).then_some((draw_x, draw_y, right - draw_x, bottom - draw_y))
}

/// The six corners of a two-triangle quad over `(x, y, width, height)`, in
/// the order every renderer quad is encoded.
const fn quad_corners(x: f32, y: f32, width: f32, height: f32) -> [[f32; 2]; 6] {
    [
        [x, y],
        [x + width, y],
        [x + width, y + height],
        [x, y],
        [x + width, y + height],
        [x, y + height],
    ]
}

/// The `(min, max)` corners of POINTS.
fn bounds(points: impl Iterator<Item = [f32; 2]>) -> ([f32; 2], [f32; 2]) {
    points.fold(
        ([f32::INFINITY; 2], [f32::NEG_INFINITY; 2]),
        |(min, max), [x, y]| ([min[0].min(x), min[1].min(y)], [max[0].max(x), max[1].max(y)]),
    )
}

/// Clip the six-vertex quads appended since `start` without changing their
/// layer order: each becomes its first vertex PLACEd at the clipped corners,
/// or is dropped when nothing of it is inside.
fn clip_new_quads<V: Copy>(
    vertices: &mut Vec<V>,
    start: usize,
    clip: Option<&Rect>,
    position: impl Fn(&V) -> [f32; 2],
    place: impl Fn(V, [f32; 2]) -> V,
) {
    let Some(clip) = clip else { return };
    let original_len = vertices.len();
    let mut write = start;
    for read in (start..original_len).step_by(6) {
        let Some(quad) = vertices.get(read..read + 6) else {
            break;
        };
        let (min, max) = bounds(quad.iter().map(&position));
        let Some((x, y, width, height)) =
            clip_geometry(min[0], min[1], max[0] - min[0], max[1] - min[1], Some(clip))
        else {
            continue;
        };
        let template = quad[0];
        let clipped = quad_corners(x, y, width, height).map(|corner| place(template, corner));
        vertices[write..write + 6].copy_from_slice(&clipped);
        write += 6;
    }
    vertices.truncate(write);
}

/// Clip rect primitives appended since `start` without changing their layer
/// order. Every renderer rect is encoded as six vertices.
pub(super) fn clip_new_rect_vertices(
    vertices: &mut Vec<RectVertex>,
    start: usize,
    clip: Option<&Rect>,
) {
    clip_new_quads(vertices, start, clip, |v| v.position, |v, position| RectVertex { position, ..v });
}

pub(super) fn clip_new_rounded_vertices(
    vertices: &mut Vec<RoundedRectVertex>,
    start: usize,
    clip: Option<&Rect>,
) {
    clip_new_quads(vertices, start, clip, |v| v.position, |v, position| {
        RoundedRectVertex { position, ..v }
    });
}

/// Clip a glyph quad, cutting its texture coordinates in the same proportion.
pub(super) fn clip_glyph_quad(
    quad: [GlyphVertex; 6],
    clip: Option<&Rect>,
) -> Option<[GlyphVertex; 6]> {
    let Some(clip) = clip else { return Some(quad) };
    let (min, max) = bounds(quad.iter().map(|v| v.position));
    let (width, height) = (max[0] - min[0], max[1] - min[1]);
    let (x, y, draw_width, draw_height) = clip_geometry(min[0], min[1], width, height, Some(clip))?;
    if width <= 0.0 || height <= 0.0 {
        return None;
    }
    let (tex_min, tex_max) = bounds(quad.iter().map(|v| v.tex_coords));
    let tex_at = |[px, py]: [f32; 2]| {
        [
            tex_min[0] + (tex_max[0] - tex_min[0]) * ((px - min[0]) / width),
            tex_min[1] + (tex_max[1] - tex_min[1]) * ((py - min[1]) / height),
        ]
    };
    let color = quad[0].color;
    Some(quad_corners(x, y, draw_width, draw_height).map(|position| GlyphVertex {
        position,
        tex_coords: tex_at(position),
        color,
    }))
}

pub(super) fn clip_subpixel_quad(
    quad: [CoverageGlyphVertex; 6],
    clip: Option<&Rect>,
) -> Option<[CoverageGlyphVertex; 6]> {
    let glyph_quad = quad.map(|vertex| GlyphVertex {
        position: vertex.position,
        tex_coords: vertex.tex_coords,
        color: vertex.fg_color,
    });
    let clipped = clip_glyph_quad(glyph_quad, clip)?;
    let fg_color = quad[0].fg_color;
    let bg_color = quad[0].bg_color;
    Some(clipped.map(|vertex| CoverageGlyphVertex {
        position: vertex.position,
        tex_coords: vertex.tex_coords,
        fg_color,
        bg_color,
    }))
}

#[cfg(test)]
mod tests;
