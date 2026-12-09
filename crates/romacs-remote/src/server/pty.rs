//! Daemon-owned persistent PTYs (`PtyOpen`, `PtyList`, `PtyAttach`,
//! `PtyDetach`, `PtyClose`): they outlive the client session that opened
//! them, keep draining their master into a bounded ring while no client is
//! attached, and replay that ring to the next client that attaches.
use std::collections::{HashMap, VecDeque};
use std::fs::File;
use std::io::{ErrorKind, Read, Write};
use std::os::fd::{AsFd, OwnedFd};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, Sender, bounded};
use romacs_keeper::spawn::{self, Status};
use romacs_remote_proto::msg::{ErrorCode, Event, Frame, PtyInfo, Response, RpcError};
use rustix::process::Signal;
use rustix::termios::{Winsize, tcgetpgrp, tcsetwinsize};

use super::proc;

/// Persistent PTY ids start here, disjoint from a session's `ProcSpawn` ids.
pub const PERSISTENT_ID_BASE: u64 = 1 << 40;
/// Recent raw output kept per PTY for replay on attach.
pub const RING_CAP: usize = 256 * 1024;
/// Frames a subscriber may have queued before the reader waits for it.
const MAX_BACKLOG: usize = 256;
/// How long a full subscriber may hold the reader before it is dropped.
const STALL_TIMEOUT: Duration = Duration::from_secs(10);
const CLOSE_GRACE: Duration = Duration::from_secs(2);
const DRAIN_GRACE: Duration = Duration::from_millis(300);
const SIGHUP: i32 = 1;
const SIGKILL: i32 = 9;

/// Whether `proc_id` names a persistent PTY rather than a session process.
pub fn is_persistent_id(proc_id: u64) -> bool {
    proc_id >= PERSISTENT_ID_BASE
}

/// Bounded byte ring: keeps the last `cap` bytes pushed.
#[derive(Debug)]
pub struct Ring {
    bytes: VecDeque<u8>,
    cap: usize,
}

impl Ring {
    pub fn new(cap: usize) -> Self {
        Self { bytes: VecDeque::new(), cap }
    }

    pub fn push(&mut self, data: &[u8]) {
        let tail = &data[data.len().saturating_sub(self.cap)..];
        let overflow = (self.bytes.len() + tail.len()).saturating_sub(self.cap);
        self.bytes.drain(..overflow);
        self.bytes.extend(tail);
    }

    pub fn contents(&self) -> Vec<u8> {
        self.bytes.iter().copied().collect()
    }
}

/// The last window title an OSC 0 or OSC 2 sequence in `chunk` sets.
pub fn osc_title(chunk: &[u8]) -> Option<String> {
    let mut title = None;
    let mut rest = chunk;
    while let Some(start) = rest.windows(2).position(|w| w == b"\x1b]") {
        rest = &rest[start + 2..];
        let [b'0' | b'2', b';', body @ ..] = rest else { continue };
        let Some(end) = body.iter().position(|&b| b == 0x07 || b == 0x1b) else { break };
        title = Some(String::from_utf8_lossy(&body[..end]).into_owned());
        rest = &body[end..];
    }
    title
}

/// What `PtyOpen` asks for.
pub struct OpenSpec {
    pub name: Option<String>,
    pub program: String,
    pub args: Vec<String>,
    pub cwd: String,
    pub env: Vec<(String, String)>,
    pub cols: u16,
    pub rows: u16,
}

type ExitStatus = (Option<i32>, Option<i32>);

struct Subscriber {
    session: u64,
    tx: Sender<Frame>,
}

struct PtyState {
    ring: Ring,
    cols: u16,
    rows: u16,
    subscriber: Option<Subscriber>,
    exit: Option<ExitStatus>,
    title: Option<String>,
}

impl PtyState {
    /// Send `ev` to the subscriber, dropping it once its session is gone.
    fn forward(&mut self, ev: Event) {
        let Some(sub) = &self.subscriber else { return };
        if sub.tx.send(Frame::Event(ev)).is_err() {
            self.subscriber = None;
        }
    }

    fn drop_subscriber(&mut self, session: u64) {
        if self.subscriber.as_ref().is_some_and(|s| s.session == session) {
            self.subscriber = None;
        }
    }
}

