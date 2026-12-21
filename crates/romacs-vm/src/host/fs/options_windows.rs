//! How Windows opens and makes a file: std's options and a new file's mode.
use std::fs::File;
use std::io;
use std::path::Path;

use windows_sys::Win32::Storage::FileSystem::{FILE_GENERIC_READ, FILE_GENERIC_WRITE, FILE_WRITE_DATA};

use super::{ALL, creatable, identity, is, shuts};

/// How a file is opened and made: std's options, and the mode of a new file,
/// which std has none of on Windows.
#[derive(Clone, Debug)]
pub struct OpenOptions {
    std: std::fs::OpenOptions,
    make: Make,
    append: bool,
    read: bool,
    mode: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Make {
    No,
    Missing,
    New,
}

impl Default for OpenOptions {
    // HOST(pure): options in memory
    fn default() -> Self {
        Self::new()
    }
}

/// As std's of the same names.
impl OpenOptions {
    // HOST(pure): options in memory
    #[must_use]
    pub fn new() -> Self {
        Self { std: std::fs::OpenOptions::new(), make: Make::No, append: false, read: false, mode: 0o666 }
    }
    // HOST(pure): options in memory
    pub fn read(&mut self, on: bool) -> &mut Self {
        self.std.read(on);
        self.read = on;
        self
    }
    // HOST(pure): options in memory
    pub fn write(&mut self, on: bool) -> &mut Self {
        self.std.write(on);
        self
    }
    // HOST(pure): options in memory
    pub fn append(&mut self, on: bool) -> &mut Self {
        self.std.append(on);
        self.append = on;
        self
    }
    // HOST(pure): options in memory
    pub fn truncate(&mut self, on: bool) -> &mut Self {
        self.std.truncate(on);
        self
    }
    // HOST(pure): options in memory
    pub fn create(&mut self, on: bool) -> &mut Self {
        self.std.create(on);
        if self.make != Make::New { self.make = if on { Make::Missing } else { Make::No }; }
        self
    }
    // HOST(pure): options in memory
    pub fn create_new(&mut self, on: bool) -> &mut Self {
        self.std.create_new(on);
        self.make = if on { Make::New } else { Make::No };
        self
    }
    /// The mode a file is made with, before the umask. One that keeps others
    /// from reading makes it this user's alone; any other gives it the rules
    /// of its directory. A file that is there keeps its own.
    // HOST(pure): options in memory
    pub fn mode(&mut self, mode: u32) -> &mut Self {
        self.mode = mode;
        self
    }

    /// PATH opened with these options.
    ///
    /// # Errors
    /// The call's own, and `PermissionDenied` when a file that is to shut
    /// others out would not.
    // HOST(acquisition): opens PATH, which may create it
    pub fn open(&self, path: impl AsRef<Path>) -> io::Result<File> {
        let path = path.as_ref();
        if self.make != Make::No { creatable(path)?; }
        if self.make == Make::No || !shuts(self.mode) { return self.std.open(path); }
        let writing = if self.append { FILE_GENERIC_WRITE & !FILE_WRITE_DATA } else { FILE_GENERIC_WRITE };
        let made = identity::make_private(path, if self.read { writing | FILE_GENERIC_READ } else { writing }, ALL);
        match made {
            Err(error) if self.make == Make::Missing && is(&error, libc::EEXIST) => self.std.clone().create(false).open(path),
            made => made,
        }
    }
}
