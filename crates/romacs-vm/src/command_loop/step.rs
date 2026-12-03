//! One pass of keyboard.c `command_loop_1` (command-loop DESIGN §2.3): the
//! step's typing begins, the loop's top resets the running command, a key
//! sequence is read, and its command runs as a turn (`turn.rs`) between
//! `pre-command-hook` and `post-command-hook`, the last command rotating
//! after it. The step's own writes tell no watcher, as GNU's C assigns
//! them. Every exit, normal or not, ends the step's typing once: in the
//! command's turn when one ran, else here.
use super::{Args, Done, M, Known, Store, call_named, escape, fboundp_at, get, landed, put};
use crate::brand::Gc;
use crate::gc::RootFrame;
use crate::prim::{Leaf, ReadCall};
use crate::typing::StepId;
use crate::{Value, Vm};

/// The step's frame across its command: the command read, and the buffer
/// current when it began.
const COMMAND: usize = 0;
const BUFFER: usize = 1;

/// `romacs--command-loop-step`: one pass of the command loop. Value: the
/// keys read, or nil at the end of an executing keyboard macro.
pub(crate) fn command_loop_step(call: ReadCall<'_, '_, '_, '_>) -> bool {
    let ReadCall { m, gc, out, .. } = call;
    let outcome = step(m, gc, out);
    m.leaf((out, outcome), |vm, (out, outcome)| {
        let keys = vm.rooted(out, 0);
        landed(vm, out, outcome.map(|()| keys))
    })
}


/// The step, its keys in OUT's first slot: typing begun before anything,
/// ended on every exit unless the command's turn ended it.
fn step<'b>(m: &mut M<'_, 'b>, mut gc: Gc<'_, 'b>, out: &RootFrame) -> Done<()> {
    let mut typing = Some(m.leaf((), |vm, ()| vm.typing_begin()));
    let outcome = pass(m, gc.by_ref(), out, &mut typing);
    if let Some(id) = typing { m.leaf((id, outcome.is_ok()), |vm, (id, local)| vm.typing_end(id, local)); }
    outcome
}

fn pass<'b>(m: &mut M<'_, 'b>, mut gc: Gc<'_, 'b>, out: &RootFrame, typing: &mut Option<StepId>) -> Done<()> {
    m.leaf((), |vm, ()| top(vm))?;
    let read = read(m, gc.by_ref(), out);
    m.leaf((), |vm, ()| vm.clear_owner_key_admission());
    read?;
    let Some((state, tick)) = m.leaf(out, resolve)? else { return Ok(()) };
    let spec = m.leaf(out, |vm, out| {
        let label = vm.known_symbol(Known::Command);
        vm.root_frame(&[label, vm.rooted(out, 0), Value::NIL])
    });
    let outcome = super::turn::turn(m, gc, &spec, typing.take(), |m, gc| run(m, gc, &state, tick));
    m.leaf((spec, state), |vm, (spec, state)| {
        vm.drop_frame(spec);
        vm.drop_frame(state);
    });
    outcome
}

/// The selected window's buffer made current.
pub(super) fn window_buffer_current(vm: &mut Vm) -> crate::Result<()> {
    let window = vm.selected_window_value()?;
    let buffer = vm.window(window)?.buffer;
    Leaf::new(vm).make_current(buffer);
    Ok(())
}

/// keyboard.c `command_loop_1`'s top, which a host also runs after each
/// command (`romacs--command-loop-top`, a leaf) so idle timers and
/// redisplay see no command running: the window's buffer current, and the
/// running command's variables nil, telling no watcher.
/// `(prog1 this-command (romacs--command-loop-top))`: the command that ran,
/// read before `reset` clears it. Nothing here collects.
pub(crate) fn finish(vm: &mut Vm) -> crate::Result<Value> {
    let command = super::get(vm, Known::ThisCommand);
    reset(vm)?;
    Ok(command)
}
pub(crate) fn reset(vm: &mut Vm) -> crate::Result<()> {
    window_buffer_current(vm)?;
    // A variable already nil is left: the step's own top follows the
    // host's after each command, which reset them.
    let stream = vm.stream();
    for name in [Known::DeactivateMark, Known::ThisCommand, Known::RealThisCommand, Known::ThisOriginalCommand, Known::ThisCommandKeysShiftTranslated] {
        let slot = vm.known_slot(name);
        if !super::nil_at(vm, slot, stream) { super::write_at(vm, slot, stream, Value::NIL)?; }
    }
    Ok(())
}

