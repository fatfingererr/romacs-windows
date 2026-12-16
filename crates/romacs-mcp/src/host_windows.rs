//! The supervisor's transport on Windows, in place of `host_unix.rs`'s. What
//! a server and the host say, journal and replay are `host.rs`'s, unchanged;
//! this file carries the bytes. Two ways, as `CONTRACT.md`'s supervision has:
//!
//! - `detached`: `--socket`, a local socket any server of this user's attaches
//!   over, one after another, as on Unix (`listen_local`). The host outlives
//!   them, so what it started is its own to end: they are in a job of its own
//!   (`own_harness`), which ends with it, as a user unit's processes do.
//! - `child`: `--stdio`. Its one server is the editor that started it, on the
//!   host's own stdin and stdout, and it ends with that editor.
//!
//! Over stdio:
//!
//! - A socket's write blocks at most `ATTACHED_WRITE`, then its server is let
//!   go and attaches again. Over stdio the editor cannot attach again, so a
//!   write here never blocks: it queues, and one thread writes the queue to
//!   stdout, outside the host's lock.
//! - The harness's output, the one source that can run on, waits (`throttle`)
//!   while more than `QUEUED` bytes wait (the chunk being written among them),
//!   outside the lock too: an editor that
//!   stops reading slows the harness, and holds up nothing else (the
//!   editor's own lines, the journal of what was read, the exit). Once the
//!   harness has ended (`harness_ended`), its last output is read at once.
//! - At the end the queue is written out, `ATTACHED_WRITE` at most
//!   (`close_endpoint`), so the exit reaches the editor; a write still
//!   blocked then ends with the process.
//! - stdout carries the protocol alone: diagnostics go to stderr.
//! - Those standard handles, the editor's pipes, are kept from the harness
//!   (`keep_editor_pipes`, `inherit_flag`).
#[path = "winsock.rs"]
mod winsock;

use std::collections::VecDeque;
use std::io::{self, Read, Write};
use std::net::TcpStream;
use std::os::windows::io::{AsRawHandle, FromRawHandle, FromRawSocket, OwnedHandle, OwnedSocket, RawHandle};
use std::path::Path;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::{Duration, Instant};

/// The most bytes queued for the editor before the harness's output waits.
const QUEUED: usize = 4 << 20;

/// The largest chunk a small write is joined to: `writeln!` writes a line
/// in pieces.
const CHUNK: usize = 1 << 16;

/// What waits to be written to stdout.
#[derive(Default)]
struct Queue {
    chunks: VecDeque<Vec<u8>>,
    /// The bytes in CHUNKS.
    bytes: usize,
    /// The bytes of the chunk being written: still the editor's to read.
    flight: usize,
    /// One chunk is being written.
    writing: bool,
    /// stdout is gone, or the editor was let go: nothing more is written.
    closed: bool,
    /// The harness has ended: its output no longer waits.
    ended: bool,
}

#[derive(Default)]
pub(crate) struct Outgoing {
    queue: Mutex<Queue>,
    changed: Condvar,
}

/// The process's own stdout, written by one thread.
static OUTGOING: OnceLock<Arc<Outgoing>> = OnceLock::new();

