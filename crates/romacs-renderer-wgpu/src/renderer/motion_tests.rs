use super::*;
use romacs_display_protocol::text_animation::{MarkStyle, SWEEP};

fn overlay(kind: TextAnimationKind, moved: f64, still: bool) -> MotionOverlay {
    MotionOverlay { kind, rect: Rect::new(10.0, 20.0, 40.0, 16.0), clip: None, row_height: 16.0, moved, still }
}

const C: [u8; 3] = [200, 100, 50];
const A: [u8; 3] = [50, 100, 200];

#[test]
fn a_fitted_mark_keeps_its_aspect_centred_on_whole_pixels() {
    let block = Rect::new(10.0, 20.0, 80.0, 30.0);
    let mark = fit_mark(block, 1.5).unwrap();
    assert_eq!(mark, Rect::new(28.0, 20.0, 45.0, 30.0), "centred: (80 - 45) / 2 past 10, rounded");
    let narrow = fit_mark(Rect::new(0.0, 0.0, 15.0, 30.0), 1.5).unwrap();
    assert_eq!(narrow, Rect::new(0.0, 10.0, 15.0, 10.0));
    let edge = f32::from(MAX_TEXTURE_EDGE);
    assert!(fit_mark(Rect::new(0.0, 0.0, 1000.0, 1000.0), 1.0).unwrap().height <= edge);
    let wide = fit_mark(Rect::new(0.0, 0.0, 2000.0, 1000.0), 3.0).unwrap();
    assert!(wide.width <= edge && wide.height <= edge, "a wide mark fits a mask too: {wide:?}");
    assert!(fit_mark(Rect::new(0.0, 0.0, 0.0, 30.0), 1.0).is_none());
}

#[test]
fn device_rects_land_on_whole_pixels_at_any_scale() {
    let r = device_rect(Rect::new(10.3, 20.6, 40.0, 16.0), (1.0, 2.0), 1.5);
    for v in [r.x, r.y, r.width, r.height] {
        assert!((v - v.round()).abs() < 1e-6, "{v}");
    }
}

#[test]
fn a_spinning_mark_narrows_but_never_vanishes() {
    let kind = |style| TextAnimationKind::Mark { style, epoch: 1, colour: C, accent: A };
    let edge_on = romacs_display_protocol::text_animation::MARK_PERIOD / 4.0;
    let width = |paint: &OverlayPaint| {
        let xs: Vec<f32> = paint.mark.iter().map(|v| v.position[0]).collect();
        xs.iter().copied().fold(f32::MIN, f32::max) - xs.iter().copied().fold(f32::MAX, f32::min)
    };
    let face = overlay_paint(&overlay(kind(MarkStyle::Spin), 0.0, false), (0.0, 0.0), 1.0);
    let turned = overlay_paint(&overlay(kind(MarkStyle::Spin), edge_on, false), (0.0, 0.0), 1.0);
    if face.mask.is_none() {
        return; // no compiled-in outline
    }
    let floor = romacs_display_protocol::text_animation::SPIN_FLOOR;
    assert!(width(&turned) < width(&face) / 2.0, "edge on, it narrows");
    assert!(width(&turned) >= (width(&face) * floor).floor(), "never below its floor: a letter, not a sliver");
    assert_eq!(face.mask, turned.mask, "the same mask, foreshortened");
    let still = overlay_paint(&overlay(kind(MarkStyle::Glitch), 3.0, true), (0.0, 0.0), 1.0);
    assert_eq!(still.mark.len(), 6, "a still mark is one plain tile");
}

#[test]
fn a_sweep_lights_its_rule_then_settles_to_the_rule_alone() {
    let kind = TextAnimationKind::RuleSweep { epoch: 1, colour: C, accent: A, looping: false };
    let moving = overlay_paint(&overlay(kind.clone(), SWEEP / 2.0, false), (0.0, 0.0), 1.0);
    let settled = overlay_paint(&overlay(kind.clone(), SWEEP + 0.1, false), (0.0, 0.0), 1.0);
    let still = overlay_paint(&overlay(kind, SWEEP / 2.0, true), (0.0, 0.0), 1.0);
    assert!(moving.rects.len() > 1);
    assert_eq!(settled.rects.len(), 1);
    assert_eq!(settled.rects, still.rects);
    let (rule, _) = settled.rects[0];
    assert_eq!(rule, Rect::new(10.0, 28.0, 40.0, 1.0), "a hairline on the first row's middle");
    assert!(moving.rects.iter().all(|(r, _)| r.x >= 10.0 && r.right() <= 50.0));
}

