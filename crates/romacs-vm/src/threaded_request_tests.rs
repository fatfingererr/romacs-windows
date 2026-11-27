//! A call from Rust into Lisp (`Vm::reader_call`, which every request,
//! watcher, `safe_call` and hook run from Rust reaches) against the same call
//! from Lisp: what it costs, and that a call through a symbol always runs the
//! symbol's current definition. Costs are this thread's instructions; a
//! machine without the counter fails, never passes unmeasured.
use super::*;

const N: u32 = 20_000;

/// This thread's instructions for RUN, which does something N times, per time.
#[expect(clippy::cast_precision_loss, reason = "a count far below 2^52")]
fn per_time(run: impl FnOnce()) -> f64 {
    let before = crate::host::thread_instructions().expect("an instruction counter");
    run();
    let total = crate::host::thread_instructions().expect("an instruction counter") - before;
    total as f64 / f64::from(N)
}

/// Instructions per iteration of `(while (< n N) BODY (setq n (1+ n)))`, BINDINGS
/// bound around it, warmed once.
fn per_iteration(vm: &mut Vm, bindings: &str, body: &str) -> f64 {
    let source = format!("(let ((n 0) {bindings}) (while (< n {N}) {body} (setq n (1+ n))))");
    let function = vm.compile_source(&source).unwrap();
    vm.execute_raw(function).unwrap();
    per_time(|| {
        vm.execute_raw(function).unwrap();
    })
}

fn vm_with(source: &str) -> Vm {
    let mut vm = Vm::new();
    // A direct call of a body this small would be evaluated in place.
    vm.disable_inline = true;
    vm.eval_source_raw(source).unwrap();
    vm
}

/// A regression guard on R1 (`command-loop` lane): a call from Rust costs at
/// most 4.5 direct calls from Lisp of the same function, each entering its
/// frame (inlining is off). It cost 6.4 before R1 (2,885 instructions
/// against 452) and 4.39 after (1,986 against 452), both counted on
/// non-incremental gate builds, where this test runs
/// (`tools/lib/nonincremental_tests.txt`). R1's target was a cut of 38%; it
/// measured 35% (the request floor of an orchestration request, 3,658 to
/// 2,371), and the bar sits just above what it reached.
///
/// The gate runs it with glibc's defaults. This test binary's engine takes
/// its 768-byte frames buffer from glibc at every entry, so with
/// `glibc.malloc.tcache_count=0` it reads 5.37. The production editor's
/// request cost is allocator-independent (measured: 2,399 instructions a
/// request either way).
#[test]
#[cfg_attr(debug_assertions, ignore = "counts instructions of an optimized, non-incremental build")]
fn a_call_from_rust_costs_at_most_4_5_direct_calls() {
    let mut vm = vm_with("(defun rq-f0 () nil)");
    let direct = per_iteration(&mut vm, "", "(rq-f0)") - per_iteration(&mut vm, "", "nil");
    let f = vm.intern("rq-f0");
    for _ in 0..10 {
        vm.reader_call(f, &[]).unwrap();
    }
    let request = per_time(|| {
        for _ in 0..N {
            vm.reader_call(f, &[]).unwrap();
        }
    });
    eprintln!("a call from Rust: {request:.0} instructions, {:.2} direct calls ({direct:.0})", request / direct);
    assert!(request <= 4.5 * direct, "a call from Rust costs {request:.0} instructions, {:.1} direct calls ({direct:.0})", request / direct);
}

/// A `funcall` of a symbol resolves it once per definition, not per call: it
/// costs about what a `funcall` of the function itself does.
#[test]
#[cfg_attr(debug_assertions, ignore = "counts instructions of an optimized build")]
fn a_funcall_of_a_symbol_costs_what_one_of_its_function_does() {
    let mut vm = vm_with("(defun rq-f0 () nil)");
    let symbol = per_iteration(&mut vm, "(f 'rq-f0)", "(funcall f)");
    let function = per_iteration(&mut vm, "(f (symbol-function 'rq-f0))", "(funcall f)");
    assert!(symbol <= 1.1 * function, "a funcall of a symbol costs {symbol:.0}, of its function {function:.0}");
}

