//! Window and chrome render commands.

use super::RenderApp;
use crate::thread_comm::WindowCommand;
use winit::window::UserAttentionType;

impl RenderApp {
    /// Answer the window-readiness requests decided since the last pass.
    pub(super) fn send_answers(&mut self) {
        for (request, made) in self.frame_windows.take_answers() {
            self.comms.tell(crate::thread_comm::Fact::Reply { request, reply: crate::thread_comm::Reply::Done(made) });
        }
    }

    pub(super) fn refresh_frame_opacity(&mut self) {
        for window in self.frame_windows.windows.values_mut() {
            let composites = window.lifecycle.native().is_some_and(|native| native.composites_alpha());
            if window.render.apply_surface_frame_opacity(&self.frame_opacity, composites) {
                window.request_redraw();
            }
        }
    }

    /// Remove child FRAME_ID and its descendants from every top-level
    /// window.
    pub(super) fn remove_child_frame(&mut self, frame_id: u64) {
        self.frame_windows
            .remove_child_frame_from_top_level_windows(frame_id);
    }

    /// FRAME's window, WIDTH by HEIGHT and titled TITLE, becomes the primary
    /// when none shows; made natively when the platform allows, on the GPU
    /// when it is up (`realize_pending_primary`). Only one window shows, so
    /// one asked for beside the primary is refused (`await_ready` answers).
    fn create_primary_window(&mut self, frame: u64, width: u32, height: u32, title: String) {
        tracing::info!("Primary window request: frame_id=0x{frame:x} {width}x{height} \"{title}\"");
        if self.frame_windows.primary_window().is_some() {
            tracing::warn!("Primary window asked for frame 0x{frame:x} while one shows; refused");
            return;
        }
        self.frame_windows.prepare_primary(frame, width, height, title);
        if self.gpu.is_none() {
            self.pending_content_size = super::startup::InitialWindowSize { width, height };
        }
    }

    /// Drop the primary window: its frame shows no model and is charged no
    /// GPU memory any more.
    pub(super) fn retire_primary_window(&mut self) {
        self.release_pointer(romacs_display_protocol::surface_pointer::PointerResetReason::Destroyed);
        let frame = self.frame_windows.primary_event_frame_id();
        if self.frame_windows.take_primary_window().is_some() && frame != 0 {
            self.note_models_window_destroyed(frame);
            if let Some(renderer) = self.renderer.as_mut() {
                renderer.forget_gpu_budget_frame_window(frame);
            }
        }
        self.frame_windows.clear_primary_mapping();
    }

    /// Ask the compositor to show FRAME's window to the user, URGENT or not.
    fn request_attention(&self, frame: u64, urgent: bool) {
        if let Some(window) = self.frame_windows.get(frame).and_then(|ws| ws.window()) {
            let attention = if urgent { UserAttentionType::Critical } else { UserAttentionType::Informational };
            window.request_user_attention(Some(attention));
        }
    }

    pub(super) fn handle_window(&mut self, cmd: WindowCommand) {
        // PendingGpu already owns the exact primary native window, while the
        // frame lifecycle still retains CPU state. Replay only native-state
        // commands targeting that identity, never stale Lisp size requests.
        let replay_primary = match &cmd {
            WindowCommand::SetWindowTitle { frame, .. } | WindowCommand::SetFullscreen { frame, .. } => {
                self.frame_windows.is_primary_frame_id(frame.raw_id())
            }
            _ => false,
        };
        match cmd {
            WindowCommand::SetFrameAlpha { frame, alpha, limit } => {
                self.frame_opacity.accept(frame, alpha, limit);
                self.refresh_frame_opacity();
            }
            WindowCommand::SetWindowTitle { frame, title } => {
                if let Some(window_state) = self.frame_windows.get_mut(frame.raw_id()) {
                    window_state.set_title(title);
                }
            }
            WindowCommand::SetFullscreen { frame, state } => self.frame_windows.set_fullscreen(frame.raw_id(), state),
            WindowCommand::RequestAttention { frame, urgent } => self.request_attention(frame.raw_id(), urgent),
            WindowCommand::RealizeFrame {
                frame,
                width,
                height,
                title,
                visual,
                adopt_primary,
                request,
            } => {
                let id = frame.raw_id();
                if let Some(visual) = visual {
                    self.handle_config(crate::thread_comm::ConfigCommand::SetVisualConfig(visual));
                }
                if adopt_primary && self.frame_windows.primary_window().is_some() {
                    self.handle_window(WindowCommand::SetWindowTitle {
                        frame: crate::thread_comm::FrameRef::Primary,
                        title,
                    });
                    self.handle_window(WindowCommand::AdoptPrimaryFrame { frame });
                } else {
                    self.create_primary_window(id, width, height, title);
                }
                if let Some(request) = request {
                    self.frame_windows.await_ready(id, request);
                }
            }
            WindowCommand::DestroyWindow { frame } => {
                let emacs_frame_id = frame.raw_id();
                tracing::info!("DestroyWindow request: frame_id=0x{:x}", emacs_frame_id);
                self.frame_windows.forget_fullscreen(emacs_frame_id);
                // A retired window's PointerLeft is discarded.
                let pointer_frame = if emacs_frame_id == 0 { self.frame_windows.primary_event_frame_id() } else { emacs_frame_id };
                self.comms.tell(crate::thread_comm::Fact::FrameClosed(pointer_frame));
                // Cancel CPU preparation immediately, not after GPU readiness.
                self.frame_windows.reject_ready(emacs_frame_id, "Native frame creation cancelled");
                if self.frame_windows.is_primary_frame_id(emacs_frame_id) {
                    let primary = self.frame_windows.primary_event_frame_id();
                    self.frame_windows.reject_ready(primary, "Native frame creation cancelled");
                    if let Some(window) = self.frame_windows.primary_window_mut() {
                        window.render.cancel_pointer_interaction();
                    }
                    self.cancel_gpu_startup();
                    self.retire_primary_window();
                }
            }
            WindowCommand::AdoptPrimaryFrame { frame } => {
                let emacs_frame_id = frame.raw_id();
                tracing::info!("AdoptPrimaryFrame request: frame_id=0x{:x}", emacs_frame_id);
                self.frame_windows.adopt_primary_frame_id(emacs_frame_id);
                if self
                    .frame_windows
                    .get(emacs_frame_id)
                    .and_then(|state| state.window())
                    .is_some_and(|window| window.has_focus())
                {
                    self.frame_opacity.focus(emacs_frame_id, true);
                    self.refresh_frame_opacity();
                }
                // The window's scheduling identity moves from the pending id
                // (0) to the adopted Emacs frame id; retire the old entry so
                // its deadlines and request token cannot go stale.
                self.frame_coordinator
                    .remove_window(super::frame_sched::NativeWindowId(0));
            }
        }
        if replay_primary
            && let Some(pending) = &self.gpu_startup
            && let Some(primary) = self.frame_windows.primary_window()
        {
            primary.replay_pending_native_state(self.comms.pixel_policy, pending.window());
        }
    }
}