struct PersistentPty {
    proc_id: u64,
    name: Option<String>,
    pid: i32,
    pidfd: OwnedFd,
    cwd: String,
    master: OwnedFd,
    writer: Mutex<File>,
    state: Mutex<PtyState>,
    exited: Condvar,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl PersistentPty {
    fn info(&self, st: &PtyState) -> PtyInfo {
        PtyInfo {
            proc_id: self.proc_id,
            name: self.name.clone(),
            pid: self.pid.cast_unsigned(),
            cwd: self.cwd.clone(),
            cols: st.cols,
            rows: st.rows,
            attached: st.subscriber.is_some(),
            running: st.exit.is_none(),
            exit_code: st.exit.and_then(|e| e.0),
            signal: st.exit.and_then(|e| e.1),
            title: st.title.clone(),
        }
    }

    fn running(&self) -> bool {
        lock(&self.state).exit.is_none()
    }

    /// Hold the reader while the subscriber's queue is full, so a slow live
    /// client throttles the PTY as ssh would. One stalled past
    /// `STALL_TIMEOUT` is dropped, and the PTY runs on into its ring.
    fn throttle(&self) {
        let Some((session, tx)) = lock(&self.state).subscriber.as_ref().map(|s| (s.session, s.tx.clone())) else {
            return;
        };
        let start = Instant::now();
        while tx.len() > MAX_BACKLOG {
            if start.elapsed() >= STALL_TIMEOUT {
                lock(&self.state).drop_subscriber(session);
                return;
            }
            thread::sleep(Duration::from_millis(5));
        }
    }

    fn publish(&self, data: &[u8]) {
        let mut st = lock(&self.state);
        st.ring.push(data);
        if let Some(title) = osc_title(data) {
            st.title = Some(title);
        }
        st.forward(Event::ProcOutput { proc_id: self.proc_id, stderr: false, data: data.to_vec() });
    }

    /// Record the exit; report whether an attached client was told of it.
    fn finish(&self, status: ExitStatus) -> bool {
        let mut st = lock(&self.state);
        st.exit = Some(status);
        let (exit_code, signal) = status;
        st.forward(Event::ProcExit { proc_id: self.proc_id, exit_code, signal });
        self.exited.notify_all();
        st.subscriber.is_some()
    }

    fn wait_exited(&self, timeout: Duration) -> bool {
        let st = lock(&self.state);
        let (st, _) = self
            .exited
            .wait_timeout_while(st, timeout, |s| s.exit.is_none())
            .unwrap_or_else(PoisonError::into_inner);
        st.exit.is_some()
    }

    fn resize(&self, cols: u16, rows: u16) {
        let ws = Winsize { ws_row: rows, ws_col: cols, ws_xpixel: 0, ws_ypixel: 0 };
        let _ = tcsetwinsize(self.master.as_fd(), ws);
        let mut st = lock(&self.state);
        st.cols = cols;
        st.rows = rows;
    }

    /// Ask the foreground job to redraw, as a reattached screen starts blank.
    fn redraw(&self) {
        if let Ok(pgrp) = tcgetpgrp(self.master.as_fd()) {
            let _ = rustix::process::kill_process_group(pgrp, Signal::WINCH);
        }
    }
}

type PtyMap = Arc<Mutex<HashMap<u64, Arc<PersistentPty>>>>;

/// Every persistent PTY of one daemon, shared by all its client sessions.
pub struct PtyRegistry {
    next_id: AtomicU64,
    next_session: AtomicU64,
    ptys: PtyMap,
}

impl Default for PtyRegistry {
    fn default() -> Self {
        Self {
            next_id: AtomicU64::new(PERSISTENT_ID_BASE),
            next_session: AtomicU64::new(1),
            ptys: Arc::new(Mutex::new(HashMap::new())),
        }
    }
}

fn not_found(proc_id: u64) -> RpcError {
    RpcError::new(ErrorCode::NotFound, format!("Unknown persistent PTY {proc_id}"))
}

impl PtyRegistry {
    /// A fresh id naming one client session's subscriptions.
    pub fn new_session(&self) -> u64 {
        self.next_session.fetch_add(1, Ordering::Relaxed)
    }

    fn get(&self, proc_id: u64) -> Result<Arc<PersistentPty>, RpcError> {
        lock(&self.ptys).get(&proc_id).cloned().ok_or_else(|| not_found(proc_id))
    }

    /// Spawn a PTY for `spec`, or return the running one of its name.
    pub fn open(&self, spec: OpenSpec) -> Result<Response, RpcError> {
        let mut map = lock(&self.ptys);
        if let Some(name) = &spec.name {
            if let Some(pty) = map.values().find(|p| p.name.as_ref() == Some(name) && p.running()) {
                let info = pty.info(&lock(&pty.state));
                return Ok(Response::PtyOpened { info, created: false });
            }
            map.retain(|_, p| p.name.as_ref() != Some(name));
        }
        let pty = Arc::new(self.spawn(spec)?);
        let info = pty.info(&lock(&pty.state));
        if let Err(err) = start_pumps(&pty, Arc::clone(&self.ptys)) {
            let _ = spawn::signal(&pty.pidfd, None, SIGKILL);
            return Err(err);
        }
        map.insert(pty.proc_id, pty);
        Ok(Response::PtyOpened { info, created: true })
    }

