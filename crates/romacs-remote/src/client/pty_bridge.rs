//! `romacs-remote pty-bridge`: one local terminal attached to a persistent
//! remote PTY. Runs inside the local terminal emulator: forwards its stdin
//! and window size to the remote PTY and the PTY's output (recent output
//! replayed first) to its stdout. A local hangup or a lost link only
//! detaches; the remote shell lives on in the remote daemon.
//! `pty-list` and `pty-close` manage those PTYs from scripts and Lisp.
use std::io::{self, Read, Write};
use std::os::fd::AsFd;
use std::os::unix::net::UnixStream;
use std::os::unix::process::CommandExt;
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;
use std::time::Duration;

use crossbeam_channel::{Sender, unbounded};
use romacs_remote_proto::msg::{CAP_PERSISTENT_PTY, ErrorCode, Event, PtyInfo, Request, Response, RpcError};
use romacs_remote_proto::path::{RemotePath, parse_remote_path};
use rustix::termios::{OptionalActions, Termios, isatty, tcgetattr, tcgetwinsize, tcsetattr};

use super::conn::{EventSink, RemoteConn};
use super::transport::{Serve, connect_serving};

/// Exit status when the remote cannot hold persistent PTYs and no fallback
/// command was given.
pub const EXIT_UNSUPPORTED: u8 = 3;
/// Exit status when the link to the daemon is lost (as ssh's 255).
pub const EXIT_LINK_LOST: u8 = 255;

/// What `pty-bridge` was asked to do.
pub struct BridgeArgs {
    pub remote: String,
    pub name: Option<String>,
    pub shell: String,
    /// The command to exec instead when the remote lacks persistent PTYs.
    pub fallback: Vec<String>,
}

enum BridgeEvent {
    Exited(Option<i32>, Option<i32>),
    Hangup,
}

fn rpc_text(err: &RpcError) -> String {
    err.message.clone()
}

/// Connect to the daemon serving `remote`, if it holds persistent PTYs.
fn connect_persistent(remote: &RemotePath, sink: EventSink) -> Option<Arc<RemoteConn>> {
    let conn = connect_serving(remote, Serve::Daemon, Duration::from_secs(5), sink).ok()?;
    if conn.hello.capabilities & CAP_PERSISTENT_PTY != 0 {
        Some(conn)
    } else {
        conn.close();
        None
    }
}

fn parse(remote: &str) -> Result<RemotePath, String> {
    parse_remote_path(remote).ok_or_else(|| format!("not a remote file name: {remote}"))
}

/// Run the bridge; returns the process exit status.
pub fn run_bridge(args: &BridgeArgs) -> Result<u8, String> {
    let remote = parse(&args.remote)?;
    let (ev_tx, ev_rx) = unbounded::<BridgeEvent>();
    let target = Arc::new(AtomicU64::new(0));
    let Some(conn) = connect_persistent(&remote, output_sink(Arc::clone(&target), ev_tx.clone())) else {
        return exec_fallback(&args.fallback);
    };
    let size = local_size();
    let info = open_pty(&conn, args, &remote, size)?;
    target.store(info.proc_id, Ordering::Relaxed);
    let _raw = RawMode::enter();
    match conn.call(Request::PtyAttach { proc_id: info.proc_id, cols: size.0, rows: size.1 }) {
        Ok(Response::PtyAttached(_)) => {}
        Ok(other) => return Err(format!("unexpected attach reply: {other:?}")),
        Err(e) => return Err(rpc_text(&e)),
    }
    spawn_stdin_pump(Arc::clone(&conn), info.proc_id, ev_tx.clone());
    spawn_signal_pumps(&conn, info.proc_id, &ev_tx)?;
    Ok(wait_for_end(&conn, info.proc_id, &ev_rx))
}

fn wait_for_end(conn: &RemoteConn, proc_id: u64, events: &crossbeam_channel::Receiver<BridgeEvent>) -> u8 {
    loop {
        match events.recv_timeout(Duration::from_millis(500)) {
            Ok(BridgeEvent::Exited(code, signal)) => return exit_status(code, signal),
            Ok(BridgeEvent::Hangup) => {
                let _ = conn.call_with_timeout(Request::PtyDetach { proc_id }, Duration::from_secs(1));
                return 0;
            }
            Err(_) if !conn.is_alive() => {
                let mut out = io::stdout().lock();
                let _ = out.write_all(b"\r\n[romacs-remote: link lost; the remote shell keeps running]\r\n");
                let _ = out.flush();
                return EXIT_LINK_LOST;
            }
            Err(_) => {}
        }
    }
}

