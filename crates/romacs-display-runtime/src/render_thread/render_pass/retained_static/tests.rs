use romacs_display_protocol::frame_glyphs::{
    CursorStyle, FrameGlyphBuffer, WindowCursor,
};
use romacs_display_protocol::{Color, DisplayWindowId};

fn cursor_frame() -> FrameGlyphBuffer {
    let window_id = DisplayWindowId::new(1);
    let mut frame = FrameGlyphBuffer::with_size(20.0, 20.0);
    frame.window_cursors.push(WindowCursor {
        window_id,
        x: 1.0,
        y: 2.0,
        width: 3.0,
        height: 4.0,
        style: CursorStyle::FilledBox,
        color: Color::WHITE,
        cursor_fg: Color::BLACK,
        active: true,
        char_cell: None,
    });
    frame
}

#[test]
fn the_retained_front_layer_excludes_filled_boxes() {
    let mut render = super::GuiFrameRenderState::new_without_device(
        42,
        false,
    );
    let mut frame = cursor_frame();
    render.set_current_frame(Some(frame.clone()));
    assert!(!super::is_eligible(true, &render));

    frame.window_cursors[0].style = CursorStyle::Bar(2.0);
    render.set_current_frame(Some(frame));
    assert!(super::is_eligible(true, &render));
    assert!(!super::is_eligible(false, &render));
}

#[test]
fn a_visible_busy_logo_can_use_the_retained_scene() {
    let mut render = super::GuiFrameRenderState::new_without_device(42, false);
    render.set_current_frame(Some(FrameGlyphBuffer::with_size(96.0, 64.0)));
    assert!(super::is_eligible(true, &render));
    render.overlays.busy_since = Some(romacs_display_protocol::frame_time::observe_platform_now());
    assert!(super::is_eligible(true, &render));
    render.overlays.busy_since = None;
    assert!(super::is_eligible(true, &render));
}

fn snapshot(rev: u64, yaw: f64) -> romacs_renderer_wgpu::model::store::Snapshot {
    romacs_renderer_wgpu::model::store::Snapshot {
        rev,
        req: 0,
        view: romacs_display_protocol::model::ModelView {
            yaw,
            pitch: 0.0,
            zoom: 1.0,
            target: [0.0; 3],
        },
        logical: (64, 32),
        size_px: (64, 32),
    }
}

fn record(
    drawn: &[u32],
    referenced: &[u32],
    current: &crate::render_thread::models::ModelPicture,
) -> super::RetainedModels {
    super::RetainedModels::record(
        Some(drawn.iter().copied().collect()),
        referenced.iter().copied().collect(),
        current,
    )
}

// Review MUST 5: a retained scene pictures each model it composited at the
// snapshot its texture showed then. Once any of them is redrawn (an orbit,
// a zoom, a Lisp request), blitting the retained raster would put the old
// camera back on screen with no editor scene change, so it must rebuild.
#[test]
fn a_retained_scene_is_stale_once_a_model_it_pictures_is_redrawn() {
    use crate::render_thread::models::ModelPicture;
    let size = romacs_renderer_wgpu::SnapshotSize::new(800, 600).unwrap();
    let current = ModelPicture::from([(5, snapshot(1, 0.0)), (7, snapshot(4, 10.0))]);
    let built = record(&[5, 7], &[5, 7], &current);
    assert_eq!(built.picture, current);
    assert!(super::retained_scene_is_current(
        (3, size, &built),
        (3, size, &current)
    ));
    // Model 7 orbited and redrew: same scene generation, same size.
    let now = ModelPicture::from([(5, snapshot(1, 0.0)), (7, snapshot(5, 30.0))]);
    assert!(
        !super::retained_scene_is_current((3, size, &built), (3, size, &now)),
        "the retained raster still shows model 7's old camera"
    );
    // Model 7 was freed: its pixels are still in the raster.
    let freed = ModelPicture::from([(5, snapshot(1, 0.0))]);
    assert!(!super::retained_scene_is_current(
        (3, size, &built),
        (3, size, &freed)
    ));
}

// SOL-REVIEW-2 MUST 3 / OPUS-REVIEW MUST 1: a raster whose glyphs reference
// a model that was not drawable at the build (still loading, or absent)
// composited nothing for it. When that model becomes drawable the raster
// is missing its pixels, so it must rebuild; a model the raster's glyphs do
// not reference stays irrelevant to it, loading or not.
#[test]
fn a_retained_scene_is_stale_once_a_model_it_references_becomes_drawable() {
    use crate::render_thread::models::ModelPicture;
    let size = romacs_renderer_wgpu::SnapshotSize::new(800, 600).unwrap();
    // Model 7 is referenced but loading: only 5 is drawn.
    let loading = ModelPicture::from([(5, snapshot(1, 0.0))]);
    let built = record(&[5], &[5, 7], &loading);
    assert_eq!(built.picture, loading, "the raster pictures only model 5");
    assert!(super::retained_scene_is_current(
        (3, size, &built),
        (3, size, &loading)
    ));
    // Model 7 uploaded: same scene generation, same size.
    let uploaded = ModelPicture::from([(5, snapshot(1, 0.0)), (7, snapshot(1, 0.0))]);
    assert!(
        !super::retained_scene_is_current((3, size, &built), (3, size, &uploaded)),
        "the retained raster lacks model 7's pixels"
    );
    // Model 9, which the raster does not reference, uploads or redraws:
    // the raster still pictures its scene.
    let unrelated = ModelPicture::from([(5, snapshot(1, 0.0)), (9, snapshot(2, 0.0))]);
    assert!(super::retained_scene_is_current(
        (3, size, &built),
        (3, size, &unrelated)
    ));
    // A referenced surface that is no model (a shader surface) never
    // appears among the models' snapshots and changes nothing.
    let built = record(&[5], &[5, 11], &loading);
    assert!(super::retained_scene_is_current(
        (3, size, &built),
        (3, size, &loading)
    ));
}

