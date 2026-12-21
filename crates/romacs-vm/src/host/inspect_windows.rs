//! What `inspect.rs` answers on Windows: there is no listener and no other
//! thread is sampled there yet.
use std::io;
use std::time::Duration;

use super::super::unavailable;

/// Refused: nothing on Windows reads another thread's state yet.
// HOST(pure): keeps nothing
pub fn stall_sample_watch() -> io::Result<()> {
    Err(unavailable("Watching for stalls is"))
}

/// None: no thread is watched on Windows (`stall_sample_watch`).
// HOST(pure): asks nothing
#[must_use]
pub fn stall_sample_cpu() -> Option<Duration> {
    None
}

/// Listen for inspect requests: refused. It answers this user alone, whom
/// the kernel names on a Unix socket; a pipe that asks as much is not built.
///
/// # Errors
/// Always.
// HOST(pure): does nothing
pub fn inspect_listen(_: &str, _: Option<&str>) -> io::Result<()> {
    Err(unavailable("Inspection is"))
}

/// Nothing: there is no listener to stop.
// HOST(pure): does nothing
pub fn inspect_stop() {}
