//! A nested command uses its caller's native lend and a fresh execution pair.
use crate::{Result, Value, Vm, binding_exchange::ParkedBindings, command_loop::{Store, keyseq::Admission, stream::CommandKeys}, known::Known, loader::LoadActive,
    macro_record::MacroActive, mutator::{Mutator, MutatorRest}, quit::WaitRecord};

#[derive(Default)]
pub(super) struct Turns {
    pub(super) parked: Vec<ParkedTurn>,
    /// Turns parked at a wait of their own, each resumed on its own when its
    /// wait ends (`park.rs`).
    pub(super) waiting: std::collections::BTreeMap<romacs_core::TurnId, ParkedTurn>,
    pub(super) spare: Vec<MutatorRest>,
    pub(super) owner: Option<Value>,
    pub(super) publish_busy: bool,
    /// The host resumes command turns parked at their waits
    /// (`Vm::set_host_parking`): no lend then.
    pub(super) host_parks: bool,
    /// Waiting command turns C-g was typed in the buffers of
    /// (`Vm::take_turn_quits`).
    pub(super) quits: Vec<romacs_core::TurnId>,
    /// The host ran this redisplay's Lisp as a turn (`Vm::run_redisplay_turn`):
    /// the frame's snapshot runs none.
    pub(super) redisplay_hosted: bool,
    owner_published: bool,
    since: Option<(u64, u64)>,
    queued: Vec<crate::CommandEvent>,
    unswitchable: std::collections::BTreeMap<&'static str, usize>,
    switches: usize,
    stop: Option<SessionStop>,
    /// The parked owner's depth. Its head key and everything behind it
    /// wait in the stream until the owner ends. The quit word stays live.
    held_input: Option<usize>,
    admitted_input: usize,
    input_signal: Option<std::sync::Arc<crate::QuitSignal>>,
    last_binding_depth: usize,
    pumping_overlaps: u64,
    callback_no_catch: u64,
    ready_while_buried: u64,
    buried_total: std::time::Duration,
    buried_max: std::time::Duration,
}

impl Turns {
    /// Every parked turn: a lend's callers and the turns waiting at a park.
    pub(super) fn all(&self) -> impl Iterator<Item = &ParkedTurn> {
        self.parked.iter().chain(self.waiting.values())
    }

    pub(super) fn all_mut(&mut self) -> impl Iterator<Item = &mut ParkedTurn> {
        self.parked.iter_mut().chain(self.waiting.values_mut())
    }

    pub(super) fn none_parked(&self) -> bool {
        self.parked.is_empty() && self.waiting.is_empty()
    }
}

#[derive(Clone, Copy)]
enum SessionStop {
    Exit(i32),
    Closed,
}

pub(super) struct ParkedTurn {
    pub(super) mutator: Mutator,
    pub(super) rest: MutatorRest,
    bindings: ParkedBindings,
    loader: LoadActive,
    macros: MacroActive,
    input: CommandKeys,
    typing: Vec<crate::typing::Active>,
    command_point: (i64, Value),
    command_variables: [Value; 9],
    owner: Option<Value>,
    owner_published: bool,
    current: Value,
    quit_flag: Value,
    force_quit_count: u8,
    wait: Option<WaitRecord>,
    idle_done: bool,
    reader_yielded: bool,
    debug_events: u8,
    wait_observed: Option<std::time::Instant>,
    /// A turn parked at a wait (`park.rs`): the quit signal's busy state it
    /// ran in, which the host's own replaces until it resumes.
    pub(super) busy: Option<crate::quit::BusyState>,
    #[cfg(debug_assertions)]
    child_id: usize,
}

enum NestedStep {
    Command,
    Idle(Option<crate::IdleRound>),
}

impl Vm {
    /// Run BODY on the lend of the current turn. Every live engine must
    /// have suspended before this call, so its roots are in the pair.
    pub(super) fn with_nested_turn<T>(&mut self, owner: Value, wait: Option<&WaitRecord>, body: impl FnOnce(&mut Vm) -> T) -> Result<T> {
        let current = self.buffer_cell();
        let variables = self.turn_command_variables();
        let bindings = self.park_bindings(0)?;
        self.park_turn(bindings, owner, current, variables, wait);
        // REENTRY(catching, clean): the caller's pair and the command context are parked and traced
        let result = self.catching(body);
        self.restore_turn();
        match result {
            Ok(value) => Ok(value),
            Err(panic) => std::panic::resume_unwind(panic),
        }
    }

    fn park_turn(&mut self, bindings: ParkedBindings, owner: Value, current: Value, command_variables: [Value; 9], wait: Option<&WaitRecord>) {
        if self.owner_turns.input_signal.is_none() {
            self.owner_turns.input_signal = Some(self.mutator.quit.clone());
        }
        self.publish_parked_owner();
        let parked = self.take_turn(bindings, current, command_variables, wait);
        self.owner_turns.parked.push(parked);
        self.owner_turns.switches += 1;
        self.set_buffer_cell(owner);
        self.sync_owner_quit_target();
        self.fresh_turn_context();
    }

