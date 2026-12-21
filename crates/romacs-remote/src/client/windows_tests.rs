//! The client on Windows: what its ssh is asked, a program's pipes read as a
//! connection, and a remote process on the pipes the caller makes. A remote
//! agent stands in: none runs on Windows.
use std::io::{BufReader, PipeReader, PipeWriter, Read, Write};
use std::process::Command;
use std::sync::Arc;
use std::time::{Duration, Instant};

use romacs_remote_proto::frame::{Codec, read_frame, read_handshake, write_frame, write_handshake};
use romacs_remote_proto::msg::{ErrorCode, Event, Frame, HelloOk, Request, Response};
use romacs_remote_proto::path::{RemotePath, parse_remote_path};

use super::super::conn::RemoteConn;
use super::super::{OwnedFd, RemoteManager, handle_remote_event, tailscale, transport};

const TTL: Duration = Duration::from_secs(5);

fn named(name: &str) -> RemotePath {
    parse_remote_path(name).unwrap_or_else(|| panic!("{name} names no remote file"))
}

/// What an agent says first: its handshake and its hello.
fn greeting(to: &mut impl Write, codec: Codec) {
    let hello = HelloOk {
        server_version: 1, uid: 1000, gid: 1000, user: "me".into(), home: "/home/me".into(), hostname: "box".into(), os: "linux".into(),
        arch: "x86_64".into(), pid: 7, capabilities: 0, daemon_epoch: 0, backend: "stand-in".into(),
    };
    write_handshake(to, codec).unwrap();
    write_frame(to, &Frame::Response { id: 0, res: Response::Hello(hello) }, codec).unwrap();
    to.flush().unwrap();
}

/// A pipe, our end first, as the VM makes one.
fn pipe(ours_reads: bool) -> std::io::Result<(OwnedFd, OwnedFd)> {
    let (read, write) = std::io::pipe()?;
    Ok(if ours_reads { (read.into(), write.into()) } else { (write.into(), read.into()) })
}

#[test]
fn ssh_shares_no_connection_whatever_comes_after() {
    let remote = named("/ssh:me@gate|ssh:you@box#2222:/f");
    let command = transport::build_ssh_command(&remote.hops, "exec agent");
    let args: Vec<&str> = command.get_args().map(|arg| arg.to_str().unwrap()).collect();
    let first = |option: &str| args.iter().find(|arg| arg.starts_with(option)).copied();
    assert_eq!(command.get_program(), "ssh");
    assert_eq!((first("ControlMaster="), first("ControlPath=")), (Some("ControlMaster=no"), Some("ControlPath=none")));
    assert!(args.windows(2).any(|pair| pair == ["-o", "BatchMode=yes"]), "{args:?}");
    assert!(args.windows(2).any(|pair| pair == ["-J", "me@gate"]), "{args:?}");
    assert!(args.ends_with(&["-p", "2222", "you@box", "--", "sh", "-c", "exec agent"]), "{args:?}");
}

/// The tokens' file is in the user's own folder, not where a variable of
/// Unix's points.
#[test]
fn the_endpoints_are_kept_in_the_users_own_folder() {
    let local = std::env::var_os("LOCALAPPDATA").expect("a Windows user's folder");
    assert_eq!(tailscale::endpoint_cache_path(), Some(std::path::Path::new(&local).join("romacs").join("remote-endpoints.json")));
}

#[test]
fn this_machine_has_no_agent_to_reach() {
    let manager = RemoteManager::default();
    let remote = named("/mock:local:/f");
    assert!(manager.get_or_connect(&remote).is_err_and(|error| error.code == ErrorCode::Unsupported));
    assert!(!manager.is_connected(&remote));
}

/// A Windows without its ssh says where to turn it on; another program that
/// is not there is named by its own error.
#[test]
fn a_missing_ssh_says_where_windows_has_it() {
    let missing = |kind: &str| transport::connect_stdio_child(
        "k".into(), kind.into(), Command::new("romacs-no-such-program"), TTL, Arc::new(|_: Event| {})).err().expect("no such program");
    for kind in ["ssh", "tailscale-ssh"] {
        assert!(missing(kind).message.contains("Optional features"), "{kind}");
    }
    assert!(!missing("docker-exec").message.contains("Optional features"));
}

