//! Multiplexed remote process execution (`Exec`) and long-lived async
//! processes/PTYs (`ProcSpawn`, `ProcInput`, `ProcResize`, `ProcSignal`).
use std::collections::HashMap;
use std::fs::File;
use std::io::{Read, Write};
use std::os::fd::{AsFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;

use crossbeam_channel::Sender;
use romacs_keeper::spawn::{self, End, Spec, Status};
use romacs_remote_proto::msg::{ErrorCode, Event, ExecResult, Frame, Response, RpcError};
use rustix::termios::{Winsize, tcsetwinsize};

struct ManagedProc {
    pid: i32,
    pidfd: OwnedFd,
    stdin: Option<File>,
    pty_master: Option<OwnedFd>,
    is_pty: bool,
}

pub struct ProcManager {
    next_id: AtomicU64,
    procs: Arc<Mutex<HashMap<u64, ManagedProc>>>,
    tx: Sender<Frame>,
}

impl ProcManager {
    pub fn new(tx: Sender<Frame>) -> Self {
        Self { next_id: AtomicU64::new(1), procs: Arc::new(Mutex::new(HashMap::new())), tx }
    }

    pub fn spawn_async(
        &self,
        program: &str,
        args: &[String],
        cwd: &str,
        env: &[(String, String)],
        pty: Option<(u16, u16)>,
        separate_stderr: bool,
    ) -> Result<Response, RpcError> {
        let resolved = resolve_program(program)?;
        let env_vec = merged_env(env);
        let argv = build_argv(&resolved, args);
        let fds = if pty.is_some() {
            vec![(0, End::Pty), (1, End::Pty), (2, End::Pty)]
        } else {
            vec![(0, End::Reads), (1, End::Writes), (2, End::Writes)]
        };
        let spec = Spec {
            argv,
            env: env_vec,
            cwd: cwd.as_bytes().to_vec(),
            umask: current_umask(),
            limits: Vec::new(),
            sigmask: 0,
            setsid: true,
            fds,
            pty_size: pty.unwrap_or((80, 24)),
        };
        let mut child = spawn::spawn(&spec).map_err(|e| RpcError::from_io(&e))?;
        let proc_id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let pid = child.pid;
        let is_pty = pty.is_some();

        let (stdin_file, pty_master, readers) = split_child_fds(&mut child.fds, is_pty, separate_stderr)?;
        let tty_name = pty_master.as_ref().and_then(pts_name);

        let managed = ManagedProc {
            pid,
            pidfd: child.pidfd,
            stdin: stdin_file,
            pty_master,
            is_pty,
        };
        self.procs
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(proc_id, managed);

        spawn_io_pumps(proc_id, readers, Arc::clone(&self.procs), self.tx.clone());
        Ok(Response::ProcSpawned { proc_id, pid: pid.cast_unsigned(), tty_name })
    }

    pub fn send_input(&self, proc_id: u64, data: &[u8], eof: bool) -> Result<Response, RpcError> {
        let mut guard = self.procs.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let Some(proc_entry) = guard.get_mut(&proc_id) else {
            return Err(RpcError::new(ErrorCode::NotFound, format!("Unknown remote process {proc_id}")));
        };
        if !data.is_empty() {
            if let Some(ref mut writer) = proc_entry.stdin {
                writer.write_all(data).map_err(|e| RpcError::from_io(&e))?;
                let _ = writer.flush();
            } else {
                return Err(RpcError::new(ErrorCode::Io, "Process stdin already closed"));
            }
        }
        if eof && !proc_entry.is_pty {
            proc_entry.stdin = None;
        } else if eof && proc_entry.is_pty
            && let Some(ref mut writer) = proc_entry.stdin
        {
            let _ = writer.write_all(&[0x04]);
            let _ = writer.flush();
        }
        Ok(Response::Ok)
    }

    pub fn resize(&self, proc_id: u64, cols: u16, rows: u16) -> Result<Response, RpcError> {
        let guard = self.procs.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let Some(proc_entry) = guard.get(&proc_id) else {
            return Err(RpcError::new(ErrorCode::NotFound, format!("Unknown remote process {proc_id}")));
        };
        if let Some(ref master) = proc_entry.pty_master {
            let ws = Winsize { ws_row: rows, ws_col: cols, ws_xpixel: 0, ws_ypixel: 0 };
            let _ = tcsetwinsize(master.as_fd(), ws);
        }
        Ok(Response::Ok)
    }

    pub fn signal(&self, proc_id: u64, sig: i32) -> Result<Response, RpcError> {
        let guard = self.procs.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let Some(proc_entry) = guard.get(&proc_id) else {
            return Ok(Response::Ok);
        };
        let _ = spawn::signal(&proc_entry.pidfd, Some(proc_entry.pid), sig);
        Ok(Response::Ok)
    }

    pub fn kill_all(&self) {
        let guard = self.procs.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        for proc_entry in guard.values() {
            let _ = spawn::signal(&proc_entry.pidfd, Some(proc_entry.pid), 15);
        }
    }
}

type ReaderStream = (File, bool);
type SplitFds = (Option<File>, Option<OwnedFd>, Vec<ReaderStream>);

fn split_child_fds(
    fds: &mut Vec<OwnedFd>,
    is_pty: bool,
    separate_stderr: bool,
) -> Result<SplitFds, RpcError> {
    if is_pty {
        let master = fds.pop().ok_or_else(|| RpcError::new(ErrorCode::Io, "Missing PTY master fd"))?;
        let reader_fd = master.try_clone().map_err(|e| RpcError::from_io(&e))?;
        let writer_fd = master.try_clone().map_err(|e| RpcError::from_io(&e))?;
        return Ok((Some(File::from(writer_fd)), Some(master), vec![(File::from(reader_fd), false)]));
    }
    let mut drain = fds.drain(..);
    let stdin_fd = drain.next().ok_or_else(|| RpcError::new(ErrorCode::Io, "Missing stdin fd"))?;
    let stdout_fd = drain.next().ok_or_else(|| RpcError::new(ErrorCode::Io, "Missing stdout fd"))?;
    let stderr_fd = drain.next();
    let mut readers = vec![(File::from(stdout_fd), false)];
    if let Some(err_fd) = stderr_fd {
        readers.push((File::from(err_fd), separate_stderr));
    }
    Ok((Some(File::from(stdin_fd)), None, readers))
}

fn spawn_io_pumps(
    proc_id: u64,
    readers: Vec<ReaderStream>,
    procs: Arc<Mutex<HashMap<u64, ManagedProc>>>,
    tx: Sender<Frame>,
) {
    let handles: Vec<_> = readers
        .into_iter()
        .map(|(mut file, is_stderr)| {
            let tx_c = tx.clone();
            thread::Builder::new()
                .name(format!("romacs-rproc-{proc_id}"))
                .spawn(move || {
                    let mut buf = [0u8; 16_384];
                    loop {
                        match file.read(&mut buf) {
                            Ok(0) | Err(_) => break,
                            Ok(n) => {
                                let ev = Event::ProcOutput {
                                    proc_id,
                                    stderr: is_stderr,
                                    data: buf[..n].to_vec(),
                                };
                                if tx_c.send(Frame::Event(ev)).is_err() {
                                    break;
                                }
                            }
                        }
                    }
                })
                .ok()
        })
        .collect();

    let _ = thread::Builder::new()
        .name(format!("romacs-rreap-{proc_id}"))
        .spawn(move || {
            for handle in handles.into_iter().flatten() {
                let _ = handle.join();
            }
            let (exit_code, signal) = wait_and_remove(proc_id, &procs);
            let _ = tx.send(Frame::Event(Event::ProcExit { proc_id, exit_code, signal }));
        });
}

fn wait_and_remove(proc_id: u64, procs: &Mutex<HashMap<u64, ManagedProc>>) -> (Option<i32>, Option<i32>) {
    loop {
        let status = {
            let guard = procs.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            let Some(entry) = guard.get(&proc_id) else {
                return (None, None);
            };
            spawn::wait(&entry.pidfd)
        };
        match status {
            Some(Status::Exited(code)) => {
                procs.lock().unwrap_or_else(std::sync::PoisonError::into_inner).remove(&proc_id);
                return (Some(code), None);
            }
            Some(Status::Signaled(sig)) => {
                procs.lock().unwrap_or_else(std::sync::PoisonError::into_inner).remove(&proc_id);
                return (None, Some(sig));
            }
            _ => thread::sleep(std::time::Duration::from_millis(5)),
        }
    }
}

/// Run a synchronous remote command (`process-file`), respecting `cancelled`.
pub fn exec_sync(
    program: &str,
    args: &[String],
    cwd: &str,
    env: &[(String, String)],
    stdin_bytes: Option<&[u8]>,
    capture_stdout: bool,
    capture_stderr: bool,
    cancelled: &AtomicBool,
) -> Result<Response, RpcError> {
    let resolved = resolve_program(program)?;
    let mut cmd = Command::new(&resolved);
    cmd.args(args)
        .current_dir(cwd)
        .stdin(if stdin_bytes.is_some() { Stdio::piped() } else { Stdio::null() })
        .stdout(if capture_stdout { Stdio::piped() } else { Stdio::null() })
        .stderr(if capture_stderr { Stdio::piped() } else { Stdio::null() });
    for (k, v) in env {
        cmd.env(k, v);
    }
    let mut child = cmd.spawn().map_err(|e| RpcError::from_io(&e))?;
    if let (Some(bytes), Some(mut stdin)) = (stdin_bytes, child.stdin.take()) {
        let owned = bytes.to_vec();
        thread::spawn(move || {
            let _ = stdin.write_all(&owned);
        });
    }
    let out_handle = child.stdout.take().map(spawn_collector);
    let err_handle = child.stderr.take().map(spawn_collector);

    let status = loop {
        if cancelled.load(Ordering::Relaxed) {
            let _ = child.kill();
            let _ = child.wait();
            return Err(RpcError::new(ErrorCode::Cancelled, "Remote command cancelled"));
        }
        match child.try_wait().map_err(|e| RpcError::from_io(&e))? {
            Some(st) => break st,
            None => thread::sleep(std::time::Duration::from_millis(2)),
        }
    };
    let stdout = out_handle.and_then(|h| h.join().ok()).unwrap_or_default();
    let stderr = err_handle.and_then(|h| h.join().ok()).unwrap_or_default();
    Ok(Response::Exec(ExecResult {
        exit_code: status.code(),
        signal: status.signal(),
        stdout,
        stderr,
    }))
}

fn spawn_collector(mut reader: impl Read + Send + 'static) -> thread::JoinHandle<Vec<u8>> {
    thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = reader.read_to_end(&mut buf);
        buf
    })
}

