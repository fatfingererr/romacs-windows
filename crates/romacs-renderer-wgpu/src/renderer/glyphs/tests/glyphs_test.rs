use super::{
    CharOverlapClassification, ExpectedCharOverlap, RenderedCharBounds, RenderedGlyphGeometry,
    char_overlap, frame_default_glyph_metrics, geometry_diagnostics_requested,
};
use romacs_display_protocol::face::BoxVerticalEdges;
use romacs_display_protocol::frame_glyphs::{
    DisplaySlotId, FrameGlyph, FrameGlyphBuffer, GlyphRowRole,
};
use romacs_display_protocol::types::FaceId;
use romacs_display_protocol::types::{Color, DisplayWindowId, Rect};

#[test]
fn adjacent_box_paints_merge_across_interleaved_complements() {
    use crate::renderer::frame_pass::{BoxPaintPolicy, BoxSpan, BoxSpanAccumulator};
    use romacs_display_protocol::types::Rect;

    let face_id = FaceId::new(9);
    let clip = Some(Rect::new(0.0, 0.0, 20.0, 10.0));
    let make = |x, face_id, clip, box_vertical_edges| BoxSpan {
        window: 0,
        x,
        y: 0.0,
        width: 10.0,
        height: 10.0,
        face_id,
        row_role: GlyphRowRole::Text,
        bg: Some(Color::BLACK),
        clip,
        policy: BoxPaintPolicy::Rounded,
        requires_background_fill: false,
        box_vertical_edges,
    };
    let mut spans = BoxSpanAccumulator::default();
    spans.push(make(0.0, face_id, clip, BoxVerticalEdges::Left));
    spans.push(make(
        0.0,
        FaceId::new(1),
        Some(Rect::new(20.0, 0.0, 10.0, 10.0)),
        BoxVerticalEdges::Both,
    ));
    spans.push(make(10.0, face_id, clip, BoxVerticalEdges::Right));

    assert_eq!(
        spans.group_count(),
        2,
        "one indexed entry per semantic group"
    );
    let spans = spans.finish();
    let alternate = spans.iter().find(|span| span.face_id == face_id).unwrap();
    assert_eq!((alternate.x, alternate.width), (0.0, 20.0));
}

#[test]
fn adjacent_same_face_box_runs_keep_explicit_internal_terminals() {
    use crate::renderer::frame_pass::{BoxPaintPolicy, BoxSpan, BoxSpanAccumulator};

    let face_id = FaceId::new(9);
    let make = |x, edges| BoxSpan {
        window: 0,
        x,
        y: 0.0,
        width: 10.0,
        height: 10.0,
        face_id,
        row_role: GlyphRowRole::Text,
        bg: Some(Color::BLACK),
        clip: None,
        policy: BoxPaintPolicy::Sharp,
        requires_background_fill: false,
        box_vertical_edges: edges,
    };
    let mut spans = BoxSpanAccumulator::default();
    spans.push(make(0.0, BoxVerticalEdges::Both));
    spans.push(make(10.0, BoxVerticalEdges::Both));

    let spans = spans.finish();
    assert_eq!(spans.len(), 2, "Right|Left is an explicit run boundary");
    assert_eq!(spans[0].box_vertical_edges, BoxVerticalEdges::Both);
    assert_eq!(spans[1].box_vertical_edges, BoxVerticalEdges::Both);
}

#[test]
fn box_runs_of_two_windows_meet_without_joining() {
    use crate::renderer::frame_pass::{BoxPaintPolicy, BoxSpan, BoxSpanAccumulator};

    // The same boxed face, open at the seam, either side of a window edge:
    // each window's run is its own, as GNU draws a window's boxes.
    let make = |window, x, edges| BoxSpan {
        window,
        x,
        y: 0.0,
        width: 10.0,
        height: 10.0,
        face_id: FaceId::new(9),
        row_role: GlyphRowRole::Text,
        bg: Some(Color::BLACK),
        clip: None,
        policy: BoxPaintPolicy::Sharp,
        requires_background_fill: false,
        box_vertical_edges: edges,
    };
    let mut spans = BoxSpanAccumulator::default();
    spans.push(make(1, 0.0, BoxVerticalEdges::Left));
    spans.push(make(2, 10.0, BoxVerticalEdges::Right));
    assert_eq!(spans.finish().len(), 2);
    let mut spans = BoxSpanAccumulator::default();
    spans.push(make(1, 0.0, BoxVerticalEdges::Left));
    spans.push(make(1, 10.0, BoxVerticalEdges::Right));
    assert_eq!(spans.finish().len(), 1, "within a window the run joins");
}