    /// The running turn's state taken out of the VM, a fresh pair in its
    /// place: mutator and rest, bindings, loader, macro, typing, keys and
    /// command context.
    pub(super) fn take_turn(&mut self, bindings: ParkedBindings, current: Value, command_variables: [Value; 9], wait: Option<&WaitRecord>) -> ParkedTurn {
        let mut next = Mutator::new();
        let debug_events = self.debug_event_mask();
        next.process_signals = false;
        next.current_stream = self.mutator.current_stream;
        self.mutator.backtrace.hand_off_tokens(&mut next.backtrace);
        let nested = self.owner_turns.spare.pop().unwrap_or_default();
        let mut input = CommandKeys::default();
        self.store_stream(Store::ExchangeKeys(&mut input));
        ParkedTurn {
            mutator: std::mem::replace(&mut self.mutator, next),
            rest: std::mem::replace(&mut self.mutator_rest, nested),
            bindings, input,
            loader: self.loader.take_active(),
            macros: self.macro_record.take_active(),
            typing: self.typing.park_active(),
            command_point: std::mem::replace(&mut self.command_point, (0, Value::NIL)),
            command_variables,
            owner: self.owner_turns.owner.take(),
            owner_published: std::mem::take(&mut self.owner_turns.owner_published),
            current,
            quit_flag: self.var(self.known_captured(Known::QuitFlag)),
            force_quit_count: std::mem::take(&mut self.force_quit_count),
            wait: wait.cloned(),
            idle_done: false,
            reader_yielded: false,
            debug_events,
            wait_observed: None,
            busy: None,
            #[cfg(debug_assertions)]
            child_id: self.owner_turns.switches + 1,
        }
    }

    /// A fresh turn's command context: no quit, no command, no match data.
    pub(super) fn fresh_turn_context(&mut self) {
        self.set_var(self.known_captured(Known::QuitFlag), Value::NIL);
        let zero = Value::integer(0).unwrap_or(Value::NIL);
        let reset = self.restore_turn_command_variables([Value::NIL, Value::NIL, zero, zero, Value::NIL, Value::NIL, Value::NIL, Value::NIL, Value::NIL]);
        debug_assert!(reset.is_ok(), "a fresh turn's command context accepts its defaults");
        let slot = self.slot("#:vm2-match-buffer");
        self.set_var(slot, Value::NIL);
    }

    fn restore_turn(&mut self) {
        let Some(parked) = self.owner_turns.parked.pop() else {
            unreachable!("a nested turn has a caller");
        };
        self.record_buried_wait(&parked);
        self.put_turn(parked);
        if self.owner_turns.parked.is_empty() {
            self.mutator.quit.route_turn_quit(None, None);
            self.owner_turns.input_signal = None;
        } else {
            self.sync_owner_quit_target();
        }
    }

    /// PARKED's state back in the VM, the pair it replaces among the spares
    /// (`take_turn`).
    pub(super) fn put_turn(&mut self, mut parked: ParkedTurn) {
        self.mutator.backtrace.hand_off_tokens(&mut parked.mutator.backtrace);
        self.mutator = parked.mutator;
        let rest = std::mem::replace(&mut self.mutator_rest, parked.rest);
        self.owner_turns.spare.push(rest);
        if self.owner_turns.publish_busy {
            self.turn_input_signal().restore_busy_owners(self.owner_turns.parked.len());
        }
        self.loader.restore_active(parked.loader);
        self.macro_record.restore_active(parked.macros);
        self.store_stream(Store::ExchangeKeys(&mut parked.input));
        self.typing.restore_active(parked.typing);
        self.command_point = parked.command_point;
        self.owner_turns.owner = parked.owner;
        self.owner_turns.owner_published = parked.owner_published;
        self.set_var(self.known_captured(Known::QuitFlag), parked.quit_flag);
        self.force_quit_count = parked.force_quit_count;
        assert!(self.restore_bindings(parked.bindings).is_ok(), "parked pair and bindings belong together");
        let restored = self.restore_turn_command_variables(parked.command_variables);
        debug_assert!(restored.is_ok(), "unwatched command cells accept the saved values");
    }

    pub(super) fn visit_turn_roots(&mut self, visit: &mut impl FnMut(&mut Value)) {
        if let Some(owner) = &mut self.owner_turns.owner { visit(owner); }
        for turn in self.owner_turns.all_mut() { turn.visit_roots(visit); }
    }

    #[cfg(debug_assertions)]
    pub(super) fn active_turn_id(&self) -> usize {
        self.owner_turns.parked.last().map_or(0, |turn| turn.child_id)
    }

    pub(crate) fn buffer_current_in_parked_turn(&self, buffer: Value) -> bool {
        self.owner_turns.all().any(|turn| turn.current == buffer)
    }

