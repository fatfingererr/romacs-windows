//! The turn pair (command-loop DESIGN §2.3.1): a turn brackets one run of
//! Lisp the loop dispatches (a command, the loop's prologue). `turn` opens
//! it with `boundary()` when it dispatches and `(owner--turn-start KIND
//! OBJECT)`, runs its body, and closes it on every exit, normal or not:
//! `(romacs-turn-end KIND OUTCOME)` iff the start returned, then the step's
//! typing end, then `boundary()`. On beta nothing keeps a label stack
//! (§2.7): KIND goes to the owner hooks and no further. The Lisp entry
//! `romacs--turn` lands with its first caller (L1b-0).
use super::{Args, Done, M, Name, arg, call_named, call_to, escape, landed, place, put, symbol};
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
/// The prologue's frame holds its shell's entry after them.
const ENTRY: usize = 3;

/// What the owner hook NAME is: `None` when void (a VM with no prelude),
/// which is not called and starts nothing; `Some(false)` for the shipped
/// no-op (`ignore`, owner.el), which need not be called; `Some(true)` for
/// any other definition, advice included, which is called.
fn hook(vm: &mut Vm, name: Name) -> Option<bool> {
    let ignore = symbol(vm, Name::Ignore);
    definition(vm, name).map(|f| f != ignore)
}

/// The owner hook NAME's definition, `None` when void.
fn definition(vm: &mut Vm, name: Name) -> Option<Value> {
    let hook = symbol(vm, name);
    match crate::prim::Leaf::new(vm).symbol_function(hook) {
        Ok(Value::NIL) | Err(_) => None,
        Ok(f) => Some(f),
    }
}

/// What closes a turn opening now, rooted: `romacs-turn-end` followed
/// through its aliases as `indirect-function` does, to the function it
/// reaches, or to the last name when that is an autoload (called by name,
/// so the evaluator loads it). `None` when void or `ignore`, not called.
fn end_callable(vm: &mut Vm) -> Option<RootFrame> {
    let ignore = symbol(vm, Name::Ignore);
    let mut name = symbol(vm, Name::RomacsTurnEnd);
    // A cycle of aliases ends at a name, whose call signals as GNU's does.
    for _ in 0..ALIAS_LIMIT {
        if name == ignore { return None; }
        let f = match crate::prim::Leaf::new(vm).symbol_function(name) {
            Ok(Value::NIL) | Err(_) => return None,
            Ok(f) => f,
        };
        if f.index_if(7).is_some() { name = f; continue; }
        return Some(vm.root_frame(&[if vm.autoload_object(f) { name } else { f }]));
    }
    Some(vm.root_frame(&[name]))
}

/// The aliases `end_callable` follows before calling the name it reached.
const ALIAS_LIMIT: usize = 64;

/// The KIND the owner hooks receive for a turn labelled LABEL: the
/// prologue's is `command` (ownership's agreed set, Sol R3-S-B).
fn owner_kind(vm: &mut Vm, label: Value) -> Value {
    if label == symbol(vm, Name::CommandPrologue) { symbol(vm, Name::Command) } else { label }
}

/// The turn SPEC (`LABEL`, `OBJECT`, `VALUE`) around BODY, its value in
/// SPEC's `VALUE`. DISPATCH runs `boundary()` at both ends. STEP, a command
/// step's typing, ends at the close whether or not the turn dispatches.
/// Both owner hooks are read as the turn opens, and the end's definition
/// kept for its close: a definition made during the turn (a reload of
/// owner.el) neither ends a turn it did not start nor leaves one unended.
/// Returns how the turn ended, after its close ran on every exit.
pub(super) fn turn<'b>(m: &mut M<'_, 'b>, mut gc: Gc<'_, 'b>, spec: &RootFrame, dispatch: bool, step: Option<StepId>,
    body: impl FnOnce(&mut M<'_, 'b>, Gc<'_, 'b>) -> Done<()>) -> Done<()> {
    if dispatch { m.leaf((), |vm, ()| boundary(vm, Edge::Open)); }
    let (start_hook, end_hook) = m.leaf((), |vm, ()| (hook(vm, Name::OwnerTurnStart), end_callable(vm)));
    let started = start(m, gc.by_ref(), spec, start_hook);
    let mut outcome = match started {
        Ok(_) => body(m, gc.by_ref()),
        Err(()) => Err(()),
    };
    if started == Ok(true) && let Some(callable) = &end_hook { outcome = end(m, gc, spec, callable, outcome); }
    if let Some(callable) = end_hook { m.leaf(callable, Vm::drop_frame); }
    if let Some(id) = step { m.leaf((id, outcome.is_ok()), |vm, (id, local)| vm.typing_end(id, local)); }
    if dispatch { m.leaf((), |vm, ()| boundary(vm, Edge::Close)); }
    outcome
}

