use super::{CursorShape, FilledBoxPresentation, PresentedCursorPaint, ResolvedCursorPaint};
use romacs_display_protocol::frame_glyphs::DisplaySlotId;
use romacs_display_protocol::types::{
    AnimatedCursor, Color, DisplayFrameId, DisplayWindowId, Rect,
};

#[test]
fn vertical_motion_does_not_inverse_the_destination_glyph_before_the_box_arrives() {
    let window_id = DisplayWindowId::new(7);
    let destination_slot = DisplaySlotId {
        window_id,
        row: 1,
        col: 0,
    };
    let destination = Rect::new(10.0, 28.0, 12.0, 18.0);
    let animated_at_source = AnimatedCursor {
        window_id,
        x: 10.0,
        y: 10.0,
        width: 12.0,
        height: 18.0,
        corners: None,
        frame_id: DisplayFrameId::new(0),
    };
    let paint =
        PresentedCursorPaint::resolve(ResolvedCursorPaint::new(Color::WHITE, Color::BLACK));

    let presentation = FilledBoxPresentation::resolve(
        window_id,
        destination_slot,
        destination,
        Some(&animated_at_source),
        paint,
    );

    assert_eq!(presentation.inverse_video(), None);
    assert_eq!(
        presentation,
        FilledBoxPresentation::InFlight {
            shape: CursorShape::Rect(Rect::new(10.0, 10.0, 12.0, 18.0)),
            paint,
        }
    );
}

#[test]
fn horizontal_and_vertical_motion_share_one_in_flight_contract() {
    let window_id = DisplayWindowId::new(7);
    let destination_slot = DisplaySlotId {
        window_id,
        row: 1,
        col: 1,
    };
    let destination = Rect::new(22.0, 28.0, 12.0, 18.0);
    let paint =
        PresentedCursorPaint::resolve(ResolvedCursorPaint::new(Color::WHITE, Color::BLACK));
    let moving_from = |x, y| AnimatedCursor {
        window_id,
        x,
        y,
        width: destination.width,
        height: destination.height,
        corners: None,
        frame_id: DisplayFrameId::new(0),
    };

    let horizontal = FilledBoxPresentation::resolve(
        window_id,
        destination_slot,
        destination,
        Some(&moving_from(10.0, destination.y)),
        paint,
    );
    let vertical = FilledBoxPresentation::resolve(
        window_id,
        destination_slot,
        destination,
        Some(&moving_from(destination.x, 10.0)),
        paint,
    );

    assert!(matches!(horizontal, FilledBoxPresentation::InFlight { .. }));
    assert!(matches!(vertical, FilledBoxPresentation::InFlight { .. }));
    assert_eq!(horizontal.inverse_video(), None);
    assert_eq!(vertical.inverse_video(), None);
}

#[test]
fn settled_box_owns_the_matching_inverse_video_cell() {
    let window_id = DisplayWindowId::new(7);
    let destination_slot = DisplaySlotId {
        window_id,
        row: 1,
        col: 1,
    };
    let destination = Rect::new(22.0, 28.0, 12.0, 18.0);
    let paint =
        PresentedCursorPaint::resolve(ResolvedCursorPaint::new(Color::WHITE, Color::BLACK));

    let presentation =
        FilledBoxPresentation::resolve(window_id, destination_slot, destination, None, paint);

    assert_eq!(
        presentation.inverse_video(),
        Some(super::InverseVideoCell {
            slot_id: destination_slot,
            paint,
        })
    );
    assert!(matches!(
        presentation,
        FilledBoxPresentation::Settled { rect, .. } if rect == destination
    ));
}
