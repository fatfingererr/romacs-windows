//! The wait registry's sockets, a part of `registry`: a connection's
//! reading source and its writing one, which share the socket, and a
//! listener with one accept in flight at a time. What has not been accepted
//! waits in the listener's own queue (its backlog), never in Romacs's
//! memory: one connection at most is taken ahead of `accept`.
#[expect(clippy::wildcard_imports, reason = "a part of the registry, kept apart for its length")]
use super::*;
use std::sync::Arc;
use windows_sys::Win32::Foundation::ERROR_NETNAME_DELETED;
use windows_sys::Win32::Networking::WinSock::{WSAECONNRESET, WSAENOBUFS};

/// Where a listener's connections come from, and those taken and waiting for
/// `accept`: a socket, one connection at most, the others in the system's
/// queue; or a pipe (`registry_pipe.rs`).
pub(super) enum Listening {
    Socket { socket: OwnedSocket, accept: socket::AcceptFn, ready: Option<OwnedSocket> },
    Pipe(pipes::Instances),
}

impl Listening {
    /// Whether a connection waits for `accept`.
    pub(super) fn ready(&self) -> bool {
        match self {
            Self::Socket { ready, .. } => ready.is_some(),
            Self::Pipe(instances) => instances.ready(),
        }
    }

    /// The listener has ended: what its accept runs on, to cancel it. The
    /// connections nobody took close now.
    pub(super) fn ended(self) -> Io {
        match self {
            Self::Socket { socket, .. } => Io::Socket(Arc::new(socket)),
            Self::Pipe(instances) => instances.ended(),
        }
    }
}

/// How many accepts in a row may meet a connection its client already
/// reset: past them the listener reports a failure once (`accept`) and
/// starts anew, never left with no accept in flight unseen.
const RESETS: usize = 8;

/// How long after a failure was told the next is: a cause that stays (no
/// memory, no handle left) fails every accept at once, and a wait that
/// answered each would spin with no client there.
const RETRY: Duration = Duration::from_secs(1);

/// Whether a listener whose last failure was TOLD then may tell another.
pub(super) fn pause_over(told: Option<Instant>) -> bool { told.is_none_or(|told| told.elapsed() >= RETRY) }

/// When listener KEY's failure, held back, is to be told: a time past by now
/// too, so a pause that ends between two looks is waited for no longer.
pub(super) fn held_back(inner: &mut Inner, key: SourceKey) -> Option<Instant> {
    match source(inner, key) {
        Some(Source::Listener { failed: Some(_), told, .. }) => told.map(|told| told + RETRY),
        _ => None,
    }
}

impl Registry {
    pub(super) fn add_socket(&self, socket: OwnedSocket) -> io::Result<SourceKey> {
        self.associate(socket::raw(&socket) as HANDLE)?;
        self.add(Source::Reader { handle: Io::Socket(Arc::new(socket)), ahead: Vec::new(), reading: Reading::Open, pending: None })
    }

    pub(super) fn socket_writer(&self, key: SourceKey) -> io::Result<SourceKey> {
        let mut inner = lock(&self.shared);
        let handle = match source(&mut inner, key) {
            None => return Err(gone()),
            Some(Source::Reader { handle, .. }) => handle.other_way(),
            Some(_) => None,
        };
        let handle = handle.ok_or_else(|| crate::host::unavailable("Duplicating a wait source is"))?;
        Self::insert(&mut inner, Source::Writer { handle, pending: None, broken: None, shut: false })
    }

    pub(super) fn half_closes(&self, key: SourceKey) -> bool {
        !matches!(source(&mut lock(&self.shared), key), Some(Source::Writer { handle: Io::Duplex(_), .. }))
    }

    pub(super) fn shut_write(&self, key: SourceKey) {
        if let Some(Source::Writer { handle: Io::Socket(socket), pending, shut, .. }) = source(&mut lock(&self.shared), key) {
            if pending.is_some() { *shut = true; } else { socket::shutdown_send(socket); }
        }
    }

    pub(super) fn add_listener(&self, socket: OwnedSocket) -> io::Result<SourceKey> {
        let accept = socket::accept_fn(&socket)?;
        self.associate(socket::raw(&socket) as HANDLE)?;
        let mut inner = lock(&self.shared);
        let key = Self::insert(&mut inner, Source::Listener { at: Listening::Socket { socket, accept, ready: None }, pending: None, failed: None, told: None })?;
        start_accept(&mut inner, key);
        Ok(key)
    }

