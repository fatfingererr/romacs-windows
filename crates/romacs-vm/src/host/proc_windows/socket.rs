//! Local (`AF_UNIX`) stream sockets as Winsock makes them: what
//! `std::os::unix::net` gives Linux's `host::listen_local` and
//! `host::connect_local`, and the overlapped calls the wait registry reads,
//! writes and accepts with. std's own Windows `UnixStream` is unstable at
//! the pinned toolchain, and no locked crate makes an `AF_UNIX` socket, so the
//! calls are Winsock's, through windows-sys.
//!
//! | Here | Linux |
//! |---|---|
//! | [`listen`]: `WSASocketW`, `bind`, `listen` | `UnixListener::bind` |
//! | [`connect`]: `WSASocketW`, `connect`, done before it returns | `UnixStream::connect` |
//! | [`start_accept`]: one `AcceptEx` in flight a listener | `accept4` once poll says readable |
//! | [`recv`], [`send`]: overlapped `WSARecv`, `WSASend` | `read(2)`, `write(2)` |
//! | [`shutdown_send`] | `shutdown(SHUT_WR)` |
//!
//! Winsock starts once a process, at version 2.2, and is never cleaned up: a
//! socket may live until the process ends, and Winsock counts its starts, so
//! std's own start and end are left as they are. Each socket is made
//! overlapped, for the registry's completion port, and not inheritable: no
//! child Romacs starts holds an editor's endpoint. Its errors are Winsock's
//! numbers, 10000 and up, which `host::c_number` reads as C's.
use std::io;
use std::os::windows::io::{AsRawSocket, FromRawSocket, OwnedSocket};
use std::path::Path;
use std::sync::OnceLock;
use windows_sys::Win32::Networking::WinSock::{
    AF_UNIX, INVALID_SOCKET, LPFN_ACCEPTEX, SD_SEND, SIO_GET_EXTENSION_FUNCTION_POINTER, SOCK_STREAM, SOCKADDR, SOCKADDR_UN, SOCKET,
    SOCKET_ERROR, SOL_SOCKET, SO_UPDATE_ACCEPT_CONTEXT, WSA_FLAG_NO_HANDLE_INHERIT, WSA_FLAG_OVERLAPPED, WSA_IO_PENDING, WSABUF, WSADATA,
    WSAECONNREFUSED, WSAENETDOWN, WSAGetLastError, WSAGetOverlappedResult, WSAID_ACCEPTEX, WSAIoctl, WSARecv, WSASend, WSASocketW,
    WSAEINVAL, WSAStartup, bind, connect as connect_socket, getpeername, getsockname, listen as listen_socket, setsockopt, shutdown,
};
use windows_sys::Win32::System::IO::OVERLAPPED;

/// The longest name a local socket takes, in UTF-8 bytes: `sun_path` holds
/// it and its NUL, as on Linux.
const PATH_MAX: usize = 107;
/// The connections a listener queues before one is accepted, as std's.
const BACKLOG: i32 = 128;
/// The bytes of an address, as Winsock's calls take its size: 110.
#[expect(clippy::cast_possible_truncation, clippy::cast_possible_wrap, reason = "110 bytes")]
const ADDRESS_LENGTH: i32 = size_of::<SOCKADDR_UN>() as i32;
/// The bytes `AcceptEx` writes each address into: the address and 16 more.
pub(super) const ADDRESS_ROOM: u32 = ADDRESS_LENGTH.unsigned_abs() + 16;

/// SOCKET's value as Winsock takes it: std keeps a socket as a u64, which
/// came from Windows's pointer-wide one.
#[expect(clippy::cast_possible_truncation, reason = "the value came from a pointer-wide SOCKET")]
pub(super) fn raw(socket: &OwnedSocket) -> SOCKET {
    socket.as_raw_socket() as SOCKET
}

/// The `AcceptEx` of a listener's provider, as `WSAIoctl` gives it.
pub(super) type AcceptFn = unsafe extern "system" fn(SOCKET, SOCKET, *mut core::ffi::c_void, u32, u32, u32, *mut u32, *mut OVERLAPPED) -> i32;

/// Winsock started, or the failure that kept it from starting, kept.
static STARTED: OnceLock<Result<(), i32>> = OnceLock::new();

fn started() -> io::Result<()> {
    let started = STARTED.get_or_init(|| {
        let mut data = WSADATA::default();
        // UNSAFE(std starts Winsock only for the sockets it makes itself, and has no AF_UNIX socket at the pinned toolchain)
        // SAFETY: DATA is a live local the call fills.
        let code = unsafe { WSAStartup(0x0202, &raw mut data) };
        if code != 0 { return Err(code); }
        // Winsock 2.2 is in every Windows Romacs runs on; an older one is refused.
        if data.wVersion == 0x0202 { Ok(()) } else { Err(windows_sys::Win32::Networking::WinSock::WSAVERNOTSUPPORTED) }
    });
    started.map_err(io::Error::from_raw_os_error)
}

