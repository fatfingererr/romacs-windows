//! The signals a spawner sends its workers on Unix, and what goes beside a packet.
#[expect(clippy::wildcard_imports, reason = "a part of the module above, split by system")]
use super::*;
use std::os::fd::AsFd;

/// FILE, a sealed frame's, to be sent beside a packet on SOCKET.
pub(super) fn beside<'a>(_: &'a Endpoint, file: &'a std::fs::File) -> EndpointRef<'a> {
    file.as_fd()
}

/// SIGNAL to the process PIDFD names.
pub(super) fn signal(pidfd: EndpointRef<'_>, signal: i32) -> std::io::Result<()> {
    crate::host::pidfd_send_signal(pidfd, signal, false)
}

/// SIGHUP to the process PIDFD names, or with GROUP to its process group.
pub(super) fn hang_up(pidfd: EndpointRef<'_>, group: bool) -> std::io::Result<()> {
    crate::host::pidfd_send_signal(pidfd, libc::SIGHUP, group)
}

/// How SIGNAL ranks among those held for a worker not yet reported.
pub(super) fn strength(signal: i32) -> i32 {
    match signal { libc::SIGKILL => 2, libc::SIGTERM => 1, _ => 0 }
}
