use super::{pieces, Piece, LIT_RAIL, RAIL};
use romacs_display_protocol::frame_glyphs::{TreeConnector, TreeNodeKind};
use romacs_display_protocol::types::{Color, Rect};

const RAILS: Color = Color::rgb(0.5, 0.5, 0.5);
const LIT: Color = Color::rgb(0.0, 0.0, 1.0);
const NODE: Color = Color::rgb(1.0, 0.0, 0.0);

fn tree(lane: u16, parent: Option<u16>) -> TreeConnector {
    TreeConnector { step_px: 12, lane, parent, rail_color: RAILS, active_color: LIT, node_color: NODE, ..TreeConnector::default() }
}

fn inside(piece: &Piece, area: Rect) -> bool {
    let c = piece.clip;
    c.x >= area.x - 1e-4 && c.y >= area.y - 1e-4 && c.right() <= area.right() + 1e-4 && c.bottom() <= area.bottom() + 1e-4
}

/// The clips of the vertical rail pieces at x X.
fn rail_spans(pieces: &[Piece], x: f32) -> Vec<(f32, f32)> {
    pieces.iter().filter(|p| p.ring.is_none() && p.radius == 0.0 && (p.clip.x + p.clip.width / 2.0 - x).abs() < 1e-3)
        .map(|p| (p.clip.y, p.clip.bottom())).collect()
}

#[test]
fn rails_cross_whole_rows_and_rows_meet_without_a_gap() {
    let mut through = tree(2, Some(1));
    (through.rails, through.cont) = (0b1, true);
    let upper = Rect::new(10.3, 100.4, 60.0, 19.0);
    let lower = Rect::new(10.3, 119.4, 60.0, 19.0);
    let (a, b) = (pieces(&through, upper, None, 1.0), pieces(&through, lower, None, 1.0));
    // Lane 0's rail: the whole of each row, the second starting where the first ends.
    let x0 = 13.5 + 6.0;
    assert_eq!(rail_spans(&a, x0), vec![(upper.y, upper.bottom())]);
    assert_eq!(rail_spans(&b, x0), vec![(lower.y, lower.bottom())]);
    assert!((upper.bottom() - lower.y).abs() < 1e-4);
    assert!(a.iter().chain(&b).all(|p| inside(p, Rect::new(10.3, 100.4, 60.0, 38.0))));
}

#[test]
fn lanes_and_the_middle_sit_on_pixel_centres() {
    let mut spine = tree(3, Some(3));
    spine.child = true;
    for scale in [1.0, 2.0] {
        let all = pieces(&spine, Rect::new(7.37, 40.2, 80.0, 18.0), None, scale);
        for piece in all.iter().filter(|p| p.ring.is_none() && p.radius == 0.0) {
            let centre = (piece.bounds.x + piece.bounds.width / 2.0) * scale;
            assert!((centre.fract() - 0.5).abs() < 1e-3, "rail centre {centre} at scale {scale}");
        }
    }
}

#[test]
fn a_spine_runs_into_its_node_and_on_below_it() {
    let mut spine = tree(1, Some(1));
    (spine.child, spine.node) = (true, TreeNodeKind::Ring);
    let cell = Rect::new(0.0, 0.0, 40.0, 20.0);
    let all = pieces(&spine, cell, None, 1.0);
    let spans = rail_spans(&all, 21.5);
    assert_eq!(spans.len(), 2, "{all:?}");
    assert!((spans[0].0 - 0.0).abs() < 1e-3);
    assert!((spans[1].1 - 20.0).abs() < 1e-3);
    // The ring sits between them, not crossed by either.
    let ring = all.iter().find(|p| p.ring.is_some() && p.radius > 2.0).expect("a ring node");
    assert!((ring.ring.unwrap() - 1.75).abs() < 0.05);
    assert!(spans[0].1 <= ring.bounds.y + 0.5 + 1e-3 && spans[1].0 >= ring.bounds.bottom() - 0.5 - 1e-3);
    assert_eq!(ring.color, NODE);
}