/// The calling thread's last Winsock error.
fn last() -> i32 {
    // UNSAFE(std has no AF_UNIX socket at the pinned toolchain; Winsock's error is read by a system call)
    // SAFETY: reads the calling thread's error; no argument.
    unsafe { WSAGetLastError() }
}

/// A new stream socket of the local family: overlapped, not inheritable.
fn stream() -> io::Result<OwnedSocket> {
    started()?;
    // UNSAFE(std has no AF_UNIX socket at the pinned toolchain)
    // SAFETY: no pointer is given; the socket made is owned below.
    let raw = unsafe { WSASocketW(i32::from(AF_UNIX), SOCK_STREAM, 0, std::ptr::null(), 0, WSA_FLAG_OVERLAPPED | WSA_FLAG_NO_HANDLE_INHERIT) };
    if raw == INVALID_SOCKET { return Err(io::Error::from_raw_os_error(last())); }
    // UNSAFE(std has no AF_UNIX socket at the pinned toolchain)
    // SAFETY: RAW was just made, is open, and nothing else owns it.
    Ok(unsafe { OwnedSocket::from_raw_socket(raw as u64) })
}

/// PATH as a local socket's address: its name in UTF-8, backslashed, which
/// Windows reads `sun_path` as, in its plain form where that names the same
/// file (`plain`). A name that is not Unicode, holds a NUL or is longer than
/// [`PATH_MAX`] names no socket, and is refused whole: never cut or changed
/// to fit.
fn address(path: &Path) -> io::Result<SOCKADDR_UN> {
    let name = path.to_str().ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "A local socket's name must be Unicode"))?;
    let name = plain(&name.replace('/', "\\"));
    if name.contains('\0') { return Err(crate::host::c_error(libc::EINVAL)); }
    if name.len() > PATH_MAX { return Err(crate::host::c_error(libc::ENAMETOOLONG)); }
    let mut address = SOCKADDR_UN { sun_family: AF_UNIX, ..SOCKADDR_UN::default() };
    for (slot, byte) in address.sun_path.iter_mut().zip(name.bytes()) { *slot = byte.cast_signed(); }
    Ok(address)
}

