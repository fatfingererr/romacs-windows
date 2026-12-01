//! Live images in the GUI's command loop (`romacs_vm::world::save`):
//! read_char's wait steps the pass Lisp asked for (lisp/vm/live-image.el)
//! while nothing else is ready, each step at most `STEP` long, and gives
//! way at once to input, a terminal, a process or the next timer, all of
//! which run Lisp and so end the pass.
use crate::terminal_wait::{self, Wake};
use romacs_display_runtime::thread_comm::InputEvent;
use romacs_vm::Vm;
use romacs_vm::world::save::Stepped;
use std::time::{Duration, Instant};

/// A step's budget: it ends at the first look at the clock past it, which
/// copying a few more elements takes, so a step is at most a millisecond
/// and a key that arrives meanwhile waits no longer for the loop to read it.
const STEP: Duration = Duration::from_micros(800);

/// read_char's wait for at most TIMEOUT, as `terminal_wait::wait`, with the
/// live image's pass stepped first for as long as nothing else is ready.
pub fn wait(vm: &mut Vm, input: &crossbeam_channel::Receiver<InputEvent>, terminal: &crossbeam_channel::Receiver<()>,
            timeout: Option<Duration>, processes: &[(std::os::fd::RawFd, i16)]) -> Wake {
    let start = Instant::now();
    while vm.live_image_wanted() {
        if let Some(wake) = terminal_wait::poll(input, terminal, processes) {
            return wake;
        }
        if timeout.is_some_and(|timeout| start.elapsed() >= timeout) {
            return Wake::Timeout;
        }
        if vm.live_image_step(STEP) != Stepped::Copying {
            break;
        }
    }
    terminal_wait::wait(input, terminal, timeout.map(|timeout| timeout.saturating_sub(start.elapsed())), processes)
}
