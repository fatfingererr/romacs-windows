//! The wait registry's named pipes that go both ways, a part of `registry`:
//! a connection, and a listener. `romacs_record::pipe` makes and reaches the
//! pipe; a connection is read and written as any source here.
//!
//! A pipe has no queue of connections of its own: a client takes a waiting
//! instance, and finds the pipe busy when there is none. So the reactor
//! makes the next instance as soon as one is taken, and the connections wait
//! here for `accept`, [`QUEUE`] of them at most. Past that the instance that
//! waits takes one more client, which nobody accepts yet, and no other
//! instance is made: further clients find it busy until Lisp takes one.
//! Nothing is read of a connection before it is taken.
//!
//! One instance at least is always the listener's: a connection joins the
//! queue only once its successor is there. So the pipe's name is never free
//! while its listener lives, and no other program can serve it.
#[expect(clippy::wildcard_imports, reason = "a part of the registry, kept apart for its length")]
use super::*;
use listen::Listening;
use romacs_record::pipe::{Server, await_client};
use std::collections::VecDeque;
use windows_sys::Win32::Foundation::ERROR_NOT_ENOUGH_MEMORY;
use windows_sys::Win32::System::IO::GetOverlappedResult;

/// The connections that wait for `accept` here at most, one more at the
/// instance that waits: what a busy evaluator leaves. More find the pipe
/// busy, and try again.
pub(super) const QUEUE: usize = 16;

/// A pipe's instances: the one its accept runs on, and those taken.
pub(super) struct Instances {
    server: Server,
    /// The port each new instance's operations complete on.
    port: usize,
    /// Waits for the next client; or holds one that came, while no
    /// successor can be made (the listener has `failed`).
    waiting: OwnedHandle,
    ready: VecDeque<OwnedHandle>,
}

impl Instances {
    pub(super) fn ready(&self) -> bool { !self.ready.is_empty() }

    pub(super) fn take(&mut self) -> Option<OwnedHandle> { self.ready.pop_front() }

    pub(super) fn ended(self) -> Io { Io::Duplex(Arc::new(self.waiting)) }

    /// Another instance in the place of the waiting one, which it gives.
    fn succeed(&mut self) -> Result<OwnedHandle, i32> {
        let number = |error: io::Error| error.raw_os_error().unwrap_or(ERROR_NOT_ENOUGH_MEMORY.cast_signed());
        let next = self.server.instance().map_err(number)?;
        associate(self.port, next.as_raw_handle()).map_err(number)?;
        Ok(std::mem::replace(&mut self.waiting, next))
    }

    /// The waiting instance has its client: queued once it has a successor.
    fn queue(&mut self) -> Result<(), i32> {
        let connection = self.succeed()?;
        self.ready.push_back(connection);
        Ok(())
    }
}

impl Registry {
    /// CONNECTION, a listener's: on the port since it was made.
    pub(super) fn add_came(&self, connection: OwnedHandle) -> io::Result<SourceKey> {
        self.add(Source::Reader { handle: Io::Duplex(Arc::new(connection)), ahead: Vec::new(), reading: Reading::Open, pending: None })
    }

    pub(super) fn add_pipe(&self, connection: OwnedHandle) -> io::Result<SourceKey> {
        self.associate(connection.as_raw_handle())?;
        self.add_came(connection)
    }

    pub(super) fn add_pipe_listener(&self, server: Server, first: OwnedHandle) -> io::Result<SourceKey> {
        self.associate(first.as_raw_handle())?;
        let instances = Instances { server, port: self.shared.port, waiting: first, ready: VecDeque::new() };
        let mut inner = lock(&self.shared);
        let key = Self::insert(&mut inner, Source::Listener { at: Listening::Pipe(instances), pending: None, failed: None, told: None })?;
        start(&mut inner, key);
        Ok(key)
    }
}

/// Start KEY's accept, when none is in flight, the queue has room and the
/// listener has not failed. A client that is here already, one that wrote and
/// left too, is queued where it is found.
pub(super) fn start(inner: &mut Inner, key: SourceKey) {
    loop {
        let Some(Source::Listener { at: Listening::Pipe(instances), pending, failed, .. }) = source(inner, key) else { return };
        if pending.is_some() || failed.is_some() || instances.ready.len() >= QUEUE { return; }
        let op = Box::into_raw(Box::new(Op { overlapped: OVERLAPPED::default(), key, buf: Vec::new(), socket: None }));
        // UNSAFE(std and the locked crates give no overlapped I/O on pipes or AF_UNIX sockets)
        // SAFETY: OP stays alive, the registry's, until its completion is dequeued, when one comes.
        let begun = unsafe { await_client(&instances.waiting, &raw mut (*op).overlapped) };
        if let Ok(false) = begun {
            *pending = Some(Pending(op));
            return;
        }
        // UNSAFE(the kernel writes an overlapped operation until its completion, which no owner type expresses)
        // SAFETY: here already, or failed: no completion will come.
        drop(unsafe { Box::from_raw(op) });
        if let Err(code) = begun.map_err(|error| error.raw_os_error().unwrap_or(0)).and_then(|_| instances.queue()) {
            *failed = Some(code);
            return;
        }
    }
}

/// KEY's accept OP finished: its client is queued, and the next is waited
/// for. An instance whose accept failed is given up for another, and the
/// failure is the listener's.
pub(super) fn came(inner: &mut Inner, key: SourceKey, op: *mut Op) {
    let Some(Source::Listener { at: Listening::Pipe(instances), pending, failed, .. }) = source(inner, key) else { return };
    *pending = None;
    let mut none = 0;
    // UNSAFE(std and the locked crates give no overlapped I/O on pipes or AF_UNIX sockets)
    // SAFETY: the kernel is done with OP, which was started on the waiting instance; it only reads the status.
    let done = unsafe { GetOverlappedResult(instances.waiting.as_raw_handle(), &raw const (*op).overlapped, &raw mut none, 0) } != 0;
    let outcome = if done { Ok(()) } else { Err(io::Error::last_os_error().raw_os_error().unwrap_or(0)) };
    // UNSAFE(the kernel writes an overlapped operation until its completion, which no owner type expresses)
    // SAFETY: done: freed here.
    drop(unsafe { Box::from_raw(op) });
    match outcome {
        Ok(()) => if let Err(code) = instances.queue() { *failed = Some(code); },
        Err(code) => {
            let _ = instances.succeed();
            *failed = Some(code);
        }
    }
    start(inner, key);
}

/// Register CONNECTION, a pipe's client end (`romacs_record::pipe::connect`),
/// as a reading source; its writing one is `socket_writer`'s.
// HOST(acquisition): makes a wait source of a pipe's end
pub(crate) fn add_pipe(connection: OwnedHandle) -> io::Result<SourceKey> {
    registry()?.add_pipe(connection)
}

/// Register SERVER, FIRST its first instance: readable once a client came,
/// which `accept` then gives.
// HOST(acquisition): makes a wait source of a pipe's server
pub(crate) fn add_pipe_listener(server: Server, first: OwnedHandle) -> io::Result<SourceKey> {
    registry()?.add_pipe_listener(server, first)
}

#[cfg(test)]
#[path = "registry_pipe_tests.rs"]
mod tests;
