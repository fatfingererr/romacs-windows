//! One pass of keyboard.c `command_loop_1` (command-loop DESIGN §2.3): the
//! step's typing begins, the loop's top resets the running command, a key
//! sequence is read, and its command runs as a turn (`turn.rs`) between
//! `pre-command-hook` and `post-command-hook`, the last command rotating
//! after it. The step's own writes tell no watcher, as GNU's C assigns
//! them. Every exit, normal or not, ends the step's typing once: in the
//! command's turn when one ran, else here.
use super::{Done, M, MAIN, Name, Store, call_named, call_to, escape, fboundp_at, get, landed, put, slot_of, symbol};
use crate::brand::Gc;
use crate::gc::RootFrame;
use crate::prim::{Leaf, ReadCall};
use crate::typing::StepId;
use crate::{Value, Vm};

/// The step's frame across its command: the command read, then the
/// delete-selection policy's answer; and the buffer current when it began.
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

/// `romacs--command-loop-top`: the loop's top, which a host also runs after
/// each command so idle timers and redisplay see no command running and the
/// selected window's buffer current. Value: nil.
pub(crate) fn command_loop_top(call: ReadCall<'_, '_, '_, '_>) -> bool {
    let ReadCall { m, out, .. } = call;
    let outcome = m.leaf((), |vm, ()| top(vm));
    m.leaf((out, outcome), |vm, (out, outcome)| landed(vm, out, outcome.map(|()| Value::NIL)))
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
    read(m, gc.by_ref(), out)?;
    let Some((state, tick)) = m.leaf(out, resolve)? else { return Ok(()) };
    let spec = m.leaf(out, |vm, out| {
        let label = symbol(vm, Name::Command);
        vm.root_frame(&[label, vm.rooted(out, 0), Value::NIL])
    });
    let outcome = super::turn::turn(m, gc, &spec, true, typing.take(), |m, gc| run(m, gc, &state, tick));
    m.leaf((spec, state), |vm, (spec, state)| {
        vm.drop_frame(spec);
        vm.drop_frame(state);
    });
    outcome
}

/// The selected window's buffer made current.
fn window_buffer_current(vm: &mut Vm) -> Done<()> {
    let window = vm.selected_window_value();
    let buffer = match window.and_then(|window| Ok(vm.window(window)?.buffer)) {
        Ok(buffer) => buffer,
        Err(error) => {
            escape(vm, error);
            return Err(());
        }
    };
    Leaf::new(vm).make_current(buffer);
    Ok(())
}

/// keyboard.c `command_loop_1`'s top: the window's buffer current, no
/// command running.
fn top(vm: &mut Vm) -> Done<()> {
    window_buffer_current(vm)?;
    for name in [Name::DeactivateMark, Name::ThisCommand, Name::RealThisCommand, Name::ThisOriginalCommand, Name::ThisCommandKeysShiftTranslated] {
        put(vm, name, Value::NIL)?;
    }
    Ok(())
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
/// watcher sees the variable, else as `let` binds it, by request.
fn reading<'b>(m: &mut M<'_, 'b>, gc: Gc<'_, 'b>, body: impl FnOnce(&mut M<'_, 'b>, Gc<'_, 'b>) -> Done<()>) -> Done<()> {
    let direct = m.leaf((), |vm, ()| {
        let slot = slot_of(vm, Name::RomacsReadingCommandKeys);
        if vm.variable_trapped(vm.indirect_variable(slot)) { return None; }
        let mark = vm.mutator.dynamic.len();
        // REENTRY(bind_variable, clean): binds an unwatched variable to t, an immediate, in a leaf: no watcher, no Lisp; nothing heap is used after
        Some(vm.bind_variable(slot, Value::TRUE).map(|()| mark).map_err(|error| escape(vm, error)))
    });
    let mark = match direct {
        None => {
            let values = m.leaf((), |vm, ()| vm.root_frame(&[Value::TRUE]));
            return super::bound(m, gc, &[super::NAMES[Name::RomacsReadingCommandKeys as usize]], values, body);
        }
        Some(mark) => mark?,
    };
    let outcome = body(m, gc);
    let unbound = m.leaf((mark, outcome.is_ok()), |vm, (mark, normal)| {
        let n = vm.mutator.dynamic.len() - mark;
        // REENTRY(unbind, clean): unbinds that unwatched binding in a leaf: no watcher, no Lisp; nothing heap is used after
        if normal { return vm.unbind(n).map_err(|error| escape(vm, error)); }
        // REENTRY(unwind, clean): unwinds that unwatched binding under an escape: no watcher, no Lisp; nothing heap is used after
        vm.unwind(n);
        Ok(())
    });
    outcome.and(unbound)
}