/// `(owner--turn-start KIND OBJECT)` unless HOOK, what the start was as the
/// turn opened, is the shipped no-op: whether the turn started (the shipped
/// no-op starts it uncalled; a void start, in a VM with no prelude, starts
/// nothing), or the escape it signalled.
fn start<'b>(m: &mut M<'_, 'b>, gc: Gc<'_, 'b>, spec: &RootFrame, hook: Option<bool>) -> Done<bool> {
    match hook {
        None => return Ok(false),
        Some(false) => return Ok(true),
        Some(true) => {}
    }
    call_named(m, gc, Name::OwnerTurnStart, spec, |vm, spec| {
        let kind = owner_kind(vm, vm.rooted(spec, LABEL));
        Args::two(kind, vm.rooted(spec, OBJECT))
    })?;
    Ok(true)
}

/// `(romacs-turn-end KIND OUTCOME)`, through the definition CALLABLE the
/// turn opened with, for a turn that ended with OUTCOME (an escape pending
/// when `Err`). An escape it makes replaces the pending one, as an
/// `unwind-protect` cleanup's does.
fn end<'b>(m: &mut M<'_, 'b>, gc: Gc<'_, 'b>, spec: &RootFrame, callable: &RootFrame, outcome: Done<()>) -> Done<()> {
    let frame = m.leaf((spec, callable, outcome.is_ok()), |vm, (spec, callable, normal)| {
        let kind = owner_kind(vm, vm.rooted(spec, LABEL));
        let ended = outcome_value(vm, normal.then(|| vm.rooted(spec, VALUE)));
        let end = vm.rooted(callable, 0);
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
/// freeze, O7's version and pin publication, then `Vm::segment_boundary`,
/// last (owner-log's: L1b-0a calls it here, with its own row). Each point
/// is empty until its slice fills it.
///
/// Contract for those slices: it runs inside a leaf (`Mx::leaf`), so it may
/// not collect, wait or call Lisp. A point that must do any of those makes
/// its call site a request first.
///
/// EDGE says which end: a turn's `Open` begins its segment, its `Close`
/// commits it; a wait makes both, `Close` then `Open`.
pub(crate) fn boundary(vm: &mut Vm, edge: Edge) {
    // P2's commit and freeze: an owner's turn begins and commits
    // (`owner_heaps.rs`).
    #[cfg(feature = "owner-heaps")]
    vm.owner_boundary(edge);
    #[cfg(not(feature = "owner-heaps"))]
    let _ = (vm, edge);
}

/// Which end of a turn a `boundary` makes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Edge {
    Open,
    Close,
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
    if let Some(report) = m.leaf(spec, |vm, spec| report(vm, vm.rooted(spec, ENTRY))) {
        call_to(m, gc.by_ref(), report, None)?;
    }
    m.leaf((), |vm, ()| {
        for name in [Name::PrefixArg, Name::LastPrefixArg, Name::DeactivateMark] { put(vm, name, Value::NIL)?; }
        vm.streams_mut().store(super::MAIN, super::Store::Keys(&[], 0));
        Ok(())
    })?;
    super::step::run_hook(m, gc, Name::PostCommandHook)?;
    m.leaf((), |vm, ()| super::step::rotate(vm))
}

/// The call a shell's ENTRY asks the prologue to run first, rooted: the
/// report of `(error DATA)` (`romacs--cmd-error` on DATA), `top-level`'s
/// form (`romacs--top-level-1`), or none.
fn report(vm: &mut Vm, entry: Value) -> Option<RootFrame> {
    if entry == symbol(vm, Name::TopLevel) {
        let top = symbol(vm, Name::RomacsTopLevel1);
        return Some(vm.root_frame(&[top]));
    }
    let error = symbol(vm, Name::Error);
    let (head, rest) = vm.cons_pair(entry).ok()?;
    let data = (head == error).then(|| vm.cons_pair(rest).ok()).flatten()?.0;
    let report = symbol(vm, Name::RomacsCmdError);
    Some(vm.root_frame(&[report, data]))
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

    /// A turn that does not dispatch still ends its step's typing (a
    /// label-only command once L1b-0's depth rule lands).
    #[test]
    fn a_label_only_turn_ends_its_steps_typing() {
        fn label_only<'b>(m: &mut M<'_, 'b>, gc: Gc<'_, 'b>, id: StepId) -> bool {
            let spec = m.leaf((), |vm, ()| { let label = symbol(vm, Name::Command); vm.root_frame(&[label, Value::NIL, Value::NIL]) });
            let outcome = turn(m, gc, &spec, false, Some(id), |_, _| Ok(()));
            m.leaf(spec, Vm::drop_frame);
            outcome.is_ok()
        }
        let mut vm = Vm::new();
        let id = vm.typing_begin();
        assert!(crate::threaded::toplevel(&mut vm, id, |mut m, gc, id| label_only(&mut m, gc, id)));
        assert_eq!(vm.typing_steps(), 0, "the step's typing ended in its turn");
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
