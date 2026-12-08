use super::{ChildDraw, EXIT, Exit};
use crate::render_thread::child_frames::ChildFrameManager;
use crate::render_thread::child_frames::reveal::{REVEAL, Reveal, ease_out_cubic};
use romacs_display_protocol::PresentedClip;
use romacs_display_protocol::frame_glyphs::FrameGlyphBuffer;
use romacs_display_protocol::frame_time::{EventTime, FrameSample, observe_platform_now};
use std::time::Duration;

fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

/// A frame drawn at AT, presented at once.
fn sample(at: EventTime) -> FrameSample {
    FrameSample::new(at, Duration::ZERO)
}

const ROOT: u64 = u64::MAX;

fn placed(frame: &mut FrameGlyphBuffer, id: u64, parent: u64, (x, y, z): (f32, f32, i32)) {
    use romacs_display_protocol::{Color, DisplayFrameId};
    frame.set_frame_identity(DisplayFrameId::new(id), DisplayFrameId::new(parent), x, y, z, false, 0.0, Color::BLACK, false, 1.0);
}

fn child_at(id: u64, parent: u64, (x, y, z): (f32, f32, i32)) -> FrameGlyphBuffer {
    let mut frame = FrameGlyphBuffer::with_size(100.0, 40.0);
    placed(&mut frame, id, parent, (x, y, z));
    frame
}

fn child(id: u64) -> FrameGlyphBuffer {
    child_at(id, ROOT, (10.0, 20.0, 0))
}

fn manager() -> ChildFrameManager {
    let mut frames = ChildFrameManager::new();
    let mut root = FrameGlyphBuffer::with_size(1000.0, 1000.0);
    placed(&mut root, ROOT, 0, (0.0, 0.0, i32::MIN));
    frames.set_root_frame(Some(&root));
    frames.set_motion(true);
    frames
}

/// A manager showing frame ID settled, the loop last passing at the
/// returned moment.
fn settled(id: u64) -> (ChildFrameManager, EventTime) {
    let mut frames = manager();
    frames.update_frame(child(id));
    let start = observe_platform_now();
    frames.advance_reveals(start);
    let now = start.plus(REVEAL);
    assert!(!frames.advance_reveals(now));
    (frames, now)
}

fn ghost_look(frames: &ChildFrameManager, id: u64, at: EventTime) -> (f32, f32) {
    frames.drawn(ChildDraw::Exiting(id), sample(at)).expect("a ghost").1
}

#[test]
fn a_dismissed_frame_is_gone_for_input_at_once_and_its_ghost_fades_down_then_drops() {
    let (mut frames, now) = settled(7);
    assert_eq!(frames.hit_test(20.0, 30.0).map(|hit| hit.0), Some(7));
    assert!(frames.remove_frame(7));
    // Gone for hit testing, the scene and presentations at once.
    assert_eq!(frames.hit_test(20.0, 30.0), None);
    assert!(!frames.frames.contains_key(&7) && frames.sorted_for_rendering().is_empty());
    // Drawn as it was until the loop starts its fade.
    assert_eq!(frames.drawing_order(), vec![ChildDraw::Exiting(7)]);
    assert_eq!(frames.exiting[&7].exit, Exit::Pending);
    assert_eq!(ghost_look(&frames, 7, now), (1.0, 0.0));
    assert!(frames.animating());
    let start = now.plus(ms(5));
    assert!(frames.advance_reveals(start));
    assert_eq!(frames.exiting[&7].exit, Exit::Since { start, from: (1.0, 0.0) });
    let (mut last_alpha, mut last_dy) = ghost_look(&frames, 7, start);
    assert_eq!((last_alpha, last_dy), (1.0, 0.0));
    for step in 1..=9 {
        let (alpha, dy) = ghost_look(&frames, 7, start.plus(ms(step * 10)));
        assert!(alpha < last_alpha && dy > last_dy, "fades and sinks at {step}");
        (last_alpha, last_dy) = (alpha, dy);
    }
    let (mid_alpha, mid_dy) = ghost_look(&frames, 7, start.plus(ms(45)));
    assert!((mid_alpha - (1.0 - ease_out_cubic(0.5))).abs() < 1e-4 && mid_alpha < 0.15, "snappy: {mid_alpha}");
    assert!((mid_dy - 3.0 * ease_out_cubic(0.5)).abs() < 1e-4);
    assert_eq!(ghost_look(&frames, 7, start.plus(EXIT)), (0.0, 3.0));
    assert!(frames.advance_reveals(start.plus(ms(89))), "still fading before its end");
    assert!(!frames.advance_reveals(start.plus(EXIT)), "no frames asked for once it ends");
    assert!(!frames.animating() && !frames.fading());
    assert!(frames.drawing_order().is_empty());
}

