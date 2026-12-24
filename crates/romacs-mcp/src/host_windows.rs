//! The supervisor's transport on Windows, in place of `host.rs`'s socket, and
//! what ends its harness. What a server and the host say, journal and replay
//! are `host.rs`'s, but for one line more; this file carries the bytes. Two
//! ways, as `CONTRACT.md`'s supervision has:
//!
//! - `detached`: `--socket`, a named pipe found through the file it names, which
//!   any server of this user's attaches over, one after another, as over the
//!   socket on Unix (`listen_local`). The host outlives
//!   them, so what it started is its own to end: they are in a job of its own
//!   (`own_harness`), which ends with it, as a user unit's processes do.
//! - `child`: `--stdio`. Its one server is the editor that started it, on the
//!   host's own stdin and stdout, and it ends with that editor. What it
//!   started is in a job of its own too, nested in the editor's, so it ends
//!   when the host does, even a host that ends by itself.
//!
//! The line more: `{"stop":true}`, a connection's one line, ends the harness,
//! for an editor that cannot signal the host (a pid is no authority over a
//! process here): its stdin is closed, it is ended when that does not end it
//! (`STOP_GRACE`), and its exit is journaled as any other. It needs no
//! attachment, as that one may be busy with a line the harness does not read,
//! or another's; over stdio, the one connection there is, it is a line of it.
//!
//! Over stdio:
//!
//! - A pipe's write blocks at most `ATTACHED_WRITE`, then its server is let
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
#[path = "pipe_stream.rs"]
mod pipe_stream;

use pipe_stream::PipeStream;
use romacs_record::pipe;
use std::collections::VecDeque;
use std::io::{self, Read, Write};
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle, RawHandle};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ExitStatus};
use std::sync::atomic::{AtomicBool, Ordering};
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
    /// One over the pipe.
    Pipe(PipeStream),
}

impl Stream {
    /// How long a write may block; a queued one never does.
    #[expect(clippy::unnecessary_wraps, reason = "Unix's, which can fail")]
    pub(crate) fn set_write_timeout(&mut self, timeout: Option<Duration>) -> io::Result<()> {
        if let Self::Pipe(stream) = self { stream.write_timeout = timeout; }
        Ok(())
    }

    pub(crate) fn try_clone(&self) -> io::Result<Self> {
        match self {
            Self::Stdio(outgoing) => Ok(Self::Stdio(outgoing.clone())),
            Self::Pipe(stream) => stream.try_clone().map(Self::Pipe),
        }
    }

    /// Both ends of one connection over a pipe, for `host.rs`'s tests.
    #[cfg(test)]
    pub(crate) fn pair() -> io::Result<(Self, Self)> {
        PipeStream::pair().map(|(server, ours)| (Self::Pipe(server), Self::Pipe(ours)))
    }

    #[cfg(test)]
    pub(crate) fn set_read_timeout(&self, timeout: Option<Duration>) -> io::Result<()> {
        if let Self::Pipe(stream) = self { stream.set_read_timeout(timeout) } else { Ok(()) }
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
            Self::Pipe(stream) => stream.shutdown(how),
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
            Self::Pipe(stream) => stream.write(buf),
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
            Self::Pipe(stream) => stream.read(buf),
        }
    }
}

/// Where servers attach, and the stop any of them may ask for.
pub(crate) struct Listener {
    ends: Ends,
    pub(crate) stop: Arc<Stop>,
}

pub(crate) enum Ends {
    /// stdio's one attachment, taken once.
    Stdio(Mutex<Option<Stream>>),
    Pipe(Attaching),
}

/// A pipe's server, and the instance that waits for the next client.
pub(crate) struct Attaching {
    server: pipe::Server,
    waiting: Mutex<OwnedHandle>,
}

impl Listener {
    /// Each server as it comes: stdio's one, or the pipe's, for ever.
    pub(crate) fn incoming(&self) -> impl Iterator<Item = io::Result<Stream>> + '_ {
        std::iter::from_fn(move || match &self.ends {
            Ends::Stdio(one) => one.lock().unwrap_or_else(PoisonError::into_inner).take().map(Ok),
            Ends::Pipe(attaching) => Some(Ok(Stream::Pipe(attaching.next_server()))),
        })
    }
}

/// How long the listener waits after it could not take a connection.
const ACCEPT_RETRY: Duration = Duration::from_secs(1);

