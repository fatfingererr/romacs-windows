//! What shared code asks of a child, a socket or a wait on Unix, where
//! Windows answers in its own way (`windows.rs`): a signal, a wait status
//! read, an output's end and a poll.
use super::{Change, WaitSource, poll_millis, raw_poll};
use std::io;
use std::os::fd::{BorrowedFd, OwnedFd};

/// An end a wait names that is readable once `wake`d: an eventfd.
pub(crate) fn wake_end() -> io::Result<OwnedFd> {
    // HOST(via eventfd): the descriptor a parked turn waits on
    crate::host::eventfd()
}

/// Make the `wake_end` FD readable.
pub(crate) fn wake(fd: BorrowedFd<'_>) {
    // HOST(escape, internal): one write to a nonblocking eventfd of this process's own
    while rustix::io::write(fd, &1u64.to_ne_bytes()) == Err(rustix::io::Errno::INTR) {}
}

/// SIGNAL to PID, or to a process group when negative.
pub(crate) fn signal(pid: i32, signal: i32) -> io::Result<()> {
    // HOST(via process_signal): sent by the primitive that signals or stops a process
    crate::host::kill(pid, signal)
}

/// SIGINT, or with HARD SIGKILL, to child PID's group, else to the child.
pub(crate) fn stop_child(pid: i32, hard: bool) {
    let name = if hard { libc::SIGKILL } else { libc::SIGINT };
    let _ = signal(-pid, name).or_else(|_| signal(pid, name));
}

/// What wait status W says.
pub(crate) fn change(w: i32) -> Change {
    if libc::WIFSTOPPED(w) {
        Change::Stopped(libc::WSTOPSIG(w))
    } else if libc::WIFEXITED(w) {
        Change::Exited(libc::WEXITSTATUS(w))
    } else if libc::WIFSIGNALED(w) {
        Change::Signaled { signal: libc::WTERMSIG(w), core: libc::WCOREDUMP(w) }
    } else {
        Change::Unknown
    }
}

/// How wait status W says a process ended: by which signal, or with which
/// exit code.
pub(crate) fn ending(w: i32) -> (&'static str, i32) {
    if libc::WIFSIGNALED(w) { ("signal", libc::WTERMSIG(w)) } else { ("exit", libc::WEXITSTATUS(w)) }
}

/// The peer of FD's socket sees the end of input. A failure is left unsaid.
#[expect(clippy::unnecessary_wraps, reason = "Windows's refuses a pipe that has no end of its own")]
pub(crate) fn end_output(fd: BorrowedFd<'_>) -> io::Result<()> {
    // HOST(escape): the peer sees the end of input (`process-send-eof`)
    let _ = rustix::net::shutdown(fd, rustix::net::Shutdown::Write);
    Ok(())
}

/// FDS's events, for at most MILLIS (-1: no bound, 0: none, a query).
pub(super) fn poll_sources(fds: &[(WaitSource, i16)], millis: i32) -> io::Result<Vec<i16>> {
    poll_millis(fds, millis, raw_poll)
}
