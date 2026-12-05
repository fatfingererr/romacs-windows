/// A surface point in a presentation composed with nothing in motion.
///
/// The production path builds the same value by mapping through the projection
/// the frame was drawn with; a settled projection maps by identity, so these
/// tests state the point they mean while still going through the real witness
/// rather than around it.
fn settled_point(
    presentation: crate::PresentationId,
    x: f32,
    y: f32,
) -> crate::PresentationFramePoint {
    crate::InteractionProjection::settled(presentation)
        .map(
            crate::GeometryPoint::<crate::RootSurfaceSpace, crate::LogicalPixels>::from_px(x, y)
                .expect("a finite surface point"),
        )
        .expect("a settled projection maps every finite point")
}

use crate::{DisplayWindowId, FrameRect, PosnPointRole, PresentedTextPosition};

fn rect(x: f32, y: f32, width: f32, height: f32) -> FrameRect {
    FrameRect::new(x, y, width, height).expect("valid test rectangle")
}

#[test]
fn presented_hit_index_resolves_every_window_region_and_exact_text_position() {
    use crate::{
        DisplayWindowId, PresentedHitIndex, PresentedHitQuery, PresentedHitRegion,
        PresentedRegionKind, PresentedTextPosition, frame_chrome::PresentationId,
    };

    let presentation = PresentationId::new(41);
    let window = DisplayWindowId::new(7);
    let kinds = [
        PresentedRegionKind::TextBody,
        PresentedRegionKind::LeftMargin,
        PresentedRegionKind::RightMargin,
        PresentedRegionKind::LeftFringe,
        PresentedRegionKind::RightFringe,
        PresentedRegionKind::LeftScrollBar,
        PresentedRegionKind::RightScrollBar,
        PresentedRegionKind::HorizontalScrollBar,
        PresentedRegionKind::TabLine,
        PresentedRegionKind::HeaderLine,
        PresentedRegionKind::ModeLine,
        PresentedRegionKind::RightDivider,
        PresentedRegionKind::BottomDivider,
    ];
    let regions = kinds
        .into_iter()
        .enumerate()
        .map(|(index, kind)| {
            PresentedHitRegion::new(
                Some(window),
                kind,
                rect(index as f32 * 10.0, 0.0, 10.0, 10.0),
                0,
            )
        })
        .chain(std::iter::once(PresentedHitRegion::new(
            None,
            PresentedRegionKind::TabBar,
            rect(0.0, 20.0, 130.0, 10.0),
            1,
        )))
        .collect();
    let positions = vec![PresentedTextPosition::new(
        window,
        rect(2.0, 2.0, 6.0, 8.0),
        123,
        4,
        9,
    )];
    let index = PresentedHitIndex::from_parts(presentation, regions, positions).unwrap();

    for (position, kind) in kinds.into_iter().enumerate() {
        let hit = index
            .resolve(PresentedHitQuery::new(settled_point(
                presentation,
                position as f32 * 10.0 + 5.0,
                5.0,
            )))
            .unwrap()
            .expect("semantic region hit");
        assert_eq!(hit.region().kind(), kind);
    }
    let text = index
        .resolve(PresentedHitQuery::new(settled_point(
            presentation,
            3.0,
            3.0,
        )))
        .unwrap()
        .unwrap()
        .text_position()
        .expect("exact text position");
    assert_eq!(text.buffer_position(), 123);
    assert_eq!((text.row(), text.column()), (4, 9));
    assert_eq!(
        index
            .resolve(PresentedHitQuery::new(settled_point(
                presentation,
                5.0,
                25.0
            )))
            .unwrap()
            .unwrap()
            .region()
            .kind(),
        PresentedRegionKind::TabBar
    );
}

#[test]
fn presented_hit_index_round_trips_exact_window_chrome_string_position() {
    use crate::{
        DisplayWindowId, GlyphStringId, PresentedHitIndex, PresentedHitQuery, PresentedHitRegion,
        PresentedRegionKind, PresentedStringPosition, PresentedWindowChromeArea,
        frame_chrome::PresentationId,
    };

    let presentation = PresentationId::new(42);
    let window = DisplayWindowId::new(7);
    let position = PresentedStringPosition::new(
        window,
        PresentedWindowChromeArea::TabLine,
        rect(20.0, 0.0, 8.0, 16.0),
        GlyphStringId::new(3),
        11,
    );
    let index = PresentedHitIndex::from_parts_with_strings(
        presentation,
        vec![PresentedHitRegion::new(
            Some(window),
            PresentedRegionKind::TabLine,
            rect(0.0, 0.0, 100.0, 16.0),
            20,
        )],
        Vec::new(),
        vec![position],
    )
    .unwrap();
    let wire = serde_json::to_string(&index).unwrap();
    let decoded: PresentedHitIndex = serde_json::from_str(&wire).unwrap();

    let hit = decoded
        .resolve(PresentedHitQuery::new(settled_point(
            presentation,
            24.0,
            8.0,
        )))
        .unwrap()
        .unwrap();
    assert_eq!(hit.string_position(), Some(position));
}