impl Outgoing {
    fn lock(&self) -> MutexGuard<'_, Queue> {
        self.queue.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn wait<'a>(&self, queue: MutexGuard<'a, Queue>) -> MutexGuard<'a, Queue> {
        self.changed.wait(queue).unwrap_or_else(PoisonError::into_inner)
    }

    /// Write the queue to SINK (stdout), in order, until it fails or the
    /// editor is let go.
    fn write_out(&self, mut sink: impl Write) {
        let mut queue = self.lock();
        loop {
            while queue.chunks.is_empty() && !queue.closed { queue = self.wait(queue); }
            let Some(chunk) = queue.chunks.pop_front() else { return };
            queue.bytes -= chunk.len();
            queue.flight = chunk.len();
            queue.writing = true;
            drop(queue);
            let written = sink.write_all(&chunk).and_then(|()| sink.flush());
            queue = self.lock();
            queue.writing = false;
            queue.flight = 0;
            if written.is_err() { close(&mut queue); }
            self.changed.notify_all();
        }
    }

    /// Wait while more than `QUEUED` bytes wait, unless the editor was let
    /// go or the harness has ended.
    fn throttle(&self) {
        let mut queue = self.lock();
        while queue.bytes + queue.flight > QUEUED && !queue.closed && !queue.ended { queue = self.wait(queue); }
    }

    fn end_harness(&self) {
        self.lock().ended = true;
        self.changed.notify_all();
    }

    /// Wait, WITHIN at most, until the queue is written out or the editor
    /// let go.
    fn drain(&self, within: Duration) {
        let end = Instant::now() + within;
        let mut queue = self.lock();
        while (!queue.chunks.is_empty() || queue.writing) && !queue.closed {
            let left = end.saturating_duration_since(Instant::now());
            if left.is_zero() { return; }
            queue = self.changed.wait_timeout(queue, left).unwrap_or_else(PoisonError::into_inner).0;
        }
    }
}

fn close(queue: &mut Queue) {
    queue.closed = true;
    queue.chunks.clear();
    queue.bytes = 0;
}

/// A server's attachment: its lines read, the host's written. A clone is the
/// same attachment.
pub(crate) enum Stream {
    /// The editor's that started this host: read from stdin, queued for
    /// stdout.
    Stdio(Arc<Outgoing>),
    /// One over the local socket, carried as `local.rs` says.
    Socket(TcpStream),
}

impl Stream {
    /// How long a write may block; a queued one never does.
    pub(crate) fn set_write_timeout(&self, timeout: Option<Duration>) -> io::Result<()> {
        match self {
            Self::Stdio(_) => Ok(()),
            Self::Socket(stream) => stream.set_write_timeout(timeout),
        }
    }

    pub(crate) fn try_clone(&self) -> io::Result<Self> {
        match self {
            Self::Stdio(outgoing) => Ok(Self::Stdio(outgoing.clone())),
            Self::Socket(stream) => stream.try_clone().map(Self::Socket),
        }
    }

    /// Let the server go: what waits for it is dropped, and nothing more is
    /// written.
    pub(crate) fn shutdown(&self, how: std::net::Shutdown) -> io::Result<()> {
        match self {
            Self::Stdio(outgoing) => {
                close(&mut outgoing.lock());
                outgoing.changed.notify_all();
                Ok(())
            }
            Self::Socket(stream) => stream.shutdown(how),
        }
    }
}

/// Queue BUF for stdout.
fn queue(outgoing: &Outgoing, buf: &[u8]) -> io::Result<usize> {
    let mut queue = outgoing.lock();
    if queue.closed { return Err(io::ErrorKind::BrokenPipe.into()); }
    match queue.chunks.back_mut() {
        Some(last) if last.len() + buf.len() <= CHUNK => last.extend_from_slice(buf),
        _ => queue.chunks.push_back(buf.to_vec()),
    }
    queue.bytes += buf.len();
    outgoing.changed.notify_all();
    Ok(buf.len())
}

impl Write for Stream {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        match self {
            Self::Stdio(outgoing) => queue(outgoing, buf),
            Self::Socket(stream) => stream.write(buf),
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Read for Stream {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        match self {
            Self::Stdio(_) => io::stdin().lock().read(buf),
            Self::Socket(stream) => stream.read(buf),
        }
    }
}

/// Where servers attach.
pub(crate) enum Listener {
    /// stdio's one attachment, taken once.
    Stdio(Mutex<Option<Stream>>),
    Socket(OwnedSocket),
}

impl Listener {
    /// Each server as it comes: stdio's one, or the socket's, for ever.
    pub(crate) fn incoming(&self) -> impl Iterator<Item = io::Result<Stream>> + '_ {
        std::iter::from_fn(move || match self {
            Self::Stdio(one) => one.lock().unwrap_or_else(PoisonError::into_inner).take().map(Ok),
            Self::Socket(socket) => Some(Ok(Stream::Socket(TcpStream::from(next_server(socket))))),
        })
    }
}

