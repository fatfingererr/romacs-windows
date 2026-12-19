//! The agents' state directory as the rows are read from it (`rows.rs`) on
//! Windows, and on every system whether a session's supervisor has ended.
//!
//! On Windows the directory is held open, so it is neither renamed nor
//! deleted while it is read, and its files are read by their names under it;
//! a file's number is its whole 128-bit one (`host::file_id`), which the
//! watermark of the rows since a moment holds.
//!
//! Whether a session's supervisor runs is asked on Windows of the lock it
//! holds, never of a pid, which another process may have by then.
#[cfg(windows)]
use super::Stamp;
#[cfg(windows)]
use std::fs::File;
use std::io;
use std::path::Path;

/// The directory, held open (no sharing of its deletion, so no rename), and
/// the name its files are read under.
#[cfg(windows)]
pub(super) struct Root {
    _held: File,
    path: std::path::PathBuf,
}

/// A file's number on its file system, as `statx_meta` gives it.
#[cfg(unix)]
pub(super) type FileNumber = u64;
/// A file's number on its file system, as `statx_meta` gives it: all of it.
#[cfg(windows)]
pub(super) type FileNumber = u128;

/// Hold `root` open as a directory, or `None` when it does not exist (nor is
/// a directory). A link in its place is refused, as no directory to read.
#[cfg(windows)]
pub(super) fn open_root(root: &Path) -> io::Result<Option<Root>> {
    use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ, FILE_SHARE_WRITE,
    };
    // HOST(std::fs, OpenOptions, acquisition): hold the agent state root open while its files are read: as a
    // directory, a link itself, shared but for its deletion
    let opened = std::fs::OpenOptions::new().read(true).share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT).open(root);
    let held = match opened {
        Ok(held) => held,
        Err(err) if matches!(err.kind(), io::ErrorKind::NotFound | io::ErrorKind::NotADirectory) => return Ok(None),
        Err(err) => return Err(err),
    };
    // HOST(metadata, pure): what the held root is
    let meta = held.metadata()?;
    if !meta.file_type().is_dir() { return Ok(None); }
    if meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, format!("{} is a link, not the agents' directory", root.display())));
    }
    Ok(Some(Root { _held: held, path: root.to_path_buf() }))
}

/// A modification time as a `statx` one: seconds and nanoseconds since 1970.
#[cfg(windows)]
fn stamp(time: std::time::SystemTime) -> Stamp {
    match time.duration_since(std::time::UNIX_EPOCH) {
        Ok(since) => (i64::try_from(since.as_secs()).unwrap_or(i64::MAX), i64::from(since.subsec_nanos())),
        Err(before) => {
            let before = before.duration();
            let (secs, nanos) = (i64::try_from(before.as_secs()).unwrap_or(i64::MAX), i64::from(before.subsec_nanos()));
            if nanos == 0 { (-secs, 0) } else { (-secs - 1, 1_000_000_000 - nanos) }
        }
    }
}

#[cfg(windows)]
pub(super) fn statx_mtime(root: &Root, rel: &str) -> Option<Stamp> {
    let modified = crate::host::metadata(root.path.join(rel)).ok()?.modified().ok()?;
    Some(stamp(modified))
}

#[cfg(windows)]
pub(super) fn statx_exists(root: &Root, rel: &str) -> bool {
    crate::host::metadata(root.path.join(rel)).is_ok()
}

#[cfg(windows)]
pub(super) fn read_bytes_at(root: &Root, rel: &str, buf: &mut Vec<u8>) -> bool {
    match crate::host::read_file(root.path.join(rel)) {
        Ok(bytes) => { *buf = bytes; true }
        Err(_) => false,
    }
}

/// `(mtime, number, size)` of `rel` under `root`, its number asked of the
/// file open.
#[cfg(windows)]
pub(super) fn statx_meta(root: &Root, rel: &str) -> Option<(Stamp, FileNumber, u64)> {
    // HOST(File::open, acquisition): open session metadata file to read its number
    let file = File::open(root.path.join(rel)).ok()?;
    // HOST(metadata, pure): mtime and size of the open file
    let meta = file.metadata().ok()?;
    let number = crate::host::file_id(&file).ok()?.number();
    Some((stamp(meta.modified().ok()?), number, meta.len()))
}

/// Acquire the owner's lock, `root/owner.lock`: `Ok(None)` when another
/// process holds it. It ends with the file returned, or its process. ROOT
/// must be this user's alone and no link, and is held while the file is
/// opened in it; the file too, and while it is open nobody can delete it or
/// take ROOT's name for another directory.
///
/// # Errors
/// Returns an I/O error if `root` cannot be created or is open to others, or
/// `owner.lock` cannot be opened or is.
#[cfg(windows)]
pub fn try_lock_owner(root: &Path) -> io::Result<Option<File>> {
    use crate::host;
    if let Some(parent) = root.parent() {
        host::create_dir_all(parent)?;
    }
    match host::create_dir(root, 0o700) {
        Err(error) if error.kind() != io::ErrorKind::AlreadyExists => return Err(error),
        _ => {}
    }
    let held = host::hold_private_dir(root)?;
    let file = host::open_store_file(held.join("owner.lock"), host::StoreOpen::Write { create: true, truncate: false })?;
    Ok(host::lock(&file, host::Flock::TryExclusive)?.then_some(file))
}

/// The file a session's supervisor holds locked for its life, in the
/// session's directory (crates/romacs-mcp/src/host.rs, `lock_session`): the
/// system lets it go as that process ends, however it does.
const HOST_LOCK: &str = "host.lock";

/// Whether the supervisor `host` records for session `id` runs, as its lock
/// says; `None` where its pid and start time say it, or it records no pid
/// (`rows::host_pid_alive`). One whose lock cannot be asked of counts as
/// running.
#[cfg(unix)]
pub(super) fn host_runs_by_lock(_: &rustix::fd::OwnedFd, _: &str, _: &serde_json::Value) -> Option<bool> {
    None
}

#[cfg(windows)]
pub(super) fn host_runs_by_lock(root: &Root, id: &str, host: &serde_json::Value) -> Option<bool> {
    super::host_pid(host)?;
    Some(!no_host_left(&root.path.join(id), None).unwrap_or(false))
}

/// Whether no supervisor runs of the session recorded in `dir`: its lock is
/// free. Then `left`, the endpoint an ended one left, is taken away when it is
/// given and is a local endpoint's. That is done holding the lock, which a
/// supervisor starting now waits for before it makes its own endpoint there,
/// so none but an ended one's is ever removed. A session no supervisor ever
/// ran has no lock, and nothing of it is removed.
///
/// # Errors
/// The lock's file cannot be opened or asked of: neither answer is known.
pub fn no_host_left(dir: &Path, left: Option<&Path>) -> io::Result<bool> {
    // HOST(std::fs, OpenOptions, acquisition): open a session's host.lock, never making it
    let lock = match std::fs::OpenOptions::new().read(true).write(left.is_some()).open(dir.join(HOST_LOCK)) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(true),
        opened => opened?,
    };
    // Only looked at, it is shared: two who look at once never take each other for a supervisor. Let go as this returns.
    let how = if left.is_some() { crate::host::Flock::TryExclusive } else { crate::host::Flock::TryShared };
    if !crate::host::lock(&lock, how)? { return Ok(false); }
    if let Some(left) = left.filter(|left| crate::host::is_local_endpoint(left)) {
        // HOST(std::fs, escape): remove an ended supervisor's endpoint, its session's lock held
        std::fs::remove_file(left)?;
    }
    Ok(true)
}