    /// Run a Lisp form as a turn for OWNER in an embedding without a command step.
    pub fn run_owner_form(&mut self, owner: &str, form: &str) -> Result<String> {
        let owner = self.named_buffer(owner).ok_or("no live buffer with that name")?;
        self.owner_turns.owner = Some(owner);
        self.set_buffer_cell(owner);
        // REENTRY(eval_source_raw, clean): OWNER is in the turn state, and the result is consumed as text
        let result = self.eval_source_raw(form).and_then(|value| self.display(value));
        self.clear_command_owner();
        self.finish_turn_exit();
        result
    }

    /// Queue host key events for the next eligible owner-turn poll.
    pub fn push_owner_input(&mut self, events: impl IntoIterator<Item = crate::CommandEvent>) {
        self.owner_turns.queued.extend(events);
        if !self.owner_turns.queued.is_empty() { self.turn_input_signal().note_input(); }
    }

    /// The number of nested turns and each poll refusal observed in this VM.
    pub fn owner_turn_counts(&self) -> (usize, Vec<(&'static str, usize)>) {
        (self.owner_turns.switches, self.owner_turns.unswitchable.iter().map(|(&name, &count)| (name, count)).collect())
    }

    /// Dynamic binding depth at the last successful budget switch.
    pub fn owner_turn_binding_depth(&self) -> usize { self.owner_turns.last_binding_depth }

    /// Drop queued owner-turn input (`discard-input`).
    pub(crate) fn discard_owner_input(&mut self) {
        self.owner_turns.queued.clear();
        self.turn_input_signal().clear_input();
    }

    pub(crate) fn turn_input_signal(&self) -> &std::sync::Arc<crate::QuitSignal> {
        self.owner_turns.input_signal.as_ref().unwrap_or(&self.mutator.quit)
    }

    #[inline(always)]
    pub(super) fn turn_poll_word(&self) -> u32 {
        let word = self.mutator.quit.poll_word();
        let attention = if let Some(bus) = &self.owner_turns.input_signal {
            (word & !crate::quit::TURN_ATTENTION) | (bus.poll_word() & crate::quit::TURN_ATTENTION)
        } else { word };
        if self.owner_turns.held_input.is_some() { attention & !crate::quit::INPUT_PENDING } else { attention }
    }

    pub(super) fn owner_quantum_elapsed(&mut self) -> bool {
        // HOST(quit::clock, pure): this turn measures a quantum only once input is pending
        let now = crate::quit::clock();
        let busy_since = self.mutator.quit.busy_since();
        let quantum = self.owner_turns.since.get_or_insert((busy_since, now));
        if quantum.0 != busy_since { *quantum = (busy_since, now); }
        now.saturating_sub(quantum.1) >= 1_000_000
    }

    pub(super) fn run_nested_input(&mut self, wait: Option<&WaitRecord>) -> Result<()> {
        if let Err(reason) = self.may_switch().and_then(|()| {
            if wait.is_none() && self.command_reader_has_keys() { Err("keyboard-read") } else { Ok(()) }
        }) {
            *self.owner_turns.unswitchable.entry(reason).or_default() += 1;
            // Ask again a quantum later, not at every budget poll.
            self.owner_turns.since = None;
            return Ok(());
        }
        let transport = self.owner_input_transport()?;
        let idle = wait.is_some_and(|wait| !wait.pumps) && !transport && self.has_host_input();
        self.owner_turns.since = None;
        self.turn_input_signal().clear_input();
        while !self.terminal_stopping() && (idle || self.nested_input_pending(transport)) {
            if wait.is_some_and(|wait| self.turn_wait_ready(wait).is_ok_and(|ready| ready.is_some())) { break; }
            // REENTRY(owner_input_step, clean): the wait and its outcome are native
            match self.owner_input_step(wait, transport) {
                Ok(NestedStep::Command) if self.owner_turns.stop.is_none() => continue,
                Ok(NestedStep::Command) => break,
                Ok(NestedStep::Idle(round)) => {
                    let Some(wait) = wait else { break };
                    if !self.wait_between_owner_steps(wait, round)? || !idle { break; }
                }
                Err(error) => {
                    self.set_echo_area_message(Some(&error));
                    break;
                }
            }
        }
        Ok(())
    }

    fn owner_input_transport(&mut self) -> Result<bool> {
        if self.owner_turns.queued.is_empty() {
            let slot = self.slot("romacs--queue-transport");
            return Ok(self.variable_value(slot).is_ok_and(|value| !matches!(value, Value::NIL | Value::UNBOUND)));
        }
        let keys = std::mem::take(&mut self.owner_turns.queued);
        self.queue_command_keys(&keys)?;
        Ok(true)
    }

    fn owner_input_step(&mut self, wait: Option<&WaitRecord>, transport: bool) -> Result<NestedStep> {
        self.owner_turns.last_binding_depth = self.mutator.dynamic.len();
        let window = self.selected_window_value()?;
        let owner = self.window(window)?.buffer;
        // REENTRY(with_nested_turn, clean): the owner and caller are traced in their respective pairs
        self.with_nested_turn(owner, wait, |vm| vm.read_admitted_owner_input(transport, wait.is_some_and(|wait| !wait.pumps)))?
    }

    fn read_admitted_owner_input(&mut self, transport: bool, idle: bool) -> Result<NestedStep> {
        if self.owner_turns.held_input.is_none() {
            if let Some(owner) = self.parked_buffer(self.buffer_cell()) {
                let admission = self.busy_input_admission(transport);
                if self.owner_turns.stop.is_some() { return Ok(NestedStep::Command); }
                match admission {
                    // REENTRY(read_owner_step, clean): the admission result carries no Lisp value
                    Admission::Admit(keys) => return self.read_owner_step(transport, if transport { 0 } else { keys }),
                    Admission::Undecided => {}
                    Admission::Hold => self.hold_owner_input(owner),
                }
            } else {
                // REENTRY(read_owner_step, clean): the selected owner is free
                return self.read_owner_step(transport, 0);
            }
        }
        if !idle { return Ok(NestedStep::Idle(None)); }
        // REENTRY(idle_round, clean): the parked wait and its Lisp roots precede this step
        let round = self.idle_round(true)?;
        if round.is_some_and(|round| round.ran || round.message) {
            // REENTRY(redisplay_nested_input, clean): the idle outcome holds no Lisp value
            self.redisplay_nested_input()?;
        }
        Ok(NestedStep::Idle(round))
    }

    fn read_owner_step(&mut self, transport: bool, admitted: usize) -> Result<NestedStep> {
        if self.nested_input_pending(transport) { self.turn_input_signal().note_input(); }
        if admitted != 0 { self.owner_turns.admitted_input = admitted; }
        // REENTRY(run_owner_command, clean): the normal reader owns the unchanged input stream
        let result = self.run_owner_command(transport);
        self.clear_owner_key_admission();
        result.map(|()| NestedStep::Command)
    }

    pub(crate) fn owner_key_admitted(&self) -> bool { self.owner_turns.admitted_input != 0 }

    pub(crate) fn take_admitted_owner_key(&mut self) {
        if !self.owner_key_admitted() { return; }
        self.owner_turns.admitted_input -= 1;
    }

    pub(crate) fn clear_owner_key_admission(&mut self) {
        if self.owner_turns.admitted_input != 0 { self.owner_turns.admitted_input = 0; }
    }

    fn wait_between_owner_steps(&mut self, wait: &WaitRecord, round: Option<crate::IdleRound>) -> Result<bool> {
        if self.turn_wait_ready(wait).map_err(|error| error.to_string())?.is_some() { return Ok(false); }
        if round.is_some_and(|round| round.ran) { return Ok(true); }
        let delay = [wait.left(), round.and_then(|round| round.delay), Some(crate::quit::QUIT_SLICE)].into_iter().flatten().min();
        let mut fds = wait.fds.clone();
        if !wait.pumps { fds.extend(self.process_wait_fds()); }
        if self.owner_turns.held_input.is_none()
            && self.with_host_input(|host| host.wait_turn_arrival(delay, &fds)).unwrap_or(false)
        {
            return Ok(true);
        }
        let round = WaitRecord::child(fds, delay, wait.quit, wait.debug_events);
        self.block(&round).map_err(|error| error.to_string())?;
        Ok(true)
    }

    /// The innermost wait pumps. A parked wait resumes in its own Lisp loop.
    pub(super) fn block_at_turn_lend(&mut self, wait: &WaitRecord) -> std::io::Result<Vec<i16>> {
        let blocking = wait.left().is_none_or(|left| !left.is_zero());
        if !blocking { return self.block(wait); }
        if wait.pumps && self.owner_turns.parked.iter().any(|turn| turn.wait.as_ref().is_some_and(|wait| wait.pumps)) {
            self.owner_turns.pumping_overlaps += 1;
        }
        if let Err(reason) = self.may_switch() {
            *self.owner_turns.unswitchable.entry(reason).or_default() += 1;
            // The inline path already counts the cases the collector also refuses.
            if self.may_collect(0) { self.unswitchable_waits += 1; }
            return self.block(wait);
        }
        if let Some(events) = self.turn_wait_ready(wait)? { return Ok(events); }
        if wait.pumps && self.owner_turns.held_input.is_some() {
            let timeout = wait.left().map_or(crate::quit::QUIT_SLICE, |left| left.min(crate::quit::QUIT_SLICE));
            let bounded = WaitRecord { deadline: crate::quit::deadline_after(Some(timeout)), ..wait.clone() };
            return self.block(&bounded);
        }
        if wait.pumps && self.owner_turns.queued.is_empty() && !self.host_key_pending() {
            let timeout = wait.left().map_or(crate::quit::QUIT_SLICE, |left| left.min(crate::quit::QUIT_SLICE));
            let waited = self.with_host_input(|host| host.wait_turn_input(Some(timeout), &wait.fds)).unwrap_or(false);
            if !waited { return self.block(wait); }
            if !self.host_key_pending() {
                return Ok(self.turn_wait_ready(wait)?.unwrap_or_else(|| vec![0; wait.fds.len()]));
            }
        }
        // REENTRY(run_nested_input, clean): WAIT holds only host data, and the engine is already suspended
        self.run_nested_input(Some(wait)).map_err(std::io::Error::other)?;
        // The Lisp pump checks its target's byte count after the inner pump returns.
        if wait.pumps { return Ok(vec![0; wait.fds.len()]); }
        if let Some(events) = self.turn_wait_ready(wait)? { return Ok(events); }
        self.block(wait)
    }

    fn turn_wait_ready(&self, wait: &WaitRecord) -> std::io::Result<Option<Vec<i16>>> {
        if self.session_stopping_at_wait() { return Ok(Some(vec![0; wait.fds.len()])); }
        wait.ready(&self.mutator.quit, self.debug_event_mask())
    }

    fn command_reader_has_keys(&self) -> bool {
        ["romacs--minibuf-level", "romacs--command-loop-level"].into_iter().any(|name| {
            self.names.get(name).and_then(|&slot| self.var(slot).integer_value()).is_some_and(|level| level > 0)
        })
    }

    fn idle_wait_parent(&self) -> Option<&ParkedTurn> {
        self.owner_turns.parked.last().filter(|turn| {
            !turn.idle_done && turn.wait.as_ref().is_some_and(|wait| !wait.pumps) && self.reads.waiting_for_first_command_key()
        })
    }

    pub(super) fn idle_wait_record(&self) -> Option<&WaitRecord> {
        self.idle_wait_parent()?.wait.as_ref()
    }

    pub(crate) fn owner_idle_ready(&self) -> bool {
        if self.owner_reader_yielded() { return true; }
        let Some(turn) = self.idle_wait_parent() else { return false };
        turn.wait.as_ref().is_some_and(|wait| wait.ready(&turn.mutator.quit, turn.debug_events).is_ok_and(|ready| ready.is_some()))
    }

    pub(crate) fn owner_idle_read_finished(&mut self) {
        if let Some(turn) = self.owner_turns.parked.last_mut() { turn.idle_done = true; }
    }

    pub(crate) fn owner_reader_yielded(&self) -> bool {
        self.owner_turns.parked.last().is_some_and(|turn| turn.reader_yielded)
    }

    pub(crate) fn yield_owner_reader(&mut self) {
        if let Some(turn) = self.owner_turns.parked.last_mut() { turn.reader_yielded = true; }
    }

    /// Redisplay or an idle callback can select a parked buffer after the
    /// read began. Return to admission before taking the first event.
    pub(crate) fn yield_unadmitted_owner_read(&mut self) -> bool {
        if self.owner_turns.parked.last().is_none_or(|turn| turn.idle_done)
            || self.owner_key_admitted() || !self.reads.waiting_for_first_command_key()
        { return false; }
        let Some(buffer) = self.selected_window_buffer_peek() else { return false; };
        if self.parked_buffer(buffer).is_none() { return false; }
        self.yield_owner_reader();
        true
    }

    pub(crate) fn note_command_owner(&mut self, buffer: Value) {
        // A minibuffer command runs inside its caller's command extent.
        if self.owner_turns.owner.is_none() {
            self.owner_turns.owner = Some(buffer);
        }
    }

    fn publish_parked_owner(&mut self) {
        if !self.owner_turns.publish_busy || self.owner_turns.owner_published { return; }
        let Some(owner) = self.owner_turns.owner else { return; };
        if let Some(id) = self.assign_busy_buffer_id(owner) {
            self.turn_input_signal().set_busy_owner(self.owner_turns.parked.len(), id);
            self.owner_turns.owner_published = true;
        }
    }

    pub(super) fn clear_command_owner(&mut self) {
        self.owner_turns.owner = None;
        if self.owner_turns.held_input == Some(self.owner_turns.parked.len()) {
            self.owner_turns.held_input = None;
        }
        if self.owner_turns.owner_published {
            self.owner_turns.owner_published = false;
            self.turn_input_signal().set_busy_owner(self.owner_turns.parked.len(), 0);
        }
    }

    pub(crate) fn route_parked_quit(&self, buffer: Value, last: Value) -> bool {
        last.integer_value() == Some(i64::from(crate::QUIT_CHAR))
            && self.parked_buffer(buffer).is_some_and(|owner| self.owner_turns.parked[owner].mutator.quit.interrupt())
    }

    pub(crate) fn parked_buffer(&self, buffer: Value) -> Option<usize> {
        self.owner_turns.parked.iter().rposition(|turn| turn.buffer_owner() == buffer)
    }

    /// The command turn waiting at a park (`park.rs`) whose buffer BUFFER is.
    pub(crate) fn waiting_turn_of(&self, buffer: Value) -> Option<romacs_core::TurnId> {
        self.owner_turns.waiting.iter().find(|(_, turn)| turn.owner == Some(buffer)).map(|(&id, _)| id)
    }

    /// C-g in BUFFER, a waiting command turn's (LAST its key): the host
    /// resumes with `Woke::Quit` (`Vm::take_turn_quits`) the turn writing
    /// it, else the first waiting for it. The keys queued behind it run
    /// after, as GNU's `cmd_error' leaves type-ahead alone (keyboard.c).
    pub(crate) fn route_waiting_quit(&mut self, buffer: Value, last: Value) -> bool {
        if last.integer_value() != Some(crate::QUIT_CHAR) { return false; }
        let holder = buffer.index(0).ok().and_then(|index| index.checked_sub(1))
            .and_then(|index| self.claim_holder(index))
            .filter(|holder| self.owner_turns.waiting.contains_key(holder));
        let Some(id) = holder.or_else(|| self.waiting_turn_of(buffer)) else { return false };
        if !self.owner_turns.quits.contains(&id) { self.owner_turns.quits.push(id); }
        true
    }

    fn hold_owner_input(&mut self, owner: usize) {
        self.owner_turns.held_input = Some(owner);
    }

    fn busy_input_admission(&mut self, transport: bool) -> Admission {
        if transport {
            let slot = self.slot("unread-command-events");
            let list = self.variable_value(slot).unwrap_or(Value::NIL);
            let Ok(keys) = self.list_values(list) else { return Admission::Hold; };
            let decoded = keys.into_iter().map(|key| match self.cons_pair(key) {
                Ok((Value::TRUE, event)) => event,
                _ => Value::NIL,
            }).collect::<Vec<_>>();
            return self.admit_owner_keys(&decoded, false, false);
        }
        let Some(peek) = self.with_host_input(|host| host.peek_input()) else { return Admission::Undecided; };
        if peek.closed { self.note_owner_terminal_closed(); return Admission::Undecided; }
        if self.unread_before_owner_input() { return Admission::Hold; }
        let keys = peek.keys.iter().map(|key| key.key_value(self).and_then(|value| value.ok()).unwrap_or(Value::NIL)).collect::<Vec<_>>();
        self.admit_owner_keys(&keys, true, peek.barrier)
    }

    fn admit_owner_keys(&mut self, keys: &[Value], physical: bool, barrier: bool) -> Admission {
        if keys.first().is_some_and(|&key| key.integer_value() == Some(i64::from(crate::QUIT_CHAR))
            || physical && crate::command_loop::special_host_key(self, key))
        { return Admission::Admit(1); }
        match self.preview_owner_keys(keys, physical) {
            Admission::Undecided if barrier => Admission::Hold,
            verdict => verdict,
        }
    }

    pub(crate) fn busy_owner_command_allowed(&mut self, command: Value) -> bool {
        let slot = self.slot("romacs-busy-buffer-commands");
        self.variable_value(slot).ok().and_then(|list| self.list_values(list).ok()).is_some_and(|commands| commands.contains(&command))
    }

    pub(crate) fn selected_owner_accepts_command(&mut self, command: Value) -> bool {
        // A waiting turn's buffer takes commands, which wait on its claim.
        if self.owner_turns.parked.is_empty() { return true; }
        let busy = self.selected_window_buffer_peek().is_some_and(|buffer| self.parked_buffer(buffer).is_some());
        !busy || self.busy_owner_command_allowed(command)
    }

    /// Blocking pumping waits begun with another pumping wait parked.
    pub fn owner_turn_pumping_overlaps(&self) -> u64 { self.owner_turns.pumping_overlaps }

    pub(crate) fn note_owner_callback_no_catch(&mut self) {
        if !self.owner_turns.parked.is_empty() {
            self.owner_turns.callback_no_catch += 1;
        }
    }

    /// Callback errors reported as `no-catch` with an outer turn parked.
    pub fn owner_turn_callback_no_catch(&self) -> u64 { self.owner_turns.callback_no_catch }

    pub(crate) fn observe_parked_output(&mut self, fd: std::os::fd::RawFd) {
        for turn in &mut self.owner_turns.parked {
            if turn.wait_observed.is_none() && turn.wait.as_ref().is_some_and(|wait| {
                wait.fds.iter().any(|&(watched, events)| fd == watched && events & libc::POLLIN != 0)
            }) {
                turn.wait_observed = Some(crate::host::monotonic());
            }
        }
    }

    fn record_buried_wait(&mut self, turn: &ParkedTurn) {
        let Some(wait) = &turn.wait else { return };
        let now = crate::host::monotonic();
        let deadline = wait.deadline.filter(|&end| end <= now);
        let fired = deadline.into_iter().chain(turn.wait_observed).min().or_else(|| {
            wait.ready(&turn.mutator.quit, turn.debug_events).ok().flatten().map(|_| now)
        });
        if let Some(fired) = fired {
            let buried = now.saturating_duration_since(fired);
            self.owner_turns.ready_while_buried += 1;
            self.owner_turns.buried_total += buried;
            self.owner_turns.buried_max = self.owner_turns.buried_max.max(buried);
        }
    }

    /// Count, total and longest time of waits observed ready before restore.
    /// A descriptor's delay starts when its output is observed, a lower bound.
    pub fn owner_turn_ready_while_buried(&self) -> (u64, std::time::Duration, std::time::Duration) {
        (self.owner_turns.ready_while_buried, self.owner_turns.buried_total, self.owner_turns.buried_max)
    }

    fn nested_input_pending(&mut self, transport: bool) -> bool {
        if self.owner_turns.held_input.is_some() { return false; }
        if transport {
            let slot = self.slot("unread-command-events");
            self.variable_value(slot).is_ok_and(|value| !matches!(value, Value::NIL | Value::UNBOUND))
        } else {
            self.host_key_pending()
        }
    }

    fn run_owner_command(&mut self, transport: bool) -> Result<()> {
        let entry = if transport { "romacs--run-transport-command" } else { "romacs--run-host-command" };
        // REENTRY(run_command_step, clean): input is queued and the result is owned text
        self.run_command_step(entry)?;
        if self.owner_turns.stop.is_none() {
            // REENTRY(redisplay_nested_input, clean): the step's result is owned text and has already been consumed
            self.redisplay_nested_input()?;
        }
        Ok(())
    }

    pub(crate) fn session_stopping_at_wait(&self) -> bool {
        (self.owner_turns.stop.is_some() || self.terminal_stopping())
            && !self.mutator.quit_unwinding && !self.aftermath_held()
    }

    pub(crate) fn terminal_stopping(&self) -> bool { self.turn_input_signal().terminal_closed() }

    fn record_session_stop(&mut self, stop: SessionStop) -> bool {
        if self.owner_turns.parked.is_empty() { return false; }
        self.owner_turns.stop.get_or_insert(stop);
        self.turn_input_signal().note_turn_exit();
        true
    }

    pub(crate) fn note_owner_terminal_closed(&mut self) {
        self.owner_turns.stop.get_or_insert(SessionStop::Closed);
        self.turn_input_signal().note_turn_exit();
    }

    /// The GUI has reached the last window's ordinary close handler.
    pub fn acknowledge_terminal_close(&self) { self.turn_input_signal().clear_turn_exit(); }

    pub(crate) fn defer_turn_exit(&mut self, code: i32) -> bool {
        if !self.record_session_stop(SessionStop::Exit(code)) { return false; }
        let quit = self.intern("quit");
        self.mutator.propagated_escape = Some(crate::threaded::Escape::Signal(quit, Value::NIL));
        true
    }

    pub(super) fn finish_turn_exit(&mut self) {
        if !self.owner_turns.parked.is_empty() { return; }
        let Some(stop) = self.owner_turns.stop.take() else { return };
        self.turn_input_signal().clear_turn_exit();
        if let SessionStop::Exit(code) = stop { let _ = self.end_session(code); }
    }

    /// Selection can change inside a running turn, including one that
    /// cannot lend to a reader. Publish that choice with the active turn.
    pub(crate) fn sync_owner_quit_target(&self) {
        let Some(signal) = &self.owner_turns.input_signal else { return; };
        let selected = self.selected_window_buffer_peek().and_then(|buffer| {
            self.owner_turns.parked.iter().rev().find(|turn| turn.owner == Some(buffer))
        });
        signal.route_turn_quit(Some(&self.mutator.quit), selected.map(|turn| &turn.mutator.quit));
    }

}

impl ParkedTurn {
    /// The buffer its command runs for, if a command's.
    pub(super) fn owner(&self) -> Option<Value> {
        self.owner
    }

