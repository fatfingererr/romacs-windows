//! callproc.c's wait for a synchronous child (`call-process`), lent from its
//! engine: its output read until the pipe closes, then its end, each wait at
//! a lend (`threaded::block`), quittable; a quit's stop of the child (SIGINT
//! to its group, a second C-g's SIGKILL, an unattended caller's grace) and
//! its reaping; and the quit raised again once the output read before it is
//! inserted. Between waits it holds no Value outside traced storage: the
//! token in a root frame, the outcome landed in the call's frame the moment
//! it is known. `process.rs` spawns the child.
use super::{Fault, Leaf, Value};
use crate::brand::{Gc, Mx};
use crate::gc::RootFrame;
use crate::prim::{ReadCall, land};
use crate::quit::{Quit, WaitRecord};
use crate::{Vm, subprocess as sp, threaded::block};
use std::os::fd::{AsFd, AsRawFd, OwnedFd, RawFd};
use std::time::Duration;

/// The tokens of the quits call-process's waits took and returned with the
/// output read before them, ((quit . TOKEN) . BYTES), not yet raised again
/// nor retired: a list in a hidden variable, which the collector traces.
const REQUITS: &str = "#:vm2-call-process-quits";

type Result<T> = std::result::Result<T, Fault>;

/// What became of call-process's child when its quit's stop ended: reaped
/// (dead, its status taken), or handed, still alive, to the reaper of deleted
/// children, which reports its death by no longer owning it
/// (`subprocess::Table::owns`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ChildEnd {
    Reaped,
    HandedOff,
}

/// A call-process child's spawn from the primitive's arguments: its pid and
/// the pipe its output comes from, or None when the call does not wait.
pub(crate) type Spawn = fn(&mut Leaf<'_>, &[Value]) -> Result<Option<(i32, Option<OwnedFd>)>>;

/// How long a quit waits for a killed child to end before it leaves
/// the child to the reaper and returns.
const KILL_GRACE: Duration = Duration::from_millis(100);

/// How long an unattended cancellation gives its child's SIGINT: well
/// inside `isolate-interrupt-timeout`, the spawner's own escalation.
const CANCEL_GRACE: Duration = Duration::from_millis(200);

/// How often a wait without a pidfd asks whether the child has ended.
const CHILD_TICK: Duration = Duration::from_millis(10);

/// `romacs--call-process-run`, its eight arguments in the engine's
/// registers: the child SPAWN makes, waited for. Its outcome lands in the
/// call's frame; whether it signalled.
pub(crate) fn call_process(call: ReadCall<'_, '_, '_, '_>, spawn: Spawn) -> bool {
    let ReadCall { m, mut gc, start, argc, out } = call;
    let spawned = m.leaf((start, argc, out), move |vm, (start, argc, out)| {
        let args = vm.mutator.stack[start..start + argc].to_vec();
        match spawn(&mut Leaf::new(vm), &args) {
            Ok(Some((pid, reader))) => Ok((pid, reader, vm.root_frame(&args[argc - 1..]))),
            Ok(None) => Err(land(vm, out, Ok(Value::NIL))),
            Err(fault) => Err(land(vm, out, Err(fault))),
        }
    });
    let (pid, reader, token) = match spawned {
        Ok(child) => child,
        Err(signalled) => return signalled,
    };
    let signalled = call_process_wait(m, gc.by_ref(), pid, reader, &token, out);
    m.leaf(token, |vm, token| vm.drop_frame(token));
    signalled
}

/// `call_process`'s wait for child PID: what it wrote to READER until the
/// pipe closed, then its end, each a quittable wait; the outcome landed in
/// OUT, (STATUS . BYTES), whether it signalled. A C-g ends the child as
/// `call_process_cleanup` does (`call_process_stop`) and lands the quit, or
/// ((quit . TOKEN) . BYTES) with the output read before it (TOKEN rooted
/// first in its frame). An inhibited press stays in `quit-flag`.
pub(crate) fn call_process_wait<'b>(m: &mut Mx<'_, 'b, Vm>, mut gc: Gc<'_, 'b>, pid: i32, mut reader: Option<OwnedFd>,
                                    token: &RootFrame, out: &RootFrame) -> bool {
    let pidfd = crate::host::pidfd_open(pid);
    let mut bytes = Vec::new();
    let mut buf = vec![0; 64 * 1024];
    let mut budget_expired = false;
    loop {
        let look = m.leaf((&bytes[..], token, out, budget_expired), |vm, (bytes, token, out, expired)| look(vm, bytes, token, out, expired));
        let active = match look {
            Ok((active, expired)) => { budget_expired = expired; active }
            Err((signalled, grace)) => {
                stop_after_quit(m, gc.by_ref(), pid, pidfd.as_ref(), grace.then_some(CANCEL_GRACE));
                return signalled;
            }
        };
        let (fds, tick) = match (&reader, &pidfd) {
            (Some(read), _) => (vec![(read.as_raw_fd(), libc::POLLIN)], None),
            (None, Some(pidfd)) => (vec![(pidfd.as_raw_fd(), libc::POLLIN)], None),
            // No pidfd (pidfd_open failed): the child's end is asked
            // every tick, left for the caller's wait to reap.
            (None, None) if sp::exited(pid) => break,
            (None, None) => (Vec::new(), Some(CHILD_TICK)),
        };
        let quit = if active { Quit::Due } else { Quit::Never };
        let wait = WaitRecord::child(fds, tick, quit, active);
        let revents = match block(m, gc.by_ref(), &wait) {
            Ok(revents) => revents,
            Err(errno) => return m.leaf((errno, out), |vm, (errno, out)| {
                let fault = Leaf::new(vm).file_errno("Waiting for process", &std::io::Error::from_raw_os_error(errno));
                land(vm, out, Err(fault))
            }),
        };
        if revents.first().is_none_or(|&r| r == 0) { continue; }
        let Some(read) = &reader else { break };
        match sp::read(read.as_fd(), &mut buf) {
            Ok(0) | Err(_) => reader = None,
            Ok(n) => bytes.extend_from_slice(&buf[..n]),
        }
    }
    m.leaf((pid, bytes, out), |vm, (pid, bytes, out)| {
        let mut cx = Leaf::new(vm);
        let outcome = match sp::wait_blocking(pid) {
            Ok(status) => {
                let text = cx.make_string(bytes, false);
                Ok(cx.cons(Value::integer(status.into()).expect("a wait status is a fixnum"), text))
            }
            Err(e) => Err(cx.file_errno("Waiting for process", &e)),
        };
        land(vm, out, outcome)
    })
}

