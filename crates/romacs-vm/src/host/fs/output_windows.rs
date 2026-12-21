//! Windows's side of `output.rs`, a function for each of its functions that
//! is Unix's there, under the same promise: told to the record and refused by
//! a world build first (`wrote`, `gate`), counted, then done by
//! `fs_windows.rs`. A name Windows should not make is refused before.
use std::ffi::CStr;
use std::fs::File;
use std::io;
use std::path::{Path, PathBuf};

use super::super::{Input, side};
use super::{Failed, Left};
use crate::host::bytes;
use crate::host::record::{gate, wrote};

/// Write every disk out: refused.
///
/// # Errors
/// Always: Windows asks an administrator for it.
// HOST(escape): forces disk writes (sync, fsync): a host write with no inverse
pub fn sync_all() -> io::Result<()> {
    gate(|| "sync".into())?;
    side::sync_all()
}

/// Windows copies no file by reference here: the caller's ordinary read and
/// write loop does.
// HOST(escape): changes an output file's content
#[must_use]
pub fn clone_file(_: &File, _: &Input) -> bool {
    false
}

/// Replace PATH's content by DATA, creating it if absent.
///
/// # Errors
/// A world build returns `EPERM`. Otherwise propagates open and write errors.
// HOST(escape): a write to a file others see
pub fn write(path: impl AsRef<Path>, data: impl AsRef<[u8]>) -> io::Result<()> {
    let path = path.as_ref();
    wrote(path);
    gate(|| format!("write {}", bytes(path)))?;
    crate::host_calls::counted("write", || side::write(path, data.as_ref()))
}

/// Move FROM to TO, replacing a file there.
///
/// # Errors
/// A world build returns `EPERM`; a name Windows should not make is
/// `InvalidInput`. Otherwise propagates the rename's.
// HOST(escape): a rename or delete others see
pub fn rename(from: impl AsRef<Path>, to: impl AsRef<Path>) -> io::Result<()> {
    let (from, to) = (from.as_ref(), to.as_ref());
    wrote(from);
    wrote(to);
    gate(|| format!("rename {} {}", bytes(from), bytes(to)))?;
    side::creatable(to)?;
    crate::host_calls::counted("rename", || std::fs::rename(from, to))
}

/// Write the directory DIR out.
///
/// # Errors
/// A world build returns `EPERM`. Otherwise propagates open and sync errors.
// HOST(escape): forces disk writes (sync, fsync): a host write with no inverse
pub fn sync_dir(dir: impl AsRef<Path>) -> io::Result<()> {
    let dir = dir.as_ref();
    gate(|| format!("sync directory {}", bytes(dir)))?;
    side::sync_dir(dir)
}

/// Delete the file PATH, a link itself, to a directory too.
///
/// # Errors
/// A world build returns `EPERM`. Otherwise propagates the deletion's.
// HOST(escape): a rename or delete others see
pub fn remove_file(path: impl AsRef<Path>) -> io::Result<()> {
    let path = path.as_ref();
    wrote(path);
    gate(|| format!("delete {}", bytes(path)))?;
    crate::host_calls::counted("remove-file", || side::remove_file(path))
}

/// Remove the empty directory at PATH, which no link is.
///
/// # Errors
/// A world build returns `EPERM`. Otherwise propagates the removal's.
// HOST(escape): a rename or delete others see
pub fn remove_dir(path: impl AsRef<Path>) -> io::Result<()> {
    let path = path.as_ref();
    wrote(path);
    gate(|| format!("delete directory {}", bytes(path)))?;
    crate::host_calls::counted("remove-dir", || side::remove_dir(path))
}

/// Make the directory PATH, this user's alone when MODE and the umask shut
/// others out.
///
/// # Errors
/// A world build returns `EPERM`. Otherwise propagates the creation's.
// HOST(acquisition): makes a file or directory name
pub fn create_dir(path: impl AsRef<Path>, mode: u32) -> io::Result<()> {
    let path = path.as_ref();
    wrote(path);
    gate(|| format!("make directory {}", bytes(path)))?;
    crate::host_calls::counted("mkdir", || side::create_dir(path, mode))
}

/// Make PATH and any missing parent directories.
///
/// # Errors
/// A world build returns `EPERM`. Otherwise propagates the creations'.
// HOST(acquisition): makes a file or directory name
pub fn create_dir_all(path: impl AsRef<Path>) -> io::Result<()> {
    let path = path.as_ref();
    wrote(path);
    gate(|| format!("make directory {}", bytes(path)))?;
    crate::host_calls::counted("mkdir-all", || side::create_dir_all(path))
}

