//! File creation, updates and removal, including descriptor-based copies.
use std::ffi::CStr;
use std::fs::File;
use std::io;
use std::path::{Path, PathBuf};

#[cfg(unix)]
use super::path_c_string;
use super::{Input, OpenOptions, side};
#[cfg(unix)]
use crate::host::os;
use crate::host::record::{gate, wrote};
use crate::host::{bytes, sys};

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
pub fn sync_all() -> io::Result<()> {
    gate(|| "sync".into())?;
    side::sync_all()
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
/// the caller's ordinary read and write loop. So does Windows's.
// HOST(escape): changes an output file's content
#[cfg(not(target_os = "linux"))]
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
pub fn write(path: impl AsRef<Path>, data: impl AsRef<[u8]>) -> io::Result<()> {
    wrote(path.as_ref());
    gate(|| format!("write {}", bytes(path.as_ref())))?;
    crate::host_calls::counted("write", || side::write(path.as_ref(), data.as_ref()))
}

/// Move FROM to TO, replacing an existing entry when the host permits.
///
/// # Errors
/// A world build returns `EPERM`. Otherwise propagates rename errors, including
/// moves across filesystems.
// HOST(escape): a rename or delete others see
pub fn rename(from: impl AsRef<Path>, to: impl AsRef<Path>) -> io::Result<()> {
    wrote(from.as_ref());
    wrote(to.as_ref());
    gate(|| format!("rename {} {}", bytes(from.as_ref()), bytes(to.as_ref())))?;
    side::creatable(to.as_ref())?;
    crate::host_calls::counted("rename", || std::fs::rename(&from, &to))
}

/// fsync the directory DIR, so a rename into it survives a host crash.
///
/// # Errors
/// A world build returns `EPERM`. Otherwise returns errors opening or syncing
/// DIR.
// HOST(escape): forces disk writes (sync, fsync): a host write with no inverse
pub fn sync_dir(dir: impl AsRef<Path>) -> io::Result<()> {
    gate(|| format!("sync directory {}", bytes(dir.as_ref())))?;
    side::sync_dir(dir.as_ref())
}

/// Unlink PATH, removing a symlink itself when present.
///
/// # Errors
/// A world build returns `EPERM`. Otherwise propagates unlink errors, including
/// a missing name.
// HOST(escape): a rename or delete others see
pub fn remove_file(path: impl AsRef<Path>) -> io::Result<()> {
    wrote(path.as_ref());
    gate(|| format!("delete {}", bytes(path.as_ref())))?;
    crate::host_calls::counted("remove-file", || side::remove_file(path.as_ref()))
}

/// Remove the empty directory at PATH.
///
/// # Errors
/// A world build returns `EPERM`. Otherwise propagates `rmdir` errors,
/// including a nonempty directory.
// HOST(escape): a rename or delete others see
pub fn remove_dir(path: impl AsRef<Path>) -> io::Result<()> {
    wrote(path.as_ref());
    gate(|| format!("delete directory {}", bytes(path.as_ref())))?;
    crate::host_calls::counted("remove-dir", || side::remove_dir(path.as_ref()))
}

/// mkdir with MODE before the umask.
///
/// # Errors
/// A world build returns `EPERM`. Otherwise propagates `mkdir` errors,
/// including an existing destination.
// HOST(acquisition): makes a file or directory name
pub fn create_dir(path: impl AsRef<Path>, mode: u32) -> io::Result<()> {
    wrote(path.as_ref());
    gate(|| format!("make directory {}", bytes(path.as_ref())))?;
    crate::host_calls::counted("mkdir", || side::create_dir(path.as_ref(), mode))
}

/// Create PATH and any missing parent directories.
///
/// # Errors
/// A world build returns `EPERM`. A failed creation can leave earlier
/// components in place.
// HOST(acquisition): makes a file or directory name
pub fn create_dir_all(path: impl AsRef<Path>) -> io::Result<()> {
    wrote(path.as_ref());
    gate(|| format!("make directory {}", bytes(path.as_ref())))?;
    crate::host_calls::counted("mkdir-all", || side::create_dir_all(path.as_ref()))
}

/// Give ORIGINAL an additional name LINK.
///
/// # Errors
/// A world build returns `EPERM`. Otherwise propagates link errors, including
/// an existing LINK or a cross-filesystem request.
// HOST(acquisition): makes a file or directory name
pub fn hard_link(original: impl AsRef<Path>, link: impl AsRef<Path>) -> io::Result<()> {
    wrote(link.as_ref());
    gate(|| format!("link {}", bytes(link.as_ref())))?;
    side::creatable(link.as_ref())?;
    crate::host_calls::counted("link", || std::fs::hard_link(&original, &link))
}

/// Create LINK with TARGET as its literal symlink contents.
///
/// # Errors
/// A world build returns `EPERM`. Otherwise propagates symlink creation errors,
/// including an existing LINK.
// HOST(acquisition): makes a file or directory name
pub fn symlink(target: impl AsRef<Path>, link: impl AsRef<Path>) -> io::Result<()> {
    wrote(link.as_ref());
    gate(|| format!("symlink {}", bytes(link.as_ref())))?;
    side::creatable(link.as_ref())?;
    crate::host_calls::counted("symlink", || side::symlink(target.as_ref(), link.as_ref()))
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
pub fn fchown(file: &File, uid: Option<u32>, gid: Option<u32>) -> io::Result<()> {
    crate::host_calls::counted("fchown", || side::fchown(file, uid, gid))
}

/// fchmodat: PATH's mode bits, a symlink's own under NOFOLLOW. On Windows a
/// mode only ever takes rights away (`fs_windows.rs`).
///
/// # Errors
/// A world build returns `EPERM`. Otherwise propagates `fchmodat` errors,
/// including unsupported symlink mode changes.
// HOST(escape): changes a file's metadata others see
pub fn chmod(path: &CStr, mode: u32, nofollow: bool) -> io::Result<()> {
    wrote(&side::named(path)?);
    gate(|| format!("chmod {}", String::from_utf8_lossy(path.to_bytes())))?;
    crate::host_calls::counted("chmod", || side::chmod(path, mode, nofollow))
}

/// Whether the file PATH names, links followed, is this user's alone,
/// asked of the one open file: owned by the effective user and open to
/// nobody else (on Unix by its mode and access list; on Windows by its
/// rules, SYSTEM and Administrators aside). Who owns it is not enough.
///
/// # Errors
/// The open's and the queries': it cannot be told, which is never false.
// HOST(pure): a stat of one open file
pub fn private_file(path: &Path) -> io::Result<bool> {
    crate::host_calls::counted("private", || side::private_file(path))
}

/// renameat2 with `RENAME_NOREPLACE`: EEXIST rather than replace TO.
///
/// # Errors
/// A world build returns `EPERM`. Otherwise propagates `renameat2` errors,
/// including `EEXIST` when TO is taken.
// HOST(escape): a rename or delete others see
pub fn rename_noreplace(from: &CStr, to: &CStr) -> io::Result<()> {
    wrote(&side::named(to)?);
    gate(|| format!("rename {}", String::from_utf8_lossy(to.to_bytes())))?;
    side::creatable(&side::named(to)?)?;
    crate::host_calls::counted("rename", || side::rename_noreplace(from, to))
}

/// utimensat: both of PATH's times set to TIME (seconds, nanoseconds), or
/// now; a symlink's own under NOFOLLOW.
///
/// # Errors
/// A world build returns `EPERM`. Otherwise propagates `utimensat` errors,
/// including invalid nanoseconds.
// HOST(escape): changes a file's metadata others see
pub fn set_times(path: &CStr, time: Option<(i64, i64)>, nofollow: bool) -> io::Result<()> {
    wrote(&side::named(path)?);
    gate(|| format!("set times {}", String::from_utf8_lossy(path.to_bytes())))?;
    crate::host_calls::counted("set-times", || side::set_times(path, time, nofollow))
}

/// mkostemp: a new close-on-exec file named TEMPLATE with its trailing
/// XXXXXX replaced, and that name.
///
/// # Errors
/// A world build returns `EPERM`. A NUL or missing `XXXXXX` suffix gives
/// `EINVAL`. Propagates randomness and creation errors, including `EEXIST`
/// after repeated name collisions.
// HOST(acquisition): makes a file or directory name
pub fn temp_file(template: &Path) -> io::Result<(PathBuf, File)> {
    gate(|| format!("temporary file {}", bytes(template)))?;
    side::temp_file(template)
}

// Replacing a file whole (Windows's `ReplaceFileW`).

/// What stands at one of a replacement's names after it, by the identities
/// read before; `Other` is another file, or one that cannot be told.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Found {
    Missing,
    Old,
    New,
    Other,
}

/// What is done once a replacement was tried.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Recovery {
    /// The new file has the name, the old one the backup's: done.
    Replaced,
    /// Nothing moved: the old file has its name, the new one its own.
    Unchanged,
    /// The name is empty, the old file at the backup's: back, replacing nothing.
    PutBack,
    /// Anything else: nothing touched, and where each is said.
    Stuck,
}

