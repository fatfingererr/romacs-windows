//! The render thread's side of the frame socket, through its command
//! drains, with a stand-in for the helper on a socketpair.

use std::os::unix::net::UnixStream;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use romacs_browser_proto::FRAME_CLASS;
use romacs_browser_proto::frame::{self, Paint, Plane};
use romacs_record::{Decoder, Hello};

use crate::thread_comm::{AssetCommand, EmacsComms, RenderCommand, ThreadComms};
use crate::render_thread::RenderApp;

/// The longest a helper waits for an ack before dropping the paint.
const ACK_BOUND: Duration = Duration::from_millis(50);

/// An event loop's waker that counts its wakes.
#[derive(Debug, Default)]
struct Wakes(AtomicUsize);

impl winit::event_loop::EventLoopProxyProvider for Wakes {
    fn wake_up(&self) { self.0.fetch_add(1, Ordering::Relaxed); }
}

fn app() -> (RenderApp, EmacsComms) {
    let (emacs, render) = ThreadComms::new().split();
    let app = RenderApp::new(
        render,
        800,
        600,
        "test".to_string(),
        Arc::new(crate::render_thread::ImageRenderState::default()),
        Arc::new((std::sync::Mutex::new(Vec::new()), std::sync::Condvar::new())),
        true,
    );
    (app, emacs)
}

fn attach(emacs: &EmacsComms) -> UnixStream {
    let (ours, theirs) = UnixStream::pair().expect("a socketpair");
    emacs.cmd_tx.try_send(RenderCommand::Asset(AssetCommand::BrowserFramesAttach { stream: theirs })).expect("sent");
    ours
}

/// As the helper: read the display's hello, send a paint of page 1 (bound
/// to nothing), and time its ack.
fn paint_and_time_the_ack(helper: &UnixStream) -> Duration {
    helper.set_read_timeout(Some(Duration::from_secs(5))).expect("timeout");
    let mut decoder = Decoder::default();
    let mut buffer = [0u8; 4096];
    let mut next = |decoder: &mut Decoder| loop {
        if let Some(record) = decoder.pop().expect("records") {
            return record;
        }
        let count = romacs_record::channel::receive(helper, &mut buffer, &mut Vec::new()).expect("the display answered");
        assert!(count > 0, "the display hung up");
        decoder.push(&buffer[..count]);
    };
    assert!(Hello::read(&next(&mut decoder)).is_ok(), "the display greets first");
    let file = std::fs::File::open("/dev/null").expect("a descriptor to send");
    let paint = Paint { page: 1, seq: 1, width: 4, height: 4, format: u32::from_le_bytes(*b"AR24"), modifier: 0, planes: vec![Plane { stride: 16, offset: 0, size: 64 }] };
    let mut bytes = Vec::new();
    romacs_record::record::encode(1, FRAME_CLASS, frame::PAINT, &paint.encode(), &mut bytes);
    // CLOCK: a stopwatch around one paint's round trip, in a test.
    let start = Instant::now();
    romacs_record::channel::send_all(helper, &bytes, &[std::os::fd::AsFd::as_fd(&file)]).expect("the paint went");
    let ack = next(&mut decoder);
    let took = start.elapsed();
    assert_eq!((ack.class, ack.kind), (FRAME_CLASS, frame::ACK));
    assert_eq!(frame::read_ack(&ack.payload).expect("an ack"), (1, 1));
    took
}

/// B6: on an idle loop, the attach's own wake is the one drain that runs:
/// it starts the import thread, which acks the first paint within the
/// helper's bound, with no other wake.
#[test]
fn an_attach_on_an_idle_loop_is_read_at_once() {
    let (mut app, emacs) = app();
    let waker = winit::event_loop::EventLoopProxy::new(Arc::new(Wakes::default()));
    assert!(!app.process_commands_with_waker(Some(waker.clone())), "the loop ran once and went idle");
    let helper = attach(&emacs);
    assert!(!app.process_commands_with_waker(Some(waker)));
    let took = paint_and_time_the_ack(&helper);
    println!("attach on an idle loop: first paint acked in {took:?}");
    assert!(took < ACK_BOUND, "acked in {took:?}");
    assert!(app.browser_frames.pending.is_none() && app.browser_frames.reading.is_some());
}

