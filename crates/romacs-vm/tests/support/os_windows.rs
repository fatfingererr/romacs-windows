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

/// The parts of Unix's `MetadataExt` that Windows's metadata has too.
pub trait MetadataExt {
    fn mtime(&self) -> i64;
    fn mtime_nsec(&self) -> i64;
}

impl MetadataExt for std::fs::Metadata {
    fn mtime(&self) -> i64 {
        self.modified().unwrap().duration_since(UNIX_EPOCH).unwrap().as_secs().cast_signed()
    }
    fn mtime_nsec(&self) -> i64 {
        self.modified().unwrap().duration_since(UNIX_EPOCH).unwrap().subsec_nanos().into()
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
