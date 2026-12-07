use super::rule_rects;
use romacs_display_protocol::frame_glyphs::RuleStyle;
use romacs_display_protocol::types::Rect;

/// Whether V logical pixels sit on a physical pixel edge at SCALE.
fn on_edge(v: f32, scale: f32) -> bool {
    ((v * scale) - (v * scale).round()).abs() < 1e-3
}

fn crisp(rects: &[Rect], scale: f32) -> bool {
    rects.iter().all(|r| [r.x, r.y, r.right(), r.bottom()].into_iter().all(|v| on_edge(v, scale)))
}

#[test]
fn a_hairline_is_one_device_row_on_the_cells_middle_at_any_scale() {
    for scale in [1.0, 1.25, 1.5, 2.0, 3.0] {
        let cell = Rect::new(10.3, 100.4, 57.0, 19.0);
        let rects = rule_rects(RuleStyle::Hairline, cell, None, scale);
        assert_eq!(rects.len(), 1, "scale {scale}");
        let r = rects[0];
        assert!(crisp(&rects, scale), "scale {scale}: {r:?}");
        assert!((r.height * scale - (scale.round().max(1.0))).abs() < 1e-3, "one logical pixel's rows at {scale}");
        let mid = cell.y + cell.height / 2.0;
        assert!(r.y <= mid && mid <= r.bottom() + 1.0 / scale, "centred at {scale}: {r:?}");
        assert!((r.x - cell.x).abs() <= 0.5 / scale && (r.right() - cell.right()).abs() <= 0.5 / scale);
    }
}

#[test]
fn accent_double_and_dashed_have_their_shapes() {
    let cell = Rect::new(0.0, 0.0, 40.0, 20.0);
    let accent = rule_rects(RuleStyle::Accent, cell, None, 1.0);
    assert_eq!(accent, vec![Rect::new(0.0, 9.0, 40.0, 2.0)]);
    let double = rule_rects(RuleStyle::Double, cell, None, 1.0);
    assert_eq!(double.len(), 2);
    assert!((double[1].y - double[0].bottom() - 3.0).abs() < 1e-6, "three pixels between the lines");
    assert!(double[0].y < 10.0 && double[1].bottom() > 10.0, "around the middle");
    let dashed = rule_rects(RuleStyle::Dashed, cell, None, 1.0);
    assert_eq!(dashed.len(), 6);
    let near = |a: f32, b: f32| (a - b).abs() < 1e-6;
    assert!(dashed.iter().all(|d| near(d.height, 1.0) && d.width <= 4.0 && near(d.y, 10.0)));
    assert!(crisp(&rule_rects(RuleStyle::Dashed, cell, None, 1.5), 1.5));
}

#[test]
fn dashes_continue_across_neighbouring_stretches() {
    let whole = rule_rects(RuleStyle::Dashed, Rect::new(0.0, 0.0, 70.0, 20.0), None, 1.0);
    let mut split = rule_rects(RuleStyle::Dashed, Rect::new(0.0, 0.0, 30.0, 20.0), None, 1.0);
    split.extend(rule_rects(RuleStyle::Dashed, Rect::new(30.0, 0.0, 40.0, 20.0), None, 1.0));
    let ink = |rects: &[Rect]| -> Vec<u16> { (0..70).filter(|&x| rects.iter().any(|r| r.x <= f32::from(x) && f32::from(x) < r.right())).collect() };
    assert_eq!(ink(&whole), ink(&split));
}

#[test]
fn rules_stay_inside_their_clip_and_skip_empty_cells() {
    let clip = Rect::new(5.0, 0.0, 10.0, 20.0);
    for style in [RuleStyle::Hairline, RuleStyle::Accent, RuleStyle::Double, RuleStyle::Dashed] {
        let rects = rule_rects(style, Rect::new(0.0, 0.0, 40.0, 20.0), Some(clip), 1.0);
        assert!(!rects.is_empty());
        assert!(rects.iter().all(|r| r.x >= clip.x && r.right() <= clip.right()), "{style:?}");
    }
    assert!(rule_rects(RuleStyle::Hairline, Rect::new(0.0, 0.0, 0.2, 20.0), None, 1.0).is_empty());
    assert!(rule_rects(RuleStyle::Hairline, Rect::new(0.0, 0.0, 40.0, 20.0), Some(Rect::new(0.0, 0.0, 40.0, 5.0)), 1.0).is_empty());
}

/// A rail is a crisp 3px bar down its cell's left edge, the cell's full
/// height: rails in cells one under another meet with no notch between,
/// at any scale, and stay inside their clip.
#[test]
fn rails_fill_their_rows_and_meet_across_lines() {
    for scale in [1.0, 1.25, 1.5, 2.0] {
        let rows: Vec<Rect> = [0.0, 1.0, 2.0].map(|k: f32| Rect::new(10.3, 100.4 + 19.3 * k, 8.0, 19.3)).to_vec();
        let rails: Vec<Rect> = rows.iter().flat_map(|cell| rule_rects(RuleStyle::Rail, *cell, None, scale)).collect();
        assert_eq!(rails.len(), 3, "scale {scale}");
        assert!(crisp(&rails, scale), "scale {scale}: {rails:?}");
        for (rail, cell) in rails.iter().zip(&rows) {
            assert!((rail.width * scale - (3.0 * scale).round()).abs() < 1e-3, "3 logical px wide at {scale}");
            assert!((rail.x - cell.x).abs() <= 0.5 / scale, "on the left edge at {scale}");
        }
        for pair in rails.windows(2) {
            assert!((pair[0].bottom() - pair[1].y).abs() < 1e-3, "no notch at {scale}: {pair:?}");
        }
    }
    let clip = Rect::new(0.0, 5.0, 40.0, 10.0);
    let cut = rule_rects(RuleStyle::Rail, Rect::new(0.0, 0.0, 8.0, 20.0), Some(clip), 1.0);
    assert_eq!(cut, vec![Rect::new(0.0, 5.0, 3.0, 10.0)]);
    assert_eq!(rule_rects(RuleStyle::Rail, Rect::new(0.0, 0.0, 1.0, 20.0), None, 1.0), vec![Rect::new(0.0, 0.0, 1.0, 20.0)], "no wider than its cell");
}