#[test]
fn sharp_chrome_keeps_distinct_face_materials_while_edges_supply_continuity() {
    use crate::renderer::frame_pass::{BoxPaintPolicy, BoxSpan, BoxSpanAccumulator};

    let make = |x, face_id, row_role, policy| BoxSpan {
        window: 0,
        x,
        y: 0.0,
        width: 10.0,
        height: 10.0,
        face_id,
        row_role,
        bg: Some(Color::BLACK),
        clip: None,
        policy,
        requires_background_fill: false,
        box_vertical_edges: if x == 0.0 {
            BoxVerticalEdges::Left
        } else {
            BoxVerticalEdges::Right
        },
    };
    let first = FaceId::new(1);
    let second = FaceId::new(2);

    let mut continuous = BoxSpanAccumulator::default();
    continuous.push(make(
        0.0,
        first,
        GlyphRowRole::ModeLine,
        BoxPaintPolicy::Sharp,
    ));
    continuous.push(make(
        10.0,
        second,
        GlyphRowRole::ModeLine,
        BoxPaintPolicy::Sharp,
    ));
    let continuous = continuous.finish();
    assert_eq!(continuous.len(), 2);
    assert_eq!(continuous[0].box_vertical_edges, BoxVerticalEdges::Left);
    assert_eq!(continuous[1].box_vertical_edges, BoxVerticalEdges::Right);

    for policy in [BoxPaintPolicy::Rounded, BoxPaintPolicy::Sharp] {
        let mut separate = BoxSpanAccumulator::default();
        separate.push(make(0.0, first, GlyphRowRole::ModeLine, policy));
        separate.push(make(10.0, second, GlyphRowRole::ModeLine, policy));
        assert_eq!(separate.finish().len(), 2);
    }
}

#[test]
fn rounded_box_background_suppression_matches_exact_face_paint() {
    use crate::renderer::frame_pass::{BoxPaintPolicy, BoxSpan};
    use romacs_display_protocol::face::{BoxType, Face};
    use romacs_display_protocol::types::Rect;

    let face_id = FaceId::new(7);
    let mut face = Face::new(face_id);
    face.box_type = BoxType::Line;
    face.box_line_width = 1.into();
    face.box_corner_radius = 4;
    let faces = rustc_hash::FxHashMap::from_iter([(face_id, face)]);
    let spans = [BoxSpan {
        window: 0,
        x: 0.0,
        y: 0.0,
        width: 30.0,
        height: 10.0,
        face_id,
        row_role: GlyphRowRole::Text,
        bg: Some(Color::BLACK),
        clip: Some(Rect::new(10.0, 0.0, 10.0, 10.0)),
        policy: BoxPaintPolicy::Rounded,
        requires_background_fill: false,
        box_vertical_edges: BoxVerticalEdges::Both,
    }];

    let alternate_clip = Rect::new(10.0, 0.0, 10.0, 10.0);
    assert!(super::WgpuRenderer::paint_has_rounded_box_span(
        0.0,
        0.0,
        30.0,
        10.0,
        face_id,
        Some(&alternate_clip),
        GlyphRowRole::Text,
        &spans,
        &faces,
    ));

    let base_face_id = FaceId::new(1);
    for base_clip in [
        Rect::new(0.0, 0.0, 10.0, 10.0),
        Rect::new(20.0, 0.0, 10.0, 10.0),
    ] {
        assert!(!super::WgpuRenderer::paint_has_rounded_box_span(
            0.0,
            0.0,
            30.0,
            10.0,
            base_face_id,
            Some(&base_clip),
            GlyphRowRole::Text,
            &spans,
            &faces,
        ));
    }
}

