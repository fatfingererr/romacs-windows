//! A primitive's side of the native quit poll (`Vm::native_poll`): which
//! primitives' loops may quit, and the poll their loops call.
use crate::{Value, prim::{Fault, Leaf}};

impl Leaf<'_> {
    pub(crate) fn owner_idle_ready(&self) -> bool { self.vm.owner_idle_ready() }

    pub(crate) fn note_owner_callback_no_catch(&mut self) { self.vm.note_owner_callback_no_catch(); }

    pub(crate) fn defer_extended_owner_command(&mut self, command: Value, prefix: Value) -> bool {
        self.vm.defer_extended_owner_command(command, prefix)
    }

    /// BODY, a primitive's work Lisp called, whose native loops stop
    /// consistently at their polls: a C-g there quits, leaving what the loop
    /// did standing, as GNU's `maybe_quit` in a C loop does. The same loops
    /// reached from redisplay, outside this scope, answer inspections only.
    /// GNU's display iterator quits nowhere; `vertical-motion` over a long
    /// buffer should.
    #[expect(clippy::inline_always, reason = "vconcat's entry grants it every call: out of line its short call measured +1.4 % instructions:u over the code before the poll, inlined -0.7 %")]
    #[inline(always)]
    pub(crate) fn quittable<T>(&mut self, body: impl FnOnce(&mut Self) -> std::result::Result<T, Fault>) -> std::result::Result<T, Fault> {
        let outer = std::mem::replace(&mut self.vm.mutator.native_quit, true);
        let result = body(self);
        self.vm.mutator.native_quit = outer;
        result
    }

    /// `Vm::native_poll`.
    pub(crate) fn native_poll(&mut self) -> std::result::Result<(), Fault> {
        self.vm.native_poll()
    }

    /// `Vm::block` from a leaf: a wait no other turn can run beside.
    pub(crate) fn block(&mut self, wait: &crate::quit::WaitRecord) -> std::io::Result<Vec<i16>> {
        self.vm.block(wait)
    }

    /// Sleep for DURATION through the turn's one wait (`Vm::block`), which a
    /// C-g or debug event ends early, for the next safepoint to take.
    pub(crate) fn sleep(&mut self, duration: std::time::Duration) -> std::result::Result<(), Fault> {
        use crate::quit::{Quit, WaitRecord};
        let end = crate::host::monotonic() + duration;
        let wait = WaitRecord { fds: Vec::new(), deadline: Some(end), quit: Quit::Pressed, debug_events: true, pumps: false };
        while crate::host::monotonic() < end && !self.vm.mutator.quit.pressed()
            && !crate::host::user_signal_waiting(self.vm.debug_event_mask()) {
            self.block(&wait).map_err(|e| Fault::Error(format!("sleep-for: {e}")))?;
        }
        Ok(())
    }

    /// `Vm::native_stop`.
    pub(crate) fn native_stop(&self) -> crate::quit::NativeStop {
        self.vm.native_stop()
    }
}

pub(crate) use crate::quit::{POLL_STEPS, Steps};
