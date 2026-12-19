//! File creation, updates and removal, including descriptor-based copies.
#[cfg(unix)]
use std::ffi::{CStr, OsStr, OsString};
#[cfg(unix)]
use std::fs::{File, OpenOptions};
#[cfg(windows)]
use std::fs::File;
use std::io;
#[cfg(unix)]
use std::os::unix::ffi::{OsStrExt, OsStringExt};
#[cfg(unix)]
use std::os::unix::fs::DirBuilderExt;
#[cfg_attr(windows, expect(unused_imports, reason = "PathBuf: a temporary file's name, made in `output_windows.rs`"))]
use std::path::{Path, PathBuf};

#[cfg(unix)]
use super::{Input, path_c_string};
#[cfg(windows)]
pub use super::side::OpenOptions;
use crate::host::record::{gate, wrote};
#[cfg_attr(windows, expect(unused_imports, reason = "os: rustix's errors, which are Unix's"))]
use crate::host::{bytes, os, sys};

#[path = "replace.rs"]
mod replace;
pub use replace::{Failed, Found, Left, Recovery, recovery};
#[cfg(windows)]
#[path = "output_windows.rs"]
mod windows;
#[cfg(windows)]
pub use windows::{
    chmod, clone_file, create_dir, create_dir_all, fchown, hard_link, private_file, remove_dir, remove_file, rename, rename_noreplace, replace_file, set_times,
    symlink, sync_all, sync_dir, temp_file, write,
};

/// Set the POSIX access ACL of the file PATH names to VALUE, in its
/// `system.posix_acl_access` form.
///
/// # Errors
/// A world build returns `EPERM`. Otherwise returns a path conversion or
/// `setxattr` error.
// HOST(escape): changes a file's metadata others see
#[cfg(unix)]
pub fn set_posix_acl(path: &Path, value: &[u8]) -> io::Result<()> {
    gate(|| format!("set ACL of {}", bytes(path)))?;
    let name = path_c_string(path)?;
    crate::host_calls::counted("set-acl", || rustix::fs::setxattr(&*name, c"system.posix_acl_access", value, rustix::fs::XattrFlags::empty()).map_err(os))
}

/// sync(2): every pending disk update, the whole system's.
///
/// # Errors
/// A world build returns `EPERM`. The host `sync` call reports no errors.
// HOST(escape): forces disk writes (sync, fsync): a host write with no inverse
#[cfg(unix)]
pub fn sync_all() -> io::Result<()> {
    gate(|| "sync".into())?;
    rustix::fs::sync();
    Ok(())
}

/// PATH opened with OPTIONS for writing only: reads go through `Input`.
///
/// # Errors
/// A world build returns `EPERM`. Otherwise propagates open errors for PATH and
/// OPTIONS.
// HOST(acquisition): opens PATH for writing, which may create it
pub fn open_output(path: impl AsRef<Path>, options: &OpenOptions) -> io::Result<File> {
    wrote(path.as_ref());
    gate(|| format!("write {}", bytes(path.as_ref())))?;
    crate::host_calls::counted("open-output", || options.clone().read(false).write(true).open(&path))
}

/// GNU copy-file's fast paths: share SOURCE's extents with DEST, else
/// `copy_file_range` until it stops. False leaves the rest to read+write.
// HOST(escape): changes an output file's content
#[cfg(target_os = "linux")]
#[must_use]
pub fn clone_file(dest: &File, source: &Input) -> bool {
    const COPY_MAX: usize = (isize::MAX as usize) >> 30 << 30;
    if rustix::fs::ioctl_ficlone(dest, &source.0).is_ok() {
        return true;
    }
    while rustix::fs::copy_file_range(&source.0, None, dest, None, COPY_MAX).is_ok_and(|n| n > 0) {}
    false
}

/// macOS's `clonefile` creates a new file, so an open destination needs
/// the caller's ordinary read and write loop.
// HOST(escape): changes an output file's content
#[cfg(target_os = "macos")]
#[must_use]
pub fn clone_file(_: &File, _: &Input) -> bool {
    false
}

/// Replace the contents of PATH with DATA, creating the file if absent.
///
/// # Errors
/// A world build returns `EPERM`. Opening or writing may fail after the file
/// has been created or truncated.
// HOST(acquisition): writes a whole file, creating it when absent (`write-region` to a new file)
#[cfg(unix)]
pub fn write(path: impl AsRef<Path>, data: impl AsRef<[u8]>) -> io::Result<()> {
    wrote(path.as_ref());
    gate(|| format!("write {}", bytes(path.as_ref())))?;
    crate::host_calls::counted("write", || std::fs::write(&path, &data))
}

/// Move FROM to TO, replacing an existing entry when the host permits.
///
/// # Errors
/// A world build returns `EPERM`. Otherwise propagates rename errors, including
/// moves across filesystems.
// HOST(escape): a rename or delete others see
#[cfg(unix)]
pub fn rename(from: impl AsRef<Path>, to: impl AsRef<Path>) -> io::Result<()> {
    wrote(from.as_ref());
    wrote(to.as_ref());
    gate(|| format!("rename {} {}", bytes(from.as_ref()), bytes(to.as_ref())))?;
    crate::host_calls::counted("rename", || std::fs::rename(&from, &to))
}