#[test]
fn merged_box_span_keeps_first_left_and_last_right_edge_ownership() {
    use crate::renderer::frame_pass::{BoxPaintPolicy, BoxSpan, BoxSpanAccumulator};

    let mut spans = BoxSpanAccumulator::default();
    let span = |x, edges| BoxSpan {
        window: 0,
        x,
        y: 0.0,
        width: 10.0,
        height: 10.0,
        face_id: FaceId::new(7),
        row_role: GlyphRowRole::Text,
        bg: Some(Color::BLACK),
        clip: None,
        policy: BoxPaintPolicy::Rounded,
        requires_background_fill: false,
        box_vertical_edges: edges,
    };
    spans.push(span(0.0, BoxVerticalEdges::Left));
    spans.push(span(10.0, BoxVerticalEdges::Right));

    let spans = spans.finish();
    assert_eq!(spans.len(), 1);
    assert_eq!(spans[0].width, 20.0);
    assert_eq!(spans[0].box_vertical_edges, BoxVerticalEdges::Both);
}

#[test]
fn media_glyphs_participate_in_the_shared_main_and_child_box_collection() {
    use crate::renderer::frame_pass::collect_frame_box_spans;
    use romacs_display_protocol::face::{BoxType, Face};
    use romacs_display_protocol::{ImageId, ImageSourceRect, Rect};

    let face_id = FaceId::new(13);
    let mut face = Face::new(face_id);
    face.box_type = BoxType::Line;
    face.box_line_width = 1.into();
    let mut frame = FrameGlyphBuffer::new();
    frame.faces.insert(face_id, face);
    frame.glyphs.push(FrameGlyph::Image {
        window_id: DisplayWindowId::new(2),
        row_role: GlyphRowRole::Text,
        clip_rect: Some(Rect::new(0.0, 0.0, 40.0, 20.0)),
        slot_id: None,
        image_id: ImageId::new(7),
        source_rect: ImageSourceRect::FULL,
        slot_rect: Rect::new(1.0, 2.0, 24.0, 14.0),
        box_rect: Rect::new(1.0, 0.0, 24.0, 20.0),
        x: 3.0,
        y: 4.0,
        width: 20.0,
        height: 10.0,
        face_id,
        box_vertical_edges: BoxVerticalEdges::Right,
    });

    let spans = collect_frame_box_spans(&frame, &frame.faces);
    assert_eq!(spans.len(), 1);
    assert_eq!(spans[0].face_id, face_id);
    assert_eq!(spans[0].box_vertical_edges, BoxVerticalEdges::Right);
    assert_eq!(
        (spans[0].x, spans[0].y, spans[0].width, spans[0].height),
        (1.0, 0.0, 24.0, 20.0),
        "boxes use the full GNU row-height glyph string, not intrinsic texture bounds"
    );
    assert!(spans[0].requires_background_fill);
}

#[test]
fn frame_default_glyph_metrics_use_frame_font_and_line_height() {
    let mut frame = FrameGlyphBuffer::new();
    frame.font_pixel_size = 27.0;
    frame.char_height = 33.0;

    assert_eq!(frame_default_glyph_metrics(&frame), Some((27.0, 33.0)));
}

#[test]
fn frame_default_glyph_metrics_none_without_font_size() {
    // A frame without a resolved font size must not produce invented
    // metrics: set_metrics clears the whole glyph atlas on a default-metric
    // change, so a fabricated fallback from a synthetic frame (e.g. a
    // filled-box cursor mini-frame) would evict every cached glyph twice.
    let mut frame = FrameGlyphBuffer::new();
    frame.font_pixel_size = f32::NAN;
    frame.char_height = 0.0;

    assert_eq!(frame_default_glyph_metrics(&frame), None);
}

#[test]
fn frame_default_glyph_metrics_derive_line_height_from_font_size() {
    let mut frame = FrameGlyphBuffer::new();
    frame.font_pixel_size = 14.0;
    frame.char_height = 0.0;

    let (font_size, line_height) =
        frame_default_glyph_metrics(&frame).expect("real font size yields metrics");
    assert_eq!(font_size, 14.0);
    assert!((line_height - 16.8).abs() < 0.001);
}

fn char_bounds(label: &str, x: f32, y: f32, width: f32, height: f32) -> RenderedCharBounds {
    RenderedCharBounds {
        glyph_index: 0,
        row_role: GlyphRowRole::Text,
        slot_id: DisplaySlotId {
            window_id: romacs_display_protocol::types::DisplayWindowId::new(1),
            row: 0,
            col: 0,
        },
        label: label.to_string(),
        face_id: FaceId::new(0),
        font_size: 14.0,
        geometry: RenderedGlyphGeometry::new(
            Rect::new(x, y, width, height),
            Rect::new(x, y, width, height),
            Rect::new(x, y, width, height),
        ),
    }
}