    /// The buffer whose claim it waits for, if it parked on one.
    pub(super) fn wait_buffer(&self) -> Option<romacs_core::BufferId> {
        self.wait.as_ref().and_then(|wait| wait.buffer)
    }

    fn buffer_owner(&self) -> Value {
        self.owner.unwrap_or(if self.command_point.1 != Value::NIL { self.command_point.1 } else { self.current })
    }

    fn visit_roots(&mut self, visit: &mut impl FnMut(&mut Value)) {
        self.input.visit_values(visit);
        visit(&mut self.command_point.1);
        self.command_variables.iter_mut().for_each(&mut *visit);
        visit(&mut self.current);
        visit(&mut self.quit_flag);
        if let Some(owner) = &mut self.owner { visit(owner); }
        let mutator = &mut self.mutator;
        mutator.external_roots.iter_mut().for_each(&mut *visit);
        mutator.parked_bases.iter_mut().flatten().for_each(&mut *visit);
        // HOST(dynamic:saved): parked bindings are traced as the active ones are
        for (slot, value, owner, _) in &mut mutator.dynamic {
            visit(value);
            visit(owner);
            visit(&mut Value::reference(*slot + 1, 7));
        }
        if let Some(escape) = &mut mutator.propagated_escape { escape.visit_values(visit); }
        for handler in &mut mutator.signal_handlers { handler.visit_values(visit); }
        mutator.backtrace.visit_values(visit);
    }
}

#[cfg(test)]
#[path = "owner_turn_cost_tests.rs"]
mod cost;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn peek_resolves_plain_translations_but_does_not_run_lisp() {
        let mut vm = Vm::new();
        vm.install_lisp_prelude().unwrap();
        vm.eval_source_raw(r#"
          (setq romacs-busy-buffer-commands '(other-window)
                keyboard-translate-table (make-char-table nil)
                key-translation-map (make-sparse-keymap))
          (aset keyboard-translate-table 25 24)
          (global-set-key [24 ?o] 'other-window)
          (define-key key-translation-map [f5] [24 ?o])
          (define-key key-translation-map [f6] (lambda (_) (setq peek-ran t) [24 ?o]))
          (global-set-key [f7] '(menu-item "next" other-window :filter
                                  (lambda (binding) (setq peek-ran t) binding)))
        "#).unwrap();
        let f5 = vm.intern("f5");
        let f6 = vm.intern("f6");
        let f7 = vm.intern("f7");
        let prefix = Value::integer(25).unwrap();
        let second = Value::integer(i64::from(b'o')).unwrap();
        assert_eq!(vm.preview_owner_keys(&[prefix], true), Admission::Undecided);
        assert_eq!(vm.preview_owner_keys(&[prefix, second], true), Admission::Admit(2));
        assert_eq!(vm.preview_owner_keys(&[f5], true), Admission::Admit(1));
        assert_eq!(vm.preview_owner_keys(&[f6], true), Admission::Hold);
        assert_eq!(vm.preview_owner_keys(&[f7], true), Admission::Hold);
        let ran = vm.eval_source_raw("(boundp 'peek-ran)").unwrap();
        assert_eq!(ran, Value::NIL);
    }