/// The step's top: `reset`, its failure the escape a caller sees.
fn top(vm: &mut Vm) -> Done<()> {
    reset(vm).map_err(|error| escape(vm, error))
}

/// The command loop's read (`read_key_sequence` with CMD-LOOP and
/// CAN-RETURN-SWITCH-FRAME), `romacs--reading-command-keys` bound: the
/// keys, or nil, in OUT's first slot.
fn read<'b>(m: &mut M<'_, 'b>, gc: Gc<'_, 'b>, out: &RootFrame) -> Done<()> {
    super::activation_value(m, gc, |m, mut gc, at| {
        super::ensure_lisp_half(m, gc.by_ref(), at)?;
        reading(m, gc, |m, gc| super::keyseq::read(m, gc, at, (false, true, true), out))
    })
}

/// BODY with `romacs--reading-command-keys` bound to t: in a leaf when no
/// watcher sees the variable, else as `let` binds it, by request. The
/// restore is chosen when it happens, from the binding made (`watched_since`),
/// as a watcher added during the read (by a filter, an input method, a
/// sequence-end hook) must run where it may collect, and its escape replace
/// the read's.
fn reading<'b>(m: &mut M<'_, 'b>, mut gc: Gc<'_, 'b>, body: impl FnOnce(&mut M<'_, 'b>, Gc<'_, 'b>) -> Done<()>) -> Done<()> {
    let mark = m.leaf((), |vm, ()| vm.mutator.dynamic.len());
    let bound = if let Some(bound) = m.leaf((), |vm, ()| bind_unwatched(vm)) {
        bound
    } else {
        let values = m.leaf((), |vm, ()| vm.root_frame(&[Value::TRUE]));
        let slot = m.leaf((), |vm, ()| vm.known_slot(Known::RomacsReadingCommandKeys));
        let bound = crate::threaded::bind_from(m, gc.by_ref(), slot, &values, 0);
        m.leaf((values, bound), |vm, (values, bound)| {
            vm.drop_frame(values);
            bound.map_err(|error| escape(vm, error))
        })
    };
    let outcome = bound.and_then(|()| body(m, gc.by_ref()));
    if m.leaf(mark, |vm, mark| watched_since(vm, mark)) { return super::restore(m, gc, mark, outcome, true); }
    let unbound = m.leaf((mark, outcome.is_ok()), |vm, (mark, normal)| {
        let n = vm.mutator.dynamic.len() - mark;
        // REENTRY(unbind, clean): unbinds that binding in a leaf only when, at the restore, no watcher sees the variable each binding made since the mark restores (its backtrace record, as unbind_one notifies it, not the reading name's alias now; `restore` by request otherwise): no Lisp; nothing heap is used after
        if normal { return vm.unbind(n).map_err(|error| escape(vm, error)); }
        // REENTRY(unwind, clean): unwinds that binding under an escape in a leaf only when, at the restore, no watcher sees the variable each binding made since the mark restores (`restore` by request otherwise, keeping or replacing the escape): no Lisp; nothing heap is used after
        vm.unwind(n);
        Ok(())
    });
    outcome.and(unbound)
}

/// Whether a watcher sees `romacs--reading-command-keys`.
fn watched(vm: &mut Vm) -> bool {
    let slot = vm.known_slot(Known::RomacsReadingCommandKeys);
    vm.variable_trapped(vm.indirect_variable(slot))
}