/// A socket attached before the loop runs (no waker yet) is read from the
/// loop's first drain.
#[test]
fn an_attach_before_the_loop_runs_is_read_from_its_first_drain() {
    let (mut app, emacs) = app();
    let helper = attach(&emacs);
    assert!(!app.process_commands());
    assert!(app.browser_frames.pending.is_some(), "no waker yet: parked");
    let waker = winit::event_loop::EventLoopProxy::new(Arc::new(Wakes::default()));
    assert!(!app.process_commands_with_waker(Some(waker)));
    assert!(app.browser_frames.pending.is_none());
    assert!(paint_and_time_the_ack(&helper) < ACK_BOUND);
}

/// A page the session binds (`PaintSender::bind_browser_surface`) is bound
/// for the import thread at once, with no command drained: a paint it
/// makes as soon as it is shown finds its surface.
#[test]
fn a_page_the_session_binds_is_bound_at_once() {
    let (app, _emacs) = app();
    let sessions = Arc::clone(&app.comms.browser_bindings);
    assert_eq!(sessions.bind(1, 40), None);
    assert_eq!(app.browser_frames.shared.binding(1).map(|binding| binding.surface), Some(40));
}

/// B7: an install the import thread left for a page the render thread has
/// since unbound, or for a helper since replaced, is never installed.
#[test]
fn an_install_for_a_binding_since_changed_is_dropped() {
    let Some((device, queue)) = romacs_renderer_wgpu::gpu_policy::test_gpu::renderer_device("Romacs Browser Frames Test") else {
        println!("skipped: no GPU");
        return;
    };
    let (mut app, _emacs) = app();
    app.browser_frames.generation = 1;
    app.browser_frames.shared.set_gpu(Some(crate::browser_frames::Gpu { device: device.clone(), queue, generation: 1 }));
    let texture = || romacs_renderer_wgpu::renderer::external_surfaces::texture(&device, (8, 8), wgpu::TextureFormat::Bgra8UnormSrgb);
    let install = |app: &RenderApp, page: u64| {
        let binding = app.browser_frames.shared.binding(page).expect("bound");
        crate::browser_frames::Install { page, surface: binding.surface, epoch: binding.epoch, texture: texture(), generation: 1 }
    };
    app.browser_frames.shared.bind(1, 40);
    let current = install(&app, 1);
    assert_eq!(app.current_installs(vec![current]).len(), 1, "a current binding's install goes in");
    let stale = install(&app, 1);
    app.handle_browser_unbind(1);
    assert!(app.current_installs(vec![stale]).is_empty(), "unbound since its copy");
    app.browser_frames.shared.bind(1, 40);
    let stale = install(&app, 1);
    let (_helper, theirs) = UnixStream::pair().expect("a socketpair");
    app.handle_browser_frames_attach(theirs);
    assert!(app.current_installs(vec![stale]).is_empty(), "its helper was replaced since");
}

/// B7: as the render thread exits, the import thread's socket is shut,
/// which ends it: the helper's end reads the end of the stream.
#[test]
fn exiting_ends_the_import_thread() {
    let (mut app, emacs) = app();
    let waker = winit::event_loop::EventLoopProxy::new(Arc::new(Wakes::default()));
    let helper = attach(&emacs);
    assert!(!app.process_commands_with_waker(Some(waker)));
    app.shutdown_browser_frames();
    helper.set_read_timeout(Some(Duration::from_secs(5))).expect("timeout");
    // At most the display's hello, sent if the thread ran before the shut,
    // then the end of the stream: a read that timed out would fail here.
    let mut rest = Vec::new();
    std::io::Read::read_to_end(&mut &helper, &mut rest).expect("the display hung up");
    let mut decoder = Decoder::default();
    decoder.push(&rest);
    while let Some(record) = decoder.pop().expect("records") {
        assert!(Hello::read(&record).is_ok(), "only a hello: {record:?}");
    }
    assert!(app.browser_frames.reading.is_none() && app.browser_frames.shared.kept_pages().is_empty());
}

