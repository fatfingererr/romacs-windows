//! Winsock's `AF_UNIX` stream sockets: only what std has no name for yet,
//! its own `UnixStream` being unstable at the pinned toolchain. The relay
//! connects to its editor (`local.rs`); the supervisor listens for its
//! servers (`host_windows.rs`). Each socket is owned from the call that makes
//! it, and no process this one starts inherits it.
use std::io;
use std::os::windows::io::{AsRawSocket, FromRawSocket, OwnedSocket};
use std::path::Path;
use std::sync::OnceLock;
use windows_sys::Win32::Networking::WinSock::{
    AF_UNIX, INVALID_SOCKET, SOCK_STREAM, SOCKADDR, SOCKADDR_UN, SOCKET, SOCKET_ERROR, WSA_FLAG_NO_HANDLE_INHERIT, WSA_FLAG_OVERLAPPED,
    WSADATA, WSAGetLastError, WSASocketW, WSAStartup, connect as connect_socket,
};

/// The bytes of an address, as Winsock's calls take its size: 110.
#[expect(clippy::cast_possible_truncation, clippy::cast_possible_wrap, reason = "110 bytes")]
pub(crate) const ADDRESS_LENGTH: i32 = size_of::<SOCKADDR_UN>() as i32;

/// Winsock started, version 2.2, once a process and never cleaned up;
/// or the error that kept it from starting.
static STARTED: OnceLock<Result<(), i32>> = OnceLock::new();

#[expect(unsafe_code, reason = "Winsock's start: std starts it only for the sockets it makes itself")]
fn started() -> io::Result<()> {
    let started = STARTED.get_or_init(|| {
        let mut data = WSADATA::default();
        // UNSAFE(std has no AF_UNIX socket at the pinned toolchain, nor a Winsock start of its own to share)
        // SAFETY: DATA is a live local the call fills.
        let code = unsafe { WSAStartup(0x0202, &raw mut data) };
        if code != 0 { Err(code) } else if data.wVersion == 0x0202 { Ok(()) } else { Err(10092) }
    });
    started.map_err(io::Error::from_raw_os_error)
}

/// The calling thread's last Winsock error.
#[expect(unsafe_code, reason = "Winsock's last error: std reads it only for its own sockets' calls")]
pub(crate) fn last() -> io::Error {
    // UNSAFE(std has no AF_UNIX socket at the pinned toolchain)
    // SAFETY: reads the calling thread's last Winsock error; no argument.
    io::Error::from_raw_os_error(unsafe { WSAGetLastError() })
}

/// SOCKET's number, as Winsock's calls take it.
#[expect(clippy::cast_possible_truncation, reason = "a SOCKET is as wide as this process's pointers")]
pub(crate) fn raw(socket: &OwnedSocket) -> SOCKET {
    socket.as_raw_socket() as SOCKET
}

/// The address naming the local socket PATH: its name in UTF-8, backslashed,
/// as Windows reads `sun_path`, refused whole when it does not fit (107
/// bytes).
pub(crate) fn address(path: &Path) -> io::Result<SOCKADDR_UN> {
    let name = path.to_str().ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "a local socket's name must be Unicode"))?.replace('/', "\\");
    let mut address = SOCKADDR_UN { sun_family: AF_UNIX, ..SOCKADDR_UN::default() };
    if name.contains('\0') || name.len() >= address.sun_path.len() {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "a local socket's name is at most 107 bytes, with no NUL"));
    }
    for (slot, byte) in address.sun_path.iter_mut().zip(name.bytes()) { *slot = byte.cast_signed(); }
    Ok(address)
}

/// A local stream socket, Winsock started first.
#[expect(unsafe_code, reason = "an AF_UNIX socket: std's is unstable at the pinned toolchain")]
pub(crate) fn stream() -> io::Result<OwnedSocket> {
    started()?;
    // UNSAFE(std has no AF_UNIX socket at the pinned toolchain)
    // SAFETY: no pointer is given; the socket made is owned below.
    let raw = unsafe { WSASocketW(i32::from(AF_UNIX), SOCK_STREAM, 0, std::ptr::null(), 0, WSA_FLAG_OVERLAPPED | WSA_FLAG_NO_HANDLE_INHERIT) };
    if raw == INVALID_SOCKET { return Err(last()); }
    // UNSAFE(std has no AF_UNIX socket at the pinned toolchain)
    // SAFETY: RAW was just made, is open, and nothing else owns it.
    Ok(unsafe { OwnedSocket::from_raw_socket(raw as u64) })
}

/// A stream socket connected to the local socket PATH.
#[expect(unsafe_code, reason = "an AF_UNIX connect: std's is unstable at the pinned toolchain")]
pub(crate) fn connect(path: &Path) -> io::Result<OwnedSocket> {
    let address = address(path)?;
    let socket = stream()?;
    // UNSAFE(std has no AF_UNIX socket at the pinned toolchain)
    // SAFETY: an open socket and ADDRESS, a live local of its own size.
    if unsafe { connect_socket(raw(&socket), (&raw const address).cast::<SOCKADDR>(), ADDRESS_LENGTH) } == SOCKET_ERROR { return Err(last()); }
    Ok(socket)
}
