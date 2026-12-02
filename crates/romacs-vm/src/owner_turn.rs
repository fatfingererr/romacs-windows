//! A nested command uses its caller's native lend and a fresh execution pair.
use crate::{Result, Value, Vm, binding_exchange::ParkedBindings, command_loop::{Store, stream::CommandKeys}, known::Known, loader::LoadActive,
    macro_record::MacroActive, mutator::{Mutator, MutatorRest}, quit::WaitRecord};

#[derive(Default)]
pub(super) struct Turns {
    pub(super) parked: Vec<ParkedTurn>,
    pub(super) spare: Vec<MutatorRest>,
    pub(super) owner: Option<Value>,
    pub(super) publish_busy: bool,
    owner_published: bool,
    since: Option<(u64, u64)>,
    queued: Vec<crate::CommandEvent>,
    unswitchable: std::collections::BTreeMap<&'static str, usize>,
    switches: usize,
    stop: Option<SessionStop>,
    input_signal: Option<std::sync::Arc<crate::QuitSignal>>,
    last_binding_depth: usize,
    pumping_overlaps: u64,
    callback_no_catch: u64,
    deferred_keys: Vec<DeferredKeys>,
    ready_while_buried: u64,
    buried_total: std::time::Duration,
    buried_max: std::time::Duration,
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
    command_variables: [Value; 8],
    owner: Option<Value>,
    owner_published: bool,
    current: Value,
    quit_flag: Value,
    force_quit_count: u8,
    wait: Option<WaitRecord>,
    idle_done: bool,
    debug_events: u8,
    deferred_keys: Vec<DeferredKeys>,
    wait_observed: Option<std::time::Instant>,
    #[cfg(debug_assertions)]
    child_id: usize,
}

struct DeferredKeys {
    events: Vec<Value>,
    prefix: Value,
}

impl DeferredKeys {
    fn visit(&mut self, visit: &mut impl FnMut(&mut Value)) {
        visit(&mut self.prefix);
        self.events.iter_mut().for_each(visit);
    }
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

    fn park_turn(&mut self, bindings: ParkedBindings, owner: Value, current: Value, command_variables: [Value; 8], wait: Option<&WaitRecord>) {
        let mut next = Mutator::new();
        let debug_events = self.debug_event_mask();
        next.process_signals = false;
        next.current_stream = self.mutator.current_stream;
        if self.owner_turns.input_signal.is_none() {
            self.mutator.quit.set_turn_parked(true);
            self.owner_turns.input_signal = Some(self.mutator.quit.clone());
        }
        self.publish_parked_owner(current);
        self.mutator.backtrace.hand_off_tokens(&mut next.backtrace);
        let nested = self.owner_turns.spare.pop().unwrap_or_default();
        let mut input = CommandKeys::default();
        self.store_stream(Store::ExchangeKeys(&mut input));
        let parked = ParkedTurn {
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
            deferred_keys: std::mem::take(&mut self.owner_turns.deferred_keys),
            debug_events,
            wait_observed: None,
            #[cfg(debug_assertions)]
            child_id: self.owner_turns.switches + 1,
        };
        self.owner_turns.parked.push(parked);
        self.owner_turns.switches += 1;
        self.set_var(self.buffer_slot, owner);
        self.set_var(self.known_captured(Known::QuitFlag), Value::NIL);
        let zero = Value::integer(0).unwrap_or(Value::NIL);
        let reset = self.restore_turn_command_variables([Value::NIL, Value::NIL, zero, zero, Value::NIL, Value::NIL, Value::NIL, Value::NIL]);
        debug_assert!(reset.is_ok(), "a fresh turn's command context accepts its defaults");
        let slot = self.slot("#:vm2-match-buffer");
        self.set_var(slot, Value::NIL);
    }