/// The local exit status mirroring the remote shell's.
pub fn exit_status(code: Option<i32>, signal: Option<i32>) -> u8 {
    match (code, signal) {
        (Some(c), _) => u8::try_from(c & 0xff).unwrap_or(1),
        (None, Some(s)) => u8::try_from((128 + s) & 0xff).unwrap_or(1),
        (None, None) => 1,
    }
}

fn exec_fallback(fallback: &[String]) -> Result<u8, String> {
    let Some((program, rest)) = fallback.split_first() else {
        eprintln!("romacs-remote: the remote does not hold persistent PTYs");
        return Ok(EXIT_UNSUPPORTED);
    };
    let err = Command::new(program).args(rest).exec();
    Err(format!("exec {program}: {err}"))
}

fn open_pty(conn: &RemoteConn, args: &BridgeArgs, remote: &RemotePath, size: (u16, u16)) -> Result<PtyInfo, String> {
    let term = std::env::var("TERM").ok().filter(|t| !t.is_empty() && t != "dumb");
    let mut env = vec![("TERM".to_owned(), term.unwrap_or_else(|| "xterm-256color".to_owned()))];
    if let Ok(colorterm) = std::env::var("COLORTERM") {
        env.push(("COLORTERM".to_owned(), colorterm));
    }
    let req = Request::PtyOpen {
        name: args.name.clone(),
        program: args.shell.clone(),
        args: vec!["-l".to_owned()],
        cwd: remote.localname.clone(),
        env,
        cols: size.0,
        rows: size.1,
    };
    match conn.call(req) {
        Ok(Response::PtyOpened { info, .. }) => Ok(info),
        Ok(other) => Err(format!("unexpected open reply: {other:?}")),
        Err(e) => Err(rpc_text(&e)),
    }
}

/// Write the attached PTY's output to stdout; report its exit.
fn output_sink(target: Arc<AtomicU64>, events: Sender<BridgeEvent>) -> EventSink {
    Arc::new(move |ev: Event| match ev {
        Event::ProcOutput { proc_id, data, .. } if proc_id == target.load(Ordering::Relaxed) => {
            let mut out = io::stdout().lock();
            let _ = out.write_all(&data);
            let _ = out.flush();
        }
        Event::ProcExit { proc_id, exit_code, signal } if proc_id == target.load(Ordering::Relaxed) => {
            let _ = events.send(BridgeEvent::Exited(exit_code, signal));
        }
        _ => {}
    })
}

fn spawn_stdin_pump(conn: Arc<RemoteConn>, proc_id: u64, events: Sender<BridgeEvent>) {
    let _ = thread::Builder::new().name("romacs-ptyb-in".into()).spawn(move || {
        let mut stdin = io::stdin().lock();
        let mut buf = [0u8; 8192];
        loop {
            match stdin.read(&mut buf) {
                Ok(n) if n > 0 => {
                    let data = buf[..n].to_vec();
                    if conn.fire_and_forget(Request::ProcInput { proc_id, data, eof: false }).is_err() {
                        break;
                    }
                }
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                _ => {
                    let _ = events.send(BridgeEvent::Hangup);
                    break;
                }
            }
        }
    });
}

