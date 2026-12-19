//! A connection over a named pipe, as the companions carry one: what they
//! use a `UnixStream` for on Unix. `romacs_record::pipe` makes and reaches the
//! pipe; here its bytes go, in blocking calls.
//!
//! The end is overlapped, as a plain one takes a read and a write in turn,
//! and a relay does both at once. So each call starts its operation, waits
//! for it, and returns only once the kernel is done with what it was given:
//! finished, timed out, or ended by another thread's `shutdown`.
//!
//! There is no half-close, and nothing here asks for one: a pipe's end is its
//! closing, and what was written before it is still read.
use std::io::{self, Read, Write};
use std::net::Shutdown;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;
use windows_sys::Win32::Foundation::{ERROR_BROKEN_PIPE, ERROR_IO_PENDING, ERROR_OPERATION_ABORTED, ERROR_PIPE_NOT_CONNECTED, HANDLE, WAIT_OBJECT_0, WAIT_TIMEOUT};
use windows_sys::Win32::Storage::FileSystem::{ReadFile, WriteFile};
use windows_sys::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};
use windows_sys::Win32::System::Threading::{CreateEventW, INFINITE, SetEvent, WaitForMultipleObjects};

/// The most one call reads or writes, as the editor's registry does: a
/// write's time limit is for this much.
const CHUNK: usize = 64 * 1024;

/// What a connection's clones share.
struct Ends {
    /// The pipe's end, until `shutdown` takes it. A call holds it too while
    /// it runs, so it closes once the last of them returned, and a clone
    /// nobody is using keeps nothing open.
    handle: Mutex<Option<Arc<OwnedHandle>>>,
    /// Set by `shutdown`.
    shut: OwnedHandle,
}

/// One end of a connection. A clone is the same end, with an event of its
/// own: one is read while another is written.
pub(crate) struct PipeStream {
    ends: Arc<Ends>,
    /// Set when the operation this clone started is over. One at a time, as
    /// starting one takes the clone for itself.
    done: OwnedHandle,
    /// How long a write of this clone's, and of those made of it, may take.
    pub(crate) write_timeout: Option<Duration>,
    /// How long a read of this clone's may take, in ms; 0 for ever. A test's
    /// alone: a server waits for its editor as long as it takes.
    #[cfg(test)]
    read_timeout: std::sync::atomic::AtomicU32,
}

/// How an operation ended.
enum Ended {
    Moved(usize),
    Shut,
    Late,
    Failed(i32),
}

impl PipeStream {
    /// HANDLE, a connected pipe's overlapped end.
    pub(crate) fn new(handle: OwnedHandle) -> io::Result<Self> {
        let ends = Ends { handle: Mutex::new(Some(Arc::new(handle))), shut: event()? };
        Ok(Self {
            ends: Arc::new(ends), done: event()?, write_timeout: None,
            #[cfg(test)]
            read_timeout: std::sync::atomic::AtomicU32::new(0),
        })
    }

    pub(crate) fn try_clone(&self) -> io::Result<Self> {
        Ok(Self {
            ends: self.ends.clone(), done: event()?, write_timeout: self.write_timeout,
            #[cfg(test)]
            read_timeout: std::sync::atomic::AtomicU32::new(self.read_timeout.load(std::sync::atomic::Ordering::Relaxed)),
        })
    }

    /// `UnixStream`'s of this name, so that a record missing fails a test and
    /// never hangs it.
    #[cfg(test)]
    #[expect(clippy::unnecessary_wraps, reason = "Unix's, which can fail")]
    pub(crate) fn set_read_timeout(&self, timeout: Option<Duration>) -> io::Result<()> {
        let millis = timeout.map_or(0, |timeout| u32::try_from(timeout.as_millis()).unwrap_or(u32::MAX));
        self.read_timeout.store(millis, std::sync::atomic::Ordering::Relaxed);
        Ok(())
    }

    /// How long a read waits.
    #[cfg_attr(not(test), expect(clippy::unused_self, reason = "for ever, but in a test"))]
    fn reading(&self) -> Option<Duration> {
        #[cfg(test)]
        return Some(self.read_timeout.load(std::sync::atomic::Ordering::Relaxed)).filter(|&millis| millis != 0).map(|millis| Duration::from_millis(millis.into()));
        #[cfg(not(test))]
        None
    }

