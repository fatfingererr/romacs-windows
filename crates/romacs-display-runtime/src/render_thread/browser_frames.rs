//! The render thread's side of the browser's frames
//! (`crate::browser_frames`): it starts the import thread on the frame
//! socket the session attaches, as the attach arrives, keeps the
//! page→surface bindings, hands the thread each new device, and installs
//! the textures it leaves.

use std::os::unix::net::UnixStream;
use std::sync::Arc;

use crate::browser_frames::{Binding, Gpu, Install, Shared};

use super::RenderApp;

/// The frame socket and its import thread, as the render thread holds them.
#[derive(Default)]
pub(crate) struct BrowserFrames {
    shared: Arc<Shared>,
    /// A socket attached before the event loop's waker was known, for the
    /// first command drain that knows it to start.
    pending: Option<UnixStream>,
    /// The event loop's waker, which the import thread calls after each
    /// copy; known from the first command drain of the running loop.
    waker: Option<winit::event_loop::EventLoopProxy>,
    /// The socket the running thread reads, to end it by.
    reading: Option<UnixStream>,
    /// Which device the renderer has: one more for each it made.
    generation: u64,
}

impl RenderApp {
    /// The helper's frame socket: a new import thread reads it from now on
    /// (from the loop's first command drain, before the loop runs), and
    /// the last one's socket is shut, which ends that thread.
    pub(super) fn handle_browser_frames_attach(&mut self, stream: UnixStream) {
        if let Some(old) = self.browser_frames.reading.take() {
            let _ = old.shutdown(std::net::Shutdown::Both);
        }
        // Nothing the last helper's thread still copies is installed.
        self.browser_frames.shared.renew();
        match self.browser_frames.waker.clone() {
            Some(waker) => self.start_browser_frames(stream, waker),
            None => self.browser_frames.pending = Some(stream),
        }
    }

    /// The running event loop's WAKER, as a command drain begins: a socket
    /// attached before it was known is read from now on.
    pub(super) fn note_browser_waker(&mut self, waker: &winit::event_loop::EventLoopProxy) {
        if self.browser_frames.waker.is_none() {
            self.browser_frames.waker = Some(waker.clone());
        }
        if let Some(stream) = self.browser_frames.pending.take() {
            self.start_browser_frames(stream, waker.clone());
        }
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

    /// Install the textures the import thread made and redraw what it
    /// painted.
    pub(super) fn service_browser_frames(&mut self) {
        let mail = self.browser_frames.shared.take_mail();
        let mut changed = mail.painted;
        for install in self.current_installs(mail.installs) {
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

    /// Of INSTALLS, those made on the renderer's device for a binding that
    /// is still current: one for a page unbound, rebound or of a helper
    /// replaced since its copy began is dropped, its texture with it.
    fn current_installs(&self, installs: Vec<Install>) -> Vec<Install> {
        let (shared, generation) = (&self.browser_frames.shared, self.browser_frames.generation);
        installs
            .into_iter()
            .filter(|install| install.generation == generation && shared.is_current(install.page, Binding { surface: install.surface, epoch: install.epoch }))
            .collect()
    }

    /// The render thread is exiting: the import thread's socket is shut,
    /// which ends it, and the textures it kept go before the device does.
    pub(super) fn shutdown_browser_frames(&mut self) {
        if let Some(reading) = self.browser_frames.reading.take() {
            let _ = reading.shutdown(std::net::Shutdown::Both);
        }
        self.browser_frames.pending = None;
        self.browser_frames.shared.set_gpu(None);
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

#[cfg(test)]
mod tests;