/// Stop a child after landing its quit. Further interrupts reach the
/// child cleanup and leave the landed outcome's unwind state intact.
fn stop_after_quit<'b>(m: &mut Mx<'_, 'b, Vm>, gc: Gc<'_, 'b>, pid: i32, pidfd: Option<&OwnedFd>, grace: Option<Duration>) {
    let (unwinding, routed) = m.leaf((), |vm, ()| (vm.mutator.quit_unwinding, vm.begin_native_quit_route()));
    let end = call_process_stop(m, gc, pid, pidfd, grace);
    debug_assert!(end == ChildEnd::Reaped || m.leaf(pid, |vm, pid| vm.subprocesses.owns(pid)), "a handed-off child has one owner");
    m.leaf((unwinding, routed), |vm, (unwinding, routed)| {
        vm.end_native_quit_route(routed);
        vm.mutator.quit_unwinding = unwinding;
    });
}

/// The wait's look at its quit before it blocks: a worker's interrupt or
/// termination (one an `inhibit-quit' since unbound held, or one whose wake
/// ended the last wait), then a C-g or the call's budget, EXPIRED saying it
/// expired at an earlier look. Ok((whether the wait quits for a press, the
/// budget's expiry)) to wait; or the quit taken, the call's outcome landed
/// in OUT with the BYTES read before it and TOKEN, as Err((whether it
/// signalled, whether the stop gives the child its grace)).
fn look(vm: &mut Vm, bytes: &[u8], token: &RootFrame, out: &RootFrame, expired: bool) -> std::result::Result<(bool, bool), (bool, bool)> {
    let outer = std::mem::replace(&mut vm.mutator.native_quit, true);
    let (quit, grace, expired) = match vm.worker_quit() {
        Some(quit) => (Some(quit), true, expired),
        None => {
            let (quit, now) = vm.native_poll_child();
            (quit, expired || now, expired || now)
        }
    };
    let active = vm.native_quit_reached();
    vm.mutator.native_quit = outer;
    let Some(quit) = quit else { return Ok((active, expired)) };
    let token = vm.rooted(token, 0);
    let outcome = Leaf::new(vm).call_process_quit_result(bytes.to_vec(), quit, token);
    Err((land(vm, out, outcome), grace))
}