/// Give ORIGINAL an additional name LINK.
///
/// # Errors
/// As `rename`'s.
// HOST(escape): a link others see
pub fn hard_link(original: impl AsRef<Path>, link: impl AsRef<Path>) -> io::Result<()> {
    let link = link.as_ref();
    wrote(link);
    gate(|| format!("link {}", bytes(link)))?;
    side::creatable(link)?;
    crate::host_calls::counted("link", || std::fs::hard_link(original, link))
}

/// Make LINK a symbolic link to TARGET, which need not be there.
///
/// # Errors
/// As `rename`'s, and Windows's when this user may make no link.
// HOST(escape): a link others see
pub fn symlink(target: impl AsRef<Path>, link: impl AsRef<Path>) -> io::Result<()> {
    let link = link.as_ref();
    wrote(link);
    gate(|| format!("symlink {}", bytes(link)))?;
    side::creatable(link)?;
    crate::host_calls::counted("symlink", || side::symlink(target.as_ref(), link))
}

/// Give FILE to another user: refused.
///
/// # Errors
/// Always.
// HOST(escape): changes a file's metadata others see
pub fn fchown(file: &File, uid: Option<u32>, gid: Option<u32>) -> io::Result<()> {
    crate::host_calls::counted("fchown", || side::fchown(file, uid, gid))
}

/// PATH's mode bits, a link's own under NOFOLLOW: a mode only ever takes
/// rights away (`fs_windows.rs`).
///
/// # Errors
/// A world build returns `EPERM`; a mode that cannot be given is refused.
// HOST(escape): changes a file's metadata others see
pub fn chmod(path: &CStr, mode: u32, nofollow: bool) -> io::Result<()> {
    wrote(&side::named(path)?);
    gate(|| format!("chmod {}", String::from_utf8_lossy(path.to_bytes())))?;
    crate::host_calls::counted("chmod", || side::chmod(path, mode, nofollow))
}

/// Whether the file PATH names, links followed, is this user's alone, asked
/// of the one open file: this user's, and by its rules open to nobody else,
/// SYSTEM and Administrators aside. Who owns it is not enough.
///
/// # Errors
/// The open's and the queries': it cannot be told, which is never false.
// HOST(pure): a stat of one open file
pub fn private_file(path: &Path) -> io::Result<bool> {
    crate::host_calls::counted("private", || side::private_file(path))
}

/// Move FROM to TO: `EEXIST` rather than replace TO.
///
/// # Errors
/// As `rename`'s, and `EEXIST` when TO is taken.
// HOST(escape): a rename or delete others see
pub fn rename_noreplace(from: &CStr, to: &CStr) -> io::Result<()> {
    let taking = side::named(to)?;
    wrote(&taking);
    gate(|| format!("rename {}", String::from_utf8_lossy(to.to_bytes())))?;
    side::creatable(&taking)?;
    crate::host_calls::counted("rename", || side::rename_noreplace(from, to))
}

/// Both of PATH's times set to TIME (seconds, nanoseconds), or now; a link's
/// own under NOFOLLOW.
///
/// # Errors
/// A world build returns `EPERM`. Otherwise propagates the open's and the
/// change's.
// HOST(escape): changes a file's metadata others see
pub fn set_times(path: &CStr, time: Option<(i64, i64)>, nofollow: bool) -> io::Result<()> {
    wrote(&side::named(path)?);
    gate(|| format!("set times {}", String::from_utf8_lossy(path.to_bytes())))?;
    crate::host_calls::counted("set-times", || side::set_times(path, time, nofollow))
}

/// A new file named TEMPLATE with its trailing XXXXXX replaced, this user's
/// alone, and that name.
///
/// # Errors
/// A world build returns `EPERM`; a TEMPLATE with no such end is `EINVAL`.
// HOST(acquisition): makes a file or directory name
pub fn temp_file(template: &Path) -> io::Result<(PathBuf, File)> {
    gate(|| format!("temporary file {}", bytes(template)))?;
    side::temp_file(template)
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
/// the old file and could not be removed.
///
/// # Errors
/// Each step's, and each refusal above.
// HOST(escape): a rename or delete others see
pub fn replace_file(new: &Path, file: &Path, backup: Option<&Path>, read_only_ok: bool) -> Result<Option<PathBuf>, Failed> {
    wrote(file);
    gate(|| format!("replace {}", bytes(file))).map_err(|error| Failed { left: Left::Unchanged, error })?;
    crate::host_calls::counted("replace", || side::replace_file(new, file, backup, read_only_ok))
}