fn with_bitmap(mut bounds: RenderedCharBounds, bitmap: Rect) -> RenderedCharBounds {
    bounds.geometry = RenderedGlyphGeometry::new(bounds.geometry.cell, bitmap, bitmap);
    bounds
}

#[test]
fn char_overlap_detects_intersecting_rendered_bitmaps() {
    let a = char_bounds("A", 0.0, 0.0, 10.0, 12.0);
    let b = char_bounds("B", 9.0, 4.0, 10.0, 12.0);

    let overlap = char_overlap(&a, &b).expect("overlap");
    assert_eq!(overlap.bounds, Rect::new(9.0, 4.0, 1.0, 8.0));
    assert_eq!(
        overlap.classification,
        CharOverlapClassification::Unexpected
    );
}

#[test]
fn char_overlap_ignores_touching_edges_and_subpixel_noise() {
    let a = char_bounds("A", 0.0, 0.0, 10.0, 12.0);
    let touching = char_bounds("B", 10.0, 0.0, 10.0, 12.0);
    let tiny = char_bounds("C", 9.75, 0.0, 10.0, 12.0);

    assert!(char_overlap(&a, &touching).is_none());
    assert!(char_overlap(&a, &tiny).is_none());
}

#[test]
fn char_overlap_classifies_font_overhang_separately() {
    let f = with_bitmap(
        char_bounds("f", 0.0, 0.0, 9.0, 12.0),
        Rect::new(0.0, 0.0, 11.0, 12.0),
    );
    let next = char_bounds("a", 9.0, 0.0, 12.0, 12.0);

    let overlap = char_overlap(&f, &next).expect("overhang overlap");
    assert_eq!(overlap.bounds.x, 9.0);
    assert_eq!(overlap.bounds.width, 2.0);
    assert_eq!(
        overlap.classification,
        CharOverlapClassification::Expected(ExpectedCharOverlap::HorizontalOverhang)
    );
}

#[test]
fn char_overlap_classifies_overhang_past_a_narrower_intervening_cell_separately() {
    // A Nerd Font icon keeps the family's 9 px advance but draws 15 px wide,
    // so its right overhang crosses the 4 px cell after it and lands in the
    // next one. GNU `right_overwritten` walks following glyphs while the
    // overhang still exceeds their summed widths: the reach is one glyph's
    // bearing, not a collision between two cells.
    let mut icon = with_bitmap(
        char_bounds("\u{f48a}", 49.0, 1188.0, 9.0, 20.0),
        Rect::new(49.0, 1192.5, 15.0, 10.0),
    );
    icon.slot_id.col = 6;
    let mut r = with_bitmap(
        char_bounds("R", 62.0, 1188.0, 9.0, 20.0),
        Rect::new(63.0, 1192.0, 7.5, 11.0),
    );
    r.slot_id.col = 8;

    let overlap = char_overlap(&icon, &r).expect("overhang overlap");
    assert_eq!(overlap.bounds, Rect::new(63.0, 1192.5, 1.0, 10.0));
    assert_eq!(
        overlap.classification,
        CharOverlapClassification::Expected(ExpectedCharOverlap::HorizontalOverhang)
    );
}

#[test]
fn char_overlap_accepts_combining_ink_wholly_left_of_its_advance() {
    // JetBrainsMono Nerd Font Regular, U+0338 at 15 px: advance 0,
    // outline x=-7.35..-1.65. GNU lbearing < 0 permits all the ink to
    // lie left of the cell. Baseline y=15; preceding R advances 9 px.
    let r = with_bitmap(
        char_bounds("R", 0.0, 0.0, 9.0, 20.0),
        Rect::new(1.395, 4.05, 6.78, 10.95),
    );
    let mut mark = with_bitmap(
        char_bounds("\u{0338}", 9.0, 0.0, 0.0, 20.0),
        Rect::new(1.65, 5.1, 5.7, 11.55),
    );
    mark.slot_id.col = 1;
    for (a, b) in [(&r, &mark), (&mark, &r)] {
        assert_eq!(
            char_overlap(a, b).unwrap().classification,
            CharOverlapClassification::Expected(ExpectedCharOverlap::HorizontalOverhang),
        );
    }
}