/// Whether a watcher sees a binding made since MARK: the variable each one
/// is restored to, as `unbind_one` notifies it, not where the reading name
/// points now (the read may have deleted the alias it was bound through).
/// A bind that failed before recording one left nothing to restore.
fn watched_since(vm: &Vm, mark: usize) -> bool {
    vm.mutator.backtrace.bindings.iter().rev().take_while(|&&(at, _)| at >= mark)
        .any(|&(_, symbol)| symbol.index_if(7).is_some_and(|index| vm.variable_trapped(index - 1)))
}

/// `romacs--reading-command-keys` bound to t in this leaf, when no watcher
/// sees it (none can run); `None` when one does.
fn bind_unwatched(vm: &mut Vm) -> Option<Done<()>> {
    if watched(vm) { return None; }
    let slot = vm.known_slot(Known::RomacsReadingCommandKeys);
    // REENTRY(bind_variable, clean): binds romacs--reading-command-keys to t, an immediate, in a leaf only when no watcher sees it: no Lisp; nothing heap is used after
    Some(vm.bind_variable(slot, Value::TRUE).map_err(|error| escape(vm, error)))
}

/// After the read: the window's buffer current and `num-input-keys`
/// counted; at a macro's end (no keys) nothing more. Else the command
/// resolved (`this-original-command`, its remapping), `last-command-event`,
/// `deactivate-mark` reset again (filters and timers ran during the read,
/// keyboard.c:1488), and the step's frame with the buffer and its
/// modification count as the command begins.
fn resolve(vm: &mut Vm, out: &RootFrame) -> Done<Option<(RootFrame, i64)>> {
    vm.owner_idle_read_finished();
    window_buffer_current(vm).map_err(|error| escape(vm, error))?;
    let count = get(vm, Known::NumInputKeys).integer_value().unwrap_or(0) + 1;
    let count = Value::integer(count).map_err(|error| escape(vm, error))?;
    put(vm, Known::NumInputKeys, count)?;
    let keys = vm.rooted(out, 0);
    if keys == Value::NIL { return Ok(None); }
    let last = last_event(vm, keys).map_err(|fault| super::signal(vm, fault))?;
    put(vm, Known::LastCommandEvent, last)?;
    put(vm, Known::DeactivateMark, Value::NIL)?;
    let binding = get(vm, Known::RomacsKeySequenceCommand);
    put(vm, Known::ThisOriginalCommand, binding)?;
    let remapped = get(vm, Known::RomacsKeySequenceRemapped);
    let command = if remapped == Value::NIL { binding } else { remapped };
    let buffer = Leaf::new(vm).current_buffer().map_err(|fault| super::signal(vm, fault))?;
    if vm.route_parked_quit(buffer, last) { return Ok(None); }
    if vm.parked_buffer(buffer).is_some() && !vm.busy_owner_command_allowed(command) { return Ok(None); }
    vm.note_command_owner(buffer);
    let tick = modified_tick(vm)?;
    Ok(Some((vm.root_frame(&[command, buffer]), tick)))
}

/// The last event of the key vector KEYS, nil when empty.
fn last_event(vm: &mut Vm, keys: Value) -> std::result::Result<Value, crate::prim::Fault> {
    let cx = Leaf::new(vm);
    match cx.vector_len(keys)?.checked_sub(1) {
        Some(last) => cx.vector_get(keys, Value::integer(i64::try_from(last).unwrap_or(i64::MAX)).map_err(crate::prim::Fault::Error)?),
        None => Ok(Value::NIL),
    }
}

fn modified_tick(vm: &mut Vm) -> Done<i64> {
    let modification = Leaf::new(vm).buffer_modification(Value::NIL).map_err(|fault| super::signal(vm, fault))?;
    Ok(i64::try_from(modification.modiff).unwrap_or(i64::MAX))
}

