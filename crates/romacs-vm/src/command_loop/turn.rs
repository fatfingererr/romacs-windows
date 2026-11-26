//! The turn pair (command-loop DESIGN §2.3.1): a turn brackets one run of
//! Lisp the loop dispatches (a command, the loop's prologue, a Lisp caller's
//! `romacs--turn`). `turn` opens it with `boundary()` when it dispatches and
//! `(owner--turn-start KIND OBJECT)`, runs its body, and closes it on every
//! exit, normal or not: `(romacs-turn-end KIND OUTCOME)` iff the start
//! returned, then the step's typing end, then `boundary()`. On beta nothing
//! keeps a label stack (§2.7): KIND goes to the owner hooks and no further.
use super::{Done, M, Name, arg, call_named, call_to, escape, landed, place, put, symbol};
use crate::brand::Gc;
use crate::gc::RootFrame;
use crate::prim::ReadCall;
use crate::threaded::Escape;
use crate::typing::StepId;
use crate::{Value, Vm, threaded};

/// A turn's frame: its label, its object, then its body's value.
pub(super) const LABEL: usize = 0;
pub(super) const OBJECT: usize = 1;
pub(super) const VALUE: usize = 2;

/// What the owner hook NAME is: `None` when void (a VM with no prelude),
/// which is not called and starts nothing; `Some(false)` for the shipped
/// no-op (`ignore`, owner.el), which need not be called; `Some(true)` for
/// any other definition, advice included, which is called.
fn hook(vm: &mut Vm, name: Name) -> Option<bool> {
    let hook = symbol(vm, name);
    match crate::prim::Leaf::new(vm).symbol_function(hook) {
        Ok(Value::NIL) | Err(_) => None,
        Ok(f) => Some(f != symbol(vm, Name::Ignore)),
    }
}

/// The KIND the owner hooks receive for a turn labelled LABEL: the
/// prologue's is `command` (ownership's agreed set, Sol R3-S-B).
fn owner_kind(vm: &mut Vm, label: Value) -> Value {
    if label == symbol(vm, Name::CommandPrologue) { symbol(vm, Name::Command) } else { label }
}

/// The turn SPEC (`LABEL`, `OBJECT`, `VALUE`) around BODY, its value in
/// SPEC's `VALUE`. DISPATCH runs `boundary()` at both ends; STEP, a command
/// step's typing, ends at the close when the turn dispatches. Returns how
/// the turn ended, after its close ran on every exit.
pub(super) fn turn<'b>(m: &mut M<'_, 'b>, mut gc: Gc<'_, 'b>, spec: &RootFrame, dispatch: bool, step: Option<StepId>,
    body: impl FnOnce(&mut M<'_, 'b>, Gc<'_, 'b>) -> Done<()>) -> Done<()> {
    if dispatch { m.leaf((), |vm, ()| boundary(vm)); }
    let started = start(m, gc.by_ref(), spec);
    let mut outcome = match started {
        Ok(_) => body(m, gc.by_ref()),
        Err(()) => Err(()),
    };
    if started == Ok(true) { outcome = end(m, gc, spec, outcome); }
    if let (Some(id), true) = (step, dispatch) { m.leaf((id, outcome.is_ok()), |vm, (id, local)| vm.typing_end(id, local)); }
    if dispatch { m.leaf((), |vm, ()| boundary(vm)); }
    outcome
}

/// `(owner--turn-start KIND OBJECT)` unless it is the shipped no-op: whether
/// the turn started (the shipped no-op starts it uncalled; a void start,
/// in a VM with no prelude, starts nothing), or the escape it signalled.
fn start<'b>(m: &mut M<'_, 'b>, gc: Gc<'_, 'b>, spec: &RootFrame) -> Done<bool> {
    match m.leaf((), |vm, ()| hook(vm, Name::OwnerTurnStart)) {
        None => return Ok(false),
        Some(false) => return Ok(true),
        Some(true) => {}
    }
    call_named(m, gc, Name::OwnerTurnStart, spec, |vm, spec| {
        let kind = owner_kind(vm, vm.rooted(spec, LABEL));
        vec![kind, vm.rooted(spec, OBJECT)]
    })?;
    Ok(true)
}