/// What to do after a replacement, from what was FOUND at the file's name,
/// the backup's and the new file's, in that order. Only the one undoing that
/// is sure is made (`Recovery::PutBack`); no file is deleted to tidy up.
// HOST(pure): decides in memory, from what was seen
#[must_use]
pub fn recovery(found: [Found; 3]) -> Recovery {
    use Found::{Missing, New, Old};
    match found {
        [New, Old, Missing] => Recovery::Replaced,
        [Old, _, New] => Recovery::Unchanged,
        [Missing, Old, New | Missing] => Recovery::PutBack,
        _ => Recovery::Stuck,
    }
}

/// What a replacement that failed left at FILE's name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Left {
    /// The old file, as before; nothing changed for good.
    Unchanged,
    /// The new text, with something after it gone wrong.
    Replaced,
    /// Neither, or not known: the old file may be at the backup's name.
    Elsewhere,
}

/// A replacement that failed: what it LEFT, and why.
#[derive(Debug)]
pub struct Failed {
    pub left: Left,
    pub error: io::Error,
}

/// Replace FILE by the file named NEW, this user's and beside it, so that
/// FILE keeps its owner, access rules, marks and named streams
/// (`ReplaceFileW`); the old file goes to BACKUP, or to a name of its own
/// that is then removed by its identity. A FILE that is read-only, or that
/// this user may not write, is replaced only with `read_only_ok`; one that
/// is another's, never. Where there is no FILE, NEW takes its name, and its
/// directory's rules unless the umask shuts others out. A failure is undone
/// only where that is sure (`recovery`); what it left at FILE's name is told
/// (`Left`), and its error says where each file is. Some: a name that holds
/// the old file and could not be removed. On Unix: unsupported, as a rename
/// does this there.
///
/// # Errors
/// Each step's, and each refusal above.
// HOST(escape): a rename or delete others see
pub fn replace_file(new: &Path, file: &Path, backup: Option<&Path>, read_only_ok: bool) -> Result<Option<PathBuf>, Failed> {
    wrote(file);
    gate(|| format!("replace {}", bytes(file))).map_err(|error| Failed { left: Left::Unchanged, error })?;
    crate::host_calls::counted("replace", || side::replace_file(new, file, backup, read_only_ok))
}

