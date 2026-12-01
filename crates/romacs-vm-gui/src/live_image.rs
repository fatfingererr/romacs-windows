//! Live images in the GUI's command loop (`romacs_vm::world::save`):
//! read_char's wait steps the pass Lisp asked for (lisp/vm/live-image.el),
//! each step at most `STEP` long. Input abandons the pass at once, as the
//! command it starts runs Lisp. Process output, terminals and timers that
//! come due meanwhile are held until the pass ends, and then read and run
//! in order, so a session whose process never stops printing still gets
//! its image; a pass that would hold them past `HOLD` is abandoned for
//! them, and Lisp waits longer before it asks again.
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

/// How long a pass may hold process output, terminals and timers.
const HOLD: Duration = Duration::from_secs(2);

/// read_char's wait for at most TIMEOUT, as `terminal_wait::wait`, with the
/// live image's pass stepped first, until it ends or input arrives.
pub fn wait(vm: &mut Vm, input: &Receiver<InputEvent>, terminal: &Receiver<()>,
            timeout: Option<Duration>, processes: &[(RawFd, i16)]) -> Wake {
    let start = Instant::now();
    let mut held = Held::default();
    while vm.live_image_wanted() {
        match input.try_recv() {
            Ok(event) => {
                vm.live_image_abandon("input arrived");
                return Wake::Input(event);
            }
            Err(TryRecvError::Disconnected) => return Wake::Closed,
            Err(TryRecvError::Empty) => {}
        }
        held.look(terminal, processes, timeout.is_some_and(|timeout| start.elapsed() >= timeout));
        if held.since.is_some_and(|since| since.elapsed() >= HOLD) {
            vm.live_image_abandon("it held process output and timers too long");
            break;
        }
        if vm.live_image_step(STEP) != Stepped::Copying {
            break;
        }
    }
    if held.terminal {
        return Wake::Terminal;
    }
    terminal_wait::wait(input, terminal, timeout.map(|timeout| timeout.saturating_sub(start.elapsed())), processes)
}

/// What a pass holds: since when, and whether it owes the terminal's wake,
/// which looking took.
#[derive(Default)]
struct Held {
    since: Option<Instant>,
    terminal: bool,
}

impl Held {
    /// Begin holding once a terminal or a process is ready or the wait's
    /// time (the next timer's) is DUE.
    fn look(&mut self, terminal: &Receiver<()>, processes: &[(RawFd, i16)], due: bool) {
        if self.since.is_some() {
            return;
        }
        self.terminal = terminal.try_recv().is_ok();
        if self.terminal || due || romacs_vm::ready_now(processes) {
            self.since = Some(Instant::now());
        }
    }
}