/// `(romacs-turn-end KIND OUTCOME)` for a turn that ended with OUTCOME (an
/// escape pending when `Err`), unless it is the shipped no-op. An escape it
/// makes replaces the pending one, as an `unwind-protect` cleanup's does.
fn end<'b>(m: &mut M<'_, 'b>, gc: Gc<'_, 'b>, spec: &RootFrame, outcome: Done<()>) -> Done<()> {
    if m.leaf((), |vm, ()| hook(vm, Name::RomacsTurnEnd)) != Some(true) { return outcome; }
    let frame = m.leaf((spec, outcome.is_ok()), |vm, (spec, normal)| {
        let kind = owner_kind(vm, vm.rooted(spec, LABEL));
        let ended = outcome_value(vm, normal.then(|| vm.rooted(spec, VALUE)));
        let end = symbol(vm, Name::RomacsTurnEnd);
        vm.root_frame(&[end, kind, ended])
    });
    if outcome.is_ok() { return call_to(m, gc, frame, None); }
    let ended = threaded::call_frame_keeping_escape(m, gc, &frame, (), |vm, (), value| value.map(|_| ()).map_err(|error| escape(vm, error)));
    m.leaf(frame, Vm::drop_frame);
    ended.and(outcome)
}

/// OUTCOME as `romacs-turn-end` receives it: `(normal VALUE)` for a turn
/// that returned VALUE, else from the escape pending: `(throw TAG VALUE)`,
/// `(quit)`, or `(error (CONDITION . DATA))`, a throw with no catch being
/// its `no-catch` error.
fn outcome_value(vm: &mut Vm, normal: Option<Value>) -> Value {
    if let Some(value) = normal {
        let head = symbol(vm, Name::Normal);
        return vm.list_value(&[head, value]);
    }
    let quit = symbol(vm, Name::Quit);
    let error = match vm.mutator.propagated_escape {
        Some(Escape::Throw(tag, value)) => {
            let head = symbol(vm, Name::Throw);
            return vm.list_value(&[head, tag, value]);
        }
        Some(Escape::Signal(condition, _) | Escape::Error { condition, .. }) if condition == quit => return vm.list_value(&[quit]),
        Some(Escape::Signal(condition, data)) => vm.alloc_cons(condition, data),
        Some(Escape::Error { object, .. }) => object,
        Some(Escape::Normal(_)) | None => Value::NIL,
    };
    let head = symbol(vm, Name::Error);
    vm.list_value(&[head, error])
}

/// The boundary a dispatched turn makes at both ends, shared with L1b's
/// waits (DESIGN §2.3.1). It runs no Lisp and writes nothing logged. In
/// order, once their slices land: L1's settle (read-only), P2's commit and
/// freeze, O7's version and pin publication, then `Vm::segment_boundary`
/// (P0a, not on beta). Each point is empty on beta.
fn boundary(_vm: &mut Vm) {}

/// `romacs--turn KIND OBJECT DISPATCH FUNCTION &rest ARGS`: FUNCTION called
/// on ARGS as a turn of KIND on OBJECT, dispatched when DISPATCH; its value.
pub(crate) fn lisp_turn(call: ReadCall<'_, '_, '_, '_>) -> bool {
    let place = place(&call);
    let ReadCall { m, gc, out, .. } = call;
    let (spec, dispatch) = m.leaf(place, |vm, place| {
        let mut values = vec![arg(vm, place, 0), arg(vm, place, 1), Value::NIL];
        values.extend((3..place.1).map(|i| arg(vm, place, i)));
        (vm.root_frame(&values), arg(vm, place, 2) != Value::NIL)
    });
    let outcome = turn(m, gc, &spec, dispatch, None, |m, gc| {
        let args = m.leaf(&spec, |vm, spec| {
            let values = vm.rooted_values(spec)[VALUE + 1..].to_vec();
            vm.root_frame(&values)
        });
        call_to(m, gc, args, Some((&spec, VALUE)))
    });
    m.leaf((spec, out, outcome), |vm, (spec, out, outcome)| {
        let value = vm.rooted(&spec, VALUE);
        vm.drop_frame(spec);
        landed(vm, out, outcome.map(|()| value))
    })
}