    /// Both ends of one connection, as `UnixStream`'s of this name.
    #[cfg(test)]
    pub(crate) fn pair() -> io::Result<(Self, Self)> {
        static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let file = std::env::temp_dir().join(format!("romacs-pair-{}-{}", std::process::id(), NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)));
        let (server, ours) = romacs_record::pipe::Server::new()?;
        server.publish(&file)?;
        let theirs = romacs_record::pipe::connect(&file, Duration::from_secs(5));
        std::fs::remove_file(&file)?;
        Ok((Self::new(ours)?, Self::new(theirs?)?))
    }

    /// End the connection, for the peer too, whatever clones there are: a
    /// call under way in any of them returns.
    ///
    /// # Errors
    /// A half-close, which a pipe has none of; Windows's.
    #[expect(unsafe_code, reason = "std has no event")]
    pub(crate) fn shutdown(&self, how: Shutdown) -> io::Result<()> {
        if how != Shutdown::Both { return Err(io::Error::new(io::ErrorKind::Unsupported, "a pipe's connection ends both ways at once")); }
        drop(self.ends.handle.lock().unwrap_or_else(PoisonError::into_inner).take());
        // UNSAFE(std has no event)
        // SAFETY: an open event of this connection's own.
        if unsafe { SetEvent(self.ends.shut.as_raw_handle()) } == 0 { Err(io::Error::last_os_error()) } else { Ok(()) }
    }

    /// START an operation on the end, given its handle and its place, and
    /// wait WITHIN for it. What START gives the kernel is the caller's until
    /// this returns, and no longer the kernel's then.
    #[expect(unsafe_code, reason = "std has no overlapped reads or writes")]
    fn run(&mut self, within: Option<Duration>, start: impl FnOnce(HANDLE, *mut OVERLAPPED) -> i32) -> Ended {
        let Some(held) = self.ends.handle.lock().unwrap_or_else(PoisonError::into_inner).clone() else { return Ended::Shut };
        let handle = held.as_raw_handle();
        let mut place = OVERLAPPED { hEvent: self.done.as_raw_handle(), ..OVERLAPPED::default() };
        // One pointer throughout: the kernel writes behind it.
        let overlapped = &raw mut place;
        let mut cut = None;
        if start(handle, overlapped) == 0 {
            let code = last();
            if code != ERROR_IO_PENDING.cast_signed() { return Ended::Failed(code); }
            let either = [self.done.as_raw_handle(), self.ends.shut.as_raw_handle()];
            let millis = within.map_or(INFINITE, |within| u32::try_from(within.as_millis()).unwrap_or(INFINITE - 1));
            // UNSAFE(std has no wait on two handles)
            // SAFETY: two open events, in an array that outlives the call.
            let woken = unsafe { WaitForMultipleObjects(2, either.as_ptr(), 0, millis) };
            if woken != WAIT_OBJECT_0 {
                cut = Some(if woken == WAIT_OBJECT_0 + 1 { Ended::Shut } else if woken == WAIT_TIMEOUT { Ended::Late } else { Ended::Failed(last()) });
                // UNSAFE(std has no overlapped reads or writes)
                // SAFETY: the operation started above, on the handle it was started on.
                unsafe { CancelIoEx(handle, overlapped) };
            }
        }
        let mut moved = 0;
        // Waited for, cancelled or not: its place and its bytes are the kernel's until then.
        // UNSAFE(std has no overlapped reads or writes)
        // SAFETY: the operation started above, on an open handle, its event its own; MOVED is a live local.
        if unsafe { GetOverlappedResult(handle, overlapped, &raw mut moved, 1) } != 0 { return Ended::Moved(moved as usize); }
        match last() {
            code if code == ERROR_OPERATION_ABORTED.cast_signed() => cut.unwrap_or(Ended::Failed(code)),
            code => Ended::Failed(code),
        }
    }
}

/// The calling thread's last error.
fn last() -> i32 {
    io::Error::last_os_error().raw_os_error().unwrap_or(0)
}

/// An event that stays set until the next operation clears it.
#[expect(unsafe_code, reason = "std has no event")]
pub(crate) fn event() -> io::Result<OwnedHandle> {
    // UNSAFE(std has no event)
    // SAFETY: no name and no security attributes: this process's alone, inherited by no child.
    let made = unsafe { CreateEventW(std::ptr::null(), 1, 0, std::ptr::null()) };
    if made.is_null() { return Err(io::Error::last_os_error()); }
    // UNSAFE(std owns a handle only from a raw one)
    // SAFETY: the handle CreateEventW returned, owned from here.
    Ok(unsafe { OwnedHandle::from_raw_handle(made) })
}

impl Read for PipeStream {
    #[expect(unsafe_code, reason = "std has no overlapped reads")]
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let (at, room) = (buf.as_mut_ptr(), u32::try_from(buf.len().min(CHUNK)).unwrap_or(0));
        if room == 0 { return Ok(0); }
        loop {
            // UNSAFE(std has no overlapped reads)
            // SAFETY: ROOM bytes of BUF, which `run` does not outlast; an open overlapped handle and its operation's place.
            match self.run(self.reading(), |handle, place| unsafe { ReadFile(handle, at, room, std::ptr::null_mut(), place) }) {
                // A peer's empty write is no end.
                Ended::Moved(0) => {}
                Ended::Moved(read) => return Ok(read),
                Ended::Shut => return Ok(0),
                Ended::Failed(code) if [ERROR_BROKEN_PIPE, ERROR_PIPE_NOT_CONNECTED].contains(&code.cast_unsigned()) => return Ok(0),
                Ended::Failed(code) => return Err(io::Error::from_raw_os_error(code)),
                Ended::Late => return Err(io::ErrorKind::TimedOut.into()),
            }
        }
    }
}

impl Write for PipeStream {
    #[expect(unsafe_code, reason = "std has no overlapped writes")]
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let (at, size) = (buf.as_ptr(), u32::try_from(buf.len().min(CHUNK)).unwrap_or(0));
        if size == 0 { return Ok(0); }
        // UNSAFE(std has no overlapped writes)
        // SAFETY: SIZE bytes of BUF, only read, which `run` does not outlast; an open overlapped handle and its operation's place.
        match self.run(self.write_timeout, |handle, place| unsafe { WriteFile(handle, at, size, std::ptr::null_mut(), place) }) {
            Ended::Moved(written) => Ok(written),
            Ended::Shut => Err(io::ErrorKind::BrokenPipe.into()),
            Ended::Failed(code) => Err(io::Error::from_raw_os_error(code)),
            Ended::Late => Err(io::ErrorKind::TimedOut.into()),
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