/// Two top-level windows, frames A and B, neither dirty, each last showing
/// the surface paired with it.
fn two_frames(app: &mut RenderApp, (a, shown_a): (u64, u32), (b, shown_b): (u64, u32)) {
    use crate::render_thread::frame_windows::{FrameKey, GuiFrameWindowManager};
    let mut windows = GuiFrameWindowManager::new();
    windows.prepare_primary(a, 800, 600, "a".into(), None);
    let first = windows.windows.remove(&FrameKey::Adopted(a)).expect("frame A");
    windows.prepare_primary(b, 800, 600, "b".into(), None);
    let second = windows.windows.remove(&FrameKey::Pending).or_else(|| windows.windows.remove(&FrameKey::Adopted(b))).expect("frame B");
    for (key, mut window, shown) in [(a, first, shown_a), (b, second, shown_b)] {
        window.render.compositor.dirty = false;
        window.render.compositor.note_shown_surfaces(std::collections::HashSet::from([shown]));
        windows.windows.insert(FrameKey::Adopted(key), window);
    }
    app.frame_windows = windows;
}

/// Whether frame KEY was marked to draw again; the mark is cleared.
fn take_dirty(app: &mut RenderApp, key: u64) -> bool {
    let window = app.frame_windows.windows.get_mut(&crate::render_thread::frame_windows::FrameKey::Adopted(key)).expect("the frame");
    std::mem::take(&mut window.render.compositor.dirty)
}

/// The narrowed redraw, measured: the real helper paints an animated page
/// into surface 40, shown on frame A only; frame B shows surface 41. Each
/// pass of the render thread's surface service is one loop wake. A is asked
/// a frame at the page's rate, B never.
#[test]
fn a_page_painting_asks_frames_only_of_the_window_showing_it() {
    const SPAN: Duration = Duration::from_secs(3);
    let Some((device, queue)) = crate::browser_frames::helper_tests::importing_device() else { return };
    let (mut app, _emacs) = app();
    let renderer = romacs_renderer_wgpu::WgpuRenderer::offscreen(Arc::new(device.clone()), Arc::new(queue.clone()), 800, 600);
    app.renderer = Some(renderer);
    app.browser_frames.generation = 1;
    two_frames(&mut app, (1, 40), (2, 41));
    app.browser_frames.shared.bind(1, 40);
    let shared = Arc::clone(&app.browser_frames.shared);
    let (mut asked_a, mut asked_b) = (0u32, 0u32);
    let gpu = crate::browser_frames::Gpu { device, queue, generation: 1 };
    let watched = crate::browser_frames::helper_tests::watch_an_animated_page(gpu, &shared, SPAN, || {
        app.service_browser_frames();
        app.redraw_written_surfaces();
        asked_a += u32::from(take_dirty(&mut app, 1));
        asked_b += u32::from(take_dirty(&mut app, 2));
        std::thread::sleep(Duration::from_micros(500));
    });
    let Some((sent, acked, dropped)) = watched else { return };
    let rate = |count: u32| f64::from(count) / SPAN.as_secs_f64();
    println!("two frames, page on A: helper sent {sent} acked {acked} dropped {dropped}; frames asked: A {:.1}/s, B {:.1}/s", rate(asked_a), rate(asked_b));
    assert!(asked_a > 0, "the window showing the page draws it");
    assert_eq!(asked_b, 0, "the other window is never asked a frame");
}