fn resolve_program(program: &str) -> Result<PathBuf, RpcError> {
    let p = Path::new(program);
    if program.contains('/') {
        return Ok(p.to_path_buf());
    }
    if let Some(path_var) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path_var) {
            let cand = dir.join(program);
            if cand.is_file() && super::fs::access_path(&cand, 1) {
                return Ok(cand);
            }
        }
    }
    Err(RpcError::new(ErrorCode::NotFound, format!("Program not found in remote PATH: {program}")))
}

fn build_argv(resolved: &Path, args: &[String]) -> Vec<Vec<u8>> {
    let mut argv = Vec::with_capacity(args.len() + 1);
    argv.push(resolved.as_os_str().as_bytes().to_vec());
    for a in args {
        argv.push(a.as_bytes().to_vec());
    }
    argv
}

fn merged_env(extra: &[(String, String)]) -> Vec<Vec<u8>> {
    let mut map: HashMap<String, String> = std::env::vars().collect();
    for (k, v) in extra {
        map.insert(k.clone(), v.clone());
    }
    map.into_iter().map(|(k, v)| format!("{k}={v}").into_bytes()).collect()
}

fn current_umask() -> u32 {
    let prev = rustix::process::umask(rustix::fs::Mode::from_raw_mode(0o022));
    rustix::process::umask(prev);
    prev.bits()
}

fn pts_name(master: &OwnedFd) -> Option<String> {
    rustix::pty::ptsname(master.as_fd(), Vec::new())
        .ok()
        .and_then(|c| c.into_string().ok())
}