    pub(super) fn accept(&self, key: SourceKey) -> io::Result<SourceKey> {
        let taken = {
            let mut inner = lock(&self.shared);
            let taken = match source(&mut inner, key) {
                // A failure is told once, as Linux's `accept4` tells it, and the listener accepts anew.
                Some(Source::Listener { failed: failed @ Some(_), told, .. }) => {
                    let code = failed.take().unwrap_or(0);
                    *told = Some(Instant::now());
                    start_accept(&mut inner, key);
                    return Err(io::Error::from_raw_os_error(code));
                }
                Some(Source::Listener { at: Listening::Socket { socket, ready, .. }, .. }) => ready.take().map(|connection| (socket::accepted(&connection, socket), connection)),
                Some(Source::Listener { at: Listening::Pipe(instances), .. }) => {
                    let Some(connection) = instances.take() else { return Err(would_block()) };
                    start_accept(&mut inner, key);
                    drop(inner);
                    return self.add_came(connection);
                }
                None => return Err(gone()),
                Some(_) => return Err(io::Error::from(io::ErrorKind::InvalidInput)),
            };
            start_accept(&mut inner, key);
            taken
        };
        let Some((made, connection)) = taken else { return Err(would_block()) };
        made?;
        self.add_socket(connection)
    }
}

impl Registry {
    pub(super) fn socket_name(&self, key: SourceKey, local: bool) -> io::Result<String> {
        match source(&mut lock(&self.shared), key) {
            Some(Source::Reader { handle: Io::Socket(socket), .. } | Source::Writer { handle: Io::Socket(socket), .. }) => socket::name(socket, local),
            Some(Source::Listener { at: Listening::Socket { socket, .. }, .. }) => socket::name(socket, local),
            // A pipe's ends have no names of their own, as an unnamed socket's.
            Some(Source::Reader { handle: Io::Duplex(_), .. } | Source::Writer { handle: Io::Duplex(_), .. }) => Ok(String::new()),
            None => Err(gone()),
            Some(_) => Err(io::Error::from(io::ErrorKind::InvalidInput)),
        }
    }
}

/// The registry made already, or the error of a key no source holds.
fn made() -> io::Result<&'static Registry> {
    REGISTRY.get().and_then(|r| r.as_ref().ok()).ok_or_else(gone)
}

/// Register SOCKET, a connected one, as a reading source: its first read
/// ahead starts now. Its writing source is [`socket_writer`]'s.
// HOST(acquisition): makes a wait source of a socket
pub(crate) fn add_socket(socket: OwnedSocket) -> io::Result<SourceKey> {
    registry()?.add_socket(socket)
}

/// A writing source of the socket, or the pipe both ways, reading source KEY
/// reads, as `dup(2)` gives Linux a socket's second descriptor: it closes once both
/// sources are closed and their writes done.
// HOST(acquisition): makes a wait source of a socket
pub(crate) fn socket_writer(key: SourceKey) -> io::Result<SourceKey> {
    made()?.socket_writer(key)
}

/// The peer of writing source KEY sees the end of its data, once the write
/// in flight is done, as `shutdown(SHUT_WR)` gives it on Linux. Nothing for
/// a pipe's writer, whose end is its close.
// HOST(escape): the peer sees the end of the data
pub(crate) fn shut_write(key: SourceKey) {
    if let Ok(registry) = made() { registry.shut_write(key); }
}

/// Whether writing source KEY can end its data and go on reading, as a socket
/// can ([`shut_write`]): a pipe that goes both ways ends both at once.
// HOST(pure): reads a kind in memory
pub(crate) fn half_closes(key: SourceKey) -> bool {
    made().map_or(true, |registry| registry.half_closes(key))
}

/// The name KEY's socket is bound to (LOCAL), or its peer's: empty when it
/// has none. Windows's own form, backslashed.
// HOST(pure): a socket's address
pub(crate) fn socket_name(key: SourceKey, local: bool) -> io::Result<String> {
    made()?.socket_name(key, local)
}