/// close(2) of FILE, with its error, which dropping it discards.
///
/// # Errors
/// What close(2) reports.
// HOST(escape): closes a descriptor, with no inverse (the closing rule)
pub fn close_file(file: File) -> io::Result<()> {
    sys::close_owned(file.into())
}

#[cfg(test)]
mod tests {
    use super::{Found, Recovery, recovery};

    /// After a replacement only the old file at the backup's name, with its
    /// own name empty, is moved; everything else is left as it stands.
    #[test]
    fn a_failed_replacement_is_undone_only_where_that_is_sure() {
        use Found::{Missing, New, Old, Other};
        assert_eq!(recovery([New, Old, Missing]), Recovery::Replaced);
        // 1175, 1176 with a backup name, a file in use: nothing moved.
        assert_eq!(recovery([Old, Missing, New]), Recovery::Unchanged);
        assert_eq!(recovery([Old, Other, New]), Recovery::Unchanged);
        // 1177: the old file under the backup's name, the new one where it was.
        assert_eq!(recovery([Missing, Old, New]), Recovery::PutBack);
        assert_eq!(recovery([Missing, Old, Missing]), Recovery::PutBack);
        // Another file at the name, or the old one gone: touch nothing.
        for found in [[Other, Old, New], [Missing, Missing, New], [Missing, Other, New], [New, Missing, Missing], [New, Other, Missing],
                      [Old, Old, Missing], [Missing, Missing, Missing], [Other, Other, Other]] {
            assert_eq!(recovery(found), Recovery::Stuck, "{found:?}");
        }
    }
}
