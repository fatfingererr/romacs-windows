use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, mpsc};
use std::time::Duration;

const MAX_JOBS: usize = 16;
const MAX_INPUT: usize = 1024 * 1024;
const MAX_OUTPUT: usize = 4 * 1024 * 1024;
const MAX_TIMEOUT: Duration = Duration::from_mins(2);
/// How often a job's worker looks at its cancellation and its child's exit
/// when its pipes are quiet. Data or room on a pipe wakes it at once.
const TICK: Duration = Duration::from_millis(5);

pub struct Request {
    pub argv: Vec<String>,
    pub input: Vec<u8>,
    pub directory: PathBuf,
    pub timeout: Duration,
}

#[derive(Debug)]
pub struct Output {
    pub status: Option<i32>,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    pub error: Option<String>,
}

struct Job {
    cancel: Arc<AtomicBool>,
    receiver: mpsc::Receiver<Arc<Output>>,
    output: Option<Arc<Output>>,
    notified: bool,
}

/// Called from a worker thread once a job completes.
pub type Wake = Arc<dyn Fn() + Send + Sync>;

#[derive(Default)]
pub struct Jobs {
    jobs: BTreeMap<u64, Job>,
    next_id: u64,
    completions: Arc<AtomicUsize>,
    workers: Vec<std::thread::JoinHandle<()>>,
    wake: Option<Wake>,
}

impl Jobs {
    /// No job and no worker: nothing of this process's threads.
    pub(crate) fn is_idle(&self) -> bool {
        self.jobs.is_empty() && self.workers.is_empty() && self.wake.is_none()
    }

    /// Wake the embedder's wait when a job completes, so it need not poll.
    pub fn set_wake(&mut self, wake: Wake) { self.wake = Some(wake); }
    /// The embedder's wake, for other work that ends a wait.
    pub(crate) fn wake(&self) -> Option<Wake> { self.wake.clone() }

    pub fn start(&mut self, request: Request) -> Result<u64, String> {
        // The jobs' one entry: a thread owner starts none (`run` and `drain` are the job's own thread's).
        crate::host::owner_guard("job");
        crate::host::assert_wrapped(crate::host::Class::Escape);
        if !cfg!(target_os = "linux") {
            return Err("asynchronous CLI jobs require Linux process-group supervision".into());
        }
        if self.jobs.len() >= MAX_JOBS {
            return Err("too many retained CLI jobs (maximum 16)".into());
        }
        if request.argv.first().is_none_or(|arg| arg.is_empty()) {
            return Err("CLI job requires a program".into());
        }
        if !request.directory.is_absolute() {
            return Err("CLI job directory must be absolute".into());
        }
        if request.input.len() > MAX_INPUT {
            return Err("CLI job input exceeds 1 MiB".into());
        }
        if request.timeout.is_zero() || request.timeout > MAX_TIMEOUT {
            return Err("CLI job timeout must be nonzero and at most 120 seconds".into());
        }
        let id = self.next_id.checked_add(1).ok_or("CLI job IDs exhausted")?;
        // Made on the submitting thread, whose host mode refuses it in a
        // world build: the worker's is its own.
        // HOST(via process_start): `romacs--process-start` issues the job's start (Vm::issue)
        let command = crate::host::command(&request.argv[0]).map_err(|error| error.to_string())?;
        let cancel = Arc::new(AtomicBool::new(false));
        let worker_cancel = cancel.clone();
        let completions = self.completions.clone();
        let wake = self.wake.clone();
        let (sender, receiver) = mpsc::channel();
        self.workers.retain(|worker| !worker.is_finished());
        let worker = std::thread::Builder::new()
            .name(format!("cli-job-{id}"))
            // HOST(pure, internal): starts a thread of this process, no outside resource (rule 5)
            .spawn(move || {
                let output = run(request, command, worker_cancel);
                if sender.send(Arc::new(output)).is_ok() {
                    completions.fetch_add(1, Ordering::Release);
                    if let Some(wake) = wake { wake(); }
                }
            })
            .map_err(|error| error.to_string())?;
        self.workers.push(worker);
        self.next_id = id;
        self.jobs.insert(
            id,
            Job {
                cancel,
                receiver,
                output: None,
                notified: false,
            },
        );
        Ok(id)
    }

