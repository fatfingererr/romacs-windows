//! Multiplexed connection actor (`RemoteConn`): concurrent RPCs, cancellation,
//! push-event routing, and cache invalidation over one transport stream.
use std::collections::HashMap;
use std::io::{Read, Write};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, Sender, bounded, unbounded};
use romacs_remote_proto::frame::{Codec, PROTOCOL_VERSION, read_frame, read_handshake, write_frame, write_handshake};
use romacs_remote_proto::msg::{CAP_COMPACT_FS, CAP_GREP, CAP_INOTIFY, CAP_PTY, ErrorCode, Event, Frame, HelloOk, Request, Response, RpcError};

use super::cache::RemoteCache;

pub type EventSink = Arc<dyn Fn(Event) + Send + Sync>;

pub struct RemoteConn {
    pub key: String,
    pub transport_kind: String,
    pub hello: HelloOk,
    pub codec: Codec,
    next_id: AtomicU64,
    tx: Sender<Frame>,
    pending: Arc<Mutex<HashMap<u64, Sender<Response>>>>,
    alive: Arc<AtomicBool>,
    pub cache: Arc<Mutex<RemoteCache>>,
    pub last_rtt_us: AtomicU64,
    pub rpcs_sent: AtomicU64,
    child_guard: Mutex<Option<Box<dyn Send>>>,
}

impl RemoteConn {
    pub fn from_streams<R, W>(
        key: String,
        transport_kind: String,
        mut reader: R,
        mut writer: W,
        cache_ttl: Duration,
        event_sink: EventSink,
        guard: Option<Box<dyn Send>>,
    ) -> Result<Arc<Self>, RpcError>
    where
        R: Read + Send + 'static,
        W: Write + Send + 'static,
    {
        let (_ver, codec) = read_handshake(&mut reader)
            .map_err(|e| RpcError::new(ErrorCode::Io, format!("handshake read failed: {e}")))?;
        write_handshake(&mut writer, codec)
            .map_err(|e| RpcError::new(ErrorCode::Io, format!("handshake write failed: {e}")))?;

        let (tx, rx) = unbounded::<Frame>();
        let pending: Arc<Mutex<HashMap<u64, Sender<Response>>>> = Arc::new(Mutex::new(HashMap::new()));
        let alive = Arc::new(AtomicBool::new(true));
        let cache = Arc::new(Mutex::new(RemoteCache::new(cache_ttl)));
        spawn_writer_thread(writer, rx, codec, Arc::clone(&alive));
        spawn_reader_thread(reader, codec, Arc::clone(&pending), Arc::clone(&cache), Arc::clone(&alive), event_sink);

        let mut conn = Self {
            key,
            transport_kind,
            hello: empty_hello(),
            codec,
            next_id: AtomicU64::new(1),
            tx,
            pending,
            alive,
            cache,
            last_rtt_us: AtomicU64::new(0),
            rpcs_sent: AtomicU64::new(0),
            child_guard: Mutex::new(guard),
        };
        conn.complete_hello()?;
        Ok(Arc::new(conn))
    }

    fn complete_hello(&mut self) -> Result<(), RpcError> {
        let t0 = Instant::now();
        let req = Request::Hello {
            client_version: PROTOCOL_VERSION,
            capabilities: CAP_PTY | CAP_INOTIFY | CAP_GREP | CAP_COMPACT_FS,
        };
        let resp = self.call_with_timeout(req, Duration::from_secs(15))?;
        self.last_rtt_us.store(t0.elapsed().as_micros() as u64, Ordering::Relaxed);
        match resp {
            Response::Hello(h) => {
                self.hello = h;
                Ok(())
            }
            Response::Error(e) => Err(e),
            other => Err(RpcError::new(ErrorCode::Io, format!("unexpected Hello reply: {other:?}"))),
        }
    }

    pub fn is_alive(&self) -> bool {
        self.alive.load(Ordering::Relaxed)
    }

    /// Issue a synchronous RPC with timeout (default 30s).
    pub fn call(&self, op: Request) -> Result<Response, RpcError> {
        self.call_with_timeout(op, Duration::from_secs(30))
    }

