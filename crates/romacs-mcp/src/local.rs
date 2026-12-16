//! The local stream socket a relay reaches its editor through, and where a
//! route leads.
//!
//! On Unix a `UnixStream` to the path, a route being a link the connect
//! follows. On Windows, whose `AF_UNIX` connect follows no file link, a route
//! `KEY.sock` is the file `KEY.route` beside it (lisp/agents's
//! `romacs-agent--lead`), its one line the endpoint, read at each connect.
//! Its socket is Winsock's: std's own `UnixStream` is unstable at the pinned
//! toolchain, and no locked crate makes one. std's `TcpStream` carries it:
//! its reads, writes, shutdown, timeouts and duplicate are a stream
//! socket's, whatever its family; its address methods, TCP's alone, are
//! never called. The Winsock calls that make it are `winsock.rs`'s.
use std::io;
use std::path::Path;

#[cfg(windows)]
#[path = "winsock.rs"]
mod winsock;

#[cfg(unix)]
pub(crate) use std::os::unix::net::UnixStream as Stream;
#[cfg(windows)]
pub(crate) use std::net::TcpStream as Stream;

/// A stream connected to the socket PATH names, or that its route leads to.
#[cfg(unix)]
pub(crate) fn connect(path: &Path) -> io::Result<Stream> {
    Stream::connect(path)
}

/// A stream connected to the socket PATH names, or that its route leads to.
#[cfg(windows)]
pub(crate) fn connect(path: &Path) -> io::Result<Stream> {
    winsock::connect(&route::endpoint(path)?).map(Stream::from)
}

/// What the path is now, so a relinked route is seen: a link's or socket's
/// inode and change time; on Windows the route file's (or else the path's)
/// creation and last write, which a replaced route file changes.
#[cfg(unix)]
pub(crate) fn identity(path: &Path) -> Option<(u64, i64, i64)> {
    use std::os::unix::fs::MetadataExt;
    std::fs::symlink_metadata(path).ok().map(|m| (m.ino(), m.ctime(), m.ctime_nsec()))
}

#[cfg(windows)]
pub(crate) fn identity(path: &Path) -> Option<(u64, i64, i64)> {
    use std::os::windows::fs::MetadataExt;
    let route = path.with_extension("route");
    let meta = std::fs::symlink_metadata(&route).or_else(|_| std::fs::symlink_metadata(path)).ok()?;
    Some((meta.creation_time(), i64::try_from(meta.last_write_time()).unwrap_or(i64::MAX), i64::try_from(meta.len()).unwrap_or(i64::MAX)))
}

/// Windows's route files: read whole or refused, never followed through a
/// link, never leading outside the runtime directory they are in.
#[cfg(windows)]
#[forbid(unsafe_code)]
pub(crate) mod route {
    use std::io::{self, Read};
    use std::path::{Path, PathBuf};

    /// The most a route file holds: an endpoint's name is at most 107 bytes.
    const MOST: u64 = 1024;

    fn refused(path: &Path, why: &str) -> io::Error {
        io::Error::new(io::ErrorKind::InvalidData, format!("{}: {why}", path.display()))
    }

    /// The endpoint PATH leads to: the line of the route file beside it, when
    /// there is one, else PATH itself. The route file is a plain file
    /// (no link, junction or other reparse point), at most `MOST` bytes, one
    /// line of UTF-8 ending in a newline; the endpoint it names is a socket
    /// of the same runtime directory's `editor/`, where an editor's own
    /// endpoint is (`romacs-agent--own-socket`). Anything else is refused.
    pub(crate) fn endpoint(path: &Path) -> io::Result<PathBuf> {
        use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
        let file = path.with_extension("route");
        // Opened as itself, never through a link (FILE_FLAG_OPEN_REPARSE_POINT), and asked of the handle opened: what
        // is read is what was checked.
        let opened = match std::fs::OpenOptions::new().read(true).custom_flags(0x0020_0000).open(&file) {
            Ok(opened) => opened,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(path.to_path_buf()),
            Err(error) => return Err(error),
        };
        let meta = opened.metadata()?;
        // FILE_ATTRIBUTE_REPARSE_POINT: a link, a junction, or any other.
        if !meta.is_file() || meta.file_attributes() & 0x400 != 0 { return Err(refused(&file, "a route is a plain file")); }
        let mut text = String::new();
        opened.take(MOST + 1).read_to_string(&mut text)?;
        let line = text.strip_suffix('\n').filter(|line| !line.is_empty() && !line.contains(['\n', '\r', '\0']) && text.len() as u64 <= MOST)
            .ok_or_else(|| refused(&file, "a route is one line of an endpoint's name"))?;
        let endpoint = PathBuf::from(line);
        let editors = file.parent().and_then(Path::parent).map(|root| root.join("editor"));
        if !endpoint.is_absolute() || endpoint.parent() != editors.as_deref() {
            return Err(refused(&file, "a route leads only to an editor's endpoint beside it"));
        }
        Ok(endpoint)
    }
}