/// Forward SIGWINCH as a resize, and take SIGHUP/SIGTERM as a hangup.
fn spawn_signal_pumps(conn: &Arc<RemoteConn>, proc_id: u64, events: &Sender<BridgeEvent>) -> Result<(), String> {
    let winch = signal_stream(signal_hook::consts::SIGWINCH)?;
    let conn = Arc::clone(conn);
    let _ = thread::Builder::new().name("romacs-ptyb-winch".into()).spawn(move || {
        let mut winch = winch;
        let mut byte = [0u8; 64];
        while winch.read(&mut byte).is_ok_and(|n| n > 0) {
            let (cols, rows) = local_size();
            let _ = conn.fire_and_forget(Request::ProcResize { proc_id, cols, rows });
        }
    });
    for sig in [signal_hook::consts::SIGHUP, signal_hook::consts::SIGTERM] {
        let mut stream = signal_stream(sig)?;
        let events = events.clone();
        let _ = thread::Builder::new().name("romacs-ptyb-hup".into()).spawn(move || {
            let mut byte = [0u8; 1];
            if stream.read(&mut byte).is_ok() {
                let _ = events.send(BridgeEvent::Hangup);
            }
        });
    }
    Ok(())
}

/// A stream that yields a byte each time `signal` arrives.
fn signal_stream(signal: i32) -> Result<UnixStream, String> {
    let (read, write) = UnixStream::pair().map_err(|e| e.to_string())?;
    signal_hook::low_level::pipe::register(signal, write).map_err(|e| e.to_string())?;
    Ok(read)
}

/// The local terminal's (cols, rows), or 80x24 when stdin is no terminal.
fn local_size() -> (u16, u16) {
    match tcgetwinsize(io::stdin().as_fd()) {
        Ok(ws) if ws.ws_col > 0 && ws.ws_row > 0 => (ws.ws_col, ws.ws_row),
        _ => (80, 24),
    }
}

/// The local terminal in raw mode, restored on drop: the remote PTY does
/// all line editing and echo.
struct RawMode(Option<Termios>);

impl RawMode {
    fn enter() -> Self {
        let stdin = io::stdin();
        if !isatty(stdin.as_fd()) {
            return Self(None);
        }
        let Ok(saved) = tcgetattr(stdin.as_fd()) else { return Self(None) };
        let mut raw = saved.clone();
        raw.make_raw();
        let _ = tcsetattr(stdin.as_fd(), OptionalActions::Now, &raw);
        Self(Some(saved))
    }
}

impl Drop for RawMode {
    fn drop(&mut self) {
        if let Some(saved) = &self.0 {
            let _ = tcsetattr(io::stdin().as_fd(), OptionalActions::Now, saved);
        }
    }
}

/// Connect for `pty-list`/`pty-close`: the daemon, or an Unsupported error.
fn manage_conn(remote: &str) -> Result<Arc<RemoteConn>, String> {
    let remote = parse(remote)?;
    connect_persistent(&remote, Arc::new(|_| {}))
        .ok_or_else(|| "the remote does not hold persistent PTYs".to_owned())
}

/// The remote's persistent PTYs.
pub fn list(remote: &str) -> Result<Vec<PtyInfo>, String> {
    let conn = manage_conn(remote)?;
    let res = conn.call(Request::PtyList);
    conn.close();
    match res {
        Ok(Response::PtyList(infos)) => Ok(infos),
        Ok(other) => Err(format!("unexpected list reply: {other:?}")),
        Err(e) => Err(rpc_text(&e)),
    }
}

/// Hang up the remote's persistent PTY called `name`.
pub fn close(remote: &str, name: &str) -> Result<(), String> {
    let conn = manage_conn(remote)?;
    let found = match conn.call(Request::PtyList) {
        Ok(Response::PtyList(infos)) => infos.into_iter().find(|i| i.name.as_deref() == Some(name)),
        Ok(_) => None,
        Err(e) => return Err(rpc_text(&e)),
    };
    let Some(info) = found else {
        return Err(format!("no persistent PTY named {name}"));
    };
    let res = conn.call_with_timeout(Request::PtyClose { proc_id: info.proc_id }, Duration::from_secs(10));
    conn.close();
    match res {
        Ok(_) => Ok(()),
        Err(e) if e.code == ErrorCode::NotFound => Ok(()),
        Err(e) => Err(rpc_text(&e)),
    }
}

#[cfg(test)]
mod tests {
    use super::exit_status;

    #[test]
    fn exit_status_mirrors_the_remote_shell() {
        assert_eq!(exit_status(Some(0), None), 0);
        assert_eq!(exit_status(Some(3), None), 3);
        assert_eq!(exit_status(None, Some(9)), 137);
        assert_eq!(exit_status(None, None), 1);
    }
}
