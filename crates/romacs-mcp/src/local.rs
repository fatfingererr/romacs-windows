//! The local stream a relay reaches its editor through, and where a route
//! leads.
//!
//! On Unix a `UnixStream` to the path, a route being a link the connect
//! follows. On Windows a named pipe, found through a file (`romacs_record::pipe`):
//! a route `KEY.sock` is the file `KEY.route` beside it (lisp/agents's
//! `romacs-agent--lead`), its one line the name of the editor's own file in
//! the runtime directory's `editor/`, read at each connect; the bytes are
//! `pipe_stream.rs`'s.
use std::io;
use std::path::Path;

#[cfg(windows)]
#[path = "pipe_stream.rs"]
mod pipe_stream;

#[cfg(unix)]
pub(crate) use std::os::unix::net::UnixStream as Stream;
#[cfg(windows)]
pub(crate) use pipe_stream::PipeStream as Stream;

/// A stream connected to the socket PATH names, or that its route leads to.
#[cfg(unix)]
pub(crate) fn connect(path: &Path) -> io::Result<Stream> {
    Stream::connect(path)
}

/// How long a connect waits while the editor has no room: as both relays try
/// again, or tell the harness, it is short.
#[cfg(windows)]
const ROOM: std::time::Duration = std::time::Duration::from_millis(250);

/// A stream connected to the endpoint PATH is the file of, or that its route
/// leads to.
#[cfg(windows)]
pub(crate) fn connect(path: &Path) -> io::Result<Stream> {
    Stream::new(romacs_record::pipe::connect(&route::endpoint(path)?, ROOM)?)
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

    /// The most of a route file that is read: more than a name has.
    const MOST: u64 = 64;

    fn refused(path: &Path, why: &str) -> io::Error {
        io::Error::new(io::ErrorKind::InvalidData, format!("{}: {why}", path.display()))
    }

    /// The endpoint's file PATH leads to: the one the route file beside it
    /// names, when there is one, else PATH itself. The route file is a plain
    /// file (no link, junction or other reparse point) of one line, a number
    /// and `.pipe`: an editor's own endpoint's file in the same runtime
    /// directory's `editor/` (`romacs-agent--own-socket`). It is no path, so
    /// it leads nowhere else. Anything else is refused.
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
        opened.take(MOST).read_to_string(&mut text)?;
        let editor = text.strip_suffix('\n').filter(|name| {
            name.strip_suffix(".pipe").is_some_and(|number| !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit()))
        });
        let root = file.parent().and_then(Path::parent);
        editor.zip(root).map(|(name, root)| root.join("editor").join(name))
            .ok_or_else(|| refused(&file, "a route is one line, the name of an editor's endpoint"))
    }
}

/// Where a route leads on Windows, and the stream that reaches it.
#[cfg(all(test, windows))]
mod tests {
    use super::{connect, route};
    use romacs_record::pipe::Server;
    use std::io::{self, Read, Write};
    use std::path::PathBuf;

    /// A runtime directory of this test's own, gone with it.
    struct Root(PathBuf);

    impl Root {
        fn new(name: &str) -> Self {
            let root = std::env::temp_dir().join(format!("romacs-route-{name}-{}", std::process::id()));
            for part in ["route", "editor"] { std::fs::create_dir_all(root.join(part)).unwrap(); }
            Self(root)
        }
        fn route(&self, line: &str) -> PathBuf {
            std::fs::write(self.0.join("route/KEY.route"), line).unwrap();
            self.0.join("route/KEY.sock")
        }
    }

    impl Drop for Root {
        fn drop(&mut self) { let _ = std::fs::remove_dir_all(&self.0); }
    }

    #[test]
    fn a_route_leads_to_an_editor_s_endpoint_beside_it_alone() {
        let root = Root::new("leads");
        assert_eq!(route::endpoint(&root.route("1234.pipe\n")).unwrap(), root.0.join("editor").join("1234.pipe"));
        for line in ["", "\n", "1234.pipe", ".pipe\n", "1234.sock\n", "host.pipe\n", "..\\1234.pipe\n", "editor/1234.pipe\n", "C:\\1234.pipe\n",
                     "\\\\.\\pipe\\1234.pipe\n", "1234.pipe\n\n", "1234.pipe\r\n", "1\u{0664}.pipe\n"] {
            assert_eq!(route::endpoint(&root.route(line)).unwrap_err().kind(), io::ErrorKind::InvalidData, "{line:?}");
        }
        assert!(route::endpoint(&root.route(&format!("{}.pipe\n", "1".repeat(80)))).is_err());
        // With no route beside it, a path is the endpoint's file itself.
        let own = root.0.join("editor/77.pipe");
        assert_eq!(route::endpoint(&own).unwrap(), own);
    }

    #[test]
    fn a_relay_follows_its_route_to_each_editor_in_turn() {
        let root = Root::new("follows");
        for editor in ["11.pipe", "222.pipe"] {
            let (server, first) = Server::new().unwrap();
            server.publish(&root.0.join("editor").join(editor)).unwrap();
            let mut relay = connect(&root.route(&format!("{editor}\n"))).unwrap();
            let mut there = super::Stream::new(first).unwrap();
            relay.write_all(editor.as_bytes()).unwrap();
            let mut said = vec![0; editor.len()];
            there.read_exact(&mut said).unwrap();
            assert_eq!(said, editor.as_bytes());
        }
        // The editor has ended; its file and the route are still there.
        assert_eq!(connect(&root.0.join("route/KEY.sock")).err().unwrap().raw_os_error(), Some(romacs_record::pipe::REFUSED));
    }
}