#[test]
fn presented_hit_index_rejects_string_position_outside_its_typed_chrome_area() {
    use crate::{
        DisplayWindowId, GlyphStringId, PresentedHitError, PresentedHitIndex, PresentedHitRegion,
        PresentedRegionKind, PresentedStringPosition, PresentedWindowChromeArea,
        frame_chrome::PresentationId,
    };

    let presentation = PresentationId::new(43);
    let window = DisplayWindowId::new(7);
    let result = PresentedHitIndex::from_parts_with_strings(
        presentation,
        vec![PresentedHitRegion::new(
            Some(window),
            PresentedRegionKind::TabLine,
            rect(0.0, 0.0, 100.0, 16.0),
            20,
        )],
        Vec::new(),
        vec![PresentedStringPosition::new(
            window,
            PresentedWindowChromeArea::TabLine,
            rect(96.0, 0.0, 8.0, 16.0),
            GlyphStringId::new(3),
            11,
        )],
    );

    assert_eq!(
        result,
        Err(PresentedHitError::StringPositionOutsideSemanticRegion)
    );
}

#[test]
fn presented_hit_index_uses_half_open_edges_z_order_and_rejects_stale_queries() {
    use crate::{
        DisplayWindowId, PresentedHitError, PresentedHitIndex, PresentedHitQuery,
        PresentedHitRegion, PresentedRegionKind, frame_chrome::PresentationId,
    };

    let presentation = PresentationId::new(8);
    let lower = PresentedHitRegion::new(
        Some(DisplayWindowId::new(1)),
        PresentedRegionKind::TextBody,
        rect(0.0, 0.0, 20.0, 10.0),
        0,
    );
    let upper = PresentedHitRegion::new(
        Some(DisplayWindowId::new(2)),
        PresentedRegionKind::ModeLine,
        rect(10.0, 0.0, 10.0, 10.0),
        1,
    );
    let index = PresentedHitIndex::from_parts(presentation, vec![lower, upper], vec![]).unwrap();

    assert_eq!(
        index
            .resolve(PresentedHitQuery::new(settled_point(
                presentation,
                10.0,
                5.0
            )))
            .unwrap()
            .unwrap()
            .region()
            .window(),
        Some(DisplayWindowId::new(2))
    );
    assert!(
        index
            .resolve(PresentedHitQuery::new(settled_point(
                presentation,
                20.0,
                5.0
            )))
            .unwrap()
            .is_none(),
        "right edge is exclusive"
    );
    assert_eq!(
        index.resolve(PresentedHitQuery::new(settled_point(
            PresentationId::new(7),
            5.0,
            5.0
        ))),
        Err(PresentedHitError::StalePresentation {
            expected: presentation,
            requested: PresentationId::new(7),
        })
    );
}

#[test]
fn presented_resize_handle_overrides_structural_window_region_without_changing_partition() {
    use crate::{
        DisplayWindowId, PresentedHitIndex, PresentedHitQuery, PresentedHitRegion,
        PresentedRegionKind, frame_chrome::PresentationId,
    };

    let presentation = PresentationId::new(8);
    let window = DisplayWindowId::new(1);
    let fringe = PresentedHitRegion::new(
        Some(window),
        PresentedRegionKind::RightFringe,
        rect(80.0, 0.0, 20.0, 40.0),
        10,
    );
    let handle = crate::PresentedResizeHandle::new(
        window,
        crate::PresentedResizeAxis::Horizontal,
        crate::PresentedResizeEdge::Trailing,
        rect(92.0, 0.0, 8.0, 40.0),
    );
    let index = PresentedHitIndex::from_parts(presentation, vec![fringe], vec![])
        .unwrap()
        .with_resize_handles(vec![handle])
        .unwrap();

    let hit = index
        .resolve(PresentedHitQuery::new(settled_point(
            presentation,
            95.0,
            20.0,
        )))
        .unwrap()
        .unwrap();
    assert_eq!(hit.region().kind(), PresentedRegionKind::RightDivider);
    assert_eq!(index.regions(), &[fringe]);

    let round_trip: PresentedHitIndex =
        serde_json::from_str(&serde_json::to_string(&index).unwrap()).unwrap();
    assert_eq!(round_trip, index);
    assert_eq!(
        round_trip
            .resolve(PresentedHitQuery::new(settled_point(
                presentation,
                95.0,
                20.0
            )))
            .unwrap()
            .unwrap()
            .region()
            .kind(),
        PresentedRegionKind::RightDivider
    );
}

