//! GNU eval.c evaluation-depth storage and emergency reserve contract.
use super::{Result, Value, Vm, ir::Builder, repr::Form};

const MAX_DEPTH: &str = "max-lisp-eval-depth";
const RESERVE: &str = "lisp-eval-depth-reserve";

// A byte reserve for evaluation and condition paths, NOT a native depth
// limit. Unknown stack bounds fail closed rather than guessing a depth. It
// must stay well under the smallest thread a VM legitimately runs on:
// 256 KiB refused every compile on traversal.rs's 256 KiB dispatch thread.
// Reentry does not depend on it: execute_args/load/lazy compile grow a fresh
// segment below a 256-512 KiB red zone before running.
pub(super) const NATIVE_STACK_HEADROOM: usize = 128 * 1024;
/// The length from which a body's optimizer passes are polled between
/// (`Vm::optimize_polled`): a pass over a shorter one takes well under a
/// millisecond.
pub(crate) const POLLED_PASSES: usize = 1 << 16;
#[inline(never)]
pub(super) fn native_stack_room() -> bool {
    stacker::remaining_stack().is_some_and(|bytes| bytes >= NATIVE_STACK_HEADROOM)
}

/// What a compile signals when the native stack's bound is not known, so
/// that no segment can be grown with sense: an emergency, never a depth.
pub(super) const COMPILE_EXHAUSTED: &str = "native stack exhausted while compiling Lisp";
/// The deepest a form may nest where Romacs walks it on the native stack:
/// a datum becoming a form (`reader::grown_datum_form`, a level a step) and
/// the compiler (`Vm::expr`, `Vm::expr_value`, one call a step: a plain call
/// is a step a level, a form the compiler rewrites takes more). The same on
/// every thread, platform and build: this count decides, never the stack
/// left, which grows as a step needs (`compile_room`). Some 6 KiB a step in
/// a debug build: about 96 MiB of frames at the worst, on segments given
/// back as the walk returns (Windows commits each 2 MiB segment whole and
/// uses it to the red zone: about 128 MiB committed). The editor's 64 MiB evaluator took 11,584 levels of a call
/// before, and Windows's 1 MiB main thread 1,156.
pub(crate) const NESTING_LIMIT: usize = 16_384;
/// What a walk past `NESTING_LIMIT` signals.
pub(crate) const NESTING_EXCEEDED: &str = "source nesting limit exceeded";
/// Compile steps between two quit polls (`Vm::compile_poll`): some
/// milliseconds of compiling even in a debug build.
const COMPILE_POLL_STEPS: u32 = 1024;
/// The room a compile keeps before each step over a form, and the segment it
/// grows by when less is left: the reader's, which are the evaluator's nested
/// callbacks' (`threaded_lend`).
const COMPILE_RED_ZONE: usize = 512 * 1024;
const COMPILE_SEGMENT: usize = 2 * 1024 * 1024;