/// How long the listener waits after it could not take a connection.
const ACCEPT_RETRY: Duration = Duration::from_secs(1);

/// The next connection at SOCKET. One its server let go of before it was
/// taken is passed over; any other failure (no memory, no handles) is said
/// and tried again a while later: a host that stopped listening could never
/// be attached again.
fn next_server(socket: &OwnedSocket) -> OwnedSocket {
    loop {
        match accept(socket) {
            Ok(server) => return server,
            Err(error) if error.kind() == io::ErrorKind::ConnectionReset => {}
            Err(error) => {
                eprintln!("romacs-agent-host: accept: {error}");
                std::thread::sleep(ACCEPT_RETRY);
            }
        }
    }
}

/// Listen at the local SOCKET, or for stdio's one server (`--stdio`).
pub(crate) fn listen(socket: Option<&Path>) -> Result<Listener, String> {
    let Some(socket) = socket else { return listen_stdio() };
    listen_local(socket).map(Listener::Socket).map_err(|error| format!("{}: {error}", socket.display()))
}

/// The attachment on stdin and stdout, its writer started.
fn listen_stdio() -> Result<Listener, String> {
    let outgoing = Arc::new(Outgoing::default());
    if OUTGOING.set(outgoing.clone()).is_err() { return Err("stdio is attached once".into()); }
    let writing = outgoing.clone();
    std::thread::Builder::new().name("stdout".into()).spawn(move || writing.write_out(io::stdout().lock())).map_err(|e| e.to_string())?;
    Ok(Listener::Stdio(Mutex::new(Some(Stream::Stdio(outgoing)))))
}

/// A socket listening at PATH, replacing only one no one listens on. This
/// host holds its session's lock (`lock_session`), so what is there is an
/// ended host's, unless it answers. Anything that is no socket is left alone
/// and refuses the start.
fn listen_local(path: &Path) -> io::Result<OwnedSocket> {
    match std::fs::symlink_metadata(path) {
        Ok(_) if winsock::connect(path).is_ok() => return Err(io::Error::new(io::ErrorKind::AddrInUse, "is live")),
        Ok(_) if is_socket(path) => std::fs::remove_file(path)?,
        Ok(_) => return Err(io::Error::new(io::ErrorKind::AlreadyExists, "is there and is no socket")),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
    if let Some(parent) = path.parent() { std::fs::create_dir_all(parent)?; }
    bind(path)
}

/// Whether what is at PATH, not followed, is a local socket: a reparse point
/// of that kind, and no other (a link, a cloud file's stand-in).
#[expect(unsafe_code, reason = "std names no reparse point's kind but a link's")]
fn is_socket(path: &Path) -> bool {
    use std::os::windows::fs::OpenOptionsExt;
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_ATTRIBUTE_TAG_INFO, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_READ_ATTRIBUTES, FileAttributeTagInfo, GetFileInformationByHandleEx,
    };
    /// `IO_REPARSE_TAG_AF_UNIX`.
    const AF_UNIX_TAG: u32 = 0x8000_0023;
    let Ok(file) = std::fs::OpenOptions::new().access_mode(FILE_READ_ATTRIBUTES).custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT).open(path) else { return false };
    let mut tag = FILE_ATTRIBUTE_TAG_INFO::default();
    let Ok(size) = u32::try_from(size_of_val(&tag)) else { return false };
    // UNSAFE(std has no reparse tag: GetFileInformationByHandleEx is a system call)
    // SAFETY: FILE keeps its handle open; TAG is a live local of the size given, and of this class's type.
    unsafe { GetFileInformationByHandleEx(file.as_raw_handle(), FileAttributeTagInfo, (&raw mut tag).cast(), size) != 0 && tag.ReparseTag == AF_UNIX_TAG }
}