#[test]
fn char_overlap_rejects_placement_outside_raster_bounds_even_inside_own_cell() {
    let a = char_bounds("A", 0.0, 0.0, 9.0, 12.0);
    let mut b = with_bitmap(
        char_bounds("B", 9.0, 0.0, 9.0, 12.0),
        Rect::new(9.0, 0.0, 8.0, 12.0),
    );
    b.slot_id.col = 1;
    // A downstream placement error moves B left of its rasterizer bounds.
    // Most of B's ink still lies inside its advance cell.
    b.geometry.bitmap.x -= 2.0;
    assert_eq!(
        char_overlap(&a, &b).unwrap().classification,
        CharOverlapClassification::Unexpected,
    );
}

#[test]
fn char_overlap_accepts_overhang_clipped_away_from_its_own_cell() {
    let mut icon = with_bitmap(
        char_bounds("icon", 0.0, 0.0, 9.0, 12.0),
        Rect::new(0.0, 0.0, 24.0, 12.0),
    );
    // Only the portion of the original raster to the right of x=10 survives.
    icon.geometry.bitmap = Rect::new(10.0, 0.0, 14.0, 12.0);
    let mut next = char_bounds("R", 13.0, 0.0, 9.0, 12.0);
    next.slot_id.col = 2;
    assert_eq!(
        char_overlap(&icon, &next).unwrap().classification,
        CharOverlapClassification::Expected(ExpectedCharOverlap::HorizontalOverhang),
    );
}

#[test]
fn char_overlap_keeps_a_bitmap_displaced_from_its_own_cell_a_collision() {
    // The font's raster belongs at x=19, but the submitted bitmap is shifted
    // to x=1. It is the mismatch with the raster bearings, not separation
    // from the advance cell, that proves a placement defect.
    let a = with_bitmap(
        char_bounds("A", 0.0, 0.0, 9.0, 12.0),
        Rect::new(0.5, 0.0, 8.0, 12.0),
    );
    let mut displaced = with_bitmap(
        char_bounds("B", 18.0, 0.0, 9.0, 12.0),
        Rect::new(19.0, 0.0, 7.0, 12.0),
    );
    displaced.geometry.bitmap.x = 1.0;
    displaced.slot_id.col = 2;

    let overlap = char_overlap(&a, &displaced).expect("bitmap collision");
    assert_eq!(
        overlap.classification,
        CharOverlapClassification::Unexpected
    );
}

#[test]
fn char_overlap_classifies_ink_starting_at_its_cell_edge_as_overhang() {
    // A zero-width glyph can draw at or beyond its cell edge; GNU's bearing
    // conditions do not require ink strictly inside the advance cell.
    let mut mark = with_bitmap(
        char_bounds("\u{0301}", 9.0, 0.0, 0.0, 12.0),
        Rect::new(9.0, 0.0, 4.0, 12.0),
    );
    mark.slot_id.col = 1;
    let mut next = char_bounds("a", 9.0, 0.0, 9.0, 12.0);
    next.slot_id.col = 2;
    // Cells: mark 9..9 (zero width), a 9..18 — they touch, do not intersect.
    for (a, b) in [(&mark, &next), (&next, &mark)] {
        let overlap = char_overlap(a, b).expect("mark ink over the next glyph");
        assert_eq!(
            overlap.classification,
            CharOverlapClassification::Expected(ExpectedCharOverlap::HorizontalOverhang),
            "classification must not depend on argument order"
        );
    }
}

#[test]
fn char_overlap_keeps_overlapping_cells_a_collision() {
    // Two advance cells that intersect are a layout defect regardless of how
    // far either bitmap reaches: overhang never explains the cells themselves.
    let mut icon = with_bitmap(
        char_bounds("\u{f48a}", 49.0, 1188.0, 9.0, 20.0),
        Rect::new(49.0, 1192.5, 15.0, 10.0),
    );
    icon.slot_id.col = 6;
    let mut r = with_bitmap(
        char_bounds("R", 55.0, 1188.0, 9.0, 20.0),
        Rect::new(56.0, 1192.0, 7.5, 11.0),
    );
    r.slot_id.col = 7;

    let overlap = char_overlap(&icon, &r).expect("bitmap collision");
    assert_eq!(
        overlap.classification,
        CharOverlapClassification::Unexpected
    );
}

