//! The endpoint's Wayland server: the pure-Rust `wayland-server` backend,
//! five globals, and no surface, buffer or compositor behind them.
//!
//! Chromium binds `wl_compositor` and one `wl_output` whose `done` has come
//! before anything else (without them it waits in round trips forever),
//! then fails without `wl_shm` or `xdg_wm_base`, and allocates no frame
//! without `zwp_linux_dmabuf_v1`'s default feedback. Any request that would
//! make a surface or a buffer is a protocol error.

use std::fs::File;
use std::io::{self, Write};
use std::os::fd::AsFd;
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::sync::Arc;
use std::thread;

use rustix::event::{PollFd, PollFlags, poll};
use rustix::fs::{MemfdFlags, memfd_create};
use wayland_protocols::wp::linux_dmabuf::zv1::server::{zwp_linux_dmabuf_feedback_v1 as feedback, zwp_linux_dmabuf_v1 as dmabuf};
use wayland_protocols::xdg::shell::server::xdg_wm_base;
use wayland_server::protocol::{wl_compositor, wl_output, wl_shm};
use wayland_server::{Client, DataInit, Dispatch, Display, DisplayHandle, GlobalDispatch, ListeningSocket, New, Resource};

/// The DMA-BUF format table: each entry a fourcc, four bytes of padding and
/// a modifier, in native byte order, in a memory file that each
/// client maps.
pub struct Table {
    file: File,
    count: u16,
}

impl Table {
    /// The table of FORMATS, each a (fourcc, modifier).
    ///
    /// # Errors
    /// No format, more than a feedback's u16 indices reach, or no memory
    /// file.
    pub fn new(formats: &[(u32, u64)]) -> Result<Self, String> {
        let count = u16::try_from(formats.len()).map_err(|_| format!("{} formats are more than DMA-BUF feedback indexes", formats.len()))?;
        if count == 0 {
            return Err("the display names no format its GPU can sample".into());
        }
        let fd = memfd_create("romacs-browser-dmabuf-formats", MemfdFlags::CLOEXEC).map_err(|error| format!("the format table: {error}"))?;
        let mut file = File::from(fd);
        file.write_all(&encode(formats)).map_err(|error| format!("the format table: {error}"))?;
        Ok(Self { file, count })
    }
}

/// FORMATS as the table's bytes.
fn encode(formats: &[(u32, u64)]) -> Vec<u8> {
    formats.iter().flat_map(|(fourcc, modifier)| {
        fourcc.to_ne_bytes().into_iter().chain([0; 4]).chain(modifier.to_ne_bytes())
    }).collect()
}

/// A server listening at its socket, not yet serving: a client that
/// connects now waits until it does.
pub struct Bound {
    listener: ListeningSocket,
    display: Display<State>,
    state: State,
}

/// Listen at `socket`, an absolute path, with feedback for the device
/// `render_node` and `table`.
///
/// # Errors
/// The socket or the display cannot be made.
pub fn bind(socket: &Path, render_node: u64, table: Table) -> Result<Bound, String> {
    let listener = ListeningSocket::bind_absolute(socket.to_owned()).map_err(|error| format!("binding {}: {error}", socket.display()))?;
    let display = Display::<State>::new().map_err(|error| format!("the Wayland display: {error}"))?;
    let state = State { device: render_node, table };
    State::advertise(&display.handle());
    Ok(Bound { listener, display, state })
}

impl Bound {
    /// Serve on a thread of its own.
    ///
    /// # Errors
    /// The thread cannot be made.
    pub fn serve(self) -> Result<Server, String> {
        let (stop, wake) = UnixStream::pair().map_err(|error| format!("the display's stop: {error}"))?;
        let Self { listener, display, state } = self;
        let worker = thread::Builder::new().name("browser-wayland".into()).spawn(move || {
            if let Err(error) = serve(&listener, display, state, &wake) {
                eprintln!("romacs-browser: the Wayland endpoint stopped: {error}");
            }
        }).map_err(|error| format!("the display's thread: {error}"))?;
        Ok(Server { stop: Some(stop), worker: Some(worker) })
    }
}

/// The server's thread, until it is dropped.
pub struct Server {
    stop: Option<UnixStream>,
    worker: Option<thread::JoinHandle<()>>,
}