/// After the read: the window's buffer current and `num-input-keys`
/// counted; at a macro's end (no keys) nothing more. Else the command
/// resolved (`this-original-command`, its remapping), `last-command-event`,
/// `deactivate-mark` reset again (filters and timers ran during the read,
/// keyboard.c:1488), and the step's frame with the buffer and its
/// modification count as the command begins.
fn resolve(vm: &mut Vm, out: &RootFrame) -> Done<Option<(RootFrame, i64)>> {
    window_buffer_current(vm)?;
    let count = get(vm, Name::NumInputKeys).integer_value().unwrap_or(0) + 1;
    let count = Value::integer(count).map_err(|error| escape(vm, error))?;
    put(vm, Name::NumInputKeys, count)?;
    let keys = vm.rooted(out, 0);
    if keys == Value::NIL { return Ok(None); }
    let events = Leaf::new(vm).vector_values(keys).map_err(|fault| super::signal(vm, fault))?;
    put(vm, Name::LastCommandEvent, events.last().copied().unwrap_or(Value::NIL))?;
    put(vm, Name::DeactivateMark, Value::NIL)?;
    let binding = get(vm, Name::RomacsKeySequenceCommand);
    put(vm, Name::ThisOriginalCommand, binding)?;
    let remapped = get(vm, Name::RomacsKeySequenceRemapped);
    let command = if remapped == Value::NIL { binding } else { remapped };
    let buffer = Leaf::new(vm).current_buffer().map_err(|fault| super::signal(vm, fault))?;
    let tick = modified_tick(vm)?;
    Ok(Some((vm.root_frame(&[command, buffer]), tick)))
}

fn modified_tick(vm: &mut Vm) -> Done<i64> {
    let modification = Leaf::new(vm).buffer_modification(Value::NIL).map_err(|fault| super::signal(vm, fault))?;
    Ok(i64::try_from(modification.modiff).unwrap_or(i64::MAX))
}

/// The command's turn: keyboard.c `command_loop_1` from `this-command` to
/// the macro's keys, the last command rotated and the keys cleared on the
/// way.
fn run<'b>(m: &mut M<'_, 'b>, mut gc: Gc<'_, 'b>, state: &RootFrame, tick: i64) -> Done<()> {
    m.leaf(state, |vm, state| {
        let command = vm.rooted(state, COMMAND);
        vm.record_recent_value(command, true);
        put(vm, Name::ThisCommand, command)?;
        put(vm, Name::RealThisCommand, command)
    })?;
    run_hook(m, gc.by_ref(), Name::PreCommandHook)?;
    if m.leaf((), |vm, ()| get(vm, Name::ThisCommand) == Value::NIL) {
        call_named(m, gc.by_ref(), Name::Undefined, (), |_, ()| vec![])?;
    } else {
        command(m, gc.by_ref(), state)?;
    }
    m.leaf((), |vm, ()| { let arg = get(vm, Name::CurrentPrefixArg); put(vm, Name::LastPrefixArg, arg) })?;
    run_hook(m, gc.by_ref(), Name::PostCommandHook)?;
    m.leaf((), |vm, ()| {
        rotate(vm)?;
        vm.streams_mut().store(MAIN, Store::Keys(&[], 0));
        Ok(())
    })?;
    mark_tail(m, gc.by_ref(), state, tick)?;
    m.leaf((), |vm, ()| { let command = get(vm, Name::ThisCommand); Leaf::new(vm).flight_step(command).map_err(|fault| super::signal(vm, fault)) })?;
    if m.leaf((), |vm, ()| get(vm, Name::DefiningKbdMacro) != Value::NIL && get(vm, Name::PrefixArg) == Value::NIL) {
        call_named(m, gc, Name::RomacsFinalizeKbdMacroChars, (), |_, ()| vec![])?;
    }
    Ok(())
}

