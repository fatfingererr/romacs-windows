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