/// A looping sweep (`Loading`) is a comet always on its track: lit at every
/// moment of its cycle, its brightest light ahead of its middle, a tail
/// fading behind it.
#[test]
fn a_looping_sweep_is_a_comet_that_never_rests() {
    use romacs_display_protocol::text_animation::LOOP_CYCLE;
    let kind = TextAnimationKind::RuleSweep { epoch: 1, colour: C, accent: A, looping: true };
    let wide = |moved| MotionOverlay { rect: Rect::new(0.0, 0.0, 400.0, 16.0), ..overlay(kind.clone(), moved, false) };
    for k in 1..13 {
        let paint = overlay_paint(&wide(f64::from(k) * LOOP_CYCLE / 13.0), (0.0, 0.0), 1.0);
        assert!(paint.rects.len() > 1, "lit at step {k}");
    }
    let mid = overlay_paint(&wide(LOOP_CYCLE / 2.0), (0.0, 0.0), 1.0);
    let light = &mid.rects[1..];
    let (brightest, _) = light.iter().max_by(|a, b| a.1.a.total_cmp(&b.1.a)).unwrap();
    let centre = f32::midpoint(light[0].0.x, light[light.len() - 1].0.right());
    assert!(brightest.x > centre, "a head ahead of its middle: {brightest:?} past {centre}");
    let behind: f32 = light.iter().filter(|(r, _)| r.x < brightest.x).map(|(_, c)| c.a).sum();
    let ahead: f32 = light.iter().filter(|(r, _)| r.x > brightest.x).map(|(_, c)| c.a).sum();
    assert!(behind > 2.0 * ahead, "a long tail behind it, a crisp front: {behind} / {ahead}");
}

#[test]
fn a_flash_fades_to_nothing_and_a_still_beacon_is_one_dot() {
    let flash = TextAnimationKind::Flash { epoch: 1, colour: C, duration_ms: 240 };
    let start = overlay_paint(&overlay(flash.clone(), 0.0, false), (0.0, 0.0), 1.0);
    assert!((start.boxes[0].2.a - 0.30).abs() < 1e-6);
    assert!(overlay_paint(&overlay(flash, 0.3, false), (0.0, 0.0), 1.0).is_empty());
    let beacon = TextAnimationKind::Beacon { epoch: 1, colour: C };
    let still = overlay_paint(&overlay(beacon.clone(), 1.1, true), (0.0, 0.0), 1.0);
    let breathing = overlay_paint(&overlay(beacon, 1.1, false), (0.0, 0.0), 1.0);
    assert_eq!(still.boxes.len(), 1);
    assert_eq!(breathing.boxes.len(), 2);
    assert!(breathing.boxes[0].0.width > breathing.boxes[1].0.width, "the halo is past the dot");
}

#[test]
fn overlay_scissors_cut_to_both_clips_or_drop_an_empty_one() {
    assert_eq!(overlay_cut(None, None, 1.0, (100, 100)), Cut::Whole);
    let a = Rect::new(0.0, 0.0, 50.0, 50.0);
    assert!(matches!(overlay_cut(Some(a), Some(Rect::new(10.0, 10.0, 100.0, 10.0)), 2.0, (200, 200)), Cut::To(_)));
    assert_eq!(overlay_cut(Some(a), Some(Rect::new(60.0, 0.0, 10.0, 10.0)), 1.0, (100, 100)), Cut::Away);
}

/// A beacon's dot is a legible ~7 px core at any cell, its halo twice as
/// wide at the top of a breath.
#[test]
fn a_beacon_has_a_legible_core_and_a_halo_twice_its_width() {
    let beacon = TextAnimationKind::Beacon { epoch: 1, colour: C };
    let peak = romacs_display_protocol::text_animation::BEACON_PERIOD / 2.0;
    let paint = overlay_paint(&overlay(beacon.clone(), peak, false), (0.0, 0.0), 1.0);
    let (halo, dot) = (paint.boxes[0].0, paint.boxes[1].0);
    assert!((6.5..=7.5).contains(&dot.width), "{dot:?}");
    assert!((halo.width - 2.0 * dot.width).abs() <= 1.0, "{halo:?}");
    let hidpi = overlay_paint(&overlay(beacon, peak, true), (0.0, 0.0), 2.0);
    assert!((13.0..=15.0).contains(&hidpi.boxes[0].0.width), "scaled with the display");
}

#[cfg(test)]
#[path = "motion_blend_test.rs"]
mod blend;