/// The most connections that wait to be taken.
const BACKLOG: i32 = 128;

/// A socket bound to PATH, listening.
#[expect(unsafe_code, reason = "an AF_UNIX listener: std's is unstable at the pinned toolchain")]
fn bind(path: &Path) -> io::Result<OwnedSocket> {
    use windows_sys::Win32::Networking::WinSock::{SOCKADDR, SOCKET_ERROR, bind, listen};
    let address = winsock::address(path)?;
    let socket = winsock::stream()?;
    // UNSAFE(std has no AF_UNIX socket at the pinned toolchain)
    // SAFETY: an open socket and ADDRESS, a live local of its own size.
    if unsafe { bind(winsock::raw(&socket), (&raw const address).cast::<SOCKADDR>(), winsock::ADDRESS_LENGTH) } == SOCKET_ERROR {
        return Err(winsock::last());
    }
    // UNSAFE(std has no AF_UNIX socket at the pinned toolchain)
    // SAFETY: the open socket just bound.
    if unsafe { listen(winsock::raw(&socket), BACKLOG) } == SOCKET_ERROR { return Err(winsock::last()); }
    Ok(socket)
}

/// A connection taken from the listening SOCKET, waited for, and inherited by
/// no process this host starts.
#[expect(unsafe_code, reason = "an AF_UNIX accept: std's own refuses the address's family")]
fn accept(socket: &OwnedSocket) -> io::Result<OwnedSocket> {
    use windows_sys::Win32::Networking::WinSock::{INVALID_SOCKET, accept};
    // UNSAFE(std's accept reads the peer's address, and refuses one that is not IP)
    // SAFETY: an open listening socket; no address is asked for.
    let raw = unsafe { accept(winsock::raw(socket), std::ptr::null_mut(), std::ptr::null_mut()) };
    if raw == INVALID_SOCKET { return Err(winsock::last()); }
    // UNSAFE(std's accept reads the peer's address, and refuses one that is not IP)
    // SAFETY: RAW was just made, is open, and nothing else owns it.
    let server = unsafe { OwnedSocket::from_raw_socket(raw as u64) };
    inherit_flag(raw as RawHandle, true)?;
    Ok(server)
}

/// The job that holds what this host started, for as long as it lives.
static HARNESS: OnceLock<OwnedHandle> = OnceLock::new();

/// Put this host in a job of its own, before it starts its harness, that
/// ends with it: whatever the harness leaves running then ends too, however
/// the host does, as a user unit's processes end with the unit. A process
/// may break away when it asks, as from the editor's jobs. Over stdio the
/// editor's job for this host is that job already (DETACHED false).
#[expect(unsafe_code, reason = "no crate in Cargo.lock makes a job object")]
pub(crate) fn own_harness(detached: bool) -> Result<(), String> {
    use windows_sys::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_BREAKAWAY_OK, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
        JobObjectExtendedLimitInformation, SetInformationJobObject,
    };
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    if !detached || HARNESS.get().is_some() { return Ok(()); }
    let failed = || format!("a job for the harness: {}", io::Error::last_os_error());
    // UNSAFE(std has no job objects)
    // SAFETY: an anonymous job with the default security, inherited by no one.
    let job = unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) };
    if job.is_null() { return Err(failed()); }
    // UNSAFE(std owns a handle only from a raw one)
    // SAFETY: the handle CreateJobObjectW returned, owned from here.
    let job = unsafe { OwnedHandle::from_raw_handle(job) };
    let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
    limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE | JOB_OBJECT_LIMIT_BREAKAWAY_OK;
    let size = u32::try_from(size_of_val(&limits)).map_err(|e| e.to_string())?;
    // UNSAFE(std has no job objects)
    // SAFETY: the job just made and a limit structure of the size given; then the job and this process's own pseudo-handle.
    let held = unsafe {
        SetInformationJobObject(job.as_raw_handle(), JobObjectExtendedLimitInformation, (&raw const limits).cast(), size) != 0
            && AssignProcessToJobObject(job.as_raw_handle(), GetCurrentProcess()) != 0
    };
    if !held { return Err(failed()); }
    // Kept open till this process ends, which closes it.
    let _ = HARNESS.set(job);
    Ok(())
}

