//! A named pipe found through a file (`romacs_record::pipe`), as Lisp's
//! `make-network-process` makes one with `:family pipe`: what `host::listen_local`
//! and `host::connect_local` are for a local socket, its sources the wait
//! registry's (`registry_pipe.rs`).
use std::io;
use std::path::Path;

/// How long a connect waits for a pipe whose instances are all taken: its
/// server makes another as soon as one is, unless its evaluator left many
/// waiting. A moment, as the editor waits with it.
const PIPE_ROOM: std::time::Duration = std::time::Duration::from_millis(100);

/// A named pipe listening, FILE made to say where (`romacs_record::pipe`), as
/// the wait source it is. FILE is there only once the pipe listens.
// HOST(acquisition): a pipe's server, and the file it is found through
pub(crate) fn listen_pipe(file: &Path) -> io::Result<romacs_core::turn::SourceKey> {
    crate::host::record::gate(|| format!("listen {}", crate::host::bytes(file)))?;
    let (server, first) = romacs_record::pipe::Server::new()?;
    server.publish(file)?;
    super::add_pipe_listener(server, first).inspect_err(|_| { let _ = std::fs::remove_file(file); })
}

/// A connection to the named pipe FILE says, as its reading wait source.
// HOST(acquisition): a connection, which waits `PIPE_ROOM` at most for a pipe that is full (acquisition first)
pub(crate) fn connect_pipe(file: &Path) -> io::Result<romacs_core::turn::SourceKey> {
    crate::host::record::gate(|| format!("connect {}", crate::host::bytes(file)))?;
    super::add_pipe(crate::host::blocking::blocking("connect", "block", || romacs_record::pipe::connect(file, PIPE_ROOM))?)
}