#[test]
fn char_overlap_horizontal_overhang_requires_one_logical_row() {
    let first = with_bitmap(
        char_bounds("f", 0.0, 0.0, 9.0, 12.0),
        Rect::new(0.0, 0.0, 11.0, 12.0),
    );
    let next = char_bounds("a", 9.0, 0.0, 12.0, 12.0);
    let mut other_window = next.clone();
    other_window.slot_id.window_id = DisplayWindowId::new(2);
    let mut other_role = next.clone();
    other_role.row_role = GlyphRowRole::ModeLine;
    let mut other_row = next;
    other_row.slot_id.row = 1;

    for (case, next) in [
        ("different window", other_window),
        ("different row role", other_role),
        ("different row", other_row),
    ] {
        let overlap = char_overlap(&first, &next).expect("horizontal bitmap collision");
        assert_eq!(
            overlap.classification,
            CharOverlapClassification::Unexpected,
            "{case} must not suppress a genuine collision"
        );
    }
}

#[test]
fn char_overlap_classifies_subpixel_boundary_overhang_separately() {
    let slash = with_bitmap(
        char_bounds("/", 775.8, 698.0, 14.0, 31.0),
        Rect::new(776.0, 701.7, 14.3, 22.3),
    );
    let m = with_bitmap(
        char_bounds("m", 789.8, 698.0, 14.0, 31.0),
        Rect::new(789.7, 708.0, 13.7, 13.7),
    );

    let overlap = char_overlap(&slash, &m).expect("subpixel boundary overhang");
    assert_eq!(
        overlap.classification,
        CharOverlapClassification::Expected(ExpectedCharOverlap::HorizontalOverhang)
    );
}

#[test]
fn char_overlap_classifies_adjacent_vertical_overhang_separately() {
    let (upper, lower) = adjacent_vertical_overhang_bounds();

    let overlap = char_overlap(&upper, &lower).expect("vertical overhang overlap");
    assert_eq!(overlap.bounds.y, 94.0);
    assert_eq!(overlap.bounds.height, 4.0);
    assert_eq!(
        overlap.classification,
        CharOverlapClassification::Expected(ExpectedCharOverlap::VerticalOverhang)
    );
}

#[test]
fn char_overlap_vertical_overhang_cannot_hide_horizontal_raster_displacement() {
    let upper = with_bitmap(
        char_bounds("upper", 0.0, 0.0, 10.0, 10.0),
        Rect::new(0.0, 0.0, 10.0, 12.0),
    );
    let mut lower = with_bitmap(
        char_bounds("lower", 0.0, 10.0, 10.0, 10.0),
        Rect::new(0.0, 9.0, 10.0, 11.0),
    );
    lower.slot_id.row = upper.slot_id.row + 1;
    lower.geometry.bitmap.x -= 4.0;

    for (a, b) in [(&upper, &lower), (&lower, &upper)] {
        assert_eq!(
            char_overlap(a, b)
                .expect("displaced raster overlap")
                .classification,
            CharOverlapClassification::Unexpected,
            "a valid vertical bearing cannot explain horizontal placement outside the raster"
        );
    }
}

fn adjacent_vertical_overhang_bounds() -> (RenderedCharBounds, RenderedCharBounds) {
    let mut upper = with_bitmap(
        char_bounds("│", 861.0, 76.0, 9.0, 19.0),
        Rect::new(865.0, 75.0, 2.0, 23.0),
    );
    upper.slot_id.row = 5;
    upper.slot_id.col = 2;

    let mut lower = with_bitmap(
        char_bounds("│", 861.0, 95.0, 9.0, 19.0),
        Rect::new(865.0, 94.0, 2.0, 23.0),
    );
    lower.slot_id.row = 6;
    lower.slot_id.col = 2;
    (upper, lower)
}

#[test]
fn char_overlap_vertical_overhang_requires_one_logical_grid_run() {
    let (upper, lower) = adjacent_vertical_overhang_bounds();
    let mut other_window = lower.clone();
    other_window.slot_id.window_id = DisplayWindowId::new(2);
    let mut other_role = lower.clone();
    other_role.row_role = GlyphRowRole::ModeLine;
    let mut other_column = lower.clone();
    other_column.slot_id.col = 3;
    let mut nonadjacent_row = lower;
    nonadjacent_row.slot_id.row = 7;

    for (case, lower) in [
        ("different window", other_window),
        ("different row role", other_role),
        ("different column", other_column),
        ("nonadjacent row", nonadjacent_row),
    ] {
        let overlap = char_overlap(&upper, &lower).expect("vertical bitmap collision");
        assert_eq!(
            overlap.classification,
            CharOverlapClassification::Unexpected,
            "{case} must not suppress a genuine collision"
        );
    }
}