/// The command's turn: keyboard.c `command_loop_1` from `this-command` to
/// the macro's keys, the last command rotated and the keys cleared on the
/// way. The evaluator is busy (quittable on one `C-g`) only while this runs,
/// not during key-sequence reads or hooks between keys.
fn run<'b>(m: &mut M<'_, 'b>, gc: Gc<'_, 'b>, state: &RootFrame, tick: i64) -> Done<()> {
    let prev = m.leaf((), |vm, ()| {
        let prev = vm.mutator.quit.busy_state();
        if prev != crate::quit::BusyState::Command { vm.enter_busy(); }
        prev.as_u8()
    });
    let outcome = run_body(m, gc, state, tick);
    if prev != crate::quit::BusyState::Command.as_u8() {
        m.leaf(prev, |vm, prev| {
            let state = crate::quit::BusyState::from_u8(prev);
            if state == crate::quit::BusyState::Idle { vm.leave_busy(); } else { vm.restore_busy_state(state); }
        });
    }
    outcome
}

fn run_body<'b>(m: &mut M<'_, 'b>, mut gc: Gc<'_, 'b>, state: &RootFrame, tick: i64) -> Done<()> {
    m.leaf(state, |vm, state| {
        let command = vm.rooted(state, COMMAND);
        vm.record_recent_value(command, true);
        put(vm, Known::ThisCommand, command)?;
        put(vm, Known::RealThisCommand, command)
    })?;
    run_hook(m, gc.by_ref(), Known::PreCommandHook)?;
    let dispatch = m.leaf((), |vm, ()| {
        let command = get(vm, Known::ThisCommand);
        if vm.selected_owner_accepts_command(command) { return Ok(Some(command != Value::NIL)); }
        put(vm, Known::ThisCommand, Value::NIL)?;
        put(vm, Known::RealThisCommand, Value::NIL)?;
        Ok(None)
    })?;
    let Some(defined) = dispatch else { return Ok(()) };
    if !defined {
        call_named(m, gc.by_ref(), Known::Undefined, (), |_, ()| Args::none())?;
    } else {
        command(m, gc.by_ref())?;
    }
    m.leaf((), |vm, ()| { let arg = get(vm, Known::CurrentPrefixArg); put(vm, Known::LastPrefixArg, arg) })?;
    run_hook(m, gc.by_ref(), Known::PostCommandHook)?;
    m.leaf((), |vm, ()| {
        rotate(vm)?;
        vm.store_stream(Store::Keys(&[], 0));
        Ok(())
    })?;
    mark_tail(m, gc.by_ref(), state, tick)?;
    m.leaf((), |vm, ()| { let command = get(vm, Known::ThisCommand); Leaf::new(vm).flight_step(command).map_err(|fault| super::signal(vm, fault)) })?;
    if m.leaf((), |vm, ()| get(vm, Known::DefiningKbdMacro) != Value::NIL && get(vm, Known::PrefixArg) == Value::NIL) {
        call_named(m, gc, Known::RomacsFinalizeKbdMacroChars, (), |_, ()| Args::none())?;
    }
    Ok(())
}

/// The command itself: the undo boundary, point noted, then
/// `romacs--command-execute` (keyboard.el), one request for the display's
/// delete-selection policy and `command-execute`. Each is run natively
/// while its Lisp would do no more (`dispatch`), the command then called
/// through `call-interactively` as `command-execute` calls it.
fn command<'b>(m: &mut M<'_, 'b>, mut gc: Gc<'_, 'b>) -> Done<()> {
    if m.leaf((), |vm, ()| fboundp_at(vm, Known::UndoAutoAddBoundary)) && !m.leaf((), |vm, ()| super::dispatch::undo_boundary(vm))? {
        call_named(m, gc.by_ref(), Known::UndoAutoAddBoundary, (), |_, ()| Args::none())?;
    }
    m.leaf((), |vm, ()| vm.note_command_point().map_err(|error| escape(vm, error)))?;
    // REENTRY(execute, clean): dispatch::execute decides on the command's symbol and plist in a leaf, writing debug-on-next-call and the prefix variables only when no watcher sees them and both functions are Romacs's own (`ready`): no Lisp; nothing heap is used after
    if m.leaf((), |vm, ()| super::dispatch::execute(vm))? {
        let mark = m.leaf((), |vm, ()| super::dispatch::enter_command_execute(vm));
        // A command with a native twin runs it in place of its Lisp.
        let called = call_named(m, gc, Known::CallInteractively, (), |vm, ()| {
            let command = get(vm, Known::ThisCommand);
            Args::one(super::dispatch::native(vm, command).unwrap_or(command))
        });
        m.leaf(mark, |vm, mark| vm.mutator.backtrace.leave(mark));
        return called;
    }
    call_named(m, gc, Known::RomacsCommandExecute, (), |_, ()| Args::none())
}