/// One call site, warmed on a closure the symbol's cell holds (three calls:
/// its function cached, the symbol remembered, the remembered entry taken),
/// then reached after each change of the cell, runs what the cell holds then.
/// (`#'f` is the symbol: each closure is taken with `symbol-function`.)
#[test]
fn a_funcall_of_a_symbol_follows_its_function_cell() {
    let mut vm = vm_with(
        "(defun rq-a () 'a) (defun rq-b () 'b) (defun rq-call (f) (funcall f))
         (defun rq-safe () (condition-case err (rq-call 'rq-x) (error (car err))))
         (defun rq-warm () (fset 'rq-x (symbol-function 'rq-a)) (list (rq-safe) (rq-safe) (rq-safe)))
         (defun rq-run ()
           (list (rq-warm)
                 (progn (fset 'rq-x (symbol-function 'rq-b)) (rq-safe)) (rq-warm)
                 (progn (fset 'rq-x 'rq-b) (rq-safe)) (rq-warm)
                 (progn (fset 'rq-x (let ((k 'captured)) (lambda () k))) (rq-safe)) (rq-warm)
                 (progn (fset 'rq-x (lambda (&rest r) (cons 'rest r))) (rq-safe)) (rq-warm)
                 (progn (fset 'rq-x (symbol-function 'point-min)) (rq-safe)) (rq-warm)
                 (progn (fmakunbound 'rq-x) (rq-safe)) (rq-warm)
                 (progn (fset 'rq-x (cons 'macro (symbol-function 'rq-b))) (rq-safe)) (rq-warm)))",
    );
    let function = vm.compile_source("(rq-run)").unwrap();
    let value = vm.execute_raw(function).unwrap();
    assert_eq!(
        vm.display(value).unwrap(),
        "((a a a) b (a a a) b (a a a) captured (a a a) (rest) (a a a) 1 (a a a) void-function (a a a) invalid-function (a a a))"
    );
}

/// Inside a call from Rust, and inside a `funcall` of a symbol from Lisp, the
/// backtrace names the called symbol.
#[test]
fn a_call_through_a_symbol_is_named_in_the_backtrace() {
    let mut vm = vm_with(
        "(defun rq-bt () (let (names) (mapbacktrace (lambda (_e fun _a _f) (push fun names))) names))
         (defun rq-call (f) (funcall f))",
    );
    let f = vm.intern("rq-bt");
    for _ in 0..3 {
        let from_rust = vm.reader_call(f, &[]).unwrap();
        let names = vm.display(from_rust).unwrap();
        assert!(names.contains("rq-bt"), "a call from Rust is named in the backtrace: {names}");
    }
    for _ in 0..3 {
        let function = vm.compile_source("(rq-call 'rq-bt)").unwrap();
        let from_lisp = vm.execute_raw(function).unwrap();
        let names = vm.display(from_lisp).unwrap();
        assert!(names.contains("rq-bt") && names.contains("rq-call"), "a funcall of a symbol is named in the backtrace: {names}");
    }
}

/// A call site that called a symbol of a private obarray does not keep it
/// alive: the collector reclaims it once nothing else holds it.
#[test]
fn a_call_site_does_not_keep_a_private_symbol_alive() {
    let mut vm = vm_with("(defun rq-call (f) (funcall f))");
    let function = vm.compile_source(
        "(let ((s (intern \"rq-private\" (obarray-make))))
           (fset s (lambda () 'private))
           (list (rq-call s) (rq-call s) (rq-call s)))",
    )
    .unwrap();
    let value = vm.execute_raw(function).unwrap();
    assert_eq!(vm.display(value).unwrap(), "(private private private)");
    vm.collect(&mut []);
    assert!(vm.obarray_symbol_names.is_empty(), "a call site keeps a dead private symbol alive");
}

/// A call from Rust at top level ends its nesting at once and leaves no
/// current program; a top-level run after it takes a spare and keeps it as
/// the current program, as before, where a collection keeps its code.
#[test]
fn a_top_level_run_after_a_call_from_rust_keeps_its_program() {
    let mut vm = vm_with("(defun rq-f0 () nil)");
    let f = vm.intern("rq-f0");
    vm.reader_call(f, &[]).unwrap();
    let function = vm.compile_source("(rq-f0)").unwrap();
    vm.execute_raw(function).unwrap();
    assert!(!vm.mutator_rest.execution.holds_nothing(), "a top-level run left its program among the spares");
}
