//! The mark in the existing lower-right busy overlay.

use super::WgpuRenderer;
use super::svg_mask::{MAX_TEXTURE_EDGE, MaskLayers, mark_vertices, outline};
use super::ui_overlays::BadgeLine;
use crate::glyph_atlas::WgpuGlyphAtlas;
use crate::vertex::{RectVertex, RoundedRectVertex};
use romacs_display_protocol::{Color, FaceId, FrameGlyph, FrameGlyphBuffer, GlyphRowRole, Rect};

const MARK_HEIGHT: f32 = 24.0;
const PLATE_PAD: f32 = 4.0;
/// The text area and fitted mark, in aligned device pixels.
fn placement(
    frame: &FrameGlyphBuffer,
    area: Rect,
    (width, height): (u32, u32),
    scale: f32,
) -> Option<(Rect, Rect)> {
    let (w, h) = outline()?.extent_for(MARK_HEIGHT * scale);
    if w.max(h) > u32::from(MAX_TEXTURE_EDGE) {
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
            .glyphs()
            .enumerate()
            .filter_map(|(index, glyph)| {
                plate_extension(
                    &glyph,
                    inks.get(index).copied().flatten(),
                    area,
                    bounds,
                    scale,
                )
            })
            .collect()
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
        let Some(texture) = self.mark_mask((mark.width as u32, mark.height as u32)) else {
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
        let mark = mark_vertices(badge.mark, Color { a: 1.0, ..accent }, glitch);
        let layers = MaskLayers { rounded, rects, mark };
        self.draw_mask_layers(view, (screen, 1.0), &layers, Some(&texture), None);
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

}

#[cfg(test)]
mod tests {
    use super::*;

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
        let mut frame_b = romacs_display_protocol::FrameGlyphBuilder::new(&mut frame);
        frame_b.add_char('f', (55.0, 15.0, frame_b.slot_row(15.0)), (8.0, 14.0, 11.0), romacs_display_protocol::FaceId::new(0), romacs_display_protocol::BoxVerticalEdges::Both);
        let glyph = &frame.rows.last().unwrap();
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
