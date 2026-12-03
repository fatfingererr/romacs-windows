//! Host-edge inotify watcher thread behind [`FileWatch`].
//!
//! One background thread (`romacs-file-watch`) polls the dedicated inotify
//! descriptor and owns the 0.1 s rename deadline, routing records through
//! [`Table`] and waking main via an eventfd only when deliveries are ready.
//! `add`, `remove` and `valid` run synchronously on main under the table's
//! lock so `file-notify-add-watch` and `file-notify-valid-p` answer at once.
use super::table::{Delivery, Spec, Table, WatchId, push_delivery};
use crate::prim::inotify_records as records;
use std::ffi::CString;
use std::io::{self, Read, Write};
use std::os::fd::{AsFd, AsRawFd, OwnedFd, RawFd};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::JoinHandle;

struct Shared {
    inotify: OwnedFd,
    table: Table,
    deliveries: Vec<Delivery>,
    main_wake_tx: std::fs::File,
}

struct State {
    // CELL(Plain)
    inner: Mutex<Shared>,
    has_deliveries: AtomicBool,
    has_watches: AtomicBool,
    stop: AtomicBool,
}

impl State {
    fn lock(&self) -> MutexGuard<'_, Shared> {
        self.inner.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

struct Worker {
    state: Arc<State>,
    main_wake: std::fs::File,
    ctrl_wake: std::fs::File,
    thread: Option<JoinHandle<()>>,
}

/// Native file-watch instance for `filenotify.el` and `autorevert.el`, kept
/// apart from the raw `inotify-*` descriptor on `Vm`.
#[derive(Default)]
pub(crate) struct FileWatch {
    worker: Option<Worker>,
}

impl FileWatch {
    /// True when no watcher thread or OS descriptor is held (image capture).
    pub(crate) fn is_empty(&self) -> bool {
        self.worker.is_none()
    }

    /// True while at least one watch is active or a delivery waits for main.
    pub(crate) fn is_watching(&self) -> bool {
        self.worker.as_ref().is_some_and(|w| {
            w.state.has_watches.load(Ordering::Acquire)
                || w.state.has_deliveries.load(Ordering::Acquire)
        })
    }

    /// One atomic load: whether routed deliveries are waiting for main.
    pub(crate) fn has_deliveries(&self) -> bool {
        self.worker
            .as_ref()
            .is_some_and(|w| w.state.has_deliveries.load(Ordering::Acquire))
    }

    /// Eventfd readable while deliveries wait for main, for keyboard waits.
    pub(crate) fn wake_fd(&self) -> Option<RawFd> {
        self.worker.as_ref().map(|w| w.main_wake.as_raw_fd())
    }

