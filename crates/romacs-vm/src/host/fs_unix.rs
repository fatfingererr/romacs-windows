//! Unix's side of the file layer (`fs.rs`, `fs/output.rs`): its calls, with
//! std's errors.
use serde_json::{Value as Json, json};
use std::borrow::Cow;
use std::ffi::{CStr, OsString};
use std::fs::{File, Metadata};
use std::io;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use super::super::{os, sys};
use super::output::{Failed, Left};
use super::{FsUsage, Ids};

pub use std::fs::OpenOptions;
pub(super) use std::fs::{create_dir_all, read, read_to_string, remove_dir, remove_file, write};
pub(super) use std::os::unix::fs::{fchown, symlink};
pub(super) use sys::chmod;

/// The path PATH's bytes are.
#[expect(clippy::unnecessary_wraps, reason = "Windows refuses some names")]
pub(super) fn named(path: &CStr) -> io::Result<Cow<'_, Path>> {
    Ok(Path::new(std::ffi::OsStr::from_bytes(path.to_bytes())).into())
}

/// The facts of a stat that Lisp can observe.
// HOST(pure): reads a stat in memory
pub(in super::super) fn stat_facts(m: &Metadata) -> Json {
    use std::os::unix::fs::MetadataExt;
    json!({"mode": m.mode(), "len": m.len(), "mtime": [m.mtime(), m.mtime_nsec()],
           "dev": m.dev(), "ino": m.ino(), "nlink": m.nlink(), "uid": m.uid(), "gid": m.gid()})
}

pub(super) fn open_input(path: &Path, flags: i32) -> io::Result<File> {
    OpenOptions::new().read(true).custom_flags(flags).open(path)
}

pub(super) fn has_acl(file: &File) -> bool {
    [c"system.posix_acl_access", c"system.nfs4_acl"].iter().any(|attribute| {
        rustix::fs::fgetxattr_query(file, *attribute).is_ok()
    })
}

pub(super) fn access(path: &CStr, mode: i32, ids: Ids) -> io::Result<()> {
    let flags = match ids { Ids::Effective => rustix::fs::AtFlags::EACCESS, Ids::Real => rustix::fs::AtFlags::empty() };
    #[cfg(target_os = "linux")]
    let bits = mode.cast_unsigned();
    #[cfg(target_os = "macos")]
    let bits = mode;
    rustix::fs::accessat(rustix::fs::CWD, path, rustix::fs::Access::from_bits_retain(bits), flags).map_err(os)
}

pub(super) fn statvfs(path: &CStr) -> io::Result<FsUsage> {
    rustix::fs::statvfs(path).map_err(os)
        .map(|u| FsUsage { block: u.f_bsize, fragment: u.f_frsize, blocks: u.f_blocks, free: u.f_bfree, available: u.f_bavail })
}

#[expect(clippy::unnecessary_wraps, reason = "Windows refuses")]
pub(super) fn sync_all() -> io::Result<()> {
    rustix::fs::sync();
    Ok(())
}

pub(super) fn sync_dir(dir: &Path) -> io::Result<()> {
    File::open(dir)?.sync_all()
}

/// Whether what PATH names, links followed, is this user's alone, asked of
/// the open file: the effective user owns it, its mode gives its group and
/// others nothing, and no access list gives anyone more (`has_acl`).
#[expect(clippy::verbose_bit_mask, reason = "the group's and others' bits, as a mode is written in octal")]
pub(super) fn private_file(path: &Path) -> io::Result<bool> {
    use std::os::unix::fs::MetadataExt;
    let file = File::open(path)?;
    let meta = file.metadata()?;
    Ok(meta.uid() == super::super::euid() && meta.mode() & 0o077 == 0 && !has_acl(&file))
}

/// PATH's mode bits, a symlink's own unless FOLLOW, by the stat a build
/// records (`super::metadata`).
pub(super) fn file_mode(path: &Path, follow: bool) -> io::Result<u32> {
    use std::os::unix::fs::MetadataExt;
    Ok(if follow { super::metadata(path) } else { super::symlink_metadata(path) }?.mode() & 0o7777)
}

/// Unix needs none: a rename is the replacement, and the Lisp that asked
/// puts the modes and access list back.
pub(super) fn replace_file(_: &Path, _: &Path, _: Option<&Path>, _: bool) -> Result<Option<PathBuf>, Failed> {
    let error = io::Error::new(io::ErrorKind::Unsupported, "A replacement that keeps a file's access rules is Windows's; here a rename is");
    Err(Failed { left: Left::Unchanged, error })
}

/// Unix makes any name a path can hold.
#[expect(clippy::unnecessary_wraps, reason = "Windows refuses some names")]
pub(super) fn creatable(_: &Path) -> io::Result<()> {
    Ok(())
}

pub(super) fn create_dir(path: &Path, mode: u32) -> io::Result<()> {
    use std::os::unix::fs::DirBuilderExt;
    std::fs::DirBuilder::new().mode(mode).create(path)
}

pub(super) fn rename_noreplace(from: &CStr, to: &CStr) -> io::Result<()> {
    rustix::fs::renameat_with(rustix::fs::CWD, from, rustix::fs::CWD, to, rustix::fs::RenameFlags::NOREPLACE).map_err(os)
}

pub(super) fn set_times(path: &CStr, time: Option<(i64, i64)>, nofollow: bool) -> io::Result<()> {
    let stamp = match time {
        Some((seconds, nanos)) => rustix::fs::Timespec { tv_sec: seconds, tv_nsec: nanos },
        None => rustix::fs::Timespec { tv_sec: 0, tv_nsec: rustix::fs::UTIME_NOW },
    };
    let flags = if nofollow { rustix::fs::AtFlags::SYMLINK_NOFOLLOW } else { rustix::fs::AtFlags::empty() };
    let times = rustix::fs::Timestamps { last_access: stamp, last_modification: stamp };
    rustix::fs::utimensat(rustix::fs::CWD, path, &times, flags).map_err(os)
}

pub(super) fn temp_file(template: &Path) -> io::Result<(PathBuf, File)> {
    let (name, file) = sys::temp_file(template.as_os_str().as_bytes())?;
    Ok((PathBuf::from(OsString::from_vec(name)), file))
}