/// fsync the directory DIR, so a rename into it survives a host crash.
///
/// # Errors
/// A world build returns `EPERM`. Otherwise returns errors opening or syncing
/// DIR.
// HOST(escape): forces disk writes (sync, fsync): a host write with no inverse
#[cfg(unix)]
pub fn sync_dir(dir: impl AsRef<Path>) -> io::Result<()> {
    gate(|| format!("sync directory {}", bytes(dir.as_ref())))?;
    File::open(dir)?.sync_all()
}

/// Unlink PATH, removing a symlink itself when present.
///
/// # Errors
/// A world build returns `EPERM`. Otherwise propagates unlink errors, including
/// a missing name.
// HOST(escape): a rename or delete others see
#[cfg(unix)]
pub fn remove_file(path: impl AsRef<Path>) -> io::Result<()> {
    wrote(path.as_ref());
    gate(|| format!("delete {}", bytes(path.as_ref())))?;
    crate::host_calls::counted("remove-file", || std::fs::remove_file(&path))
}

/// Remove the empty directory at PATH.
///
/// # Errors
/// A world build returns `EPERM`. Otherwise propagates `rmdir` errors,
/// including a nonempty directory.
// HOST(escape): a rename or delete others see
#[cfg(unix)]
pub fn remove_dir(path: impl AsRef<Path>) -> io::Result<()> {
    wrote(path.as_ref());
    gate(|| format!("delete directory {}", bytes(path.as_ref())))?;
    crate::host_calls::counted("remove-dir", || std::fs::remove_dir(&path))
}

/// mkdir with MODE before the umask.
///
/// # Errors
/// A world build returns `EPERM`. Otherwise propagates `mkdir` errors,
/// including an existing destination.
// HOST(acquisition): makes a file or directory name
#[cfg(unix)]
pub fn create_dir(path: impl AsRef<Path>, mode: u32) -> io::Result<()> {
    wrote(path.as_ref());
    gate(|| format!("make directory {}", bytes(path.as_ref())))?;
    crate::host_calls::counted("mkdir", || std::fs::DirBuilder::new().mode(mode).create(&path))
}

/// Create PATH and any missing parent directories.
///
/// # Errors
/// A world build returns `EPERM`. A failed creation can leave earlier
/// components in place.
// HOST(acquisition): makes a file or directory name
#[cfg(unix)]
pub fn create_dir_all(path: impl AsRef<Path>) -> io::Result<()> {
    wrote(path.as_ref());
    gate(|| format!("make directory {}", bytes(path.as_ref())))?;
    crate::host_calls::counted("mkdir-all", || std::fs::create_dir_all(&path))
}

/// Give ORIGINAL an additional name LINK.
///
/// # Errors
/// A world build returns `EPERM`. Otherwise propagates link errors, including
/// an existing LINK or a cross-filesystem request.
// HOST(acquisition): makes a file or directory name
#[cfg(unix)]
pub fn hard_link(original: impl AsRef<Path>, link: impl AsRef<Path>) -> io::Result<()> {
    wrote(link.as_ref());
    gate(|| format!("link {}", bytes(link.as_ref())))?;
    crate::host_calls::counted("link", || std::fs::hard_link(&original, &link))
}

/// Create LINK with TARGET as its literal symlink contents.
///
/// # Errors
/// A world build returns `EPERM`. Otherwise propagates symlink creation errors,
/// including an existing LINK.
// HOST(acquisition): makes a file or directory name
#[cfg(unix)]
pub fn symlink(target: impl AsRef<Path>, link: impl AsRef<Path>) -> io::Result<()> {
    wrote(link.as_ref());
    gate(|| format!("symlink {}", bytes(link.as_ref())))?;
    crate::host_calls::counted("symlink", || std::os::unix::fs::symlink(&target, &link))
}

/// ftruncate FILE to empty: `copy-file`'s replacement of an existing
/// output, through the descriptor its caller checked (not the path).
///
/// # Errors
/// Propagates errors setting the file length to zero.
// HOST(escape): changes an output file's content
pub fn truncate(file: &File) -> io::Result<()> {
    crate::host_calls::counted("ftruncate", || file.set_len(0))
}

/// Set the owner or group of FILE, leaving each unspecified ID unchanged.
///
/// # Errors
/// Propagates `fchown` errors, including insufficient permission.
// HOST(escape): changes a file's metadata others see
#[cfg(unix)]
pub fn fchown(file: &File, uid: Option<u32>, gid: Option<u32>) -> io::Result<()> {
    crate::host_calls::counted("fchown", || std::os::unix::fs::fchown(file, uid, gid))
}

/// fchmodat: PATH's mode bits, a symlink's own under NOFOLLOW.
///
/// # Errors
/// A world build returns `EPERM`. Otherwise propagates `fchmodat` errors,
/// including unsupported symlink mode changes.
// HOST(escape): changes a file's metadata others see
#[cfg(unix)]
pub fn chmod(path: &CStr, mode: u32, nofollow: bool) -> io::Result<()> {
    wrote(Path::new(OsStr::from_bytes(path.to_bytes())));
    gate(|| format!("chmod {}", String::from_utf8_lossy(path.to_bytes())))?;
    crate::host_calls::counted("chmod", || sys::chmod(path, mode, nofollow))
}