impl Drop for Server {
    /// Stop the thread and wait for it.
    fn drop(&mut self) {
        drop(self.stop.take());
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

/// Accept clients and dispatch their requests until STOP's peer closes.
fn serve(listener: &ListeningSocket, mut display: Display<State>, mut state: State, stop: &UnixStream) -> io::Result<()> {
    let mut handle = display.handle();
    loop {
        let (accept, quit) = {
            let mut ready = [PollFd::new(listener, PollFlags::IN), PollFd::new(&display, PollFlags::IN), PollFd::new(stop, PollFlags::IN)];
            match poll(&mut ready, None) {
                Err(rustix::io::Errno::INTR) => continue,
                result => result?,
            };
            (!ready[0].revents().is_empty(), !ready[2].revents().is_empty())
        };
        if quit {
            return Ok(());
        }
        if accept {
            while let Some(stream) = listener.accept()? {
                handle.insert_client(stream, Arc::new(()))?;
            }
        }
        display.dispatch_clients(&mut state)?;
        display.flush_clients()?;
    }
}

struct State {
    device: u64,
    table: Table,
}

impl State {
    fn advertise(handle: &DisplayHandle) {
        handle.create_global::<Self, wl_compositor::WlCompositor, _>(4, ());
        handle.create_global::<Self, wl_shm::WlShm, _>(1, ());
        handle.create_global::<Self, wl_output::WlOutput, _>(4, ());
        handle.create_global::<Self, xdg_wm_base::XdgWmBase, _>(5, ());
        handle.create_global::<Self, dmabuf::ZwpLinuxDmabufV1, _>(4, ());
    }

    /// The default feedback: one tranche of every format, for the device.
    fn send_feedback(&self, output: &feedback::ZwpLinuxDmabufFeedbackV1) {
        let device = || self.device.to_ne_bytes().to_vec();
        output.format_table(self.table.file.as_fd(), u32::from(self.table.count) * 16);
        output.main_device(device());
        output.tranche_target_device(device());
        output.tranche_flags(feedback::TrancheFlags::empty());
        output.tranche_formats((0..self.table.count).flat_map(u16::to_ne_bytes).collect());
        output.tranche_done();
        output.done();
    }
}

/// A global whose binding needs no state; `$on_bind` gets the new resource.
macro_rules! bind_global {
    ($interface:ty, $resource:ident => $on_bind:block) => {
        impl GlobalDispatch<$interface, ()> for State {
            fn bind(_: &mut Self, _: &DisplayHandle, _: &Client, new: New<$interface>, (): &(), data: &mut DataInit<'_, Self>) {
                let $resource = data.init(new, ());
                $on_bind
            }
        }
    };
}

bind_global!(wl_compositor::WlCompositor, _resource => {});
bind_global!(xdg_wm_base::XdgWmBase, _resource => {});
bind_global!(dmabuf::ZwpLinuxDmabufV1, _resource => {});
bind_global!(wl_shm::WlShm, shm => {
    shm.format(wl_shm::Format::Argb8888);
    shm.format(wl_shm::Format::Xrgb8888);
});
bind_global!(wl_output::WlOutput, output => { describe(&output); });

/// One 1×1 output at scale 1, ready: the `done` Chromium waits for.
fn describe(output: &wl_output::WlOutput) {
    output.geometry(0, 0, 1, 1, wl_output::Subpixel::Unknown, "Romacs".into(), "browser".into(), wl_output::Transform::Normal);
    output.mode(wl_output::Mode::Current | wl_output::Mode::Preferred, 1, 1, 60_000);
    if output.version() >= 2 {
        output.scale(1);
    }
    if output.version() >= 4 {
        output.name("ROMACS-1".into());
        output.description("The browser helper's output".into());
    }
    if output.version() >= 2 {
        output.done();
    }
}

/// The requests of INTERFACE, handled by HANDLER.
macro_rules! dispatch {
    ($module:ident::$interface:ident, $state:ident, $resource:ident, $request:ident, $init:ident => $handler:block) => {
        impl Dispatch<$module::$interface, ()> for State {
            fn request($state: &mut Self, _: &Client, $resource: &$module::$interface, $request: $module::Request,
                       (): &(), _: &DisplayHandle, $init: &mut DataInit<'_, Self>) $handler
        }
    };
}

dispatch!(wl_compositor::WlCompositor, _state, resource, _request, _init => {
    resource.post_error(0u32, "the browser helper's display has no surfaces".to_owned());
});
dispatch!(wl_shm::WlShm, _state, resource, _request, _init => {
    resource.post_error(0u32, "the browser helper's display has no shared-memory buffers".to_owned());
});
dispatch!(wl_output::WlOutput, _state, _resource, _request, _init => {});
dispatch!(xdg_wm_base::XdgWmBase, _state, resource, request, _init => {
    if !matches!(request, xdg_wm_base::Request::Destroy | xdg_wm_base::Request::Pong { .. }) {
        resource.post_error(0u32, "the browser helper's display has no xdg surfaces".to_owned());
    }
});
dispatch!(dmabuf::ZwpLinuxDmabufV1, state, resource, request, init => {
    match request {
        dmabuf::Request::GetDefaultFeedback { id } => state.send_feedback(&init.init(id, ())),
        dmabuf::Request::Destroy => {}
        _ => resource.post_error(0u32, "the browser helper's display gives only default DMA-BUF feedback".to_owned()),
    }
});
dispatch!(feedback::ZwpLinuxDmabufFeedbackV1, _state, _resource, _request, _init => {});

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_table_entry_is_a_fourcc_padding_and_a_modifier() {
        let bytes = encode(&[(0x3432_5241, 0x0200_0000_1876_7b03), (0x3432_4241, 0)]);
        assert_eq!(bytes.len(), 32);
        assert_eq!(&bytes[..4], &0x3432_5241_u32.to_ne_bytes());
        assert_eq!(&bytes[4..8], &[0; 4]);
        assert_eq!(&bytes[8..16], &0x0200_0000_1876_7b03_u64.to_ne_bytes());
    }

    #[test]
    fn a_table_holds_at_least_one_format_and_what_u16_indexes() {
        assert!(Table::new(&[]).is_err());
        assert!(Table::new(&vec![(1, 0); 65_536]).is_err());
        assert_eq!(Table::new(&[(1, 0)]).map(|table| table.count), Ok(1));
    }
}