#[test]
fn a_frame_dismissed_mid_reveal_fades_from_where_it_was() {
    let mut frames = manager();
    frames.update_frame(child(3));
    let start = observe_platform_now();
    frames.advance_reveals(start);
    let at = start.plus(ms(30));
    frames.remove_frame(3);
    // Until its fade starts it shows as its reveal left it, never whole.
    let shown = ghost_look(&frames, 3, at);
    assert!((shown.0 - ease_out_cubic(0.25)).abs() < 1e-4 && shown.0 < 1.0);
    assert!(frames.advance_reveals(at));
    let Exit::Since { from, .. } = frames.exiting[&3].exit else { panic!("its fade started") };
    assert_eq!(from, shown);
    let mut last = from.0;
    for step in 0..=9 {
        let (alpha, dy) = ghost_look(&frames, 3, at.plus(ms(step * 10)));
        assert!(alpha <= last && alpha <= from.0, "never brighter than it was at {step}");
        assert!(dy >= from.1);
        last = alpha;
    }
}

#[test]
fn a_frame_never_seen_leaves_no_ghost() {
    // Its reveal never started: nothing was drawn.
    let mut frames = manager();
    frames.update_frame(child(4));
    assert_eq!(frames.frames[&4].reveal, Reveal::Pending);
    frames.remove_frame(4);
    assert!(!frames.fading() && !frames.animating());
    // Clipped wholly outside the root.
    let (mut frames, now) = settled(5);
    frames.update_frame(child_at(5, ROOT, (5000.0, 5000.0, 0)));
    assert_eq!(frames.frames[&5].clip_in_root, PresentedClip::Empty);
    frames.remove_frame(5);
    assert!(!frames.fading());
    // Transparent.
    let (mut frames, _) = settled(6);
    frames.frames.get_mut(&6).unwrap().applied_frame_alpha = 0.0;
    frames.remove_frame(6);
    assert!(!frames.fading());
    assert!(!frames.advance_reveals(now));
}

#[test]
fn a_frame_shown_again_takes_its_ghosts_place_without_a_flash() {
    // Shown again before its fade started: it stays as it was.
    let (mut frames, now) = settled(8);
    frames.remove_frame(8);
    assert!(frames.update_frame(child(8)));
    assert!(!frames.fading());
    assert_eq!(frames.frames[&8].reveal, Reveal::Settled);
    assert_eq!(frames.drawing_order(), vec![ChildDraw::Live(8)]);
    // Shown again mid-fade: its reveal resumes from the ghost's opacity.
    frames.remove_frame(8);
    frames.advance_reveals(now);
    let at = now.plus(ms(20));
    assert!(frames.advance_reveals(at));
    let faded = ghost_look(&frames, 8, at).0;
    assert!(faded > 0.0 && faded < 1.0);
    frames.update_frame(child(8));
    assert!(!frames.fading(), "never drawn twice");
    assert_eq!(frames.drawing_order(), vec![ChildDraw::Live(8)]);
    let resumed = frames.frames[&8].drawn(sample(at)).0;
    assert!((resumed - faded).abs() < 1e-3, "resumed {resumed}, ghost {faded}");
    assert!(frames.frames[&8].drawn(sample(at.plus(ms(10)))).0 > resumed, "and rises from there");
}

#[test]
fn reduced_motion_drops_every_ghost_and_leaves_none() {
    let (mut frames, now) = settled(9);
    frames.remove_frame(9);
    frames.advance_reveals(now);
    assert!(frames.fading());
    frames.set_motion(false);
    assert!(!frames.fading() && !frames.animating());
    assert!(frames.drawing_order().is_empty());
    frames.update_frame(child(9));
    frames.remove_frame(9);
    assert!(!frames.fading(), "without motion a frame vanishes at once");
}

#[test]
fn ghosts_draw_at_their_depth_below_a_live_frame_at_theirs() {
    let mut frames = manager();
    frames.update_frame(child_at(1, ROOT, (0.0, 0.0, 0)));
    frames.update_frame(child_at(2, ROOT, (0.0, 0.0, 1)));
    frames.update_frame(child_at(3, 2, (5.0, 5.0, 0)));
    frames.advance_reveals(observe_platform_now());
    // Its subtree leaves ghosts, in order, above the frame below them.
    frames.remove_frame(2);
    assert_eq!(frames.drawing_order(), vec![ChildDraw::Live(1), ChildDraw::Exiting(2), ChildDraw::Exiting(3)]);
    // A frame newly at a ghost's depth draws over it.
    frames.update_frame(child_at(4, ROOT, (0.0, 0.0, 1)));
    let order = frames.drawing_order();
    let at = |item| order.iter().position(|drawn| *drawn == item);
    assert!(at(ChildDraw::Exiting(2)) < at(ChildDraw::Live(4)));
    assert_eq!(frames.all_drawn(sample(observe_platform_now())).count(), 4);
}
