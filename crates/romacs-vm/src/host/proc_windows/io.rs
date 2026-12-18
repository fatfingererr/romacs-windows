//! What a wait source's overlapped reads and writes run on: a pipe's end, one
//! way or both, or a connected socket, and the calls that start them and read their
//! outcome. The registry (`registry`) owns each operation and its memory;
//! this only issues the call its handle takes. Each closes as it must: a
//! pipe's end by `CloseHandle`, a socket by `closesocket`, as its owner type
//! does on drop.
use super::socket;
use std::os::windows::io::{AsRawHandle, OwnedHandle, OwnedSocket};
use std::sync::Arc;
use windows_sys::Win32::Foundation::{ERROR_IO_PENDING, HANDLE};
use windows_sys::Win32::Storage::FileSystem::{ReadFile, WriteFile};
use windows_sys::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};

/// A source's handle. A socket, or a pipe that goes both ways, is shared by
/// its reading source and its writing one (`registry::socket_writer`), as two
/// descriptors of one socket on Linux, and closes when the last of them, and
/// any write of theirs still in flight, is done.
pub(super) enum Io {
    Pipe(OwnedHandle),
    Duplex(Arc<OwnedHandle>),
    Socket(Arc<OwnedSocket>),
}

impl Io {
    /// The handle the completion port and `CancelIoEx` take.
    pub(super) fn raw(&self) -> HANDLE {
        match self {
            Io::Pipe(handle) => handle.as_raw_handle(),
            Io::Duplex(handle) => handle.as_raw_handle(),
            Io::Socket(socket) => socket::raw(socket) as HANDLE,
        }
    }

    /// The socket, when it is one.
    pub(super) fn socket(&self) -> Option<&Arc<OwnedSocket>> {
        match self {
            Io::Socket(socket) => Some(socket),
            Io::Pipe(_) | Io::Duplex(_) => None,
        }
    }

    /// The same handle for a connection's writing source, when it is one.
    pub(super) fn other_way(&self) -> Option<Io> {
        match self {
            Io::Socket(socket) => Some(Io::Socket(Arc::clone(socket))),
            Io::Duplex(handle) => Some(Io::Duplex(Arc::clone(handle))),
            Io::Pipe(_) => None,
        }
    }

    /// Start a read of at most LEN bytes into BUF: in flight, its completion
    /// to come; else the error, and none comes.
    ///
    /// # Safety
    /// OVERLAPPED and the LEN bytes at BUF stay alive and unmoved until the
    /// completion is dequeued.
    pub(super) unsafe fn read(&self, overlapped: *mut OVERLAPPED, buf: *mut u8, len: u32) -> Result<(), i32> {
        match self {
            Io::Pipe(_) | Io::Duplex(_) => {
                // UNSAFE(std and the locked crates give no overlapped I/O on pipes: miow's is unsafe too, polling's port is private)
                // SAFETY: an open overlapped handle; the caller keeps BUF and OVERLAPPED alive until the completion.
                let ok = unsafe { ReadFile(self.raw(), buf, len, std::ptr::null_mut(), overlapped) };
                started(ok)
            }
            // UNSAFE(std has no AF_UNIX socket at the pinned toolchain; overlapped reads need WSARecv)
            // SAFETY: the caller's, which `recv` asks.
            Io::Socket(socket) => unsafe { socket::recv(socket, overlapped, buf, len) },
        }
    }

    /// Start a write of the LEN bytes at BUF: in flight; else the error.
    ///
    /// # Safety
    /// As [`Io::read`]'s.
    pub(super) unsafe fn write(&self, overlapped: *mut OVERLAPPED, buf: *const u8, len: u32) -> Result<(), i32> {
        match self {
            Io::Pipe(_) | Io::Duplex(_) => {
                // UNSAFE(std and the locked crates give no overlapped I/O on pipes: miow's is unsafe too, polling's port is private)
                // SAFETY: as `read`'s; the call only reads the bytes.
                let ok = unsafe { WriteFile(self.raw(), buf, len, std::ptr::null_mut(), overlapped) };
                started(ok)
            }
            // UNSAFE(std has no AF_UNIX socket at the pinned toolchain; overlapped writes need WSASend)
            // SAFETY: the caller's, which `send` asks.
            Io::Socket(socket) => unsafe { socket::send(socket, overlapped, buf, len) },
        }
    }

    /// OVERLAPPED's outcome, without waiting: its bytes, or the error
    /// (`ERROR_IO_INCOMPLETE`, Winsock's `WSA_IO_INCOMPLETE` too, while it is
    /// in flight).
    ///
    /// # Safety
    /// OVERLAPPED was started on this handle and is alive.
    pub(super) unsafe fn outcome(&self, overlapped: *const OVERLAPPED) -> Result<usize, i32> {
        match self {
            Io::Pipe(_) | Io::Duplex(_) => {
                let mut bytes = 0u32;
                // UNSAFE(std and the locked crates give no overlapped I/O on pipes: miow's is unsafe too, polling's port is private)
                // SAFETY: the caller's; with bWait FALSE the call only reads its status and count.
                let ok = unsafe { GetOverlappedResult(self.raw(), overlapped, &raw mut bytes, 0) };
                if ok == 0 { Err(std::io::Error::last_os_error().raw_os_error().unwrap_or(0)) } else { Ok(bytes as usize) }
            }
            // UNSAFE(std has no AF_UNIX socket at the pinned toolchain; an overlapped call's outcome is Winsock's)
            // SAFETY: the caller's, which `outcome` asks.
            Io::Socket(socket) => unsafe { socket::outcome(socket, overlapped) },
        }
    }

    /// Ask that OVERLAPPED, in flight on this handle, end: its completion
    /// still comes, cancelled or finished.
    ///
    /// # Safety
    /// OVERLAPPED is alive.
    pub(super) unsafe fn cancel(&self, overlapped: *const OVERLAPPED) {
        // UNSAFE(std and the locked crates give no overlapped I/O on pipes or AF_UNIX sockets)
        // SAFETY: the caller's; a cancel of a finished one does nothing.
        unsafe { CancelIoEx(self.raw(), overlapped) };
    }
}

/// A `ReadFile` or `WriteFile` call's result OK: in flight, or the error.
fn started(ok: i32) -> Result<(), i32> {
    if ok != 0 { return Ok(()); }
    match std::io::Error::last_os_error().raw_os_error().unwrap_or(0) {
        code if code == ERROR_IO_PENDING.cast_signed() => Ok(()),
        code => Err(code),
    }
}