    fn spawn(&self, spec: OpenSpec) -> Result<PersistentPty, RpcError> {
        let program = default_program(&spec.program);
        let cwd = resolve_cwd(&spec.cwd);
        let child = proc::spawn_pty(&program, &spec.args, &cwd, &spec.env, (spec.cols, spec.rows))?;
        let writer = child.master.try_clone().map_err(|e| RpcError::from_io(&e))?;
        Ok(PersistentPty {
            proc_id: self.next_id.fetch_add(1, Ordering::Relaxed),
            name: spec.name,
            pid: child.pid,
            pidfd: child.pidfd,
            cwd,
            master: child.master,
            writer: Mutex::new(File::from(writer)),
            state: Mutex::new(PtyState {
                ring: Ring::new(RING_CAP),
                cols: spec.cols,
                rows: spec.rows,
                subscriber: None,
                exit: None,
                title: None,
            }),
            exited: Condvar::new(),
        })
    }

    pub fn list(&self) -> Response {
        let map = lock(&self.ptys);
        let mut infos: Vec<PtyInfo> = map.values().map(|p| p.info(&lock(&p.state))).collect();
        infos.sort_by_key(|i| i.proc_id);
        Response::PtyList(infos)
    }

    /// Subscribe `session` to the PTY, taking it over from any other
    /// session, after replaying its ring; an exited PTY is then forgotten.
    pub fn attach(&self, proc_id: u64, session: u64, tx: &Sender<Frame>, cols: u16, rows: u16) -> Result<Response, RpcError> {
        let pty = self.get(proc_id)?;
        pty.resize(cols, rows);
        let (info, exited) = {
            let mut st = lock(&pty.state);
            let replay = st.ring.contents();
            if !replay.is_empty() {
                let _ = tx.send(Frame::Event(Event::ProcOutput { proc_id, stderr: false, data: replay }));
            }
            st.subscriber = Some(Subscriber { session, tx: tx.clone() });
            if let Some((exit_code, signal)) = st.exit {
                st.forward(Event::ProcExit { proc_id, exit_code, signal });
            }
            (pty.info(&st), st.exit.is_some())
        };
        if exited {
            lock(&self.ptys).remove(&proc_id);
        } else {
            pty.redraw();
        }
        Ok(Response::PtyAttached(info))
    }

    /// Unsubscribe `session` from the PTY; a newer subscriber is kept.
    pub fn detach(&self, proc_id: u64, session: u64) -> Result<Response, RpcError> {
        let pty = self.get(proc_id)?;
        lock(&pty.state).drop_subscriber(session);
        Ok(Response::Ok)
    }

    /// Unsubscribe `session` from every PTY: its client went away.
    pub fn detach_session(&self, session: u64) {
        for pty in lock(&self.ptys).values() {
            lock(&pty.state).drop_subscriber(session);
        }
    }

    /// Forget the PTY and hang it up: SIGHUP, then SIGKILL after a bound.
    pub fn close(&self, proc_id: u64) -> Result<Response, RpcError> {
        let pty = lock(&self.ptys).remove(&proc_id).ok_or_else(|| not_found(proc_id))?;
        if pty.running() {
            let _ = spawn::signal(&pty.pidfd, None, SIGHUP);
            if !pty.wait_exited(CLOSE_GRACE) {
                let _ = spawn::signal(&pty.pidfd, None, SIGKILL);
                pty.wait_exited(CLOSE_GRACE);
            }
        }
        Ok(Response::Ok)
    }

    pub fn input(&self, proc_id: u64, data: &[u8], eof: bool) -> Result<Response, RpcError> {
        let pty = self.get(proc_id)?;
        let mut writer = lock(&pty.writer);
        writer.write_all(data).map_err(|e| RpcError::from_io(&e))?;
        if eof {
            writer.write_all(&[0x04]).map_err(|e| RpcError::from_io(&e))?;
        }
        Ok(Response::Ok)
    }

    pub fn resize(&self, proc_id: u64, cols: u16, rows: u16) -> Result<Response, RpcError> {
        self.get(proc_id)?.resize(cols, rows);
        Ok(Response::Ok)
    }

