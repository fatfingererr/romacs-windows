//! A nested command uses its caller's native lend and a fresh execution pair.
use crate::{Result, Value, Vm, binding_exchange::ParkedBindings, command_loop::{Store, stream::InputStream}, loader::LoadActive,
    macro_record::MacroActive, mutator::{Mutator, MutatorRest}};

#[derive(Default)]
pub(super) struct Turns {
    pub(super) parked: Vec<ParkedTurn>,
    pub(super) spare: Vec<MutatorRest>,
    owner: Option<Value>,
    since: Option<(u64, u64)>,
    queued: Vec<crate::CommandEvent>,
    unswitchable: std::collections::BTreeMap<&'static str, usize>,
    switches: usize,
    exit: Option<i32>,
    input_signal: Option<std::sync::Arc<crate::QuitSignal>>,
    last_binding_depth: usize,
}

pub(super) struct ParkedTurn {
    pub(super) mutator: Mutator,
    pub(super) rest: MutatorRest,
    bindings: ParkedBindings,
    loader: LoadActive,
    macros: MacroActive,
    input: InputStream,
    typing: Vec<crate::typing::Active>,
    command_point: (i64, Value),
    command_variables: [Value; 2],
    owner: Option<Value>,
    current: Value,
    quit_flag: Value,
    force_quit_count: u8,
    #[cfg(debug_assertions)]
    child_id: usize,
}

impl Vm {
    /// Run BODY on the lend of the current turn. Every live engine must
    /// have suspended before this call, so its roots are in the pair.
    pub(super) fn with_nested_turn<T>(&mut self, owner: Value, body: impl FnOnce(&mut Vm) -> T) -> Result<T> {
        let current = self.buffer_cell();
        let variables = self.turn_command_variables();
        let bindings = self.park_bindings(0)?;
        self.park_turn(bindings, owner, current, variables);
        // REENTRY(catching, clean): the caller's pair and the command context are parked and traced
        let result = self.catching(body);
        self.restore_turn();
        match result {
            Ok(value) => Ok(value),
            Err(panic) => std::panic::resume_unwind(panic),
        }
    }

    fn park_turn(&mut self, bindings: ParkedBindings, owner: Value, current: Value, command_variables: [Value; 2]) {
        let mut next = Mutator::new();
        next.process_signals = false;
        next.current_stream = self.mutator.current_stream;
        if self.owner_turns.input_signal.is_none() {
            self.owner_turns.input_signal = Some(self.mutator.quit.clone());
        }
        self.mutator.backtrace.hand_off_tokens(&mut next.backtrace);
        let nested = self.owner_turns.spare.pop().unwrap_or_default();
        let mut input = InputStream::default();
        self.store_stream(Store::Exchange(&mut input));
        let parked = ParkedTurn {
            mutator: std::mem::replace(&mut self.mutator, next),
            rest: std::mem::replace(&mut self.mutator_rest, nested),
            bindings, input,
            loader: self.loader.take_active(),
            macros: self.macro_record.take_active(),
            typing: self.typing.park_active(),
            command_point: std::mem::replace(&mut self.command_point, (0, Value::NIL)),
            command_variables,
            owner: self.owner_turns.owner.replace(owner),
            current,
            quit_flag: self.var(self.quit_slots[0]),
            force_quit_count: std::mem::take(&mut self.force_quit_count),
            #[cfg(debug_assertions)]
            child_id: self.owner_turns.switches + 1,
        };
        self.owner_turns.parked.push(parked);
        self.owner_turns.switches += 1;
        self.set_var(self.buffer_slot, owner);
        self.set_var(self.quit_slots[0], Value::NIL);
        let slot = self.slot("#:vm2-match-buffer");
        self.set_var(slot, Value::NIL);
    }

    fn restore_turn(&mut self) {
        let Some(mut parked) = self.owner_turns.parked.pop() else {
            unreachable!("a nested turn has a caller");
        };
        self.mutator.backtrace.hand_off_tokens(&mut parked.mutator.backtrace);
        self.mutator = parked.mutator;
        let rest = std::mem::replace(&mut self.mutator_rest, parked.rest);
        self.owner_turns.spare.push(rest);
        self.loader.restore_active(parked.loader);
        self.macro_record.restore_active(parked.macros);
        self.store_stream(Store::Exchange(&mut parked.input));
        self.typing.restore_active(parked.typing);
        self.command_point = parked.command_point;
        self.owner_turns.owner = parked.owner;
        self.set_var(self.quit_slots[0], parked.quit_flag);
        self.force_quit_count = parked.force_quit_count;
        assert!(self.restore_bindings(parked.bindings).is_ok(), "parked pair and bindings belong together");
        let restored = self.restore_turn_command_variables(parked.command_variables);
        debug_assert!(restored.is_ok(), "unwatched command cells accept the saved values");
        if self.owner_turns.parked.is_empty() { self.owner_turns.input_signal = None; }
    }

    pub(super) fn visit_turn_roots(&mut self, visit: &mut impl FnMut(&mut Value)) {
        if let Some(owner) = &mut self.owner_turns.owner { visit(owner); }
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
        self.owner_turns.owner = None;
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

    pub(super) fn run_nested_input(&mut self) -> Result<()> {
        if let Err(reason) = self.may_switch() {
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
        while self.nested_input_pending(transport) {
            self.owner_turns.last_binding_depth = self.mutator.dynamic.len();
            let window = self.selected_window_value()?;
            let owner = self.window(window)?.buffer;
            // REENTRY(with_nested_turn, clean): the new owner becomes a traced turn root before Lisp runs
            let outcome = self.with_nested_turn(owner, |vm| vm.run_owner_command(transport))?;
            if let Err(error) = outcome {
                self.set_echo_area_message(Some(&error));
                break;
            }
            if self.owner_turns.exit.is_some() { break; }
        }
        self.turn_input_signal().clear_input();
        self.owner_turns.since = None;
        if self.owner_turns.exit.is_none() && self.nested_input_pending(transport) {
            self.turn_input_signal().note_input();
        }
        Ok(())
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
        if self.owner_turns.exit.is_none() {
            // REENTRY(redisplay_nested_input, clean): the step's result is owned text and has already been consumed
            self.redisplay_nested_input()?;
        }
        Ok(())
    }

    pub(crate) fn defer_turn_exit(&mut self, code: i32) -> bool {
        if self.owner_turns.parked.is_empty() { return false; }
        self.owner_turns.exit = Some(code);
        self.turn_input_signal().note_turn_exit();
        let quit = self.intern("quit");
        self.mutator.propagated_escape = Some(crate::threaded::Escape::Signal(quit, Value::NIL));
        true
    }

    pub(super) fn finish_turn_exit(&mut self) {
        if self.owner_turns.parked.is_empty() && let Some(code) = self.owner_turns.exit.take() {
            let _ = self.end_session(code);
        }
    }
}

impl ParkedTurn {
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
