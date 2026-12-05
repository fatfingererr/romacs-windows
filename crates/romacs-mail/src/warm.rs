//! Index warm-up: after a restart the index's pages are cold, and the first
//! thread a user opens waits on disk for each page it touches (57–231 ms
//! measured, 13–18 ms warm).  A detached low-priority thread reads the
//! index and its WAL once, so their pages are in the page cache ahead of use.

use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};

/// Start warming `index_path` (and its `-wal`, if any) on a background
/// thread at the lowest CPU priority.  Never blocks the caller; any error
/// ends the thread quietly.
pub fn spawn(index_path: &Path) {
    let mut wal = index_path.as_os_str().to_owned();
    wal.push("-wal");
    let files = [index_path.to_path_buf(), PathBuf::from(wal)];
    let _ = std::thread::Builder::new().name("index-warm".into()).spawn(move || {
        // Linux applies nice per thread; with BFQ it also sets the IO class.
        let _ = rustix::process::setpriority_process(Some(rustix::thread::gettid()), 19);
        for path in &files {
            let _ = warm(path);
        }
    });
}

/// Read `path` through once.  `fadvise(WILLNEED)` is not enough: on
/// btrfs over dm-crypt it reads one readahead window (4 MiB of 1.4 GB).
fn warm(path: &Path) -> std::io::Result<()> {
    let mut file = File::open(path)?;
    let _ = rustix::fs::fadvise(&file, 0, None, rustix::fs::Advice::Sequential);
    let mut buf = vec![0u8; 4 << 20];
    while file.read(&mut buf)? > 0 {}
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn warm_reads_present_files_and_skips_missing() {
        let dir = tempfile::tempdir().expect("tempdir");
        let index = dir.path().join("index.sqlite");
        std::fs::write(&index, vec![7u8; 1 << 16]).expect("write");
        assert!(warm(&index).is_ok());
        assert!(warm(&dir.path().join("index.sqlite-wal")).is_err());
    }
}
