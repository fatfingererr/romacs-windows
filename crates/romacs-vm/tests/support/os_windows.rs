//! What a test asks of `std::os::unix`, for Windows: a link, and a file's
//! time and size under the names Unix gives them.
#![allow(dead_code, reason = "each test file takes what it needs")]
use std::path::Path;
use std::time::UNIX_EPOCH;

/// A symbolic link at LINK to TARGET, a directory's where TARGET, read from
/// LINK's directory, is one. Windows lets a user make one in Developer Mode
/// or with the privilege.
pub fn symlink(target: impl AsRef<Path>, link: impl AsRef<Path>) -> std::io::Result<()> {
    let (target, link) = (target.as_ref(), link.as_ref());
    if link.parent().is_some_and(|dir| dir.join(target).is_dir()) {
        std::os::windows::fs::symlink_dir(target, link)
    } else {
        std::os::windows::fs::symlink_file(target, link)
    }
}

/// TEXT, when it is a path from a drive, as Lisp has it: no verbatim prefix,
/// its slashes, a small drive letter. Any other text is as it was.
pub fn lisp_path(text: &str) -> String {
    let path = text.strip_prefix(r"\\?\").unwrap_or(text);
    match path.as_bytes() {
        [drive, b':', b'\\' | b'/', ..] if drive.is_ascii_alphabetic() => path[..1].to_lowercase() + &path[1..].replace('\\', "/"),
        _ => text.to_owned(),
    }
}

/// The parts of Unix's `MetadataExt` that Windows's metadata has too.
pub trait MetadataExt {
    fn mtime(&self) -> i64;
    fn mtime_nsec(&self) -> i64;
    fn atime(&self) -> i64;
    fn atime_nsec(&self) -> i64;
    /// How many names the file has: 1, as std does not tell.
    fn nlink(&self) -> u64 {
        1
    }
    fn mode(&self) -> u32;
}

impl MetadataExt for std::fs::Metadata {
    fn mtime(&self) -> i64 {
        self.modified().unwrap().duration_since(UNIX_EPOCH).unwrap().as_secs().cast_signed()
    }
    fn mtime_nsec(&self) -> i64 {
        self.modified().unwrap().duration_since(UNIX_EPOCH).unwrap().subsec_nanos().into()
    }
    fn atime(&self) -> i64 {
        self.accessed().unwrap().duration_since(UNIX_EPOCH).unwrap().as_secs().cast_signed()
    }
    fn atime_nsec(&self) -> i64 {
        self.accessed().unwrap().duration_since(UNIX_EPOCH).unwrap().subsec_nanos().into()
    }
    fn mode(&self) -> u32 {
        self.permissions().mode()
    }
}

/// Of a file's mode bits Windows has one, whether it may be written
/// (`read-only`); the rest are its access rules.
pub trait PermissionsExt {
    fn from_mode(mode: u32) -> Self;
    fn mode(&self) -> u32;
}

impl PermissionsExt for std::fs::Permissions {
    fn from_mode(mode: u32) -> Self {
        let mut permissions = std::fs::metadata(std::env::temp_dir()).unwrap().permissions();
        permissions.set_readonly(mode & 0o200 == 0);
        permissions
    }
    fn mode(&self) -> u32 {
        if self.readonly() { 0o444 } else { 0o666 }
    }
}

/// How a process ended that did not exit: the NTSTATUS error it died of,
/// where Unix has a signal.
pub trait ExitStatusExt {
    fn signal(&self) -> Option<i32>;
}

impl ExitStatusExt for std::process::ExitStatus {
    fn signal(&self) -> Option<i32> {
        self.code().filter(|&code| code < 0)
    }
}