thread_local! {
    /// The compile steps open on this thread: a compile begun inside another
    /// (a macro's expander compiling) counts on from it, as its frames sit
    /// on the same stack. Kept per thread, as the stack is.
    static COMPILE_STEPS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Compile steps left before the next quit poll, on this thread.
    static COMPILE_POLL: std::cell::Cell<u32> = const { std::cell::Cell::new(COMPILE_POLL_STEPS) };
    /// Whether a compile on this thread runs inside `Vm::quittable_compile`.
    static QUITTABLE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// Whether a quit stopped that compile (`Vm::compile_poll`,
    /// `Vm::datum_stop_due`): what it fails with passes the places that defer
    /// a failed form to its reach (`compile_stopped`).
    static STOPPED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Whether a quit stopped the compile running on this thread.
pub(crate) fn compile_stopped() -> bool {
    STOPPED.get()
}

/// The outer compile's `QUITTABLE` and `STOPPED`, given back however the
/// inner one ends, a caught panic included (`Vm::catching`).
struct Flags(bool, bool);

impl Drop for Flags {
    fn drop(&mut self) {
        QUITTABLE.set(self.0);
        STOPPED.set(self.1);
    }
}

/// Whether a compile step is due to poll for quit: one in
/// `COMPILE_POLL_STEPS`, whatever the form's depth or width (each operand
/// of a wide form is a step).
#[inline]
fn compile_poll_due() -> bool {
    let left = COMPILE_POLL.get();
    if left > 1 { COMPILE_POLL.set(left - 1); return false; }
    COMPILE_POLL.set(COMPILE_POLL_STEPS);
    true
}

/// One open compile step: the count it took is given back when it drops,
/// unwinding too.
pub(crate) struct Step(usize);
impl Drop for Step {
    fn drop(&mut self) {
        COMPILE_STEPS.set(self.0);
    }
}

/// Open a compile step, or refuse past `NESTING_LIMIT`.
#[inline]
pub(crate) fn compile_step_open() -> Result<Step> {
    let open = COMPILE_STEPS.get();
    if open >= NESTING_LIMIT {
        return Err(NESTING_EXCEEDED.into());
    }
    COMPILE_STEPS.set(open + 1);
    Ok(Step(open))
}

/// Whether a compile step can run in place: more than the red zone is left.
/// Most steps can, and run with no frame of `compile_step`'s.
#[inline(never)]
pub(super) fn compile_room() -> bool {
    stacker::remaining_stack().is_some_and(|room| room >= COMPILE_RED_ZONE)
}

/// RUN, a compile step `compile_room` refused to run in place, on a new
/// segment. Its depth is bounded by `NESTING_LIMIT`, counted before it, so
/// the segments are too. Only a stack whose bound is unknown refuses.
/// Growing enters no Lisp and collects nothing.
#[cold]
#[inline(never)]
pub(super) fn compile_step<T>(run: impl FnOnce() -> Result<T>) -> Result<T> {
    if stacker::remaining_stack().is_none() {
        return Err(COMPILE_EXHAUSTED.into());
    }
    stacker::grow(COMPILE_SEGMENT, run)
}

/// The room a walk over a form's tree (a clone, a literal) keeps before each
/// level: a level's frame is a few KiB at most, and a smaller zone than a
/// compile step's grows less often at a form that is wide where room is short.
const TREE_RED_ZONE: usize = 128 * 1024;

/// RUN, one level of a walk over a form's tree (a form's clone, `literal`),
/// with `TREE_RED_ZONE` free: grown when less is left, by the compile's
/// segment. A tree is finite and is no Lisp, so the walk ends by itself, in
/// stack its own depth bounds (`NESTING_LIMIT`, where the tree came from a
/// datum): it counts nothing and never refuses. Its callers walk leaves in
/// place.
pub(crate) fn grown<T>(run: impl FnOnce() -> T) -> T {
    stacker::maybe_grow(TREE_RED_ZONE, COMPILE_SEGMENT, run)
}

/// The current native stack pointer, read without a call so the threaded
/// handlers keep their sibling calls.
#[inline]
pub(super) fn stack_pointer() -> usize {
    let sp: usize;
    // SAFETY: the instruction copies the stack pointer into a register and
    // touches no memory, stack or flags, as its options declare.
    // UNSAFE(inline asm: no crate reads the stack pointer without a call)
    #[cfg(target_arch = "x86_64")]
    unsafe { std::arch::asm!("mov {}, rsp", out(reg) sp, options(nomem, nostack, preserves_flags)) };
    // SAFETY: as above, on aarch64.
    // UNSAFE(inline asm: no crate reads the stack pointer without a call)
    #[cfg(target_arch = "aarch64")]
    unsafe { std::arch::asm!("mov {}, sp", out(reg) sp, options(nomem, nostack, preserves_flags)) };
    #[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
    { sp = stacker::remaining_stack().map_or(0, |r| r.saturating_add(NATIVE_STACK_HEADROOM)) };
    sp
}

/// The address below which fewer than `NATIVE_STACK_HEADROOM` bytes remain on
/// the current stack segment; `usize::MAX` (refuse) when the bound is unknown.
/// Valid for the segment it is computed on: each engine computes its own.
pub(super) fn native_stack_floor() -> usize {
    #[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
    { stacker::remaining_stack().map_or(usize::MAX, |rem| stack_pointer().saturating_sub(rem).saturating_add(NATIVE_STACK_HEADROOM)) }
    #[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
    { NATIVE_STACK_HEADROOM.saturating_mul(2) }
}
/// `native_stack_floor` from ROOM, what `stacker::remaining_stack` read just
/// now on this segment.
pub(super) fn native_stack_floor_from(room: usize) -> usize {
    #[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
    { stack_pointer().saturating_sub(room).saturating_add(NATIVE_STACK_HEADROOM) }
    #[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
    { let _ = room; NATIVE_STACK_HEADROOM.saturating_mul(2) }
}

impl Vm {
    /// `literal` of an element of a form it converts, as a quoted constant or
    /// a lambda's held body is converted whole: a list or vector a level of
    /// the walk (`grown`), a leaf in place.
    pub(super) fn literal_step(&mut self, f: &Form) -> Result<Value> {
        if f.is_leaf() { self.literal(f) } else { grown(|| self.literal(f)) }
    }
    /// `expr` of F, a form the compiler made for this step (an expansion, a
    /// rewrite, a datum's tree, a call it built), then F dropped, by a loop
    /// as every form drops (`Drop for Form`): a form the compiler made can
    /// nest as deep as the compile allows, and a refusal returns through
    /// every step with little room left.
    pub(crate) fn expr_owned(&mut self, b: &mut Builder, f: Form) -> Result<usize> {
        self.expr(b, &f)
    }
    /// GNU's `maybe_quit` in a compile, at a step `compile_poll_due` names.
    /// Inside a scope `quittable_compile` granted, a quit stops the compile
    /// at once, its escape pending (`compile_stopped`); outside one it only
    /// answers inspections. It collects nothing and runs no Lisp, so the
    /// collection a compile holds stays held.
    #[inline]
    pub(crate) fn compile_poll(&mut self) -> Result<()> {
        if !compile_poll_due() { return Ok(()); }
        self.compile_poll_now()
    }

    /// `compile_poll` now, whatever the count: between a body's steps and
    /// the passes that finish it, each a walk of the whole body.
    pub(crate) fn compile_poll_now(&mut self) -> Result<()> {
        let polled = self.native_poll_text();
        if polled.is_err() && QUITTABLE.get() { STOPPED.set(true); }
        polled
    }

    /// `ir::optimize`, polling after each pass, each a walk of the whole body:
    /// a body of millions of operations takes a few, some 100 ms each in an
    /// optimized build. For a body of `POLLED_PASSES` operations or more;
    /// `optimize` then makes one pass more, finding nothing, which a shorter
    /// body does not pay.
    pub(crate) fn optimize_polled(&mut self, mut code: Vec<super::Op>, sites: &[Vec<usize>], regs: usize) -> Result<Vec<super::Op>> {
        loop {
            let pass = crate::ir::optimize_pass(code, sites, regs);
            // Before the next pass, and before `optimize`'s last.
            self.compile_poll_now()?;
            match pass {
                Ok(next) => code = next,
                Err(done) => return Ok(done),
            }
        }
    }

    /// `compile_poll` for a walk that only reads the VM (a datum's
    /// conversion to a form): whether a quit is due inside a quittable
    /// compile, the stop then marked for `quittable_compile` to take.
    pub(crate) fn datum_stop_due(&self) -> bool {
        let due = QUITTABLE.get() && compile_poll_due() && self.native_stop_due();
        if due { STOPPED.set(true); }
        due
    }

    /// BODY, a compile that an entry able to raise its escape runs (`eval`,
    /// a lazy body's first call, the loader), in a quit scope: a quit may
    /// stop it (`compile_poll`, `datum_stop_due`). A stopped compile's
    /// failure has its escape pending: the poll's, the one a probe saw (taken
    /// here), or the quit itself when what passed the failure on took it.
    pub(crate) fn quittable_compile<T>(&mut self, body: impl FnOnce(&mut Self) -> Result<T>) -> Result<T> {
        let outer = Flags(QUITTABLE.replace(true), STOPPED.replace(false));
        let result = self.inside_quit_scope(body);
        let stopped = STOPPED.get();
        drop(outer);
        if stopped && result.is_err() && self.mutator.propagated_escape.is_none()
            && self.inside_quit_scope(Self::native_poll_text).is_ok()
        {
            let quit = self.intern("quit");
            self.mutator.propagated_escape = Some(crate::threaded::Escape::Signal(quit, Value::NIL));
            self.mutator.propagated_escape_hooked = false;
        }
        result
    }

    /// `expr_inner` of F as a step `compile_room` refused to run in place,
    /// its closure out of `expr`'s frame, which every level of a compile holds.
    #[inline(never)]
    pub(crate) fn expr_stepped(&mut self, b: &mut Builder, f: &Form) -> Result<usize> {
        compile_step(|| self.expr_inner(b, f))
    }
    /// `expr_datum` of VALUE as such a step, as `expr_stepped` for `expr_value`.
    #[inline(never)]
    pub(crate) fn expr_datum_stepped(&mut self, b: &mut Builder, value: Value) -> Result<usize> {
        compile_step(|| self.expr_datum(b, value))
    }
    /// The current buffer's object index and its local value of
    /// `max-lisp-eval-depth`, if it has one: GNU swaps that binding into the
    /// C variable at set-buffer, so evaluation reads it.
    fn eval_limit_local(&self) -> Option<crate::variable_runtime::LocalEntry> {
        let symbol = self.forwarded.eval_limit_symbol;
        if symbol == usize::MAX {
            return None;
        }
        let buffer = self.buffer_cell().object_index_if()?;
        self.objects.local_entry(buffer, symbol)
    }
    /// `max-lisp-eval-depth` as evaluation reads it: the current buffer's
    /// binding (its local one, else the C storage).
    pub(super) fn eval_limit(&mut self) -> i64 {
        match self.eval_limit_local() {
            Some(local) => self.objects.local_value(local).integer_value().unwrap_or(0),
            None => self.forwarded.eval_limit(),
        }
    }
    fn set_eval_limit(&mut self, limit: i64) {
        match self.eval_limit_local() {
            Some(local) => self.objects.set_local(local, self.forwarded.eval_limit_symbol, Value::expect_fixnum(limit)),
            None => self.forwarded.set_integer(MAX_DEPTH, limit),
        }
    }
    /// GNU eval.c:2604-2609: limits below 100 are raised, not merely read as 100.
    pub(super) fn eval_depth_limit(&mut self) -> usize {
        let old = self.eval_limit();
        let limit = usize::try_from(old).unwrap_or(0);
        if old < 100 && self.mutator.eval_depth > limit {
            self.set_eval_limit(100);
            return 100;
        }
        limit
    }

    /// Check an already incremented depth; entry/exit ownership stays with the engine.
    #[inline]
    pub(super) fn check_eval_depth(&mut self) -> Result<()> {
        // The common case inline, as `threaded::depth_room`: a global limit
        // of 100 or more, not exceeded, which `eval_depth_limit` would leave
        // as it is. Every call from Rust checks it.
        if self.forwarded.eval_limit_symbol == usize::MAX {
            let limit = self.forwarded.eval_limit();
            if limit >= 100 && usize::try_from(limit).is_ok_and(|limit| self.mutator.eval_depth <= limit) {
                return Ok(());
            }
        }
        self.check_eval_depth_cold()
    }

    /// `check_eval_depth` past its inline case: a buffer-local limit, or a
    /// limit under 100 or exceeded.
    #[cold]
    #[inline(never)]
    fn check_eval_depth_cold(&mut self) -> Result<()> {
        if self.mutator.eval_depth > self.eval_depth_limit() {
            Err("excessive-lisp-nesting".into())
        } else {
            Ok(())
        }
    }

    /// GNU eval.c:266-276. The returned integer is the unwind token: callers
    /// must restore it on every exit, in LIFO order. No Lisp call site exists
    /// yet for debugger/handler-bind; signal-hook-function borrows twenty.
    pub(super) fn max_ensure_room(&mut self, room: i64) -> Option<i64> {
        let depth = i64::try_from(self.mutator.eval_depth).unwrap_or(i64::MAX);
        let sum = depth.checked_add(room).unwrap_or(i64::MAX);
        let old = self.eval_limit();
        let reserve = self.forwarded.integer(RESERVE);
        // Widen the difference: a negative user limit must not wrap before
        // the minimum with the (bounded) reserve has been taken.
        let diff = (i128::from(sum) - i128::from(old)).min(i128::from(reserve));
        if diff <= 0 {
            return None;
        }
        let diff = i64::try_from(diff).expect("positive difference bounded by reserve");
        self.set_eval_limit(old + diff);
        self.forwarded.set_integer(RESERVE, reserve - diff);
        Some(old)
    }

    /// GNU eval.c:255-260: return CURRENT max minus saved max to CURRENT
    /// reserve; do not restore a saved pair (Lisp may have changed either).
    pub(super) fn restore_stack_limits(&mut self, old_depth: i64) {
        let current = self.eval_limit();
        let reserve = self.forwarded.integer(RESERVE);
        let restored = i128::from(reserve) + i128::from(current) - i128::from(old_depth);
        let restored = i64::try_from(restored).expect("restored eval reserve fits intmax_t");
        self.forwarded.set_integer(RESERVE, restored);
        self.set_eval_limit(old_depth);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::forwarded;

    /// A compile poll stops a compile wherever its countdown stands when the
    /// quit comes: swept over the countdown's phase, each stop leaves no
    /// step counted, the flag down and the quit pending, and the same form
    /// compiles and runs after.
    #[test]
    fn a_compile_stopped_at_any_poll_counts_nothing_after() {
        let mut vm = Vm::new();
        vm.enter_busy();
        let sum = || Form::List(vec![Form::Sym("+".into()), Form::Int(1), Form::Int(2)]);
        let wide = Form::List(std::iter::once(Form::Sym("progn".into())).chain((0..5000).map(|_| sum())).collect());
        let holds = vm.mutator.gc_holds;
        for phase in (1..=COMPILE_POLL_STEPS).step_by(97) {
            COMPILE_POLL.set(phase);
            assert!(vm.mutator.quit.interrupt(), "a busy VM takes the press");
            assert!(vm.quittable_compile(|vm| vm.compile(&wide)).is_err(), "phase {phase}");
            assert_eq!(COMPILE_STEPS.get(), 0, "phase {phase}");
            assert!(!compile_stopped(), "phase {phase}");
            assert_eq!(vm.mutator.gc_holds, holds, "phase {phase}");
            assert!(matches!(vm.mutator.propagated_escape.take(), Some(crate::threaded::Escape::Signal(..))), "phase {phase}");
        }
        let compiled = vm.quittable_compile(|vm| vm.compile(&wide));
        assert_eq!(compiled.and_then(|f| vm.execute_raw(f)).map(|v| vm.display(v).unwrap()).as_deref(), Ok("3"));
    }

    /// A compile on a small thread (256 KiB; Windows's main thread has
    /// 1 MiB), called from Rust so that no engine grows the stack first: a
    /// form 250 levels deep compiles and runs on grown segments (`expr`); a
    /// constant quoted 20,000 deep, more than one segment holds in any build,
    /// converts (`literal`), and a form that deep clones (`Form::clone`); a
    /// datum compiled as it is (`expr_value`) that contains itself, or nests
    /// 100,000 deep, ends at the refusal past `NESTING_LIMIT` steps; an `or`
    /// chain 2,000 deep compiles, its levels steps a few each, and so does a
    /// `cond` of 100,000 clauses, by a loop (`expr_wide`), which before were
    /// refused. After each refusal the count is back: the deep form compiles
    /// again, and so does a small one. A compile entered with less than the
    /// headroom left runs on a segment of its own (`tests/eval_depth.rs`
    /// holds that too).
    #[test]
    fn compile_grows_within_its_bound_on_a_small_thread() {
        let seen = std::thread::Builder::new().stack_size(256 << 10).spawn(|| {
            let mut vm = Vm::new();
            let nested = |n: usize| (0..n).fold(Form::Int(0), |inner, _| Form::List(vec![Form::Sym("+".into()), Form::Int(1), inner]));
            let ran = |vm: &mut Vm, compiled: Result<usize>| match compiled.and_then(|f| vm.execute_raw(f)) {
                Ok(value) => {
                    let (mut value, mut depth) = (value, 0);
                    while let Some((car, _)) = vm.cons_pair_if(value) {
                        (value, depth) = (car, depth + 1);
                    }
                    if depth > 0 { depth.to_string() } else { vm.display(value).unwrap() }
                }
                Err(e) => format!("VM-ERROR {e}"),
            };
            let compiled = vm.compile(&nested(250));
            let mut seen = vec![ran(&mut vm, compiled)];
            let quoted = Form::List(vec![Form::Sym("quote".into()), (0..20_000).fold(Form::Int(0), |inner, _| Form::List(vec![inner]))]);
            let compiled = vm.compile(&quoted);
            seen.push(ran(&mut vm, compiled));
            let copy = quoted.clone();
            let (mut form, mut depth) = (&copy, 0);
            while let Form::List(items) = form {
                (form, depth) = (items.last().unwrap(), depth + 1);
            }
            seen.push(depth.to_string());
            drop(quoted);
            drop(copy);
            let (cycle, _) = vm.read_source_raw("#1=(+ 1 #1#)").unwrap().unwrap();
            let compiled = vm.compile_request(crate::node::Node::V(cycle)).map(|(f, _)| f);
            seen.push(ran(&mut vm, compiled));
            let compiled = vm.compile(&nested(250));
            seen.push(ran(&mut vm, compiled));
            let (plus, one) = (vm.intern("+"), Value::integer(1).unwrap());
            let deep = (0..100_000).fold(Value::integer(0).unwrap(), |inner, _| {
                let tail = vm.alloc_cons(inner, Value::NIL);
                let tail = vm.alloc_cons(one, tail);
                vm.alloc_cons(plus, tail)
            });
            let compiled = vm.compile_request(crate::node::Node::V(deep)).map(|(f, _)| f);
            seen.push(ran(&mut vm, compiled));
            for n in [250, 5] {
                let compiled = vm.compile(&nested(n));
                seen.push(ran(&mut vm, compiled));
            }
            let or = (0..2000).fold(Form::Int(7), |inner, _| Form::List(vec![Form::Sym("or".into()), Form::Sym("nil".into()), inner]));
            let compiled = vm.compile(&or);
            seen.push(ran(&mut vm, compiled));
            drop(or);
            let clauses = (0..100_000).map(|_| Form::List(vec![Form::Sym("nil".into()), Form::Int(1)]));
            let cond = Form::List(std::iter::once(Form::Sym("cond".into())).chain(clauses).collect());
            let compiled = vm.compile(&cond);
            seen.push(ran(&mut vm, compiled));
            let compiled = compiled_low(&mut vm);
            seen.push(ran(&mut vm, compiled));
            let compiled = vm.compile(&nested(5));
            seen.push(ran(&mut vm, compiled));
            seen
        }).unwrap().join().unwrap();
        let refused = format!("VM-ERROR {NESTING_EXCEEDED}");
        assert_eq!(seen, ["250", "20000", "20001", &refused, "250", &refused, "250", "5", "7", "nil", "42", "5"]);
    }

    /// The steps a form took come back when it returns: on a small thread
    /// (256 KiB), two forms side by side, each nested three quarters as deep
    /// as one compile takes (found by search, so whatever a level's steps),
    /// both compile; twice that depth does not. Were the first form's steps
    /// not given back, the second would have a quarter of them, and refuse.
    #[test]
    fn a_steps_count_comes_back_when_it_returns() {
        let (deep, both, twice) = std::thread::Builder::new().stack_size(256 << 10).spawn(|| {
            let mut vm = Vm::new();
            let (mut low, mut high) = (64, 128);
            while high < 1 << 20 && compiles(&mut vm, high) {
                (low, high) = (high, high * 2);
            }
            while high - low > low / 16 {
                let middle = (low + high) / 2;
                if compiles(&mut vm, middle) { low = middle } else { high = middle }
            }
            let deep = low * 3 / 4;
            let pair = Form::List(vec![Form::Sym("progn".into()), plus_chain(deep), plus_chain(deep)]);
            let both = vm.compile(&pair).and_then(|f| vm.execute_raw(f)).and_then(|value| vm.display(value));
            drop(pair);
            (deep, both, compiles(&mut vm, 2 * deep))
        }).unwrap().join().unwrap();
        assert_eq!((both, twice), (Ok(deep.to_string()), false));
    }

    /// (+ 1 (+ 1 ... 0)), N levels.
    fn plus_chain(n: usize) -> Form {
        (0..n).fold(Form::Int(0), |inner, _| Form::List(vec![Form::Sym("+".into()), Form::Int(1), inner]))
    }

    /// Whether `plus_chain` N compiles.
    fn compiles(vm: &mut Vm, n: usize) -> bool {
        let form = plus_chain(n);
        vm.compile(&form).is_ok()
    }

    /// A step refused past `NESTING_LIMIT` leaves the count as it was, and an
    /// open step gives its count back when it drops, unwinding too.
    #[test]
    fn a_refused_step_keeps_the_count() {
        COMPILE_STEPS.set(NESTING_LIMIT - 1);
        let last = compile_step_open();
        assert!(last.is_ok());
        assert_eq!(compile_step_open().err(), Some(NESTING_EXCEEDED.into()));
        assert_eq!(COMPILE_STEPS.get(), NESTING_LIMIT);
        drop(last);
        assert_eq!(COMPILE_STEPS.get(), NESTING_LIMIT - 1);
        let unwound = std::panic::catch_unwind(|| {
            let _step = compile_step_open();
            panic!("unwinding through an open step");
        });
        assert!(unwound.is_err());
        assert_eq!(COMPILE_STEPS.get(), NESTING_LIMIT - 1);
        COMPILE_STEPS.set(0);
    }

    /// `compile` of 42 called with less than the headroom left, below a
    /// recursion of 16 KiB frames.
    #[inline(never)]
    fn compiled_low(vm: &mut Vm) -> Result<usize> {
        let mut ballast = [0u8; 16 * 1024];
        std::hint::black_box(&mut ballast);
        let low = stacker::remaining_stack().is_some_and(|room| room <= 96 * 1024);
        let compiled = if low { vm.compile(&Form::Int(42)) } else { compiled_low(vm) };
        std::hint::black_box(&ballast);
        compiled
    }

    fn number(vm: &mut Vm, name: &str) -> i64 {
        let slot = vm.slot(name);
        let fwd = vm.forwarding(slot).expect("forwarded depth integer");
        vm.forwarded_value(fwd).unwrap().integer_value().unwrap()
    }

    fn limits(vm: &mut Vm, max: i64, reserve: i64) {
        vm.forwarded.set_integer(MAX_DEPTH, max);
        vm.forwarded.set_integer(RESERVE, reserve);
    }

    #[test]
    fn forwarded_defaults_and_integer_contract() {
        let mut vm = Vm::new();
        for (name, expected) in [
            ("max-lisp-eval-depth", 1600),
            ("lisp-eval-depth-reserve", 200),
        ] {
            let slot = vm.slot(name);
            assert!(
                matches!(vm.forwarding(slot), Some(forwarded::Fwd::Int(_))),
                "DEPTH_FORWARDED: {name}"
            );
            assert_eq!(number(&mut vm, name), expected, "DEPTH_DEFAULT: {name}");
            let value = vm
                .eval_source_raw(&format!(
                    "(condition-case e (setq {name} 'bad) (wrong-type-argument (car e)))"
                ))
                .unwrap();
            assert_eq!(vm.display(value).unwrap(), "wrong-type-argument", "DEPTH_INTEGER_TYPE: {name}");
            let value = vm
                .eval_source_raw(&format!("(let (({name} 321)) {name})"))
                .unwrap();
            assert_eq!(value.integer_value(), Some(321), "DEPTH_LET_BINDS: {name}");
            assert_eq!(number(&mut vm, name), expected, "DEPTH_LET_RESTORES: {name}");
        }
        assert_eq!(vm.mutator.eval_depth, 0);
    }

    #[test]
    fn limit_clamps_and_checks_strict_boundary() {
        let mut vm = Vm::new();
        limits(&mut vm, -2, 200);
        assert_eq!(vm.eval_depth_limit(), 0);
        assert_eq!(number(&mut vm, MAX_DEPTH), -2);
        vm.mutator.eval_depth = 99;
        assert_eq!(vm.eval_depth_limit(), 100, "DEPTH_CLAMP");
        assert_eq!(number(&mut vm, "max-lisp-eval-depth"), 100);
        vm.mutator.eval_depth = 100;
        assert!(vm.check_eval_depth().is_ok(), "DEPTH_BOUNDARY_INCLUSIVE");
        vm.mutator.eval_depth = 101;
        assert!(vm.check_eval_depth().is_err(), "DEPTH_BOUNDARY");
    }

    /// The check's fast path (a limit of 100 or more, not exceeded) reads a
    /// buffer-local limit, and leaves a limit below 100 to GNU's raise, which
    /// happens only once the depth exceeds it.
    #[test]
    fn check_reads_a_buffer_local_limit_and_raises_only_past_a_low_one() {
        let mut vm = Vm::new();
        vm.eval_source_raw("(set (make-local-variable 'max-lisp-eval-depth) 150)").unwrap();
        vm.mutator.eval_depth = 150;
        assert!(vm.check_eval_depth().is_ok(), "LOCAL_BOUNDARY_INCLUSIVE");
        vm.mutator.eval_depth = 151;
        assert!(vm.check_eval_depth().is_err(), "LOCAL_LIMIT");
        let mut vm = Vm::new();
        limits(&mut vm, 50, 200);
        vm.mutator.eval_depth = 50;
        assert!(vm.check_eval_depth().is_ok(), "LOW_LIMIT_NOT_EXCEEDED");
        assert_eq!(number(&mut vm, "max-lisp-eval-depth"), 50, "LOW_LIMIT_KEPT");
        vm.mutator.eval_depth = 51;
        assert!(vm.check_eval_depth().is_ok(), "LOW_LIMIT_RAISED");
        assert_eq!(number(&mut vm, "max-lisp-eval-depth"), 100, "LOW_LIMIT_RAISED_TO_100");
    }

    #[test]
    fn reserve_borrow_and_exact_restoration_arithmetic() {
        let mut vm = Vm::new();
        limits(&mut vm, 1600, 200);
        vm.mutator.eval_depth = 1590;
        let old = vm.max_ensure_room(50).expect("DEPTH_RESERVE_BORROW");
        assert_eq!(old, 1600, "DEPTH_RESERVE_TOKEN");
        assert_eq!(number(&mut vm, "max-lisp-eval-depth"), 1640, "DEPTH_RESERVE_RAISED");
        assert_eq!(number(&mut vm, "lisp-eval-depth-reserve"), 160, "DEPTH_RESERVE_TAKEN");
        // GNU restores from CURRENT values, not a snapshot of both globals.
        limits(&mut vm, 1660, 123);
        vm.restore_stack_limits(old);
        assert_eq!(
            number(&mut vm, "max-lisp-eval-depth"),
            1600,
            "DEPTH_RESTORE"
        );
        assert_eq!(number(&mut vm, "lisp-eval-depth-reserve"), 183, "DEPTH_RESTORE_RESERVE_FROM_CURRENT");
    }

    #[test]
    fn reserve_caps_noops_and_nested_tokens() {
        let mut vm = Vm::new();
        limits(&mut vm, 1600, 200);
        vm.mutator.eval_depth = 1500;
        assert_eq!(vm.max_ensure_room(50), None, "DEPTH_RESERVE_NOOP");
        vm.mutator.eval_depth = 1590;
        let outer = vm.max_ensure_room(50).expect("DEPTH_RESERVE_NESTED");
        let inner = vm.max_ensure_room(1000).unwrap();
        assert_eq!(number(&mut vm, "max-lisp-eval-depth"), 1800, "DEPTH_RESERVE_CAPPED");
        assert_eq!(number(&mut vm, "lisp-eval-depth-reserve"), 0, "DEPTH_RESERVE_EXHAUSTED");
        assert_eq!(vm.max_ensure_room(1000), None, "DEPTH_RESERVE_EMPTY_NOOP");
        vm.restore_stack_limits(inner);
        vm.restore_stack_limits(outer);
        assert_eq!(number(&mut vm, "max-lisp-eval-depth"), 1600, "DEPTH_NESTED_RESTORE_MAX");
        assert_eq!(number(&mut vm, "lisp-eval-depth-reserve"), 200, "DEPTH_NESTED_RESTORE_RESERVE");
        limits(&mut vm, 1600, -5);
        assert_eq!(vm.max_ensure_room(1000), None, "DEPTH_NEGATIVE_RESERVE_NOOP");
    }

    #[test]
    fn reserve_checked_sum_overflow_saturates_before_borrow() {
        let mut vm = Vm::new();
        limits(&mut vm, 1600, 200);
        vm.mutator.eval_depth = usize::MAX;
        let old = vm
            .max_ensure_room(i64::MAX)
            .expect("DEPTH_RESERVE_OVERFLOW");
        assert_eq!(number(&mut vm, "max-lisp-eval-depth"), 1800, "DEPTH_OVERFLOW_CAPPED");
        assert_eq!(number(&mut vm, "lisp-eval-depth-reserve"), 0, "DEPTH_OVERFLOW_TAKEN");
        vm.restore_stack_limits(old);
        assert_eq!(number(&mut vm, "max-lisp-eval-depth"), 1600);
        assert_eq!(number(&mut vm, "lisp-eval-depth-reserve"), 200);
    }
}