impl Attaching {
    /// The next connection. A failure (no memory, no handles) is said and
    /// tried again a while later: a host that stopped listening could never
    /// be attached again.
    fn next_server(&self) -> PipeStream {
        loop {
            match self.accept() {
                Ok(server) => return server,
                Err(error) => {
                    eprintln!("romacs-agent-host: accept: {error}");
                    std::thread::sleep(ACCEPT_RETRY);
                }
            }
        }
    }

    /// The next client, waited for. One that came, wrote a line and left
    /// before it was looked at is one too: its line is still to be read, and
    /// a stop is asked for so. A client is given away only once the next
    /// instance is there, so the pipe's name is never free: while none can be
    /// made the client stays, and is found here again.
    #[expect(unsafe_code, reason = "std has no overlapped wait for a pipe's client")]
    fn accept(&self) -> io::Result<PipeStream> {
        use windows_sys::Win32::System::IO::{GetOverlappedResult, OVERLAPPED};
        let mut waiting = self.waiting.lock().unwrap_or_else(PoisonError::into_inner);
        let done = pipe_stream::event()?;
        let mut place = OVERLAPPED { hEvent: done.as_raw_handle(), ..OVERLAPPED::default() };
        let overlapped = &raw mut place;
        // UNSAFE(std has no named pipe)
        // SAFETY: an operation in flight is waited for below, before its place goes.
        if !unsafe { pipe::await_client(&waiting, overlapped) }? {
            let mut none = 0;
            // UNSAFE(std has no overlapped wait for a pipe's client)
            // SAFETY: the operation started above, on an open handle, its event its own; NONE is a live local.
            if unsafe { GetOverlappedResult(waiting.as_raw_handle(), overlapped, &raw mut none, 1) } == 0 { return Err(io::Error::last_os_error()); }
        }
        let next = self.server.instance()?;
        PipeStream::new(std::mem::replace(&mut *waiting, next))
    }
}

/// Listen at the endpoint SOCKET is to be the file of, or for stdio's one
/// server (`--stdio`). First the host keeps what is its own from the harness
/// it is to start (`keep_editor_pipes`), and that harness in its job.
pub(crate) fn listen(socket: &Option<PathBuf>) -> Result<Listener, String> {
    keep_editor_pipes()?;
    // Over stdio the editor's job still ends everything when the editor ends
    // this host: a job of its own refused is reported, and the host goes on.
    match own_harness() {
        Err(error) if socket.is_none() => eprintln!("romacs-agent-host: {error}; what the harness leaves ends with the editor's job"),
        held => held?,
    }
    listen_at(socket.as_deref())
}

fn listen_at(socket: Option<&Path>) -> Result<Listener, String> {
    let ends = match socket {
        None => listen_stdio()?,
        Some(socket) => listen_local(socket).map(Ends::Pipe).map_err(|error| format!("{}: {error}", socket.display()))?,
    };
    Ok(Listener { ends, stop: Arc::default() })
}

/// The attachment on stdin and stdout, its writer started.
fn listen_stdio() -> Result<Ends, String> {
    let outgoing = Arc::new(Outgoing::default());
    if OUTGOING.set(outgoing.clone()).is_err() { return Err("stdio is attached once".into()); }
    let writing = outgoing.clone();
    std::thread::Builder::new().name("stdout".into()).spawn(move || writing.write_out(io::stdout().lock())).map_err(|e| e.to_string())?;
    Ok(Ends::Stdio(Mutex::new(Some(Stream::Stdio(outgoing)))))
}