/// The command itself: the undo boundary, point noted, the display's
/// delete-selection policy (a command it supersedes runs as `ignore`, so it
/// still consumes the prefix argument), then `command-execute`.
fn command<'b>(m: &mut M<'_, 'b>, mut gc: Gc<'_, 'b>, state: &RootFrame) -> Done<()> {
    if m.leaf((), |vm, ()| fboundp_at(vm, Name::UndoAutoAddBoundary)) {
        call_named(m, gc.by_ref(), Name::UndoAutoAddBoundary, (), |_, ()| vec![])?;
    }
    m.leaf((), |vm, ()| vm.note_command_point().map_err(|error| escape(vm, error)))?;
    if m.leaf((), |vm, ()| fboundp_at(vm, Name::RomacsDeleteSelectionBeforeCommand)) {
        let args = m.leaf((), |vm, ()| {
            let policy = symbol(vm, Name::RomacsDeleteSelectionBeforeCommand);
            let command = get(vm, Name::ThisCommand);
            vm.root_frame(&[policy, command])
        });
        call_to(m, gc.by_ref(), args, Some((state, COMMAND)))?;
        m.leaf(state, |vm, state| {
            if vm.rooted(state, COMMAND) == Value::NIL { return Ok(()); }
            let ignore = symbol(vm, Name::Ignore);
            put(vm, Name::ThisCommand, ignore)
        })?;
    }
    call_named(m, gc, Name::CommandExecute, (), |vm, ()| vec![get(vm, Name::ThisCommand)])
}

/// keyboard.c `safe_run_hooks` of the hook NAME through
/// `romacs--safe-run-hooks`, not asked for when the hook's value is nil.
pub(super) fn run_hook<'b>(m: &mut M<'_, 'b>, gc: Gc<'_, 'b>, hook: Name) -> Done<()> {
    if m.leaf((), move |vm, ()| get(vm, hook) == Value::NIL) { return Ok(()); }
    call_named(m, gc, Name::RomacsSafeRunHooks, (), move |vm, ()| vec![symbol(vm, hook)])
}

/// The command that ran becomes the last one; a repeatable one unless its
/// key was a mouse event (a cons).
pub(super) fn rotate(vm: &mut Vm) -> Done<()> {
    let (this, real) = (get(vm, Name::ThisCommand), get(vm, Name::RealThisCommand));
    put(vm, Name::LastCommand, this)?;
    put(vm, Name::RealLastCommand, real)?;
    let event = get(vm, Name::LastCommandEvent);
    if vm.cons_pair(event).is_err() { put(vm, Name::LastRepeatableCommand, real)?; }
    Ok(())
}

/// keyboard.c `command_loop_1` after a command, with the mark active: a
/// one-command transient mark mode steps down, then the mark is deactivated
/// if the command asked for it, else `activate-mark-hook` runs after a
/// change of buffer or text.
fn mark_tail<'b>(m: &mut M<'_, 'b>, gc: Gc<'_, 'b>, state: &RootFrame, tick: i64) -> Done<()> {
    match m.leaf((state, tick), |vm, (state, tick)| mark_asks(vm, state, tick))? {
        None => Ok(()),
        Some(true) => call_named(m, gc, Name::DeactivateMark, (), |_, ()| vec![]),
        Some(false) => call_named(m, gc, Name::RunHooks, (), |vm, ()| vec![symbol(vm, Name::ActivateMarkHook)]),
    }
}

/// What the mark asks after a command, the one-command transient mark mode
/// stepped down on the way: nothing, `deactivate-mark` (`Some(true)`), or
/// `activate-mark-hook` (`Some(false)`).
fn mark_asks(vm: &mut Vm, state: &RootFrame, tick: i64) -> Done<Option<bool>> {
    if get(vm, Name::MarkActive) == Value::NIL { return Ok(None); }
    let mode = get(vm, Name::TransientMarkMode);
    let (identity, only) = (symbol(vm, Name::Identity), symbol(vm, Name::Only));
    if mode == identity { put(vm, Name::TransientMarkMode, Value::NIL)?; } else if mode == only { put(vm, Name::TransientMarkMode, identity)?; }
    if get(vm, Name::DeactivateMark) != Value::NIL {
        return Ok(fboundp_at(vm, Name::DeactivateMark).then_some(true));
    }
    let buffer = Leaf::new(vm).current_buffer().map_err(|fault| super::signal(vm, fault))?;
    let changed = buffer != vm.rooted(state, BUFFER) || modified_tick(vm)? != tick;
    Ok(changed.then_some(false))
}