    fn restore_turn(&mut self) {
        let Some(mut parked) = self.owner_turns.parked.pop() else {
            unreachable!("a nested turn has a caller");
        };
        self.record_buried_wait(&parked);
        self.mutator.backtrace.hand_off_tokens(&mut parked.mutator.backtrace);
        self.clear_native_quit_route();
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
        self.owner_turns.deferred_keys = parked.deferred_keys;
        assert!(self.restore_bindings(parked.bindings).is_ok(), "parked pair and bindings belong together");
        let restored = self.restore_turn_command_variables(parked.command_variables);
        debug_assert!(restored.is_ok(), "unwatched command cells accept the saved values");
        if self.owner_turns.parked.is_empty() {
            self.mutator.quit.set_turn_parked(false);
            self.owner_turns.input_signal = None;
        }
    }

    pub(super) fn visit_turn_roots(&mut self, visit: &mut impl FnMut(&mut Value)) {
        if let Some(owner) = &mut self.owner_turns.owner { visit(owner); }
        for keys in &mut self.owner_turns.deferred_keys { keys.visit(visit); }
        for turn in &mut self.owner_turns.parked { turn.visit_roots(visit); }
    }

    #[cfg(debug_assertions)]
    pub(super) fn active_turn_id(&self) -> usize {
        self.owner_turns.parked.last().map_or(0, |turn| turn.child_id)
    }

    pub(crate) fn buffer_current_in_parked_turn(&self, buffer: Value) -> bool {
        self.owner_turns.parked.iter().any(|turn| turn.current == buffer)
    }

