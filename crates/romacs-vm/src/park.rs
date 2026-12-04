//! Turns that wait off the native stack (`CORE-SEAM.md` §2). A run whose
//! outermost engine reaches a `Step::Park` leaves it parked, nothing
//! unwound (`threaded::ParkedEngine`); the turn's whole state is taken out
//! of the Vm (`Vm::take_turn`) and kept by its id until the host resumes it
//! with what its wait woke with, in any order. Opt-in per run
//! (`Mutator::parkable`): anywhere else a park blocks in place.
use romacs_core::{Step, TurnId, Wait, Woke};

use crate::{Known, Result, Value, Vm, prim::Leaf, quit::BusyState, threaded};

impl Vm {
    /// Whether a `Step::Park` may leave its engine: the outermost engine of
    /// a run that opted in. A nested engine has native frames above it.
    pub(crate) fn may_park(&self) -> bool {
        self.mutator.parkable && self.mutator.entries == 1
    }

    /// Run the one form SOURCE as turn ID, until it ends or parks at a wait.
    ///
    /// # Errors
    /// The form's read, compile or uncaught signal; or ID already waits.
    pub fn run_turn(&mut self, id: TurnId, source: &str) -> Result<Step> {
        self.between_turns(id)?;
        // REENTRY(read_source_raw, clean): the source is text and nothing is held
        let (value, used) = self.read_source_raw(source)?.ok_or("a turn runs one form")?;
        let form = self.source_form(value, 0)?;
        // REENTRY(cached_source_form, held): an open compiler builder holds collection
        let function = self.cached_source_form(&source[..used], &form)?;
        let outer = self.mutator.quit.busy_state();
        // REENTRY(execute_raw, clean): a compiled form, nothing held
        let outcome = self.parkable(|vm| vm.execute_raw(function));
        self.settle_turn(id, outer, outcome)
    }

    /// Resume turn ID, parked at its wait, with what woke it: a C-g quits it
    /// there, at its next poll, unless it inhibits quitting.
    ///
    /// # Errors
    /// Its uncaught signal; or no turn ID waits, or it waits on no poll.
    pub fn resume_turn(&mut self, id: TurnId, woke: Woke) -> Result<Step> {
        self.between_turns(id)?;
        if let Woke::Claimed(_) = woke {
            return Err("a turn parks on a poll only, until buffers are claimed".into());
        }
        let mut turn = self.owner_turns.waiting.remove(&id).ok_or("no turn waits with that id")?;
        let outer = self.mutator.quit.busy_state();
        let busy = turn.busy.take();
        // The one quit signal goes back to the turn, in place before its
        // state is (`put_turn` publishes busy owners on it).
        std::mem::swap(&mut turn.mutator.quit, &mut self.mutator.quit);
        self.put_turn(turn);
        if let Some(busy) = busy.filter(|&busy| busy != outer) { self.restore_busy_state(busy); }
        let parked = self.mutator_rest.parked_engine.take().expect("a waiting turn's parked engine");
        let events = match woke {
            Woke::Polled(events) => events,
            Woke::Quit => {
                self.set_var(self.known_captured(Known::QuitFlag), Value::TRUE);
                vec![0; parked.wait.fds.len()]
            }
            Woke::Claimed(_) => unreachable!("refused above"),
        };
        // REENTRY(resume_parked, clean): the parked engine's Values are its turn's registers and suspended record
        let outcome = self.parkable(|vm| threaded::resume_parked(vm, parked, Ok(events)));
        self.settle_turn(id, outer, outcome)
    }

    /// Turn IDs run and resume from the top level only, between turns.
    fn between_turns(&self, id: TurnId) -> Result<()> {
        if self.mutator.entries != 0 || !self.mutator.dynamic.is_empty() || !self.mutator.stack.is_empty() {
            return Err("a turn runs between turns".into());
        }
        if self.mutator_rest.parked_engine.is_some() {
            return Err("a parked turn is in place".into());
        }
        debug_assert!(self.owner_turns.parked.is_empty(), "no lend is open between turns");
        let _ = id;
        Ok(())
    }

    fn parkable<T>(&mut self, run: impl FnOnce(&mut Vm) -> T) -> T {
        let outer = std::mem::replace(&mut self.mutator.parkable, true);
        let out = run(self);
        self.mutator.parkable = outer;
        out
    }

    /// A run's end: turn ID ended, or its engine parked and the turn goes
    /// out of the Vm to wait, a fresh turn's state in its place. Either way
    /// the quit signal's busy state is OUTER again, the host's as it ran it.
    fn settle_turn(&mut self, id: TurnId, outer: BusyState, outcome: Result<Value>) -> Result<Step> {
        debug_assert!(self.mutator.entries == 0 && self.mutator.running_engines == 0 && self.mutator.eval_depth == 0,
            "a turn settles with no engine running");
        debug_assert_eq!(self.mutator_rest.suspended.len(), usize::from(self.mutator_rest.parked_engine.is_some()),
            "only a parked engine stays suspended");
        let busy = self.mutator.quit.busy_state();
        if busy != outer { self.restore_busy_state(outer); }
        let Some(parked) = &self.mutator_rest.parked_engine else {
            // REENTRY(finish_request, collector): the turn ended and its value is not kept
            return self.finish_request(outcome).map(|_| Step::Done);
        };
        let record = parked.wait.clone();
        let current = self.buffer_cell();
        let variables = self.turn_command_variables();
        let bindings = self.park_bindings(0)?;
        let mut turn = self.take_turn(bindings, current, variables, Some(&record));
        // The process's signals stay with the state that runs: the one quit
        // signal, held by it alone (a second holder reads as a host sharing
        // it, `Vm::block`), and the OS signals it took. The turn gets the
        // signal back at its resume.
        std::mem::swap(&mut self.mutator.quit, &mut turn.mutator.quit);
        self.mutator.process_signals = turn.mutator.process_signals;
        turn.busy = Some(busy);
        self.fresh_turn_context();
        self.owner_turns.waiting.insert(id, turn);
        Ok(Step::Waiting(Wait::Poll { fds: record.fds, deadline: record.deadline }))
    }
}

/// What a parked step's continuation gets (`prim::Step::Park`): each
/// descriptor's poll events, a list of fixnums, or the wait's errno negated.
pub(crate) fn woke_value(vm: &mut Vm, woke: std::result::Result<Vec<i16>, i32>) -> Value {
    match woke {
        Ok(events) => {
            let items: Vec<Value> = events.iter().map(|&e| Value::integer(i64::from(e)).expect("poll events")).collect();
            vm.list_value(&items)
        }
        Err(errno) => Value::integer(-i64::from(errno)).expect("an errno"),
    }
}

/// `woke_value`'s WOKE read back.
pub(crate) fn woke_events(cx: &Leaf<'_>, woke: Value) -> std::result::Result<Vec<i16>, i32> {
    if let Some(errno) = woke.integer_value() {
        return Err(i32::try_from(-errno).unwrap_or(libc::EIO));
    }
    let mut events = Vec::new();
    let mut list = woke;
    while let Some((head, rest)) = cx.pair(list) {
        events.push(head.integer_value().and_then(|n| i16::try_from(n).ok()).unwrap_or(0));
        list = rest;
    }
    Ok(events)
}
