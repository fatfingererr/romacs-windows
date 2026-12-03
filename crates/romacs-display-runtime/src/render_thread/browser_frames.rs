//! The render thread's side of the browser's frames
//! (`crate::browser_frames`): it starts the import thread on the frame
//! socket the session attaches, keeps the page→surface bindings, hands the
//! thread each new device, and installs the textures it leaves.

use std::os::unix::net::UnixStream;
use std::sync::Arc;

use crate::browser_frames::{Gpu, Shared};

use super::RenderApp;

/// The frame socket and its import thread, as the render thread holds them.
#[derive(Default)]
pub(crate) struct BrowserFrames {
    shared: Arc<Shared>,
    /// A socket attached and not yet read by a thread.
    pending: Option<UnixStream>,
    /// The socket the running thread reads, to end it by.
    reading: Option<UnixStream>,
    /// Which device the renderer has: one more for each it made.
    generation: u64,
}

impl RenderApp {
    /// The helper's frame socket: a new import thread reads it, and the
    /// last one's socket is shut, which ends that thread.
    pub(super) fn handle_browser_frames_attach(&mut self, stream: UnixStream) {
        if let Some(old) = self.browser_frames.reading.take() {
            let _ = old.shutdown(std::net::Shutdown::Both);
        }
        self.browser_frames.pending = Some(stream);
    }

    /// Paints of PAGE show as SURFACE from its next paint on. A surface the
    /// page showed as before is freed.
    pub(super) fn handle_browser_bind(&mut self, page: u64, surface: u32) {
        if let Some(old) = self.browser_frames.shared.bind(page, surface).filter(|old| *old != surface) {
            self.free_browser_surface(old);
        }
    }

    /// PAGE's paints are dropped, and its surface freed.
    pub(super) fn handle_browser_unbind(&mut self, page: u64) {
        if let Some(surface) = self.browser_frames.shared.unbind(page) {
            self.free_browser_surface(surface);
        }
    }

    fn free_browser_surface(&mut self, surface: u32) {
        if let Some(renderer) = self.renderer.as_mut() {
            renderer.free_surface(surface);
        }
        self.redraw_browser_windows();
    }

    /// The renderer has a new device: the import thread copies on it, and
    /// the session learns what it can import.
    pub(super) fn note_browser_device_ready(&mut self) {
        let Some(gpu) = self.gpu.as_ref() else { return };
        let frames = &mut self.browser_frames;
        frames.generation += 1;
        let (device, queue) = ((*gpu.device).clone(), (*gpu.queue).clone());
        let display = romacs_dmabuf::display(&device).map(|display| (display.render_node, display.formats));
        frames.shared.set_gpu(Some(Gpu { device, queue, generation: frames.generation }));
        self.comms.tell(crate::thread_comm::Fact::BrowserDisplay(display));
    }

    /// The device is lost: the import thread drops its textures and acks
    /// paints without copying until a new one is ready.
    pub(super) fn note_browser_device_lost(&mut self) {
        self.browser_frames.shared.set_gpu(None);
        self.comms.tell(crate::thread_comm::Fact::BrowserDisplay(None));
    }

    /// Start the import thread on an attached socket, install the textures
    /// it made and redraw what it painted.
    pub(super) fn service_browser_frames(&mut self, event_loop: &dyn winit::event_loop::ActiveEventLoop) {
        if let Some(stream) = self.browser_frames.pending.take() {
            self.start_browser_frames(stream, event_loop.create_proxy());
        }
        let mail = self.browser_frames.shared.take_mail();
        let generation = self.browser_frames.generation;
        let mut changed = mail.painted;
        for install in mail.installs.into_iter().filter(|install| install.generation == generation) {
            let Some(renderer) = self.renderer.as_mut() else { break };
            match renderer.install_external_surface(install.surface, install.texture) {
                Ok(()) => changed = true,
                Err(error) => tracing::warn!(surface = install.surface, %error, "browser surface not installed"),
            }
        }
        if changed {
            self.redraw_browser_windows();
        }
    }

    /// Redraw every top-level window, past its retained cursorless scene:
    /// a page's texture changed under it, and no scene change says so.
    fn redraw_browser_windows(&mut self) {
        self.frame_windows.for_each_top_level_window_mut(|window_state| window_state.render.compositor.retained_static = None);
        self.request_documents_redraw();
    }

    fn start_browser_frames(&mut self, stream: UnixStream, proxy: winit::event_loop::EventLoopProxy) {
        let reading = match stream.try_clone() {
            Ok(reading) => reading,
            Err(error) => return tracing::warn!(%error, "browser frame socket not read"),
        };
        let shared = Arc::clone(&self.browser_frames.shared);
        let started = std::thread::Builder::new()
            .name("romacs-browser-frames".to_owned())
            .spawn(move || crate::browser_frames::run(&stream, shared, move || proxy.wake_up()));
        match started {
            Ok(_) => self.browser_frames.reading = Some(reading),
            Err(error) => tracing::warn!(%error, "browser frame thread not started"),
        }
    }
}
