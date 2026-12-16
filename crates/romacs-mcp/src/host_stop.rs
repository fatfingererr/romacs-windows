//! How a harness ends before its own end: a stop asked for at the host's
//! socket (`{"stop":true}`), or its session's directory removed. Kept apart
//! from `Shared`, whose lock a journal that cannot be written holds while it
//! tries again: neither that, nor a line the harness does not read, holds up
//! a stop.
use serde_json::Value as Json;
use std::path::Path;
use std::process::{Child, ChildStdin, ExitStatus};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// How often the host looks at its harness and its session's directory.
pub(crate) const WATCH: Duration = Duration::from_millis(250);

/// How long a harness asked to stop has to end by itself, its stdin closed,
/// before it is ended.
pub(crate) const STOP_GRACE: Duration = Duration::from_secs(2);

/// Whether a stop was asked for, and the harness's stdin, which it closes.
pub(crate) struct Stop {
    asked: AtomicBool,
    stdin: Arc<Mutex<Option<ChildStdin>>>,
}

impl Stop {
    pub(crate) const fn new(stdin: Arc<Mutex<Option<ChildStdin>>>) -> Self {
        Self { asked: AtomicBool::new(false), stdin }
    }

    pub(crate) fn ask(&self) {
        self.asked.store(true, Ordering::Release);
    }

    fn asked(&self) -> bool {
        self.asked.load(Ordering::Acquire)
    }

    /// Close the harness's stdin, unless a writer holds it (blocked on a
    /// harness that reads nothing): that one is ended when its grace is over.
    fn close_input(&self) {
        if let Ok(mut stdin) = self.stdin.try_lock() { drop(stdin.take()); }
    }
}

/// Whether REQUEST asks to end the harness.
pub(crate) fn is_stop(request: &Json) -> bool {
    request.get("stop").and_then(Json::as_bool) == Some(true)
}

/// The harness's exit status. A session whose directory was removed is
/// gone (a test's tree deleted while its harness waits, a session the
/// editor removed): nothing reads what its harness does, so it is ended,
/// and the host with it, rather than kept forever by a harness waiting on
/// its stdin. One asked to stop has `STOP_GRACE` to end.
pub(crate) fn wait_while_kept(child: &mut Child, dir: &Path, stop: &Stop) -> Result<ExitStatus, String> {
    let mut stopping: Option<Instant> = None;
    loop {
        if let Some(status) = child.try_wait().map_err(|e| e.to_string())? { return Ok(status); }
        // Gone only when it is confirmed gone: an error reading it (a
        // moment's I/O trouble) is no end of the session.
        if std::fs::metadata(dir).is_err_and(|error| error.kind() == std::io::ErrorKind::NotFound) {
            let _ = child.kill();
        }
        match stopping {
            Some(since) if since.elapsed() >= STOP_GRACE => { let _ = child.kill(); }
            None if stop.asked() => {
                stop.close_input();
                stopping = Some(Instant::now());
            }
            _ => {}
        }
        std::thread::sleep(WATCH);
    }
}
