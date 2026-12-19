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

/// This process's resident memory in kB.
pub fn rss_kb() -> usize {
    use windows_sys::Win32::System::ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    let mut counters = PROCESS_MEMORY_COUNTERS::default();
    let size = u32::try_from(std::mem::size_of::<PROCESS_MEMORY_COUNTERS>()).unwrap();
    // UNSAFE(no crate in the lockfile reads a process's memory counters)
    // SAFETY: COUNTERS is this frame's, SIZE is its size, and the
    // pseudo-handle of this process is always valid.
    assert_ne!(unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), &raw mut counters, size) }, 0);
    counters.WorkingSetSize / 1024
}