#[test]
fn the_last_reply_turns_a_rounded_corner_and_a_middle_one_branches() {
    let cell = Rect::new(0.0, 0.0, 60.0, 20.0);
    let last = pieces(&tree(2, Some(1)), cell, None, 1.0);
    let elbows: Vec<_> = last.iter().filter(|p| p.ring.is_some() && p.radius > 0.0).collect();
    assert_eq!(elbows.len(), 1, "{last:?}");
    // The parent's rail stops above the middle: nothing of it below.
    assert!(rail_spans(&last, 21.5).iter().all(|&(_, bottom)| bottom <= 10.5));
    let mut middle = tree(2, Some(1));
    middle.cont = true;
    let branch = pieces(&middle, cell, None, 1.0);
    assert!(branch.iter().all(|p| p.ring.is_none()), "{branch:?}");
    assert!((rail_spans(&branch, 21.5).iter().map(|s| s.1 - s.0).sum::<f32>() - 20.0).abs() < 1e-3);
}

#[test]
fn the_selected_path_is_lit_and_the_rest_is_not() {
    let mut row = tree(2, Some(1));
    (row.cont, row.rails, row.active_rails, row.active_branch) = (true, 0b1, 0b10, false);
    let all = pieces(&row, Rect::new(0.0, 0.0, 60.0, 20.0), None, 1.0);
    let at = |x: f32| all.iter().filter(move |p| (p.clip.x + p.clip.width / 2.0 - x).abs() < 1e-3 && p.ring.is_none());
    assert!(at(9.5).all(|p| p.color == RAILS && p.bounds.width == RAIL), "lane 0 stays dim");
    assert!(at(21.5).all(|p| p.color == LIT && p.bounds.width == LIT_RAIL), "the parent's rail is on the path");
    let arm = all.iter().find(|p| p.bounds.width > p.bounds.height).expect("an arm");
    assert_eq!(arm.color, RAILS, "this row's own branch is not");
}

#[test]
fn everything_stays_in_the_cell_and_its_clip() {
    let mut deep = tree(9, Some(8));
    (deep.rails, deep.child, deep.node) = (0b1011_0101, true, TreeNodeKind::Match);
    let cell = Rect::new(5.0, 5.0, 64.0, 16.0);
    let clip = Rect::new(0.0, 8.0, 50.0, 100.0);
    let all = pieces(&deep, cell, Some(clip), 1.0);
    assert!(!all.is_empty());
    assert!(all.iter().all(|p| inside(p, Rect::new(5.0, 8.0, 45.0, 13.0))), "{all:?}");
    assert!(pieces(&deep, cell, Some(Rect::new(200.0, 0.0, 5.0, 5.0)), 1.0).is_empty());
}

#[test]
fn lane_zero_and_deep_match_halos_fit_inside_narrow_cell_without_clipping() {
    for (step, lane) in [(4u16, 0u16), (3, 0), (4, 6), (3, 10), (12, 0)] {
        let mut row = tree(lane, None);
        (row.step_px, row.node) = (step, TreeNodeKind::Match);
        let width = 6.0 + f32::from(lane + 1) * f32::from(step);
        let cell = Rect::new(0.0, 0.0, width, 20.0);
        let all = pieces(&row, cell, None, 1.0);
        assert_eq!(all.len(), 2, "halo + filled dot for step={step} lane={lane}");
        for piece in &all {
            assert!(piece.bounds.x >= cell.x && piece.bounds.right() <= cell.right(),
                    "match piece {:?} clipped by cell {:?} (step={step}, lane={lane})", piece.bounds, cell);
        }
    }
    // Read rings scale their stroke with radius so the centre stays hollow at narrow steps.
    for step in [3u16, 4, 12] {
        let mut row = tree(0, None);
        (row.step_px, row.node) = (step, TreeNodeKind::Ring);
        let cell = Rect::new(0.0, 0.0, 6.0 + f32::from(step), 20.0);
        let ring = pieces(&row, cell, None, 1.0).into_iter().find(|p| p.ring.is_some()).expect("ring");
        let stroke = ring.ring.unwrap();
        assert!(stroke < ring.radius * 0.6, "ring filled in at step={step}: stroke={stroke} radius={}", ring.radius);
    }
}