    pub fn result(&mut self, id: u64) -> Result<Option<Arc<Output>>, String> {
        let job = self.jobs.get_mut(&id).ok_or("unknown CLI job")?;
        refresh(job);
        Ok(job.output.clone())
    }

    pub fn ready(&mut self) -> Vec<u64> {
        self.completions.swap(0, Ordering::AcqRel);
        self.jobs
            .iter_mut()
            .filter_map(|(&id, job)| {
                refresh(job);
                if job.output.is_some() && !job.notified {
                    job.notified = true;
                    Some(id)
                } else {
                    None
                }
            })
            .collect()
    }

    pub fn shutdown(&mut self) -> Result<(), String> {
        for job in self.jobs.values() {
            job.cancel.store(true, Ordering::Release);
        }
        let deadline = crate::host::monotonic() + Duration::from_secs(1);
        loop {
            self.workers.retain(|worker| !worker.is_finished());
            if self.workers.is_empty() { return Ok(()); }
            if crate::host::monotonic() >= deadline {
                return Err("CLI job cleanup did not settle within one second".into());
            }
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    pub fn has_ready(&self) -> bool {
        self.completions.load(Ordering::Acquire) != 0
    }

    pub fn forget(&mut self, id: u64) -> Result<(), String> {
        let job = self.jobs.remove(&id).ok_or("unknown CLI job")?;
        job.cancel.store(true, Ordering::Release);
        Ok(())
    }
}

impl Drop for Jobs {
    fn drop(&mut self) {
        let _ = self.shutdown();
    }
}

fn refresh(job: &mut Job) {
    if job.output.is_none()
        && let Ok(output) = job.receiver.try_recv()
    {
        job.output = Some(output);
    }
}

#[cfg(not(target_os = "linux"))]
fn run(_: Request, _: std::process::Command, _: Arc<AtomicBool>) -> Output {
    Output {
        status: None,
        stdout: Vec::new(),
        stderr: Vec::new(),
        error: Some("unsupported platform".into()),
    }
}

/// Write what is left of INPUT, from WRITTEN, to STDIN, as a nonblocking
/// pipe takes it; STDIN closed once all of it is written or its reader
/// went. An error ends the job.
#[cfg(target_os = "linux")]
fn feed(stdin: &mut Option<std::process::ChildStdin>, input: &[u8], written: &mut usize) -> Result<(), String> {
    use std::io::Write;
    if *written == input.len() {
        stdin.take();
    } else if let Some(pipe) = stdin.as_mut() {
        match pipe.write(&input[*written..]) {
            Ok(count) => *written += count,
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {}
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
            Err(error) if error.kind() == std::io::ErrorKind::BrokenPipe => {
                stdin.take();
            }
            Err(error) => return Err(error.to_string()),
        }
    }
    Ok(())
}

#[cfg(target_os = "linux")]
fn run(request: Request, mut command: std::process::Command, cancel: Arc<AtomicBool>) -> Output {
    use std::io::Read;
    use std::os::fd::{AsFd, AsRawFd};
    use std::os::unix::process::CommandExt;

    /// Read what READER holds into BYTES: whether it is still open.
    fn drain(reader: &mut impl Read, bytes: &mut Vec<u8>) -> Result<bool, String> {
        let mut buffer = [0; 8192];
        loop {
            match reader.read(&mut buffer) {
                Ok(0) => return Ok(false),
                Ok(count) => {
                    let remaining = MAX_OUTPUT - bytes.len();
                    bytes.extend_from_slice(&buffer[..count.min(remaining)]);
                    if count > remaining {
                        return Err("CLI job output exceeds 4 MiB per stream".into());
                    }
                }
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => return Ok(true),
                Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(error) => return Err(error.to_string()),
            }
        }
    }

    crate::host::assert_off_mutator();
    let mut output = Output {
        status: None,
        stdout: Vec::new(),
        stderr: Vec::new(),
        error: None,
    };
    if cancel.load(Ordering::Acquire) {
        output.error = Some("CLI job cancelled".into());
        return output;
    }
    let started = crate::host::monotonic();
    crate::host::owner_guard("process_jobs.rs:spawn");
    let child = command
        .args(&request.argv[1..])
        .current_dir(&request.directory)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .process_group(0)
        // HOST(acquisition): starts the job's child
        // HOST(thread): the job's watcher thread, which holds no Vm
        .spawn();
    let mut child = match child {
        Ok(child) => child,
        Err(error) => {
            output.error = Some(error.to_string());
            return output;
        }
    };
    let pid = child.id() as libc::pid_t;
    crate::isolate::child_spawned(pid);
    let mut stdin = child.stdin.take();
    let mut stdout = child.stdout.take().unwrap();
    let mut stderr = child.stderr.take().unwrap();
    // HOST(thread): the job's watcher thread, which holds no Vm
    let setup = crate::host::set_nonblocking(stdout.as_fd())
        // HOST(thread): the job's watcher thread, which holds no Vm
        .and_then(|()| crate::host::set_nonblocking(stderr.as_fd()))
        // HOST(thread): the job's watcher thread, which holds no Vm
        .and_then(|()| crate::host::set_nonblocking(stdin.as_ref().unwrap().as_fd()));
    let mut written = 0;
    if let Err(error) = &setup {
        output.error = Some(error.to_string());
    }
    while output.error.is_none() {
        if cancel.load(Ordering::Acquire) {
            output.error = Some("CLI job cancelled".into());
            break;
        }
        let elapsed = crate::host::monotonic().saturating_duration_since(started);
        if elapsed >= request.timeout {
            output.error = Some("CLI job timed out".into());
            break;
        }
        let open = match drain(&mut stdout, &mut output.stdout)
            .and_then(|out| Ok((out, drain(&mut stderr, &mut output.stderr)?)))
        {
            Ok(open) => open,
            Err(error) => {
                output.error = Some(error);
                break;
            }
        };
        if let Err(error) = feed(&mut stdin, &request.input, &mut written) {
            output.error = Some(error);
            break;
        }
        match crate::subprocess::child_exited(pid) {
            Ok(true) => break,
            Ok(false) => {}
            Err(error) => {
                output.error = Some(error.to_string());
                break;
            }
        }
        // Wait for a pipe to have data or room, at most a tick: a child's
        // output is read as fast as it writes it, not a pipe's buffer a tick,
        // which bounded a job to some 13 MiB/s and let a loaded host's late
        // wakes run a fast producer out of its time. A closed pipe is not
        // watched, as it would wake every call.
        let pending = stdin.as_ref().filter(|_| written < request.input.len());
        let watched: Vec<_> = [
            open.0.then_some((stdout.as_raw_fd(), libc::POLLIN)),
            open.1.then_some((stderr.as_raw_fd(), libc::POLLIN)),
            pending.map(|pipe| (pipe.as_raw_fd(), libc::POLLOUT)),
        ]
        .into_iter()
        .flatten()
        .collect();
        if let Err(error) = crate::subprocess::poll(&watched, Some(TICK.min(request.timeout.saturating_sub(elapsed)))) {
            output.error = Some(error.to_string());
            break;
        }
    }
    // Keep the leader unreaped until its group is killed, pinning the numeric PID.
    // HOST(thread): the job's watcher thread, which holds no Vm
    let _ = crate::host::kill(-pid, libc::SIGKILL);
    // HOST(thread): the job's watcher thread, which holds no Vm
    let _ = crate::host::kill(pid, libc::SIGKILL);
    stdin.take();
    crate::host::owner_guard("process_jobs.rs:wait");
    // HOST(block): waits for the child to end
    // HOST(thread): the job's watcher thread, which holds no Vm
    let waited = child.wait();
    crate::isolate::child_reaped(pid);
    match waited {
        Ok(status) => output.status = status.code(),
        Err(error) => {
            output.error.get_or_insert_with(|| error.to_string());
        }
    }
    // Never await EOF: a descendant may have escaped the group with inherited pipes.
    if setup.is_ok()
        && let Err(error) = drain(&mut stdout, &mut output.stdout)
            .and_then(|_| drain(&mut stderr, &mut output.stderr))
    {
        output.error.get_or_insert(error);
    }
    output
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use std::time::Instant;

    /// A job of SCRIPT with the longest timeout a job may have: a test of
    /// what a job does must not race its clock on a loaded host (the output
    /// caps once lost to a 2 s timeout). The timeout's own test sets a short one.
    fn request(script: &str) -> Request {
        Request {
            argv: vec!["/bin/sh".into(), "-c".into(), script.into()],
            input: Vec::new(),
            directory: PathBuf::from("/"),
            timeout: MAX_TIMEOUT,
        }
    }

    /// The job's output once it ends. Its worker ends it by its timeout at
    /// the latest, so the deadline only guards against a worker that hangs.
    fn wait(jobs: &mut Jobs, id: u64) -> Arc<Output> {
        let deadline = Instant::now() + MAX_TIMEOUT + Duration::from_secs(10);
        loop {
            if let Some(output) = jobs.result(id).unwrap() {
                return output;
            }
            assert!(Instant::now() < deadline, "job did not finish");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn stdin_cwd_status_and_repeatable_notifications() {
        let mut jobs = Jobs::default();
        let mut req = request("cat; pwd; printf error >&2; exit 7");
        req.input = "Ελληνικά 🦀\n".as_bytes().to_vec();
        let id = jobs.start(req).unwrap();
        let output = wait(&mut jobs, id);
        assert_eq!(output.stdout, "Ελληνικά 🦀\n/\n".as_bytes());
        assert_eq!(output.stderr, b"error");
        assert_eq!(output.status, Some(7));
        assert!(output.error.is_none());
        assert!(Arc::ptr_eq(&output, &jobs.result(id).unwrap().unwrap()));
        assert_eq!(jobs.ready(), vec![id]);
        assert!(jobs.ready().is_empty());
        jobs.forget(id).unwrap();
        assert!(jobs.result(id).is_err());
        assert_eq!(output.status, Some(7));
        let next = jobs.start(request("exit 0")).unwrap();
        assert!(next > id);
        wait(&mut jobs, next);
    }

    #[test]
    fn timeout_and_both_output_caps() {
        let mut jobs = Jobs::default();
        let mut req = request("sleep 30 & wait");
        req.timeout = Duration::from_millis(40);
        let id = jobs.start(req).unwrap();
        assert!(
            wait(&mut jobs, id)
                .error
                .as_ref()
                .unwrap()
                .contains("timed out")
        );
        for script in ["yes x", "yes x >&2"] {
            let id = jobs.start(request(script)).unwrap();
            let output = wait(&mut jobs, id);
            assert!(output.error.as_ref().unwrap().contains("4 MiB"), "{script}: {:?}", output.error);
            assert!(output.stdout.len() <= MAX_OUTPUT && output.stderr.len() <= MAX_OUTPUT);
        }
    }

    #[test]
    fn descendant_pipes_and_independent_jobs() {
        let mut jobs = Jobs::default();
        let slow = jobs.start(request("sleep 30")).unwrap();
        let quick = jobs.start(request("sleep 30 & printf done")).unwrap();
        assert_eq!(wait(&mut jobs, quick).stdout, b"done");
        assert!(jobs.result(slow).unwrap().is_none());
        assert_eq!(jobs.ready(), vec![quick]);
        jobs.forget(slow).unwrap();
        std::thread::sleep(Duration::from_millis(30));
        assert!(jobs.ready().is_empty());
        assert!(!jobs.has_ready() || jobs.ready().is_empty());
    }

    #[test]
    fn validation_and_retention_bound() {
        let mut jobs = Jobs::default();
        let mut req = request("true");
        req.timeout = Duration::ZERO;
        assert!(jobs.start(req).is_err());
        let mut req = request("true");
        req.input = vec![0; MAX_INPUT + 1];
        assert!(jobs.start(req).is_err());
        for _ in 0..MAX_JOBS {
            jobs.start(request("true")).unwrap();
        }
        assert!(jobs.start(request("true")).is_err());
    }

    /// The process group of a test's job, killed however the test ends, so a
    /// failing one leaves no sleep behind (the job's leader is its group's
    /// leader).
    struct Group(i32);

    impl Drop for Group {
        fn drop(&mut self) {
            let _ = crate::host::kill(-self.0, libc::SIGKILL);
        }
    }

    /// Forgetting a job, or dropping its owner, kills its group and reaps
    /// it, without waiting for its end. That is shown by state, not a clock:
    /// the group's sleep, and the job's timeout, would end it only long after
    /// the hang guard, so a reaped leader and a dead descendant within the
    /// guard are the kill's work, and the calls cannot have waited for the
    /// job. A drop returns only once the leader is reaped.
    #[test]
    fn forgotten_and_dropped_processes_are_reaped() {
        for drop_owner in [false, true] {
            let directory = std::env::temp_dir().join(format!(
                "process-jobs-test-{}-{drop_owner}",
                std::process::id()
            ));
            std::fs::create_dir_all(&directory).unwrap();
            let path = directory.join("pids");
            let _ = std::fs::remove_file(&path);
            let mut jobs = Jobs::default();
            let mut req = request("echo $$ > pids; sleep 300 & echo $! >> pids; wait");
            req.directory = directory.clone();
            let id = jobs.start(req).unwrap();
            let deadline = Instant::now() + Duration::from_mins(1);
            let pids = loop {
                let pids: Vec<i32> = std::fs::read_to_string(&path)
                    .unwrap_or_default()
                    .split_whitespace()
                    .filter_map(|pid| pid.parse().ok())
                    .collect();
                if pids.len() == 2 {
                    break pids;
                }
                assert!(Instant::now() < deadline);
                std::thread::sleep(Duration::from_millis(5));
            };
            let _group = Group(pids[0]);
            if drop_owner {
                drop(jobs);
                let reaped = !std::path::Path::new(&format!("/proc/{}", pids[0])).exists();
                if !reaped {
                    // Settle the owned fixture before failing; no leaked probe child.
                    while std::path::Path::new(&format!("/proc/{}", pids[0])).exists()
                        && Instant::now() < deadline
                    {
                        std::thread::sleep(Duration::from_millis(1));
                    }
                }
                assert!(reaped, "PROCESS_OWNER_DROP_ACKNOWLEDGES_REAP_BEFORE_RETURN");
            } else {
                jobs.forget(id).unwrap();
            }
            assert!(Instant::now() < deadline, "forgetting or dropping the job waited for its end");
            loop {
                let within = Instant::now() < deadline;
                let leader_reaped = !std::path::Path::new(&format!("/proc/{}", pids[0])).exists();
                let descendant_dead = std::fs::read_to_string(format!("/proc/{}/stat", pids[1]))
                    .map(|stat| stat.split_once(") ").unwrap().1.starts_with('Z'))
                    .unwrap_or(true);
                assert!(within, "owned leader not reaped or group descendant alive");
                if leader_reaped && descendant_dead {
                    break;
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            std::fs::remove_dir_all(directory).unwrap();
        }
    }

    #[test]
    fn full_duplex_and_complete_notification_set() {
        let mut jobs = Jobs::default();
        let mut req = request("head -c 1048576 /dev/zero; head -c 1048576 /dev/zero >&2; cat");
        req.input = vec![b'x'; MAX_INPUT];
        let id = jobs.start(req).unwrap();
        let output = wait(&mut jobs, id);
        assert!(output.error.is_none(), "{:?}", output.error);
        assert_eq!(output.stdout.len(), 2 * MAX_INPUT);
        assert_eq!(&output.stdout[MAX_INPUT..], vec![b'x'; MAX_INPUT]);
        assert_eq!(output.stderr.len(), MAX_INPUT);
        jobs.forget(id).unwrap();
        jobs.ready();
        let ids: Vec<_> = (0..MAX_JOBS)
            .map(|_| jobs.start(request("true")).unwrap())
            .collect();
        let mut seen = Vec::new();
        let deadline = Instant::now() + Duration::from_secs(3);
        while seen.len() < ids.len() {
            if jobs.has_ready() {
                seen.extend(jobs.ready());
            }
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(1));
        }
        seen.sort_unstable();
        assert_eq!(seen, ids);
        assert!(jobs.ready().is_empty());
        assert!(!jobs.has_ready() || jobs.ready().is_empty());
        assert_eq!(output.stdout.len(), 2 * MAX_INPUT);
    }
}