/// Register SOCKET, listening: readable once a connection is accepted. Its
/// first accept starts now.
// HOST(acquisition): makes a wait source of a listening socket
pub(crate) fn add_listener(socket: OwnedSocket) -> io::Result<SourceKey> {
    registry()?.add_listener(socket)
}

/// The connection listener KEY accepted, registered as a reading source,
/// and its next accept started; "would block" (C's `EAGAIN`) while none has
/// come.
///
/// # Errors
/// "Would block"; the listener's failure (Winsock's number); a key no
/// listener holds.
// HOST(take): a connection a listener accepted
pub(crate) fn accept(key: SourceKey) -> io::Result<SourceKey> {
    made()?.accept(key)
}

/// Start KEY's next accept, when none is in flight, none waits to be taken
/// and the listener has not failed. One its client reset before it came is
/// passed over for the next, `RESETS` in a row at most; any other failure,
/// or one reset more, is the listener's, told once by `accept`.
pub(super) fn start_accept(inner: &mut Inner, key: SourceKey) {
    if let Some(Source::Listener { at: Listening::Pipe(_), .. }) = source(inner, key) { return pipes::start(inner, key); }
    for attempt in 0..=RESETS {
        let Some(Source::Listener { at: Listening::Socket { socket, accept, ready }, pending, failed, .. }) = source(inner, key) else { return };
        if pending.is_some() || ready.is_some() || failed.is_some() { return; }
        let into = match socket::accepting() {
            Ok(into) => into,
            Err(error) => {
                *failed = Some(error.raw_os_error().unwrap_or(WSAENOBUFS));
                return;
            }
        };
        let room = 2 * socket::ADDRESS_ROOM as usize;
        let op = Box::into_raw(Box::new(Op { overlapped: OVERLAPPED::default(), key, buf: vec![0; room], socket: Some(into) }));
        // UNSAFE(std has no AF_UNIX socket at the pinned toolchain; AcceptEx is reached through WSAIoctl)
        // SAFETY: OP, its buffer and the socket it holds stay alive, the
        // registry's, until the completion is dequeued.
        let started = unsafe {
            match &(*op).socket {
                Some(into) => socket::start_accept(*accept, socket, into, (*op).buf.as_mut_ptr(), &raw mut (*op).overlapped),
                None => Err(WSAENOBUFS),
            }
        };
        match started {
            Ok(()) => {
                *pending = Some(Pending(op));
                return;
            }
            Err(code) => {
                // UNSAFE(the kernel writes an overlapped operation until its completion, which no owner type expresses)
                // SAFETY: failed with an error status: no completion will come.
                drop(unsafe { Box::from_raw(op) });
                if code != WSAECONNRESET || attempt == RESETS {
                    *failed = Some(code);
                    return;
                }
            }
        }
    }
}

/// KEY's accept OP finished: its connection waits to be taken, or one its
/// client reset is passed over; any other failure is the listener's. The
/// next accept starts once this one is taken.
pub(super) fn accepted(inner: &mut Inner, key: SourceKey, op: *mut Op) {
    if let Some(Source::Listener { at: Listening::Pipe(_), .. }) = source(inner, key) { return pipes::came(inner, key, op); }
    let Some(Source::Listener { at: Listening::Socket { socket, ready, .. }, pending, failed, .. }) = source(inner, key) else { return };
    *pending = None;
    // UNSAFE(std has no AF_UNIX socket at the pinned toolchain; an overlapped call's outcome is Winsock's)
    // SAFETY: the kernel is done with OP, which was started on SOCKET.
    let outcome = unsafe { socket::outcome(socket, &raw const (*op).overlapped) };
    // UNSAFE(the kernel writes an overlapped operation until its completion, which no owner type expresses)
    // SAFETY: done: freed here, the socket it accepted into taken first.
    let mut op = unsafe { Box::from_raw(op) };
    match outcome {
        Ok(_) => *ready = op.socket.take(),
        Err(code) if code == WSAECONNRESET || code == ERROR_NETNAME_DELETED.cast_signed() => {}
        Err(code) => *failed = Some(code),
    }
    drop(op);
    start_accept(inner, key);
}

#[cfg(test)]
#[path = "registry_listen_tests.rs"]
pub(super) mod tests;