    #[test]
    fn idle_forward_char_does_not_publish_an_owner() {
        let mut vm = Vm::new();
        vm.install_lisp_prelude().unwrap();
        vm.set_frame_geometry(1000, 700, 20, 10).unwrap();
        vm.eval_source_raw("(insert \"abc\") (goto-char 1) (global-set-key (kbd \"C-f\") 'forward-char)").unwrap();
        vm.share_quit_signal(vm.quit_signal());
        vm.enter_busy();
        let stores = crate::quit::busy_owner_stores();
        let outcome = vm.command_event(crate::CommandEvent::Character(6)).unwrap();
        assert_eq!(outcome.command.as_deref(), Some("forward-char"));
        assert!(outcome.signal.is_none(), "{outcome:?}");
        assert_eq!(crate::quit::busy_owner_stores(), stores);
    }

    #[test]
    fn an_assigned_owner_id_leaves_the_buffer_clean() {
        let mut vm = Vm::new();
        let buffer = vm.create_named_buffer("owner-read", false).unwrap();
        let id = vm.assign_busy_buffer_id(buffer).unwrap();
        let index = buffer.index(0).unwrap() - 1;
        vm.objects.forget_store(index);
        assert!(!vm.objects.stored_into(index));
        assert_eq!(vm.busy_buffer_id(buffer), Some(id));
        assert!(!vm.objects.stored_into(index));
    }