/// `romacs--command-loop-prologue ENTRY`: keyboard.c `command_loop_1`'s
/// start as one turn (`command-prologue`, owner KIND `command`), run when a
/// shell enters or re-enters its loop. ENTRY `(error DATA)` reports DATA
/// (`romacs--cmd-error`), ENTRY `top-level` evaluates `top-level` under its
/// catch (`romacs--top-level-1`); then `prefix-arg`, `last-prefix-arg` and
/// `deactivate-mark` are cleared and the command keys too,
/// `post-command-hook` runs, and the last command rotates. Value: nil.
pub(crate) fn command_loop_prologue(call: ReadCall<'_, '_, '_, '_>) -> bool {
    let place = place(&call);
    let ReadCall { m, gc, out, .. } = call;
    let spec = m.leaf(place, |vm, place| {
        let label = symbol(vm, Name::CommandPrologue);
        vm.root_frame(&[label, Value::NIL, Value::NIL, arg(vm, place, 0)])
    });
    let outcome = turn(m, gc, &spec, true, None, |m, gc| recover(m, gc, &spec));
    m.leaf((spec, out, outcome), |vm, (spec, out, outcome)| {
        vm.drop_frame(spec);
        landed(vm, out, outcome.map(|()| Value::NIL))
    })
}

/// The prologue's body: `romacs--command-loop-resume` as it was, whole, in
/// GNU's order (keyboard.c:1323-1356), with the entry's report first.
fn recover<'b>(m: &mut M<'_, 'b>, mut gc: Gc<'_, 'b>, spec: &RootFrame) -> Done<()> {
    if let Some(report) = m.leaf(spec, |vm, spec| report(vm, vm.rooted(spec, VALUE + 1))) {
        call_named(m, gc.by_ref(), Name::ALL[report], spec, |vm, spec| {
            let data = vm.cons_pair(vm.rooted(spec, VALUE + 1)).ok().and_then(|(_, rest)| vm.cons_pair(rest).ok());
            data.map(|(data, _)| vec![data]).unwrap_or_default()
        })?;
    }
    m.leaf((), |vm, ()| {
        for name in [Name::PrefixArg, Name::LastPrefixArg, Name::DeactivateMark] { put(vm, name, Value::NIL)?; }
        vm.streams_mut().store(super::MAIN, super::Store::Keys(&[], 0));
        Ok(())
    })?;
    super::step::run_hook(m, gc, Name::PostCommandHook)?;
    m.leaf((), |vm, ()| super::step::rotate(vm))
}

/// What a shell's ENTRY asks the prologue to run first, as the index of its
/// `Name`: the report of `(error DATA)` (called on DATA), `top-level`'s
/// form, or nothing.
fn report(vm: &mut Vm, entry: Value) -> Option<usize> {
    if entry == symbol(vm, Name::TopLevel) { return Some(Name::RomacsTopLevel1 as usize); }
    let error = symbol(vm, Name::Error);
    vm.cons_pair(entry).is_ok_and(|(head, _)| head == error).then_some(Name::RomacsCmdError as usize)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn owner_hooks_are_called_unless_shipped_or_void() {
        let mut vm = Vm::new();
        assert_eq!(hook(&mut vm, Name::OwnerTurnStart), None);
        vm.eval_source("(defalias 'owner--turn-start #'ignore)").unwrap();
        assert_eq!(hook(&mut vm, Name::OwnerTurnStart), Some(false));
        vm.eval_source("(defun owner--turn-start (_kind _object) nil)").unwrap();
        assert_eq!(hook(&mut vm, Name::OwnerTurnStart), Some(true));
    }

    #[test]
    fn outcomes_name_how_a_turn_ended() {
        let mut vm = Vm::new();
        let value = vm.intern("v");
        let shown = |vm: &mut Vm, v: Value| vm.display(v).unwrap();
        let normal = outcome_value(&mut vm, Some(value));
        assert_eq!(shown(&mut vm, normal), "(normal v)");
        let (tag, quit, error) = (vm.intern("done"), symbol(&mut vm, Name::Quit), symbol(&mut vm, Name::Error));
        vm.mutator.propagated_escape = Some(Escape::Throw(tag, value));
        let thrown = outcome_value(&mut vm, None);
        assert_eq!(shown(&mut vm, thrown), "(throw done v)");
        vm.mutator.propagated_escape = Some(Escape::Signal(quit, Value::NIL));
        let quitted = outcome_value(&mut vm, None);
        assert_eq!(shown(&mut vm, quitted), "(quit)");
        let data = vm.list_value(&[value]);
        vm.mutator.propagated_escape = Some(Escape::Signal(error, data));
        let failed = outcome_value(&mut vm, None);
        assert_eq!(shown(&mut vm, failed), "(error (error v))");
        vm.mutator.propagated_escape = None;
    }
}