/// A child's output is read past what it prints before the protocol, and the
/// child ends with its connection. The child types an agent's greeting from a
/// file, then reads its input, as an agent does.
#[test]
fn a_program_on_pipes_is_a_connection_and_ends_with_it() {
    let dir = tempfile::tempdir().unwrap();
    let mut bytes = b"Welcome to box\r\n".to_vec();
    greeting(&mut bytes, Codec::Json);
    std::fs::write(dir.path().join("greeting"), bytes).unwrap();
    let mut command = Command::new("cmd.exe");
    command.args(["/d", "/c", "type greeting & findstr nothing"]).current_dir(dir.path());
    transport::no_window(&mut command);
    let conn = transport::connect_stdio_child("k".into(), "ssh".into(), command, TTL, Arc::new(|_: Event| {})).unwrap();
    assert_eq!((conn.hello.user.as_str(), conn.transport_kind.as_str()), ("me", "ssh"));
    assert!(conn.is_alive());
    conn.close();
    let deadline = Instant::now() + Duration::from_secs(10);
    // The child's folder can go once the child has.
    while std::fs::remove_dir_all(dir.path()).is_err() {
        assert!(Instant::now() < deadline, "the child holds its folder yet");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// A stand-in agent on its ends: it starts one process, gives back what that
/// was sent, and ends it with status 7.
fn agent(input: PipeReader, mut output: PipeWriter) {
    greeting(&mut output, Codec::Postcard);
    let mut input = BufReader::new(input);
    let (_, codec) = read_handshake(&mut input).unwrap();
    let said = |stderr, data: &[u8]| Frame::Event(Event::ProcOutput { proc_id: 1, stderr, data: data.to_vec() });
    while let Ok(frame) = read_frame(&mut input, codec) {
        let Frame::Request { id, op } = frame else { continue };
        let answers = match op {
            Request::ProcSpawn { program, .. } => vec![
                said(false, program.as_bytes()),
                Frame::Response { id, res: Response::ProcSpawned { proc_id: 1, pid: 42, tty_name: None } },
                said(true, b"aside"),
            ],
            Request::ProcInput { data, eof: false, .. } => vec![said(false, &data)],
            Request::ProcInput { eof: true, .. } => vec![Frame::Event(Event::ProcExit { proc_id: 1, exit_code: Some(7), signal: None })],
            _ => vec![],
        };
        for frame in answers { write_frame(&mut output, &frame, codec).unwrap(); }
        output.flush().unwrap();
    }
}

#[test]
fn a_remote_process_runs_on_the_pipes_the_caller_makes() {
    let manager = RemoteManager::default().with_pipes(pipe);
    let remote = named("/ssh:me@box:/f");
    let ((from_agent, to_us), (from_us, to_agent)) = (std::io::pipe().unwrap(), std::io::pipe().unwrap());
    let served = std::thread::spawn(move || agent(from_us, to_us));
    let key = remote.connection_key();
    let (name, procs, watches) = (key.clone(), Arc::clone(&manager.procs), Arc::clone(&manager.watches));
    let sink = Arc::new(move |event: Event| handle_remote_event(&name, event, &procs, &watches));
    let conn = RemoteConn::from_streams(key.clone(), "stand-in".into(), from_agent, to_agent, TTL, sink, None).unwrap();
    manager.conns.lock().unwrap().insert(key, conn);

    let bridge = manager.spawn_process(&remote, "cat ".into(), vec![], vec![], None, true).unwrap();
    assert_eq!((bridge.remote_pid, bridge.proc_id), (42, 1));
    let mut stdin = std::fs::File::from(bridge.stdin_write);
    stdin.write_all(b"hello").unwrap();
    drop(stdin);
    let read = |end: OwnedFd| { let mut text = String::new(); std::fs::File::from(end).read_to_string(&mut text).unwrap(); text };
    assert_eq!(read(bridge.stdout_read), "cat hello", "what came before the answer, then what was sent, then the end");
    assert_eq!(read(bridge.stderr_read.unwrap()), "aside");
    assert_eq!(manager.take_proc_exit(&bridge.conn_key, 1), Some((Some(7), None)));
    drop(manager);
    served.join().unwrap();
}

/// Without a maker of pipes a remote process is an error, not a panic.
#[test]
fn a_manager_given_no_pipes_starts_no_process() {
    assert!((RemoteManager::default().make_pipe)(true).is_err());
}