    /// Synchronously register SPEC on main, starting the watcher thread on
    /// the first watch.
    pub(crate) fn add(&mut self, spec: Spec) -> io::Result<WatchId> {
        let dir_cstr = CString::new(spec.target.dir())
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "file name contains NUL"))?;
        self.ensure_worker()?;
        let result = {
            let Some(worker) = self.worker.as_ref() else {
                return Err(io::Error::other("file-watch worker unavailable"));
            };
            let mut shared = worker.state.lock();
            if let Some(mask) = shared.table.needed_kernel_mask(spec.target.dir(), spec.change, spec.attributes) {
                match crate::host::inotify_add_watch(shared.inotify.as_fd(), &dir_cstr, mask) {
                    Ok(wd) => {
                        let id = shared.table.add(wd, mask, spec);
                        worker.state.has_watches.store(true, Ordering::Release);
                        Ok(id)
                    }
                    Err(e) => Err((e, shared.table.is_empty() && shared.deliveries.is_empty())),
                }
            } else {
                let Some(wd) = shared.table.wd_for_dir(spec.target.dir()) else {
                    return Err(io::Error::other("missing cached watch descriptor"));
                };
                let id = shared.table.add(wd, 0, spec);
                worker.state.has_watches.store(true, Ordering::Release);
                Ok(id)
            }
        };
        match result {
            Ok(id) => Ok(id),
            Err((e, stop)) => {
                if stop {
                    self.stop_worker();
                }
                Err(e)
            }
        }
    }

    /// Synchronously remove watch ID, flushing any pending rename or queued
    /// deliveries for ID so callers can deliver them before `stopped`.
    pub(crate) fn remove(&mut self, id: WatchId) -> Vec<Delivery> {
        let Some(worker) = self.worker.as_ref() else {
            return Vec::new();
        };
        let (mut for_id, should_stop) = {
            let mut shared = worker.state.lock();
            drain_locked(&mut shared, &worker.state, true);
            let mut kept = Vec::with_capacity(shared.deliveries.len());
            let mut mine = Vec::new();
            for delivery in shared.deliveries.drain(..) {
                if delivery.id == id {
                    mine.push(delivery);
                } else {
                    kept.push(delivery);
                }
            }
            shared.deliveries = kept;
            let (rm_wd, flushed) = shared.table.remove(id);
            if let Some(wd) = rm_wd {
                let _ = crate::host::inotify_rm_watch(shared.inotify.as_fd(), wd);
            }
            mine.extend(flushed);
            if shared.deliveries.is_empty() {
                worker.state.has_deliveries.store(false, Ordering::Release);
                drain_eventfd(&worker.main_wake);
            }
            let empty_table = shared.table.is_empty();
            worker.state.has_watches.store(!empty_table, Ordering::Release);
            (mine, empty_table && shared.deliveries.is_empty())
        };
        if should_stop {
            self.stop_worker();
        }
        // Preserve only non-stopped deliveries: `file-notify-rm-watch` emits
        // `stopped` itself after removing the descriptor.
        for_id.retain(|d| d.action != super::table::Action::Stopped);
        for_id
    }

    /// Synchronously answer whether ID is currently watched.
    pub(crate) fn valid(&self, id: WatchId) -> bool {
        self.worker.as_ref().is_some_and(|w| w.state.lock().table.valid(id))
    }

    /// Take all routed deliveries queued by the watcher thread, shutting
    /// the thread down if no watches remain.
    pub(crate) fn take_deliveries(&mut self) -> Vec<Delivery> {
        if !self.has_deliveries() {
            return Vec::new();
        }
        let Some(worker) = self.worker.as_ref() else {
            return Vec::new();
        };
        let (deliveries, should_stop) = {
            let mut shared = worker.state.lock();
            let deliveries = std::mem::take(&mut shared.deliveries);
            worker.state.has_deliveries.store(false, Ordering::Release);
            drain_eventfd(&worker.main_wake);
            let empty_table = shared.table.is_empty();
            worker.state.has_watches.store(!empty_table, Ordering::Release);
            (deliveries, empty_table)
        };
        if should_stop {
            self.stop_worker();
        }
        deliveries
    }

    fn ensure_worker(&mut self) -> io::Result<()> {
        if self.worker.is_some() {
            return Ok(());
        }
        let inotify = crate::host::inotify_init()?;
        let inotify_raw = inotify.as_raw_fd();
        let main_wake = std::fs::File::from(crate::host::eventfd()?);
        // HOST(pure): in-process: a duplicate in this process's own descriptor table
        let main_wake_tx = main_wake.try_clone()?;
        let ctrl_wake = std::fs::File::from(crate::host::eventfd()?);
        // HOST(pure): in-process: a duplicate in this process's own descriptor table
        let ctrl_read = ctrl_wake.try_clone()?;
        let state = Arc::new(State {
            inner: Mutex::new(Shared {
                inotify,
                table: Table::default(),
                deliveries: Vec::new(),
                main_wake_tx,
            }),
            has_deliveries: AtomicBool::new(false),
            has_watches: AtomicBool::new(false),
            stop: AtomicBool::new(false),
        });
        let thread_state = Arc::clone(&state);
        // HOST(pure): starts a thread of this process, no outside resource (rule 5)
        let thread = std::thread::Builder::new().name("romacs-file-watch".into()).stack_size(128 * 1024).spawn(move || watch_loop(&thread_state, inotify_raw, &ctrl_read))?;
        self.worker = Some(Worker { state, main_wake, ctrl_wake, thread: Some(thread) });
        Ok(())
    }

    fn stop_worker(&mut self) {
        let Some(mut worker) = self.worker.take() else { return };
        worker.state.stop.store(true, Ordering::Release);
        signal_eventfd(&worker.ctrl_wake);
        if let Some(thread) = worker.thread.take() {
            let _ = thread.join();
        }
    }
}

impl Drop for FileWatch {
    fn drop(&mut self) {
        self.stop_worker();
    }
}

fn watch_loop(state: &State, inotify_raw: RawFd, ctrl_read: &std::fs::File) {
    let fds = [(inotify_raw, libc::POLLIN), (ctrl_read.as_raw_fd(), libc::POLLIN)];
    loop {
        if state.stop.load(Ordering::Acquire) {
            return;
        }
        let timeout = {
            let shared = state.lock();
            shared
                .table
                .deadline()
                .map(|d| d.saturating_duration_since(crate::host::monotonic()))
        };
        let Ok(revents) = crate::subprocess::poll(&fds, timeout) else {
            return;
        };
        if state.stop.load(Ordering::Acquire) {
            return;
        }
        if revents[1] != 0 {
            drain_eventfd(ctrl_read);
        }
        let mut shared = state.lock();
        drain_locked(&mut shared, state, revents[0] != 0);
    }
}

fn drain_locked(shared: &mut Shared, state: &State, readable: bool) {
    let now = crate::host::monotonic();
    let mut out = Vec::new();
    let mut rm_wds = Vec::new();
    if readable && let Ok(bytes) = crate::host::inotify_read(shared.inotify.as_fd()) {
        if bytes.is_empty() {
            shared.table.expire(now, &mut out, &mut rm_wds);
        } else {
            let recs = records(&bytes);
            shared.table.route(&recs, now, &mut out, &mut rm_wds);
        }
    } else {
        shared.table.expire(now, &mut out, &mut rm_wds);
    }
    for wd in rm_wds {
        let _ = crate::host::inotify_rm_watch(shared.inotify.as_fd(), wd);
    }
    state.has_watches.store(!shared.table.is_empty(), Ordering::Release);
    if !out.is_empty() {
        for delivery in out {
            let is_dir = shared.table.is_dir_watch(delivery.id);
            push_delivery(&mut shared.deliveries, delivery, is_dir);
        }
        state.has_deliveries.store(true, Ordering::Release);
        signal_eventfd(&shared.main_wake_tx);
    }
}

fn signal_eventfd(fd: &std::fs::File) {
    let _ = (&*fd).write(&1u64.to_ne_bytes());
}

fn drain_eventfd(fd: &std::fs::File) {
    let _ = (&*fd).read(&mut [0u8; 8]);
}