    #[test]
    fn a_lend_before_command_dispatch_does_not_claim_its_buffer() {
        let mut vm = Vm::new();
        let temporary = vm.create_named_buffer("owner-temporary", false).unwrap();
        let command = vm.create_named_buffer("owner-command", false).unwrap();
        let feed = vm.quit_signal();
        vm.share_quit_signal(feed.clone());
        vm.enter_busy();
        vm.set_buffer_cell(temporary);

        vm.with_nested_turn(command, None, |_| {}).unwrap();
        assert!(feed.busy_owners().is_empty());
        assert_eq!(vm.busy_buffer_id(temporary), None);

        vm.note_command_owner(command);
        vm.with_nested_turn(temporary, None, |_| {}).unwrap();
        assert_eq!(feed.busy_owners(), [vm.busy_buffer_id(command).unwrap()]);
    }

    #[test]
    fn busy_owners_stay_visible_while_parked_and_use_stable_buffer_ids() {
        let mut vm = Vm::new();
        vm.eval_source(r#"(get-buffer-create "owner-a") (get-buffer-create "owner-b")"#).unwrap();
        let a = vm.named_buffer("owner-a").unwrap();
        let b = vm.named_buffer("owner-b").unwrap();
        let feed = vm.quit_signal();
        vm.share_quit_signal(feed.clone());
        vm.enter_busy();
        vm.note_command_owner(a);
        assert!(feed.busy_owners().is_empty());
        vm.with_nested_turn(b, None, |vm| {
            let a_id = vm.busy_buffer_id(a).unwrap();
            assert_eq!(feed.busy_owners(), [a_id]);
            vm.note_command_owner(b);
            vm.with_nested_turn(a, None, |vm| {
                let b_id = vm.busy_buffer_id(b).unwrap();
                assert_ne!(a_id, b_id);
                assert_eq!(feed.busy_owners(), [a_id, b_id]);
                vm.collect_compacting();
                let a = vm.named_buffer("owner-a").unwrap();
                let b = vm.named_buffer("owner-b").unwrap();
                assert_eq!(vm.busy_buffer_id(a), Some(a_id));
                assert_eq!(vm.busy_buffer_id(b), Some(b_id));
            }).unwrap();
        }).unwrap();
        assert_eq!(feed.busy_owners().len(), 1);
        vm.clear_command_owner();
        assert!(feed.busy_owners().is_empty());
    }
}