/// A page painting into surface 40 on frame A, while frame B shows surface
/// 41: A is marked dirty and redrawn, and its raster, which composited 40,
/// is stale, so a cursor blink there rebuilds it with the new page. B is
/// neither dirtied nor redrawn, and its raster stays current for its blinks.
#[test]
fn a_surface_written_on_one_frame_leaves_the_other_frames_raster_and_blink_alone() {
    use crate::render_thread::frame_windows::{FrameKey, GuiFrameWindowManager};
    use crate::render_thread::models::ModelPicture;
    use std::collections::HashSet;
    const A: u64 = 1;
    const B: u64 = 2;
    const PAGE: u32 = 40;
    const OTHER: u32 = 41;
    let revision = |page: u64| move |id: u32| match id {
        PAGE => Some(page),
        OTHER => Some(1),
        _ => None,
    };
    let size = romacs_renderer_wgpu::SnapshotSize::new(800, 600).unwrap();
    let none = ModelPicture::new();
    let raster_a = record(&[PAGE], &[PAGE], &none).with_revisions(revision(1));
    let raster_b = record(&[OTHER], &[OTHER], &none).with_revisions(revision(1));

    let mut windows = GuiFrameWindowManager::new();
    windows.prepare_primary(A, 800, 600, "a".into(), None);
    let a = windows.windows.remove(&FrameKey::Adopted(A)).unwrap();
    windows.prepare_primary(B, 800, 600, "b".into(), None);
    let b = windows.windows.remove(&FrameKey::Pending).or_else(|| windows.windows.remove(&FrameKey::Adopted(B))).unwrap();
    windows.windows.insert(FrameKey::Adopted(A), a);
    windows.windows.insert(FrameKey::Adopted(B), b);
    assert_eq!(windows.windows.len(), 2, "two top-level windows");
    for (key, shown) in [(A, PAGE), (B, OTHER)] {
        let compositor = &mut windows.windows.get_mut(&FrameKey::Adopted(key)).unwrap().render.compositor;
        compositor.dirty = false;
        compositor.note_shown_surfaces(HashSet::from([shown]));
    }

    windows.redraw_windows_showing(&HashSet::from([PAGE]));
    let dirty = |key| windows.windows[&FrameKey::Adopted(key)].render.compositor.dirty;
    assert!(dirty(A), "the frame showing the page draws again");
    assert!(!dirty(B), "the frame not showing it is left alone");

    // The blink after the paint (revision 2): A rebuilds, B blits.
    assert!(raster_a.surfaces_unwritten(revision(1)));
    assert!(!raster_a.surfaces_unwritten(revision(2)), "A's raster holds the old page");
    assert!(raster_b.surfaces_unwritten(revision(2)), "B's raster never showed the page");
    assert!(super::retained_scene_is_current((3, size, &raster_b), (3, size, &none)));
}

/// A raster that referenced a surface before its first install depends on
/// its having none: the first paint makes it stale.
#[test]
fn a_raster_built_before_a_surfaces_first_paint_is_stale_after_it() {
    let none = crate::render_thread::models::ModelPicture::new();
    let raster = record(&[], &[40], &none).with_revisions(|_| None);
    assert!(raster.surfaces_unwritten(|_| None));
    assert!(!raster.surfaces_unwritten(|id| (id == 40).then_some(1)));
}

#[test]
fn a_fading_ghost_keeps_the_frame_off_the_retained_scene_until_it_ends() {
    use romacs_display_protocol::DisplayFrameId;
    use romacs_display_protocol::frame_time::observe_platform_now;
    use std::time::Duration;
    let placed = |id, parent| {
        let mut frame = FrameGlyphBuffer::with_size(20.0, 20.0);
        frame.set_frame_identity(DisplayFrameId::new(id), DisplayFrameId::new(parent), 0.0, 0.0, 1, false, 0.0, Color::BLACK, false, 1.0);
        frame
    };
    let mut render = super::GuiFrameRenderState::new_without_device(42, false);
    render.set_current_frame(Some(placed(42, 0)));
    render.compositor.child_frames.set_motion(true);
    assert!(render.update_child_frame(placed(43, 42)));
    let start = observe_platform_now();
    render.compositor.child_frames.advance_reveals(start);
    let shown = start.plus(Duration::from_millis(200));
    render.compositor.child_frames.advance_reveals(shown);
    let drawn = romacs_display_protocol::frame_time::FrameSample::new(shown, Duration::ZERO);
    render.compositor.child_frames.note_drawn(crate::render_thread::child_frames::ChildDraw::Live(43), drawn, None);
    assert!(super::is_eligible(true, &render));
    let generation = render.compositor.current_scene_generation;
    assert!(render.remove_child_frame(43));
    assert_ne!(render.compositor.current_scene_generation, generation, "the retained scene holds it");
    assert!(!super::is_eligible(true, &render), "a ghost fades with no new scene");
    render.compositor.child_frames.advance_reveals(shown);
    assert!(!super::is_eligible(true, &render));
    assert!(!render.compositor.child_frames.advance_reveals(shown.plus(Duration::from_millis(100))));
    assert!(super::is_eligible(true, &render));
}