/// Make DIR when it is missing. No access is set: the editor makes a
/// session's directory private (`set-file-modes`) before it starts the host,
/// and one made here has its parent's.
pub(crate) fn create_private(dir: &Path) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))
}

/// The harness's exit code, which Windows always gives.
pub(crate) fn exit_code(status: std::process::ExitStatus) -> i32 {
    status.code().unwrap_or(-1)
}

/// Wait while more than `QUEUED` bytes wait for the editor, unless it was let
/// go or the harness has ended. Called outside the host's lock.
pub(crate) fn throttle() {
    if let Some(outgoing) = OUTGOING.get() { outgoing.throttle(); }
}

/// The harness has ended: its last output is read without waiting.
pub(crate) fn harness_ended() {
    if let Some(outgoing) = OUTGOING.get() { outgoing.end_harness(); }
}

/// Let the socket go, so no server attaches to a host about to end; over
/// stdio write out what waits for the editor, `ATTACHED_WRITE` at most: the
/// exit is its last record.
pub(crate) fn close_endpoint(socket: Option<&Path>) {
    if let Some(socket) = socket { let _ = std::fs::remove_file(socket); }
    if let Some(outgoing) = OUTGOING.get() { outgoing.drain(super::ATTACHED_WRITE); }
}

/// Keep the editor's pipes, this host's standard handles, from every process
/// it starts. They came to it inheritable, and std starts a child with every
/// inheritable handle (`bInheritHandles`, no list): the harness, and whatever
/// it leaves running, would hold them, and the editor would see no end of a
/// host that has ended. The harness's own pipes and file std makes
/// inheritable for it alone. Run before any thread or child; a handle whose
/// flag cannot be cleared refuses the start.
pub(crate) fn keep_editor_pipes() -> Result<(), String> {
    let handles = [("stdin", io::stdin().as_raw_handle()), ("stdout", io::stdout().as_raw_handle()),
                   ("stderr", io::stderr().as_raw_handle())];
    for (name, handle) in handles {
        // No such handle was given: none to keep.
        if handle.is_null() || handle == windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE { continue; }
        match inherit_flag(handle, true) {
            Ok(false) => {}
            Ok(true) => return Err(format!("{name}: its handle stays inheritable")),
            Err(error) => return Err(format!("{name}: {error}")),
        }
    }
    Ok(())
}

/// Whether HANDLE is inherited by the processes this one starts, its flag
/// cleared first when CLEAR. Neither call closes, duplicates or owns HANDLE.
/// An error is Windows's own (`GetLastError`). Private: only this process's
/// own standard handles and the sockets it accepted are given to it.
#[expect(unsafe_code, reason = "no crate in Cargo.lock reads or clears a handle's inherit flag")]
fn inherit_flag(handle: RawHandle, clear: bool) -> io::Result<bool> {
    use windows_sys::Win32::Foundation::{GetHandleInformation, HANDLE_FLAG_INHERIT, SetHandleInformation};
    // SAFETY: changes only the flags of HANDLE, taken by value; one not open fails (ERROR_INVALID_HANDLE).
    // UNSAFE(std and windows-sys give no safe call that clears the inherit flag)
    if clear && unsafe { SetHandleInformation(handle, HANDLE_FLAG_INHERIT, 0) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let mut flags = 0;
    // SAFETY: writes one u32 to FLAGS, a live local; a HANDLE not open fails.
    // UNSAFE(std and windows-sys give no safe call that reads the inherit flag)
    if unsafe { GetHandleInformation(handle, &raw mut flags) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(flags & HANDLE_FLAG_INHERIT != 0)
}

#[cfg(test)]
#[path = "host_windows_tests.rs"]
mod tests;