/// A pipe listening, PATH its file, replacing only a file whose server is
/// gone. This host holds its session's lock (`lock_session`), so what is
/// there is an ended host's, unless it answers: an ended one's name may be
/// another program's by now, which is then no host of this session's.
/// Anything that is no endpoint's file is left alone and refuses the start.
fn listen_local(path: &Path) -> io::Result<Attaching> {
    let live = || io::Error::new(io::ErrorKind::AddrInUse, "is live");
    match pipe::connect(path, Duration::ZERO) {
        Ok(_) => return Err(live()),
        Err(error) if error.raw_os_error() == Some(pipe::BUSY) => return Err(live()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(_) if pipe::is_endpoint(path) => std::fs::remove_file(path)?,
        Err(error) if std::fs::symlink_metadata(path).is_err() => return Err(error),
        Err(_) => return Err(io::Error::new(io::ErrorKind::AlreadyExists, "is there and is no endpoint's file")),
    }
    if let Some(parent) = path.parent() { std::fs::create_dir_all(parent)?; }
    let (server, first) = pipe::Server::new()?;
    server.publish(path)?;
    Ok(Attaching { server, waiting: Mutex::new(first) })
}

/// How often the host looks at its harness and its session's directory.
pub(crate) const WATCH: Duration = Duration::from_millis(250);

/// How long a harness asked to stop has to end by itself, its stdin closed,
/// before it is ended.
const STOP_GRACE: Duration = Duration::from_secs(2);

/// A stop asked for. Kept apart from the host's `Shared`, whose lock a
/// journal that cannot be written holds while it tries again: neither that,
/// nor a line the harness does not read, holds up a stop.
#[derive(Default)]
pub(crate) struct Stop(AtomicBool);

impl Stop {
    pub(crate) fn ask(&self) {
        self.0.store(true, Ordering::Release);
    }
}

/// Whether REQUEST asks to end the harness.
pub(crate) fn is_stop(request: &serde_json::Value) -> bool {
    request.get("stop").and_then(serde_json::Value::as_bool) == Some(true)
}

/// The harness's exit status, as `host.rs`'s of this name: one whose session's
/// directory was removed is ended. One asked to STOP has `STOP_GRACE` to end,
/// its STDIN closed, unless a writer holds that (blocked on a harness that
/// reads nothing): then it is ended when its grace is over.
pub(crate) fn wait_while_kept(child: &mut Child, dir: &Path, stop: &Stop, stdin: &Mutex<Option<ChildStdin>>) -> Result<ExitStatus, String> {
    let mut stopping: Option<Instant> = None;
    loop {
        if let Some(status) = child.try_wait().map_err(|e| e.to_string())? { return Ok(status); }
        // Gone only when it is confirmed gone: an error reading it (a
        // moment's I/O trouble) is no end of the session.
        if std::fs::metadata(dir).is_err_and(|error| error.kind() == std::io::ErrorKind::NotFound) {
            let _ = child.kill();
        }
        match stopping {
            Some(since) if since.elapsed() >= STOP_GRACE => { let _ = child.kill(); }
            None if stop.0.load(Ordering::Acquire) => {
                if let Ok(mut stdin) = stdin.try_lock() { drop(stdin.take()); }
                stopping = Some(Instant::now());
            }
            _ => {}
        }
        std::thread::sleep(WATCH);
    }
}

/// The job that holds what this host started, for as long as it lives.
static HARNESS: OnceLock<OwnedHandle> = OnceLock::new();

/// Put this host in a job of its own, before it starts its harness, that
/// ends with it: whatever the harness leaves running then ends too, however
/// the host does, as a user unit's processes end with the unit. A process
/// may break away when it asks, as from the editor's jobs. Over stdio too:
/// the editor lets its job for this host go once the host ends by itself
/// (`children::ended`), so that job alone would leave the harness's
/// leftovers running. Windows nests this one in the editor's, which still
/// ends everything when the editor ends the host.
#[expect(unsafe_code, reason = "no crate in Cargo.lock makes a job object")]
fn own_harness() -> Result<(), String> {
    use windows_sys::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_BREAKAWAY_OK, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
        JobObjectExtendedLimitInformation, SetInformationJobObject,
    };
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    if HARNESS.get().is_some() { return Ok(()); }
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

/// Wait while more than `QUEUED` bytes wait for the editor, unless it was let
/// go or the harness has ended. Called outside the host's lock.
pub(crate) fn throttle() {
    if let Some(outgoing) = OUTGOING.get() { outgoing.throttle(); }
}

/// The harness has ended: its last output is read without waiting.
pub(crate) fn harness_ended() {
    if let Some(outgoing) = OUTGOING.get() { outgoing.end_harness(); }
}

/// Cut the journal PATH back to LENGTH bytes. Its own handle only appends,
/// which is no right to cut on Windows, so another does.
pub(crate) fn cut(path: &Path, length: u64) -> io::Result<()> {
    std::fs::OpenOptions::new().write(true).open(path)?.set_len(length)
}

/// Take the endpoint's file away, so no server attaches to a host about to end; over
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
fn keep_editor_pipes() -> Result<(), String> {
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
/// own standard handles are given to it.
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