/// `call_process_cleanup` for a quit: SIGINT to the child's process group
/// (its own, made by spawn's setsid), then a wait for it to die, which a
/// further C-g ends with SIGKILL, as "If you quit, the process is killed
/// with SIGINT, or SIGKILL if you quit again". The child is reaped here, or,
/// if SIGKILL has not ended it within `KILL_GRACE` (a child in
/// uninterruptible sleep), left to the reaper of deleted children
/// (`reap_children`, the host's reaper once the VM goes), with no status
/// made up for it: the quit returns either way. Without a pidfd (PIDFD None)
/// the child's end is asked every `CHILD_TICK`, so the wait still hears the
/// stop. A worker's quit or an expired call budget gives GRACE
/// ([`CANCEL_GRACE`]) for the SIGINT before it sends SIGKILL by itself, as
/// the second C-g would; the main VM's quit gives None and waits for that
/// C-g. What became of the child is the answer (`ChildEnd`).
pub(crate) fn call_process_stop<'b>(m: &mut Mx<'_, 'b, Vm>, mut gc: Gc<'_, 'b>, pid: i32, pidfd: Option<&OwnedFd>,
                                    grace: Option<Duration>) -> ChildEnd {
    // The group's signal, else the child's.
    let kill = |signal| {
        let _ = crate::host::kill(-pid, signal).or_else(|_| crate::host::kill(pid, signal));
    };
    kill(libc::SIGINT);
    let fds: Vec<_> = pidfd.map(|fd| (fd.as_raw_fd(), libc::POLLIN)).into_iter().collect();
    let tick = pidfd.is_none().then_some(CHILD_TICK);
    let mut deadline = grace.map(|grace| crate::host::monotonic() + grace);
    while !sp::exited(pid) {
        let (asked, again) = m.leaf((), |vm, ()| {
            let asked = vm.mutator.quit.take_deadline() || vm.worker_quit().is_some();
            (asked, vm.mutator.quit.take_one() != 0)
        });
        if asked {
            deadline.get_or_insert_with(|| crate::host::monotonic() + CANCEL_GRACE);
        }
        let left = deadline.map(|end| end.saturating_duration_since(crate::host::monotonic()));
        if again || left.is_some_and(|left| left.is_zero()) {
            kill(libc::SIGKILL);
            break;
        }
        let timeout = match (tick, left) { (Some(tick), Some(left)) => Some(tick.min(left)), (tick, left) => tick.or(left) };
        if block(m, gc.by_ref(), &WaitRecord::child(fds.clone(), timeout, Quit::Due, false)).is_err() {
            if deadline.is_some() { kill(libc::SIGKILL); }
            break;
        }
    }
    // An unattended stop ends the whole group: a
    // helper the leader left behind (a shell starts its `&' jobs with
    // SIGINT ignored) would outlive the cancel. The leader is not reaped
    // yet (`sp::exited' waits with WNOWAIT), so its group id cannot have
    // been reused, and this SIGKILL reaches only the child's own group.
    if deadline.is_some() { kill(libc::SIGKILL); }
    call_process_reap(m, gc, pid, &fds, KILL_GRACE)
}

/// Child PID reaped within GRACE, FDS (its pidfd, if any) waited on and
/// its end asked every `CHILD_TICK`; or, still alive at the deadline,
/// handed to the reaper of deleted children, its one owner from then
/// on, with no status made up for it.
pub(crate) fn call_process_reap<'b>(m: &mut Mx<'_, 'b, Vm>, mut gc: Gc<'_, 'b>, pid: i32, fds: &[(RawFd, i16)], grace: Duration) -> ChildEnd {
    let end = crate::host::monotonic() + grace;
    while !sp::exited(pid) {
        let left = end.saturating_duration_since(crate::host::monotonic());
        if left.is_zero() { break; }
        let _ = block(m, gc.by_ref(), &WaitRecord::child(fds.to_vec(), Some(left.min(CHILD_TICK)), Quit::Never, false));
    }
    if sp::exited(pid) {
        // Dead, or no child of ours any more: nothing left to own.
        let _ = sp::wait_blocking(pid);
        return ChildEnd::Reaped;
    }
    m.leaf(pid, |vm, pid| vm.subprocesses.deleted.push((pid, None)));
    ChildEnd::HandedOff
}

impl Leaf<'_> {
    /// The quit call-process's wait took, raised again once the output read
    /// before it is inserted (`romacs--call-process-quit`): C-g's, as
    /// `maybe_quit` raised it, so the expansion it leaves defers it
    /// (`quit_watched`). Only TOKEN, the wait's own and not yet raised,
    /// makes it C-g's, and is taken: any other (from a macro, say, or a
    /// token already raised) signals a plain quit, which an expansion treats
    /// as any error.
    pub(crate) fn call_process_requit(&mut self, token: Value) -> Fault {
        if self.take_requit(token) { self.vm.mutator.quit_unwinding = true; }
        Fault::Signal(self.sym("quit"), Value::NIL)
    }

    /// TOKEN, outstanding (in [`REQUITS`]) until raised again or retired,
    /// as the token of a quit a call-process wait took and returns with the
    /// output read before it. TOKEN is the caller's fresh cons, known by
    /// `eq` alone, so no number or other value stands for it.
    pub(crate) fn issue_requit(&mut self, token: Value) {
        let outstanding = self.hidden_value(REQUITS);
        let outstanding = self.cons(token, outstanding);
        self.set_hidden_value(REQUITS, outstanding);
    }

    /// Whether TOKEN is outstanding, which it then is not.
    pub(crate) fn take_requit(&mut self, token: Value) -> bool {
        let (mut kept, mut found, mut tail) = (Vec::new(), false, self.hidden_value(REQUITS));
        while let Some((car, cdr)) = self.pair(tail) {
            if car == token { found = true } else { kept.push(car) }
            tail = cdr;
        }
        if found {
            let rest = kept.into_iter().rev().fold(Value::NIL, |list, t| self.cons(t, list));
            self.set_hidden_value(REQUITS, rest);
        }
        found
    }
}
