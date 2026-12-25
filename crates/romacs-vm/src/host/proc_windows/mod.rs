//! Windows's processes in host terms: what `subprocess/windows.rs` and
//! `prim/leaf/process/make_windows.rs` fill Romacs's per-system process
//! functions with. Each part answers to a Linux one:
//!
//! | Here | Linux |
//! |---|---|
//! | `registry`: sources by key, their levels, waits on them | the descriptor table and poll(2) |
//! | `pipe`: a child's standard stream | pipe(2) |
//! | `spawn`: `CreateProcessW`, only the named handles inherited | `posix_spawn` with the descriptors placed |
//! | `job`: one job a child | the process group of `setsid` |
//! | `children`: each child's process handle and job until it is reaped | the kernel's unreaped child, pinning its pid |
//! | `console`: Ctrl-C on a child's own console, raised by a helper | SIGINT to the child's process group |
//! | `socket`: a local stream socket, by Winsock | `std::os::unix::net` |
//! | `romacs_record::pipe`: the agents' endpoint, a named pipe | the same |
//! | `helper`: a process that serves this one over two pipes | `romacs_keeper::spawn` with a socket |
//! | `io`: a source's overlapped reads and writes, on a pipe or a socket | read(2) and write(2) |
//!
//! None of it runs Lisp or holds a Lisp value.
mod children;
mod console;
mod helper;
mod io;
mod job;
mod local_pipe;
mod pipe;
mod quote;
mod registry;
mod socket;
mod spawn;

pub(crate) use children::{TERMINATED, ended, exited_now, forget, interrupt, let_go, terminate, wait, watch};
pub use console::{OPTION as CONSOLE_SIGNAL_OPTION, signal_console};
pub use helper::{Helper, start_helper};
pub(crate) use job::outlived;
pub(crate) use local_pipe::{connect_pipe, listen_pipe};
pub(crate) use pipe::{child_input, pipe};
pub(crate) use registry::{
    abort, accept, add_listener, add_null, add_pipe, add_pipe_listener, add_reader, add_socket, add_wake, add_writer, close, half_closes, poll, read, shut_write,
    socket_name, socket_writer, wake, write,
};
pub(crate) use socket::{connect, listen};
pub use spawn::program_line;
pub(crate) use spawn::{Spawn, spawn};