#[test]
fn semantic_hit_index_limits_large_frame_queries_to_the_selected_row_band() {
    let presentation = crate::PresentationId::new(30);
    let window = crate::DisplayWindowId::new(1);
    let mut positions = Vec::new();
    for row in 0..100 {
        for column in 0..100 {
            positions.push(crate::PresentedTextPosition::new(
                window,
                rect(column as f32 * 8.0, row as f32 * 16.0, 8.0, 16.0),
                1 + row * 100 + column,
                row,
                column,
            ));
        }
    }
    let index = crate::PresentedHitIndex::from_parts(
        presentation,
        vec![crate::PresentedHitRegion::new(
            Some(window),
            crate::PresentedRegionKind::TextBody,
            rect(0.0, 0.0, 800.0, 1600.0),
            0,
        )],
        positions,
    )
    .unwrap();

    let hit = index
        .resolve(crate::PresentedHitQuery::new(settled_point(
            presentation,
            404.0,
            808.0,
        )))
        .unwrap()
        .unwrap();
    assert_eq!(hit.text_position().unwrap().buffer_position(), 5_051);
    assert_eq!(
        index.candidate_count(404.0, 808.0),
        2,
        "one body region plus one cell; unrelated 9,999 cells must not be examined"
    );
}

#[test]
fn semantic_hit_index_rebuilds_private_buckets_after_transport() {
    let presentation = crate::PresentationId::new(31);
    let window = crate::DisplayWindowId::new(1);
    let index = crate::PresentedHitIndex::from_parts(
        presentation,
        vec![crate::PresentedHitRegion::new(
            Some(window),
            crate::PresentedRegionKind::TextBody,
            rect(0.0, 0.0, 80.0, 16.0),
            0,
        )],
        vec![crate::PresentedTextPosition::new(
            window,
            rect(8.0, 0.0, 8.0, 16.0),
            2,
            0,
            1,
        )],
    )
    .unwrap();

    let wire = serde_json::to_string(&index).unwrap();
    assert!(
        !wire.contains("buckets"),
        "derived indexes are not protocol data"
    );
    let decoded: crate::PresentedHitIndex = serde_json::from_str(&wire).unwrap();
    let hit = decoded
        .resolve(crate::PresentedHitQuery::new(settled_point(
            presentation,
            9.0,
            8.0,
        )))
        .unwrap()
        .unwrap();
    assert_eq!(hit.text_position().unwrap().buffer_position(), 2);
}

#[test]
fn semantic_hit_index_rejects_adversarial_wire_geometry() {
    let wire = r#"{
        "presentation": 32,
        "regions": [{
            "window": 1,
            "kind": "TextBody",
            "bounds": {"x": 0.0, "y": 0.0, "width": -8.0, "height": 16.0},
            "z_order": 0
        }],
        "text_positions": []
    }"#;

    assert!(serde_json::from_str::<crate::PresentedHitIndex>(wire).is_err());
}

#[test]
fn point_roles_transport_without_changing_physical_hit_bounds_or_legacy_json() {
    let bounds = FrameRect::new(5.0, 8.0, 2.0, 1.0).unwrap();
    let base = PresentedTextPosition::new(DisplayWindowId::new(3), bounds, 7, 0, 4);
    let legacy_json = serde_json::to_string(&base).unwrap();
    assert!(!legacy_json.contains("point_role"));
    let legacy: PresentedTextPosition = serde_json::from_str(&legacy_json).unwrap();
    assert_eq!(legacy.point_role(), PosnPointRole::Glyph);
    for role in [
        PosnPointRole::Glyph,
        PosnPointRole::OverlaidMarker,
        PosnPointRole::InsertionBoundary,
        PosnPointRole::SyntheticBoundary,
    ] {
        let point = base.with_point_role(role);
        let restored: PresentedTextPosition =
            serde_json::from_str(&serde_json::to_string(&point).unwrap()).unwrap();
        assert_eq!(restored, point);
        assert_eq!(restored.bounds(), bounds);
        assert_eq!(restored.buffer_position(), 7);
    }
}

/// A frame whose producer builds no hit regions (layout2 stamps only its
/// presentation) answers a pointer query at that presentation with no hit,
/// not as stale: the render thread used to drop every wheel notch and
/// pointer move over such a frame.
#[test]
fn a_frame_without_hit_regions_answers_no_hit_at_its_presentation() {
    use crate::{FrameGlyphBuffer, PresentedHitQuery, frame_chrome::PresentationId};

    let mut frame = FrameGlyphBuffer::with_size(200.0, 100.0);
    frame.presentation_id = PresentationId::new(9);
    let query = PresentedHitQuery::new(settled_point(frame.presentation_id, 5.0, 5.0));
    assert!(frame.resolve_presented_hit(query).unwrap().is_none());
    assert!(frame.presented_hit_index().resolve(query).unwrap().is_none());
}
