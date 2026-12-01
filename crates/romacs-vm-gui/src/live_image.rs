//! Live images in the GUI's command loop (`romacs_vm::world::save`):
//! read_char's wait begins the pass Lisp asked for (lisp/vm/live-image.el)
//! at the next quiet moment, `QUIET` with nothing to read, and steps it,
//! each step at most `STEP` long. Input, a terminal, a process or a timer
//! that comes meanwhile wakes the loop at once, which runs Lisp: the pass
//! is abandoned, and Lisp asks again at the next idle.
use crate::terminal_wait::{self, Wake};
use crossbeam_channel::{Receiver, TryRecvError};
use romacs_display_runtime::thread_comm::InputEvent;
use romacs_vm::Vm;
use romacs_vm::world::save::Stepped;
use std::os::fd::RawFd;
use std::time::{Duration, Instant};

/// A step's budget: it ends at the first look at the clock past it, which
/// copying a few more elements takes, so a step is at most a millisecond
/// and a key that arrives meanwhile waits no longer for the loop to read it.
const STEP: Duration = Duration::from_micros(600);

/// How long nothing must wake the loop before a pass begins.
const QUIET: Duration = Duration::from_millis(500);

/// read_char's wait for at most TIMEOUT, as `terminal_wait::wait`, with the
/// live image's pass begun at a quiet moment and stepped until it is
/// copied or something wakes the loop.
pub fn wait(vm: &mut Vm, input: &Receiver<InputEvent>, terminal: &Receiver<()>,
            timeout: Option<Duration>, processes: &[(RawFd, i16)]) -> Wake {
    if !vm.live_image_wanted() || timeout.is_some_and(|timeout| timeout < QUIET) {
        return terminal_wait::wait(input, terminal, timeout, processes);
    }
    if !vm.live_image_copying() {
        match terminal_wait::wait(input, terminal, Some(QUIET), processes) {
            Wake::Timeout => {}
            wake => return wake,
        }
    }
    let start = Instant::now();
    let timeout = timeout.map(|timeout| timeout.saturating_sub(QUIET));
    loop {
        if let Some(wake) = ready(input, terminal, processes, timeout.is_some_and(|timeout| start.elapsed() >= timeout)) {
            vm.live_image_abandon(woke(&wake));
            return wake;
        }
        if vm.live_image_step(STEP) != Stepped::Copying {
            break;
        }
    }
    terminal_wait::wait(input, terminal, timeout.map(|timeout| timeout.saturating_sub(start.elapsed())), processes)
}

/// What wakes the loop now, without waiting: input first, then a terminal,
/// a process, or the wait's time when DUE.
fn ready(input: &Receiver<InputEvent>, terminal: &Receiver<()>, processes: &[(RawFd, i16)], due: bool) -> Option<Wake> {
    match input.try_recv() {
        Ok(event) => return Some(Wake::Input(event)),
        Err(TryRecvError::Disconnected) => return Some(Wake::Closed),
        Err(TryRecvError::Empty) => {}
    }
    match terminal.try_recv() {
        Ok(()) => return Some(Wake::Terminal),
        Err(TryRecvError::Disconnected) => return Some(Wake::Closed),
        Err(TryRecvError::Empty) => {}
    }
    if romacs_vm::ready_now(processes) {
        return Some(Wake::Process);
    }
    due.then_some(Wake::Timeout)
}

/// Why WAKE abandons a pass, as the live images' state says it.
fn woke(wake: &Wake) -> &'static str {
    match wake {
        Wake::Input(_) | Wake::Closed => "input arrived",
        Wake::Terminal => "a terminal had output",
        Wake::Process => "a process had output",
        Wake::Timeout => "a timer came due",
    }
}