/// NAME without its exact form's `\\?\` (`\\?\UNC\` a share's), when the
/// plain form names the same file: each part one Windows takes as written
/// (`file_names::creatable`). The prefix costs four of a socket name's 107
/// bytes, and the peer would read it in the name; a part Windows would
/// change keeps the exact form.
pub(super) fn plain(name: &str) -> String {
    // A drive's exact name alone, `X:` its first part, or a share's: a volume's (`Volume{…}`) or another device's has
    // no plain form, and would read as a relative name without its prefix.
    let drive = |rest: &str| rest.as_bytes().get(1) == Some(&b':') && rest.as_bytes()[0].is_ascii_alphabetic();
    let (lead, rest, root) = if let Some(rest) = name.strip_prefix(r"\\?\UNC\") { (r"\\", rest, 2) }
        else if let Some(rest) = name.strip_prefix(r"\\?\").filter(|rest| drive(rest)) { ("", rest, 1) } else { return name.to_owned() };
    let same = rest.split('\\').skip(root).all(|part| part.is_empty() || crate::host::file_names::creatable(part.as_bytes()).is_ok());
    if same { format!("{lead}{rest}") } else { name.to_owned() }
}

/// A socket listening at PATH. Its directory must be there: Winsock says
/// "network down" when it is not, read here as the missing file it is.
// HOST(acquisition): a socket: a listener (`host::listen_local` gates it)
pub(crate) fn listen(path: &Path) -> io::Result<OwnedSocket> {
    let address = address(path)?;
    let socket = stream()?;
    let handle = raw(&socket);
    // UNSAFE(std has no AF_UNIX socket at the pinned toolchain)
    // SAFETY: an open socket and ADDRESS, a live local of its own size.
    if unsafe { bind(handle, (&raw const address).cast::<SOCKADDR>(), ADDRESS_LENGTH) } == SOCKET_ERROR {
        let code = last();
        let missing = code == WSAENETDOWN && path.parent().is_some_and(|dir| !dir.as_os_str().is_empty() && !dir.exists());
        return Err(if missing { crate::host::c_error(libc::ENOENT) } else { io::Error::from_raw_os_error(code) });
    }
    // UNSAFE(std has no AF_UNIX socket at the pinned toolchain)
    // SAFETY: an open, bound socket.
    if unsafe { listen_socket(handle, BACKLOG) } == SOCKET_ERROR { return Err(io::Error::from_raw_os_error(last())); }
    Ok(socket)
}

/// A socket connected to the listener at PATH, done before it returns: a
/// local listener takes a connection into its queue at once. Nothing there
/// is the missing file Linux names it, read from the file at the refusal:
/// one made or removed between the two is read as it is then.
// HOST(acquisition): a socket: a connection (`host::connect_local` gates it)
pub(crate) fn connect(path: &Path) -> io::Result<OwnedSocket> {
    let address = address(path)?;
    let socket = stream()?;
    // UNSAFE(std has no AF_UNIX socket at the pinned toolchain)
    // SAFETY: an open socket and ADDRESS, a live local of its own size.
    let done = unsafe { connect_socket(raw(&socket), (&raw const address).cast::<SOCKADDR>(), ADDRESS_LENGTH) };
    if done == SOCKET_ERROR {
        let code = last();
        let missing = code == WSAECONNREFUSED && std::fs::symlink_metadata(path).is_err_and(|e| e.kind() == io::ErrorKind::NotFound);
        return Err(if missing { crate::host::c_error(libc::ENOENT) } else { io::Error::from_raw_os_error(code) });
    }
    Ok(socket)
}

/// The sizes `WSAIoctl` and `setsockopt` are told: a GUID's, a function
/// pointer's, a socket's.
#[expect(clippy::cast_possible_truncation, reason = "16 bytes")]
const GUID_LENGTH: u32 = size_of::<windows_sys::core::GUID>() as u32;
#[expect(clippy::cast_possible_truncation, reason = "8 bytes")]
const POINTER_LENGTH: u32 = size_of::<LPFN_ACCEPTEX>() as u32;
#[expect(clippy::cast_possible_truncation, clippy::cast_possible_wrap, reason = "8 bytes")]
const SOCKET_LENGTH: i32 = size_of::<SOCKET>() as i32;

/// LISTENER's provider's `AcceptEx`, asked of Winsock as its documentation
/// says (`SIO_GET_EXTENSION_FUNCTION_POINTER`).
pub(super) fn accept_fn(listener: &OwnedSocket) -> io::Result<AcceptFn> {
    let (guid, mut found, mut bytes): (_, LPFN_ACCEPTEX, u32) = (WSAID_ACCEPTEX, None, 0);
    // UNSAFE(std has no AF_UNIX socket at the pinned toolchain; AcceptEx is reached through WSAIoctl)
    // SAFETY: an open socket; the GUID and FOUND are live locals of the sizes given; no overlapped call.
    let done = unsafe {
        WSAIoctl(raw(listener), SIO_GET_EXTENSION_FUNCTION_POINTER, (&raw const guid).cast(),
                 GUID_LENGTH, (&raw mut found).cast(), POINTER_LENGTH, &raw mut bytes,
                 std::ptr::null_mut(), None)
    };
    if done == SOCKET_ERROR { return Err(io::Error::from_raw_os_error(last())); }
    found.ok_or_else(|| io::Error::other("Winsock gave no AcceptEx"))
}

/// A socket for an accepted connection to go into.
pub(super) fn accepting() -> io::Result<OwnedSocket> {
    stream()
}

/// Start ACCEPT accepting LISTENER's next connection into ACCEPTED: in
/// flight, its completion to come; else Winsock's error, and none comes.
///
/// # Safety
/// OVERLAPPED and the `2 * ADDRESS_ROOM` bytes at ADDRESSES stay alive and
/// unmoved, and ACCEPTED open, until the completion is dequeued.
pub(super) unsafe fn start_accept(accept: AcceptFn, listener: &OwnedSocket, accepted: &OwnedSocket, addresses: *mut u8, overlapped: *mut OVERLAPPED) -> Result<(), i32> {
    let mut bytes = 0u32;
    // UNSAFE(std has no AF_UNIX socket at the pinned toolchain; AcceptEx is reached through WSAIoctl)
    // SAFETY: two open sockets; the caller keeps ADDRESSES and OVERLAPPED alive
    // until the completion; no data is received with the connection.
    let done = unsafe { accept(raw(listener), raw(accepted), addresses.cast(), 0, ADDRESS_ROOM, ADDRESS_ROOM, &raw mut bytes, overlapped) };
    if done != 0 { return Ok(()); }
    match last() { WSA_IO_PENDING => Ok(()), code => Err(code) }
}

/// Make ACCEPTED, a connection `AcceptEx` took from LISTENER, a connection
/// like any other, which shutdown and the address calls need.
pub(super) fn accepted(accepted: &OwnedSocket, listener: &OwnedSocket) -> io::Result<()> {
    let listener = raw(listener);
    // UNSAFE(std has no AF_UNIX socket at the pinned toolchain)
    // SAFETY: an open socket; the option's value is LISTENER, a live local of its size.
    let done = unsafe { setsockopt(raw(accepted), SOL_SOCKET, SO_UPDATE_ACCEPT_CONTEXT, (&raw const listener).cast(), SOCKET_LENGTH) };
    if done == SOCKET_ERROR { Err(io::Error::from_raw_os_error(last())) } else { Ok(()) }
}

/// Start reading at most LEN bytes into BUF: in flight; else Winsock's error.
///
/// # Safety
/// OVERLAPPED and the LEN bytes at BUF stay alive and unmoved until the
/// completion is dequeued.
pub(super) unsafe fn recv(socket: &OwnedSocket, overlapped: *mut OVERLAPPED, buf: *mut u8, len: u32) -> Result<(), i32> {
    let buffer = WSABUF { len, buf };
    let mut flags = 0u32;
    // UNSAFE(std has no AF_UNIX socket at the pinned toolchain; overlapped reads need WSARecv)
    // SAFETY: an open socket; Winsock copies BUFFER before it returns; the
    // caller keeps the bytes and OVERLAPPED alive until the completion.
    let done = unsafe { WSARecv(raw(socket), &raw const buffer, 1, std::ptr::null_mut(), &raw mut flags, overlapped, None) };
    if done == 0 { return Ok(()); }
    match last() { WSA_IO_PENDING => Ok(()), code => Err(code) }
}

/// Start writing the LEN bytes at BUF: in flight; else Winsock's error.
///
/// # Safety
/// As [`recv`]'s.
pub(super) unsafe fn send(socket: &OwnedSocket, overlapped: *mut OVERLAPPED, buf: *const u8, len: u32) -> Result<(), i32> {
    let buffer = WSABUF { len, buf: buf.cast_mut() };
    // UNSAFE(std has no AF_UNIX socket at the pinned toolchain; overlapped writes need WSASend)
    // SAFETY: as `recv`'s; Winsock only reads the bytes.
    let done = unsafe { WSASend(raw(socket), &raw const buffer, 1, std::ptr::null_mut(), 0, overlapped, None) };
    if done == 0 { return Ok(()); }
    match last() { WSA_IO_PENDING => Ok(()), code => Err(code) }
}

/// OVERLAPPED's outcome on SOCKET, without waiting: its bytes, or Winsock's
/// error (`WSA_IO_INCOMPLETE` while it is in flight).
///
/// # Safety
/// OVERLAPPED was started on SOCKET and is alive.
pub(super) unsafe fn outcome(socket: &OwnedSocket, overlapped: *const OVERLAPPED) -> Result<usize, i32> {
    let (mut bytes, mut flags) = (0u32, 0u32);
    // UNSAFE(std has no AF_UNIX socket at the pinned toolchain; an overlapped call's outcome is Winsock's)
    // SAFETY: the caller's; with fWait FALSE the call only reads the status.
    let done = unsafe { WSAGetOverlappedResult(raw(socket), overlapped, &raw mut bytes, 0, &raw mut flags) };
    if done == 0 { Err(last()) } else { Ok(bytes as usize) }
}

/// The name SOCKET is bound to (LOCAL), or its peer's, as Windows gives it:
/// empty for one that has none, as Linux gives an unnamed socket's.
pub(super) fn name(socket: &OwnedSocket, local: bool) -> io::Result<String> {
    let mut address = SOCKADDR_UN::default();
    let mut length = ADDRESS_LENGTH;
    let ask: unsafe extern "system" fn(SOCKET, *mut SOCKADDR, *mut i32) -> i32 = if local { getsockname } else { getpeername };
    // UNSAFE(std has no AF_UNIX socket at the pinned toolchain)
    // SAFETY: an open socket; ADDRESS and LENGTH are live locals, LENGTH its size.
    if unsafe { ask(raw(socket), (&raw mut address).cast::<SOCKADDR>(), &raw mut length) } == SOCKET_ERROR {
        return match last() { WSAEINVAL => Ok(String::new()), code => Err(io::Error::from_raw_os_error(code)) };
    }
    let room = usize::try_from(length).unwrap_or(0).saturating_sub(size_of_val(&address.sun_family));
    let bytes: Vec<u8> = address.sun_path.iter().take(room).take_while(|&&byte| byte != 0).map(|&byte| byte.cast_unsigned()).collect();
    String::from_utf8(bytes).map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "a local socket's name is not UTF-8"))
}

/// The peer sees the end of SOCKET's data, once what was written has gone.
/// A failure is left unsaid, as Linux's `end_output` leaves it.
pub(super) fn shutdown_send(socket: &OwnedSocket) {
    // UNSAFE(std has no AF_UNIX socket at the pinned toolchain)
    // SAFETY: an open socket.
    unsafe { shutdown(raw(socket), SD_SEND) };
}