/// keyboard.c `safe_run_hooks` of the hook NAME through
/// `romacs--safe-run-hooks`, not asked for when the hook's value is nil.
pub(super) fn run_hook<'b>(m: &mut M<'_, 'b>, gc: Gc<'_, 'b>, hook: Known) -> Done<()> {
    if m.leaf((), move |vm, ()| get(vm, hook) == Value::NIL) { return Ok(()); }
    call_named(m, gc, Known::RomacsSafeRunHooks, (), move |vm, ()| Args::one(vm.known_symbol(hook)))
}

/// The command that ran becomes the last one; a repeatable one unless its
/// key was a mouse event (a cons).
pub(super) fn rotate(vm: &mut Vm) -> Done<()> {
    let (this, real) = (get(vm, Known::ThisCommand), get(vm, Known::RealThisCommand));
    put(vm, Known::LastCommand, this)?;
    put(vm, Known::RealLastCommand, real)?;
    let event = get(vm, Known::LastCommandEvent);
    if vm.cons_pair(event).is_err() { put(vm, Known::LastRepeatableCommand, real)?; }
    Ok(())
}

/// keyboard.c `command_loop_1` after a command, with the mark active: a
/// one-command transient mark mode steps down, then the mark is deactivated
/// if the command asked for it, else `activate-mark-hook` runs after a
/// change of buffer or text.
fn mark_tail<'b>(m: &mut M<'_, 'b>, gc: Gc<'_, 'b>, state: &RootFrame, tick: i64) -> Done<()> {
    match m.leaf((state, tick), |vm, (state, tick)| mark_asks(vm, state, tick))? {
        None => Ok(()),
        Some(true) => call_named(m, gc, Known::DeactivateMark, (), |_, ()| Args::none()),
        Some(false) => call_named(m, gc, Known::RunHooks, (), |vm, ()| Args::one(vm.known_symbol(Known::ActivateMarkHook))),
    }
}

/// What the mark asks after a command, the one-command transient mark mode
/// stepped down on the way: nothing, `deactivate-mark` (`Some(true)`), or
/// `activate-mark-hook` (`Some(false)`), not asked for while it is nil.
fn mark_asks(vm: &mut Vm, state: &RootFrame, tick: i64) -> Done<Option<bool>> {
    if get(vm, Known::MarkActive) == Value::NIL { return Ok(None); }
    let mode = get(vm, Known::TransientMarkMode);
    let (identity, only) = (vm.known_symbol(Known::Identity), vm.known_symbol(Known::Only));
    if mode == identity { put(vm, Known::TransientMarkMode, Value::NIL)?; } else if mode == only { put(vm, Known::TransientMarkMode, identity)?; }
    if get(vm, Known::DeactivateMark) != Value::NIL {
        return Ok(fboundp_at(vm, Known::DeactivateMark).then_some(true));
    }
    let buffer = Leaf::new(vm).current_buffer().map_err(|fault| super::signal(vm, fault))?;
    let changed = buffer != vm.rooted(state, BUFFER) || modified_tick(vm)? != tick;
    Ok((changed && get(vm, Known::ActivateMarkHook) != Value::NIL).then_some(false))
}
