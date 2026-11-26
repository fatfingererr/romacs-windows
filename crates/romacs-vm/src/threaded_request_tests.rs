//! A call from Rust into Lisp (`Vm::reader_call`, which every request,
//! watcher, `safe_call` and hook run from Rust reaches) against the same call
//! from Lisp: what it costs, and that a call through a symbol always runs the
//! symbol's current definition. Costs are this thread's instructions; a
//! machine without the counter fails, never passes unmeasured.
use super::*;

const N: usize = 20_000;

fn instructions(run: impl FnOnce()) -> u64 {
    let before = crate::host::thread_instructions().expect("an instruction counter");
    run();
    crate::host::thread_instructions().expect("an instruction counter") - before
}

/// Instructions per iteration of `(while (< n N) BODY (setq n (1+ n)))`, BINDINGS
/// bound around it, warmed once.
fn per_iteration(vm: &mut Vm, bindings: &str, body: &str) -> f64 {
    let source = format!("(let ((n 0) {bindings}) (while (< n {N}) {body} (setq n (1+ n))))");
    let function = vm.compile_source(&source).unwrap();
    vm.execute_raw(function).unwrap();
    instructions(|| {
        vm.execute_raw(function).unwrap();
    }) as f64
        / N as f64
}

fn vm_with(source: &str) -> Vm {
    let mut vm = Vm::new();
    // A direct call of a body this small would be evaluated in place.
    vm.disable_inline = true;
    vm.eval_source_raw(source).unwrap();
    vm
}

/// The bar of R1 (`command-loop` lane): a call from Rust costs at most 4
/// direct calls from Lisp of the same function, each entering its frame
/// (inlining is off). It cost 6.4 before (2,885 instructions against 452, a
/// non-incremental gate build): the bar is that call cut by 38%, R1's target.
#[test]
fn a_call_from_rust_costs_at_most_four_direct_calls() {
    let mut vm = vm_with("(defun rq-f0 () nil)");
    let direct = per_iteration(&mut vm, "", "(rq-f0)") - per_iteration(&mut vm, "", "nil");
    let f = vm.intern("rq-f0");
    for _ in 0..10 {
        vm.reader_call(f, &[]).unwrap();
    }
    let request = instructions(|| {
        for _ in 0..N {
            vm.reader_call(f, &[]).unwrap();
        }
    }) as f64
        / N as f64;
    assert!(request <= 4.0 * direct, "a call from Rust costs {request:.0} instructions, {:.1} direct calls ({direct:.0})", request / direct);
}

/// A `funcall' of a symbol resolves it once per definition, not per call: it
/// costs about what a `funcall' of the function itself does.
#[test]
fn a_funcall_of_a_symbol_costs_what_one_of_its_function_does() {
    let mut vm = vm_with("(defun rq-f0 () nil)");
    let symbol = per_iteration(&mut vm, "(f 'rq-f0)", "(funcall f)");
    let function = per_iteration(&mut vm, "(f (symbol-function 'rq-f0))", "(funcall f)");
    assert!(symbol <= 1.1 * function, "a funcall of a symbol costs {symbol:.0}, of its function {function:.0}");
}

/// One call site, reached again after each change of the symbol's function
/// cell, runs the definition the cell holds then.
#[test]
fn a_funcall_of_a_symbol_follows_its_function_cell() {
    let mut vm = vm_with(
        "(defun rq-a () 'a) (defun rq-b () 'b) (defun rq-call (f) (funcall f))
         (defun rq-run ()
           (let ((out nil))
             (fset 'rq-x #'rq-a) (push (rq-call 'rq-x) out) (push (rq-call 'rq-x) out) (push (rq-call 'rq-x) out)
             (fset 'rq-x #'rq-b) (push (rq-call 'rq-x) out) (push (rq-call 'rq-x) out)
             (fset 'rq-x 'rq-a) (push (rq-call 'rq-x) out)
             (fset 'rq-x (let ((k 'captured)) (lambda () k))) (push (rq-call 'rq-x) out)
             (fset 'rq-x (lambda (&rest r) (cons 'rest r))) (push (rq-call 'rq-x) out)
             (fset 'rq-x #'point-min) (push (rq-call 'rq-x) out)
             (defalias 'rq-x #'rq-b) (push (rq-call 'rq-x) out)
             (fmakunbound 'rq-x) (push (condition-case err (rq-call 'rq-x) (error (car err))) out)
             (defmacro rq-x () ''macro) (push (condition-case err (rq-call 'rq-x) (error (car err))) out)
             (fset 'rq-x #'rq-a) (push (rq-call 'rq-x) out)
             (nreverse out)))",
    );
    let function = vm.compile_source("(rq-run)").unwrap();
    let value = vm.execute_raw(function).unwrap();
    assert_eq!(
        vm.display(value).unwrap(),
        "(a a a b b a captured (rest) 1 b void-function invalid-function a)"
    );
}

/// Inside a call from Rust, and inside a `funcall' of a symbol from Lisp, the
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