    /// Run a Lisp form as a turn for OWNER in an embedding without a command step.
    pub fn run_owner_form(&mut self, owner: &str, form: &str) -> Result<String> {
        let owner = self.named_buffer(owner).ok_or("no live buffer with that name")?;
        self.owner_turns.owner = Some(owner);
        self.set_var(self.buffer_slot, owner);
        // REENTRY(eval_source_raw, clean): OWNER is in the turn state, and the result is consumed as text
        let result = self.eval_source_raw(form).and_then(|value| self.display(value));
        // REENTRY(finish_owner_input, clean): the form's outcome is owned text
        let replayed = self.finish_owner_input();
        self.clear_command_owner();
        self.finish_turn_exit();
        result.and_then(|outcome| replayed.map(|()| outcome))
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

    fn turn_input_signal(&self) -> &crate::QuitSignal {
        self.owner_turns.input_signal.as_deref().unwrap_or(&self.mutator.quit)
    }

    #[inline(always)]
    pub(super) fn turn_poll_word(&self) -> u32 {
        let word = self.mutator.quit.poll_word();
        if let Some(bus) = &self.owner_turns.input_signal {
            (word & !crate::quit::TURN_ATTENTION) | (bus.poll_word() & crate::quit::TURN_ATTENTION)
        } else {
            word
        }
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
            return Ok(());
        }
        self.owner_turns.since = None;
        let transport = if !self.owner_turns.queued.is_empty() {
            let keys = std::mem::take(&mut self.owner_turns.queued);
            self.queue_command_keys(&keys)?;
            true
        } else {
            let slot = self.slot("romacs--queue-transport");
            self.variable_value(slot).is_ok_and(|value| !matches!(value, Value::NIL | Value::UNBOUND))
        };
        let idle = wait.is_some_and(|wait| !wait.pumps) && !transport && self.has_host_input();
        while idle || self.nested_input_pending(transport) {
            if wait.is_some_and(|wait| self.turn_wait_ready(wait).is_ok_and(|ready| ready.is_some())) { break; }
            self.owner_turns.last_binding_depth = self.mutator.dynamic.len();
            let window = self.selected_window_value()?;
            let owner = self.window(window)?.buffer;
            // REENTRY(with_nested_turn, clean): the new owner becomes a traced turn root before Lisp runs
            let outcome = self.with_nested_turn(owner, wait, |vm| vm.run_owner_command(transport))?;
            if let Err(error) = outcome {
                self.set_echo_area_message(Some(&error));
                break;
            }
            if self.owner_turns.stop.is_some() { break; }
        }
        self.turn_input_signal().clear_input();
        self.owner_turns.since = None;
        if self.owner_turns.stop.is_none() && self.nested_input_pending(transport) {
            self.turn_input_signal().note_input();
        }
        Ok(())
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
            let routed = self.begin_native_quit_route();
            let ready = self.block(wait);
            self.end_native_quit_route(routed);
            return ready;
        }
        if let Some(events) = self.turn_wait_ready(wait)? { return Ok(events); }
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
        let Some(turn) = self.idle_wait_parent() else { return false };
        turn.wait.as_ref().is_some_and(|wait| wait.ready(&turn.mutator.quit, turn.debug_events).is_ok_and(|ready| ready.is_some()))
    }

    pub(crate) fn owner_idle_read_finished(&mut self) {
        if let Some(turn) = self.owner_turns.parked.last_mut() { turn.idle_done = true; }
    }

    pub(crate) fn note_command_owner(&mut self, buffer: Value) {
        // A minibuffer command runs inside its caller's command extent.
        if self.owner_turns.owner.is_none() {
            self.owner_turns.owner = Some(buffer);
        }
    }

    fn publish_parked_owner(&mut self, current: Value) {
        if !self.owner_turns.publish_busy || self.owner_turns.owner_published { return; }
        let owner = self.owner_turns.owner.unwrap_or(current);
        if let Some(id) = self.assign_busy_buffer_id(owner) {
            self.turn_input_signal().set_busy_owner(self.owner_turns.parked.len(), id);
            self.owner_turns.owner_published = true;
        }
    }

    pub(super) fn clear_command_owner(&mut self) {
        self.owner_turns.owner = None;
        if self.owner_turns.owner_published {
            self.owner_turns.owner_published = false;
            self.turn_input_signal().set_busy_owner(self.owner_turns.parked.len(), 0);
        }
    }

    pub(crate) fn defer_busy_owner_keys(&mut self, buffer: Value, command: Value, last: Value) -> bool {
        let Some(parked) = self.owner_turns.parked.iter().rposition(|turn| turn.buffer_owner() == buffer) else { return false };
        if last.integer_value() == Some(i64::from(crate::QUIT_CHAR)) {
            self.owner_turns.parked[parked].mutator.quit.interrupt();
            return true;
        }
        if self.busy_owner_command_allowed(command) { return false; }
        let keys = self.streams().raw_keys(self.stream()).to_vec();
        self.owner_turns.parked[parked].deferred_keys.push(DeferredKeys { events: keys, prefix: Value::UNBOUND });
        true
    }

    pub(crate) fn defer_extended_owner_command(&mut self, command: Value, prefix: Value) -> bool {
        if self.owner_turns.parked.is_empty() { return false; }
        let buffer = self.buffer_cell();
        let Some(parked) = self.owner_turns.parked.iter().rposition(|turn| turn.buffer_owner() == buffer) else { return false };
        if self.busy_owner_command_allowed(command) { return false; }
        let events = self.streams().keys(self.stream()).to_vec();
        self.owner_turns.parked[parked].deferred_keys.push(DeferredKeys { events, prefix });
        true
    }

    fn busy_owner_command_allowed(&mut self, command: Value) -> bool {
        let slot = self.slot("romacs-busy-buffer-commands");
        self.variable_value(slot).ok().and_then(|list| self.list_values(list).ok()).is_some_and(|commands| commands.contains(&command))
    }

    /// Replay complete sequences at the command boundary, in their owner's buffer.
    pub(super) fn finish_owner_input(&mut self) -> Result<()> {
        if self.owner_turns.deferred_keys.is_empty() || self.owner_turns.stop.is_some() { return Ok(()); }
        let keys = std::mem::take(&mut self.owner_turns.deferred_keys);
        let owner = self.owner_turns.owner.unwrap_or(self.command_point.1);
        if !self.live_buffer_value(owner) { return Ok(()); }
        let selected = self.selected_window_value()?;
        let buffer = self.window(selected)?.buffer;
        let window = self.leaf_windows()?.into_iter().find(|&window| self.window(window).is_ok_and(|w| w.buffer == owner));
        let target = window.unwrap_or(selected);
        let sequences: Vec<_> = keys.iter().map(|sequence| {
            let events = self.list_value(&sequence.events);
            self.alloc_cons(sequence.prefix, events)
        }).collect();
        let sequences = self.list_value(&sequences);
        let frame = self.root_frame(&[owner, selected, buffer, target, sequences]);
        let replayed = (|| {
            if window.is_none() { self.set_window_buffer_value(target, owner, false)?; }
            self.select_window_value(target, false)?;
            // REENTRY(replay_owner_input, rooted): the remaining events and windows are in the frame
            self.replay_owner_input(&frame)
        })();
        let [owner, selected, buffer, target, _] = self.release_frame(frame);
        let restored = self.restore_replay_window(owner, selected, buffer, target);
        replayed.and(restored)
    }

    fn replay_owner_input(&mut self, frame: &crate::gc::RootFrame) -> Result<()> {
        while let Ok((sequence, rest)) = self.cons_pair(self.rooted(frame, 4)) {
            self.set_rooted(frame, 4, rest);
            let (prefix, events) = self.cons_pair(sequence)?;
            if prefix != Value::UNBOUND {
                let slot = self.slot("prefix-arg");
                self.assign_variable(slot, prefix)?;
            }
            let slot = self.slot("unread-post-input-method-events");
            let mut queue = self.variable_value(slot)?;
            if queue == Value::UNBOUND { queue = Value::NIL; }
            for event in self.list_values(events)?.into_iter().rev() { queue = self.alloc_cons(event, queue); }
            self.assign_variable(slot, queue)?;
            // REENTRY(run_command_step, rooted): the events are in the input queue and the frame keeps the other sequences
            self.run_command_step("romacs--run-transport-command")?;
        }
        Ok(())
    }

    fn restore_replay_window(&mut self, owner: Value, selected: Value, buffer: Value, target: Value) -> Result<()> {
        if self.selected_window_value()? != target { return Ok(()); }
        if target == selected && owner != buffer && self.live_buffer_value(buffer) && self.window(target)?.buffer == owner {
            self.set_window_buffer_value(target, buffer, false)?;
        }
        if self.window(selected).is_ok_and(|window| window.live()) { self.select_window_value(selected, false)?; }
        Ok(())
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
        self.owner_turns.stop.is_some() && !self.mutator.quit_unwinding && !self.aftermath_held()
    }

    fn record_session_stop(&mut self, stop: SessionStop) -> bool {
        if self.owner_turns.parked.is_empty() { return false; }
        self.owner_turns.stop.get_or_insert(stop);
        self.turn_input_signal().note_turn_exit();
        true
    }

    pub(crate) fn note_owner_terminal_closed(&mut self) {
        self.record_session_stop(SessionStop::Closed);
    }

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

    pub(crate) fn begin_native_quit_route(&mut self) -> bool {
        if self.owner_turns.parked.is_empty() { return false; }
        let owner = self.owner_turns.owner.unwrap_or(self.command_point.1);
        let selected = self.selected_window_value().and_then(|window| self.window(window));
        if !selected.is_ok_and(|window| window.buffer == owner) { return false; }
        self.turn_input_signal().route_native_quit(&self.mutator.quit)
    }

    pub(crate) fn end_native_quit_route(&self, routed: bool) {
        if routed { self.clear_native_quit_route(); }
    }

    fn clear_native_quit_route(&self) { self.turn_input_signal().clear_native_quit(); }

}

impl ParkedTurn {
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
        for keys in &mut self.deferred_keys { keys.visit(visit); }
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