    pub fn signal(&self, proc_id: u64, sig: i32) -> Result<Response, RpcError> {
        let pty = self.get(proc_id)?;
        let _ = spawn::signal(&pty.pidfd, None, sig);
        Ok(Response::Ok)
    }
}

fn default_program(program: &str) -> String {
    if !program.is_empty() {
        return program.to_owned();
    }
    std::env::var("SHELL").ok().filter(|s| !s.is_empty()).unwrap_or_else(|| "/bin/sh".to_owned())
}

fn resolve_cwd(cwd: &str) -> String {
    let home = std::env::var("HOME").unwrap_or_else(|_| "/".to_owned());
    match cwd.strip_prefix('~') {
        _ if cwd.is_empty() => home,
        Some(rest) if rest.is_empty() || rest.starts_with('/') => format!("{home}{rest}"),
        _ => cwd.to_owned(),
    }
}

/// Start the reader (drains the master forever) and the reaper.
fn start_pumps(pty: &Arc<PersistentPty>, map: PtyMap) -> Result<(), RpcError> {
    let reader = pty.master.try_clone().map_err(|e| RpcError::from_io(&e))?;
    let (done_tx, done_rx) = bounded::<()>(0);
    let id = pty.proc_id - PERSISTENT_ID_BASE;
    let reader_pty = Arc::clone(pty);
    thread::Builder::new()
        .name(format!("romacs-pty-rd-{id}"))
        .spawn(move || pump_output(&reader_pty, File::from(reader), &done_tx))
        .map_err(|e| RpcError::from_io(&e))?;
    let reaper_pty = Arc::clone(pty);
    thread::Builder::new()
        .name(format!("romacs-pty-reap-{id}"))
        .spawn(move || reap(&reaper_pty, &done_rx, &map))
        .map_err(|e| RpcError::from_io(&e))?;
    Ok(())
}

fn pump_output(pty: &PersistentPty, mut master: File, done: &Sender<()>) {
    let mut buf = [0u8; 16_384];
    loop {
        match master.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                pty.throttle();
                pty.publish(&buf[..n]);
            }
            Err(e) if e.kind() == ErrorKind::Interrupted => {}
            Err(_) => break,
        }
    }
    let _ = done.send_timeout((), Duration::ZERO);
}

fn reap(pty: &PersistentPty, reader_done: &Receiver<()>, map: &Mutex<HashMap<u64, Arc<PersistentPty>>>) {
    let status = wait_for_exit(&pty.pidfd);
    // Let the reader forward what the child wrote last before its exit.
    let _ = reader_done.recv_timeout(DRAIN_GRACE);
    if pty.finish(status) {
        lock(map).remove(&pty.proc_id);
    }
}

fn wait_for_exit(pidfd: &OwnedFd) -> ExitStatus {
    loop {
        match spawn::wait(pidfd) {
            Some(Status::Exited(code)) => return (Some(code), None),
            Some(Status::Signaled(sig)) => return (None, Some(sig)),
            _ => {}
        }
        let mut pfds = [rustix::event::PollFd::new(pidfd, rustix::event::PollFlags::IN)];
        let _ = rustix::event::poll(&mut pfds, None);
    }
}

#[cfg(test)]
mod tests {
    use super::{RING_CAP, Ring, osc_title, resolve_cwd};

    #[test]
    fn ring_keeps_only_the_newest_bytes() {
        let mut ring = Ring::new(8);
        ring.push(b"abcdef");
        ring.push(b"ghij");
        assert_eq!(ring.contents(), b"cdefghij");
        ring.push(b"0123456789AB");
        assert_eq!(ring.contents(), b"456789AB");
        let mut big = Ring::new(RING_CAP);
        big.push(&vec![1; RING_CAP + 5]);
        big.push(&[2; 3]);
        assert_eq!(big.contents().len(), RING_CAP);
        assert_eq!(&big.contents()[RING_CAP - 3..], &[2, 2, 2]);
    }

    #[test]
    fn osc_title_takes_the_last_title_sequence() {
        assert_eq!(osc_title(b"plain output"), None);
        assert_eq!(osc_title(b"\x1b]0;one\x07x\x1b]2;two\x1b\\").as_deref(), Some("two"));
        assert_eq!(osc_title(b"\x1b]7;file://h/tmp\x07"), None);
        assert_eq!(osc_title(b"\x1b]2;unterminated"), None);
    }

    #[test]
    fn resolve_cwd_expands_home() {
        let home = std::env::var("HOME").unwrap_or_else(|_| "/".to_owned());
        assert_eq!(resolve_cwd(""), home);
        assert_eq!(resolve_cwd("~"), home);
        assert_eq!(resolve_cwd("~/src"), format!("{home}/src"));
        assert_eq!(resolve_cwd("/etc"), "/etc");
    }
}