    /// Issue an RPC while periodically calling `poll_quit` so Emacs `C-g`
    /// cancels the in-flight RPC immediately instead of stalling the VM.
    pub fn call_quittable<F>(&self, op: Request, timeout: Duration, mut poll_quit: F) -> Result<Response, RpcError>
    where
        F: FnMut() -> bool,
    {
        if !self.is_alive() {
            return Err(RpcError::new(ErrorCode::Io, "remote connection closed"));
        }
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let (resp_tx, resp_rx) = bounded::<Response>(1);
        self.pending
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(id, resp_tx);
        self.rpcs_sent.fetch_add(1, Ordering::Relaxed);
        if self.tx.send(Frame::Request { id, op }).is_err() {
            self.pending.lock().unwrap_or_else(std::sync::PoisonError::into_inner).remove(&id);
            return Err(RpcError::new(ErrorCode::Io, "remote writer closed"));
        }
        let start = Instant::now();
        let step = Duration::from_millis(15);
        loop {
            match resp_rx.recv_timeout(step) {
                Ok(resp) => {
                    self.last_rtt_us.store(start.elapsed().as_micros() as u64, Ordering::Relaxed);
                    return match resp {
                        Response::Error(err) => Err(err),
                        ok => Ok(ok),
                    };
                }
                Err(crossbeam_channel::RecvTimeoutError::Timeout) => {
                    if poll_quit() {
                        let _ = self.tx.send(Frame::Cancel { id });
                        self.pending.lock().unwrap_or_else(std::sync::PoisonError::into_inner).remove(&id);
                        return Err(RpcError::new(ErrorCode::Cancelled, "quit"));
                    }
                    if start.elapsed() >= timeout {
                        let _ = self.tx.send(Frame::Cancel { id });
                        self.pending.lock().unwrap_or_else(std::sync::PoisonError::into_inner).remove(&id);
                        return Err(RpcError::new(ErrorCode::Io, "remote RPC timed out"));
                    }
                }
                Err(crossbeam_channel::RecvTimeoutError::Disconnected) => {
                    return Err(RpcError::new(ErrorCode::Io, "remote connection lost"));
                }
            }
        }
    }

    pub fn call_with_timeout(&self, op: Request, timeout: Duration) -> Result<Response, RpcError> {
        self.call_quittable(op, timeout, || false)
    }

    pub fn fire_and_forget(&self, op: Request) -> Result<(), RpcError> {
        if !self.is_alive() {
            return Err(RpcError::new(ErrorCode::Io, "remote connection closed"));
        }
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        self.rpcs_sent.fetch_add(1, Ordering::Relaxed);
        self.tx
            .send(Frame::Request { id, op })
            .map_err(|_| RpcError::new(ErrorCode::Io, "remote writer closed"))
    }

    pub fn ping_us(&self) -> Result<u64, RpcError> {
        let t0 = Instant::now();
        let _ = self.call_with_timeout(Request::Ping, Duration::from_secs(5))?;
        let us = t0.elapsed().as_micros() as u64;
        self.last_rtt_us.store(us, Ordering::Relaxed);
        Ok(us)
    }

    pub fn close(&self) {
        self.alive.store(false, Ordering::Relaxed);
        let mut guard = self.child_guard.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        *guard = None;
    }
}

fn empty_hello() -> HelloOk {
    HelloOk {
        server_version: PROTOCOL_VERSION,
        uid: 0,
        gid: 0,
        user: String::new(),
        home: "/".to_owned(),
        hostname: String::new(),
        os: String::new(),
        arch: String::new(),
        pid: 0,
        capabilities: 0,
        daemon_epoch: 0,
        backend: String::new(),
    }
}

fn spawn_writer_thread<W: Write + Send + 'static>(
    mut writer: W,
    rx: Receiver<Frame>,
    codec: Codec,
    alive: Arc<AtomicBool>,
) {
    let _ = thread::Builder::new().name("romacs-rc-tx".into()).spawn(move || {
        while let Ok(frame) = rx.recv() {
            if write_frame(&mut writer, &frame, codec).is_err() {
                break;
            }
            if rx.is_empty() && writer.flush().is_err() {
                break;
            }
        }
        alive.store(false, Ordering::Relaxed);
    });
}

fn spawn_reader_thread<R: Read + Send + 'static>(
    mut reader: R,
    codec: Codec,
    pending: Arc<Mutex<HashMap<u64, Sender<Response>>>>,
    cache: Arc<Mutex<RemoteCache>>,
    alive: Arc<AtomicBool>,
    event_sink: EventSink,
) {
    let _ = thread::Builder::new().name("romacs-rc-rx".into()).spawn(move || {
        while let Ok(frame) = read_frame(&mut reader, codec) {
            match frame {
                Frame::Response { id, res } => {
                    let waiter = pending
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                        .remove(&id);
                    if let Some(tx) = waiter {
                        let _ = tx.send(res);
                    }
                }
                Frame::Event(Event::CacheInvalidate { paths }) => {
                    let mut c = cache.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                    for p in &paths {
                        c.invalidate_path(p);
                    }
                }
                Frame::Event(ev) => (event_sink)(ev),
                Frame::Request { .. } | Frame::Cancel { .. } => {}
            }
        }
        alive.store(false, Ordering::Relaxed);
        pending.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clear();
    });
}