/// Whether the file PATH names, links followed, is this user's alone,
/// asked of the one open file: owned by the effective user and open to
/// nobody else by its mode and access list. Who owns it is not enough.
///
/// # Errors
/// The open's and the queries': it cannot be told, which is never false.
// HOST(pure): a stat of one open file
#[cfg(unix)]
#[expect(clippy::verbose_bit_mask, reason = "the group's and others' bits, as a mode is written in octal")]
pub fn private_file(path: &Path) -> io::Result<bool> {
    use std::os::unix::fs::MetadataExt;
    let file = Input(File::open(path)?, None, None);
    let meta = file.0.metadata()?;
    Ok(meta.uid() == crate::host::euid() && meta.mode() & 0o077 == 0 && !file.has_acl())
}

/// renameat2 with `RENAME_NOREPLACE`: EEXIST rather than replace TO.
///
/// # Errors
/// A world build returns `EPERM`. Otherwise propagates `renameat2` errors,
/// including `EEXIST` when TO is taken.
// HOST(escape): a rename or delete others see
#[cfg(unix)]
pub fn rename_noreplace(from: &CStr, to: &CStr) -> io::Result<()> {
    wrote(Path::new(OsStr::from_bytes(to.to_bytes())));
    gate(|| format!("rename {}", String::from_utf8_lossy(to.to_bytes())))?;
    crate::host_calls::counted("rename", || rustix::fs::renameat_with(rustix::fs::CWD, from, rustix::fs::CWD, to, rustix::fs::RenameFlags::NOREPLACE).map_err(os))
}

/// utimensat: both of PATH's times set to STAMP, a symlink's own under
/// NOFOLLOW.
#[cfg(unix)]
fn utimensat(path: &CStr, stamp: rustix::fs::Timespec, nofollow: bool) -> io::Result<()> {
    let flags = if nofollow { rustix::fs::AtFlags::SYMLINK_NOFOLLOW } else { rustix::fs::AtFlags::empty() };
    let times = rustix::fs::Timestamps { last_access: stamp, last_modification: stamp };
    rustix::fs::utimensat(rustix::fs::CWD, path, &times, flags).map_err(os)
}

/// utimensat: both of PATH's times set to TIME (seconds, nanoseconds), or
/// now; a symlink's own under NOFOLLOW.
///
/// # Errors
/// A world build returns `EPERM`. Otherwise propagates `utimensat` errors,
/// including invalid nanoseconds.
// HOST(escape): changes a file's metadata others see
#[cfg(unix)]
pub fn set_times(path: &CStr, time: Option<(i64, i64)>, nofollow: bool) -> io::Result<()> {
    wrote(Path::new(OsStr::from_bytes(path.to_bytes())));
    gate(|| format!("set times {}", String::from_utf8_lossy(path.to_bytes())))?;
    let stamp = match time {
        Some((seconds, nanos)) => rustix::fs::Timespec { tv_sec: seconds, tv_nsec: nanos },
        None => rustix::fs::Timespec { tv_sec: 0, tv_nsec: rustix::fs::UTIME_NOW },
    };
    crate::host_calls::counted("set-times", || utimensat(path, stamp, nofollow))
}

/// mkostemp: a new close-on-exec file named TEMPLATE with its trailing
/// XXXXXX replaced, and that name.
///
/// # Errors
/// A world build returns `EPERM`. A NUL or missing `XXXXXX` suffix gives
/// `EINVAL`. Propagates randomness and creation errors, including `EEXIST`
/// after repeated name collisions.
// HOST(acquisition): makes a file or directory name
#[cfg(unix)]
pub fn temp_file(template: &Path) -> io::Result<(PathBuf, File)> {
    gate(|| format!("temporary file {}", bytes(template)))?;
    let (name, file) = sys::temp_file(template.as_os_str().as_bytes())?;
    Ok((PathBuf::from(OsString::from_vec(name)), file))
}

/// Replacing a file whole, which keeps its owner and access rules on Windows
/// (`output_windows.rs`): unsupported here, where a rename is the
/// replacement and the Lisp that asked puts the modes and access list back.
///
/// # Errors
/// Always.
// HOST(pure): refuses; does nothing
#[cfg(unix)]
pub fn replace_file(_: &Path, _: &Path, _: Option<&Path>, _: bool) -> Result<Option<PathBuf>, Failed> {
    let error = io::Error::new(io::ErrorKind::Unsupported, "A replacement that keeps a file's access rules is Windows's; here a rename is");
    Err(Failed { left: Left::Unchanged, error })
}

/// close(2) of FILE, with its error, which dropping it discards.
///
/// # Errors
/// What close(2) reports.
// HOST(escape): closes a descriptor, with no inverse (the closing rule)
pub fn close_file(file: File) -> io::Result<()> {
    sys::close_owned(file.into())
}
