//! `std::fs` as `tailscale.rs` uses it for the file of tokens, on Windows.
//!
//! Mode 0600 makes that file the user's alone on Unix, in any folder. Windows
//! has no mode, and a folder's rules are no promise: `%LOCALAPPDATA%` can be
//! sent elsewhere, and a program can let others into a folder of it. So the
//! file is made with rules of its own, and read only while it is this user's
//! alone. Both are calls of Windows's, which are the VM's; it gives them once
//! ([`PrivateFiles`]). Without them nothing is kept, and a token is asked of
//! its host again.
use std::fs::File;
use std::io::{self, Read};
use std::path::Path;
use std::sync::OnceLock;

pub(super) use std::fs::rename;

/// The VM's calls for a file that only this user may read or write.
#[derive(Clone, Copy)]
pub struct PrivateFiles {
    /// Make one to write, where nothing is: the user's alone from the start.
    pub make: fn(&Path) -> io::Result<File>,
    /// Open one to read: an error when it is not the user's alone.
    pub open: fn(&Path) -> io::Result<File>,
}

static CALLS: OnceLock<PrivateFiles> = OnceLock::new();

/// Make private files by FILES from now on.
pub(super) fn keep(files: PrivateFiles) {
    let _ = CALLS.set(files);
}

fn calls() -> io::Result<PrivateFiles> {
    CALLS.get().copied().ok_or_else(|| io::ErrorKind::Unsupported.into())
}

pub(super) fn read_to_string(path: impl AsRef<Path>) -> io::Result<String> {
    let mut text = String::new();
    (calls()?.open)(path.as_ref())?.read_to_string(&mut text)?;
    Ok(text)
}

/// The folder, with the rules of the one it is in: each file has its own.
pub(super) struct DirBuilder;

impl DirBuilder {
    pub(super) fn new() -> Self { Self }
    pub(super) fn recursive(&mut self, _: bool) -> &mut Self { self }
    pub(super) fn mode(&mut self, _: u32) -> &mut Self { self }
    pub(super) fn create(&self, path: &Path) -> io::Result<()> { std::fs::create_dir_all(path) }
}

/// A private file written anew: what had its name goes first, so that no one
/// who holds that one open sees the new text.
pub(super) struct OpenOptions;

impl OpenOptions {
    pub(super) fn new() -> Self { Self }
    pub(super) fn write(&mut self, _: bool) -> &mut Self { self }
    pub(super) fn create(&mut self, _: bool) -> &mut Self { self }
    pub(super) fn truncate(&mut self, _: bool) -> &mut Self { self }
    pub(super) fn mode(&mut self, _: u32) -> &mut Self { self }
    pub(super) fn open(&self, path: impl AsRef<Path>) -> io::Result<File> {
        let path = path.as_ref();
        match std::fs::remove_file(path) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
            _ => (calls()?.make)(path),
        }
    }
}