#[test]
fn char_overlap_vertical_overhang_must_intersect_the_shared_row_boundary() {
    let mut upper = with_bitmap(
        char_bounds("upper", 0.0, 0.0, 10.0, 10.0),
        Rect::new(4.0, 0.0, 2.0, 18.0),
    );
    upper.slot_id.row = 5;
    upper.slot_id.col = 2;

    let mut lower = with_bitmap(
        char_bounds("lower", 0.0, 10.0, 10.0, 10.0),
        Rect::new(4.0, 14.0, 2.0, 4.0),
    );
    lower.slot_id.row = 6;
    lower.slot_id.col = 2;

    let overlap = char_overlap(&upper, &lower).expect("deep vertical bitmap collision");
    assert_eq!(overlap.bounds, Rect::new(4.0, 14.0, 2.0, 4.0));
    assert_eq!(
        overlap.classification,
        CharOverlapClassification::Unexpected,
        "vertical ink that collides away from the shared row boundary is not a joining overhang"
    );
}

#[test]
fn char_overlap_classifies_box_drawing_corner_join_separately() {
    let mut corner = with_bitmap(
        char_bounds("╮", 1734.0, 95.0, 9.0, 19.0),
        Rect::new(1733.0, 103.0, 7.0, 14.0),
    );
    corner.slot_id.row = 5;
    corner.slot_id.col = 2;

    let mut stem = with_bitmap(
        char_bounds("│", 1734.0, 114.0, 9.0, 19.0),
        Rect::new(1738.0, 113.0, 2.0, 23.0),
    );
    stem.slot_id.row = 6;
    stem.slot_id.col = 2;

    let overlap = char_overlap(&corner, &stem).expect("box-drawing join overlap");
    assert_eq!(overlap.bounds, Rect::new(1738.0, 113.0, 2.0, 4.0));
    assert_eq!(
        overlap.classification,
        CharOverlapClassification::Expected(ExpectedCharOverlap::VerticalOverhang)
    );
}

#[test]
fn char_overlap_classifies_adjacent_dual_bearing_overhang_separately() {
    let w = with_bitmap(
        char_bounds("w", 888.0, 384.0, 16.0, 33.0),
        Rect::new(889.0, 395.0, 17.0, 15.0),
    );
    let x = with_bitmap(
        char_bounds("x", 904.0, 384.0, 16.0, 33.0),
        Rect::new(903.0, 395.0, 18.0, 15.0),
    );

    let overlap = char_overlap(&w, &x).expect("dual-bearing overhang overlap");
    assert_eq!(overlap.bounds.x, 903.0);
    assert_eq!(overlap.bounds.width, 3.0);
    assert_eq!(
        overlap.classification,
        CharOverlapClassification::Expected(ExpectedCharOverlap::HorizontalOverhang)
    );
}

#[test]
fn coverage_shader_validates_grayscale_and_subpixel_entry_points() {
    let source = include_str!("../../../shaders/glyph_coverage.wgsl");
    let module = naga::front::wgsl::parse_str(source).expect("coverage WGSL syntax");
    naga::valid::Validator::new(
        naga::valid::ValidationFlags::all(),
        naga::valid::Capabilities::all(),
    )
    .validate(&module)
    .expect("coverage WGSL validation");
    for name in ["vs_main", "fs_grayscale", "fs_subpixel"] {
        assert!(
            module.entry_points.iter().any(|entry| entry.name == name),
            "missing coverage entry point {name}"
        );
    }
}

#[test]
fn geometry_diagnostics_are_opt_in() {
    use std::ffi::OsStr;

    assert!(!geometry_diagnostics_requested(None));
    assert!(!geometry_diagnostics_requested(Some(OsStr::new(""))));
    assert!(!geometry_diagnostics_requested(Some(OsStr::new("0"))));
    assert!(geometry_diagnostics_requested(Some(OsStr::new("1"))));
    assert!(geometry_diagnostics_requested(Some(OsStr::new("yes"))));
}
