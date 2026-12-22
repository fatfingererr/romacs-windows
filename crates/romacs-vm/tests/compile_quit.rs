//! C-g while a form compiles (`Vm::compile_poll`): a quit that lands in the
//! compiler ends the compile as one that lands in running code ends the run
//! (quit_async.rs), whatever the form's width, depth or source (`eval`, a
//! lazy body's first call, a macro's expansion, the loader), and the same
//! runtime compiles and runs as before afterwards: no count left raised, no
//! function half published, no file's source cache spoiled.
use romacs_vm::{QuitSignal, Vm};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};
include!("support/eval_or_error.rs");

/// How soon after the press a compile ends, in this test build: the polls
/// come every 1,024 steps of the walk and of a datum's conversion, once
/// before the passes that finish a body and between a long body's optimizer
/// passes (each a walk of the whole body, a fraction of a second here for a
/// million operands); its lowering at the first call is not polled. An
/// optimized program's are some hundred times shorter.
const BOUND: Duration = Duration::from_millis(500);

/// A VM with the Lisp prelude, busy running a command, and the signal its
/// host's input thread holds.
fn busy_vm() -> (Vm, Arc<QuitSignal>) {
    let mut vm = Vm::new();
    vm.install_lisp_prelude().unwrap();
    let signal = Arc::new(QuitSignal::new());
    vm.share_quit_signal(signal.clone());
    vm.enter_busy();
    (vm, signal)
}

/// A file of this test's, removed however the test ends.
struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Scratch {
        let path = std::env::temp_dir().join(format!("compile-quit-{name}-{}", std::process::id()));
        let _ = std::fs::remove_file(&path);
        Scratch(path)
    }
    fn lisp(&self) -> String {
        format!("{:?}", self.0.display().to_string())
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// SOURCE's printed value, C-g pressed AFTER past the moment MARKER exists
/// (SOURCE writes it just before the work the press is for), and the time
/// from the press to the end.
fn quit_after(vm: &mut Vm, signal: &Arc<QuitSignal>, source: &str, marker: &Path, after: Duration) -> (String, Duration) {
    let (signal_, marker_) = (signal.clone(), marker.to_path_buf());
    let presser = std::thread::spawn(move || {
        let start = Instant::now();
        while !marker_.exists() {
            assert!(start.elapsed() < Duration::from_mins(1), "the work never began");
            std::thread::sleep(Duration::from_millis(1));
        }
        std::thread::sleep(after);
        assert!(signal_.interrupt(), "a busy evaluator takes the press");
        Instant::now()
    });
    let value = eval(vm, source);
    let ended = Instant::now();
    let sent_at = presser.join().unwrap();
    (value, ended.saturating_duration_since(sent_at))
}

/// WORK, a form that compiles for long, run under a handler for `quit`
/// once MARKER is written: `quit`, within `BOUND` of the press.
fn quits_while_compiling(vm: &mut Vm, signal: &Arc<QuitSignal>, name: &str, work: &str) {
    let marker = Scratch::new(name);
    let source = format!("(condition-case nil (progn (write-region \"\" nil {}) {work} 'done) (quit 'quit))", marker.lisp());
    let (value, latency) = quit_after(vm, signal, &source, &marker.0, Duration::from_millis(20));
    assert_eq!(value, "quit", "{work}");
    assert!(latency < BOUND, "{work}: ended {latency:?} after C-g");
}

/// A wide `progn`, `and`, `or` and `cond`, made before the press (a long
/// `make-list` is a primitive's loop, not the compile): every operand is a
/// compile step, and the poll comes every so many steps, not at a depth.
#[test]
fn wide_forms_quit_while_compiling() {
    let (mut vm, signal) = busy_vm();
    eval(&mut vm, "(defvar compile-quit-forms (list (cons 'progn (make-list 1000000 1)) (cons 'and (make-list 1000000 t)) \
                     (cons 'or (make-list 1000000 nil)) (cons 'cond (make-list 300000 '((eq 1 2) 1)))))");
    for (name, work) in [
        ("progn", "(eval (nth 0 compile-quit-forms))"),
        ("and", "(eval (nth 1 compile-quit-forms))"),
        ("or", "(eval (nth 2 compile-quit-forms))"),
        ("cond", "(eval (nth 3 compile-quit-forms))"),
    ] {
        quits_while_compiling(&mut vm, &signal, name, work);
    }
    assert_eq!(eval(&mut vm, "(eval (cons 'progn (make-list 1000 2)))"), "2");
}

/// A macro whose expansion is wide, and one whose expander never returns.
#[test]
fn a_macro_expansion_quits() {
    let (mut vm, signal) = busy_vm();
    eval(&mut vm, "(defmacro compile-quit-wide (n) (cons 'progn (make-list n 1)))");
    eval(&mut vm, "(defmacro compile-quit-spin () (while t) nil)");
    quits_while_compiling(&mut vm, &signal, "wide-macro", "(eval '(compile-quit-wide 1000000))");
    quits_while_compiling(&mut vm, &signal, "spin-macro", "(eval '(compile-quit-spin))");
    assert_eq!(eval(&mut vm, "(eval '(compile-quit-wide 3))"), "1");
}

/// A function whose body compiles at its first call: quit there, and the
/// function stays what was defined, its next call compiling it whole.
#[test]
fn a_lazy_body_quits_and_publishes_nothing() {
    let (mut vm, signal) = busy_vm();
    eval(&mut vm, "(eval (list 'defun 'compile-quit-big nil (cons 'progn (append (make-list 1000000 1) '(7)))))");
    quits_while_compiling(&mut vm, &signal, "lazy", "(compile-quit-big)");
    assert_eq!(eval(&mut vm, "(compile-quit-big)"), "7");
}

/// Nested `eval`s of a form near the nesting limit, again and again: quit
/// wherever it lands, compiling or running, and no nesting is left counted.
#[test]
fn deep_and_reentrant_evaluation_quits_and_counts_nothing_after() {
    let (mut vm, signal) = busy_vm();
    eval(&mut vm, "(defvar compile-quit-deep (let ((f 3)) (dotimes (_ 15000) (setq f (list 'progn f))) f))");
    quits_while_compiling(&mut vm, &signal, "deep", "(dotimes (_ 1000000) (eval (list 'eval (list 'quote compile-quit-deep))))");
    assert_eq!(eval(&mut vm, "(eval compile-quit-deep)"), "3");
    assert_eq!(eval(&mut vm, "(eval (list 'eval (list 'quote compile-quit-deep)))"), "3");
}

/// A file whose second form is one wide form: quit while it compiles, and
/// the same file loads whole afterwards.
#[test]
fn a_load_quits_while_compiling_and_loads_whole_after() {
    let (mut vm, signal) = busy_vm();
    let (marker, file) = (Scratch::new("load-marker"), Scratch::new("load.el"));
    let wide = "(setq compile-quit-loaded (progn ".to_owned() + &"1 ".repeat(1_000_000) + "8))\n";
    std::fs::write(&file.0, format!("(write-region \"\" nil {})\n{wide}", marker.lisp())).unwrap();
    eval(&mut vm, "(defvar compile-quit-loaded nil)");
    let source = format!("(condition-case nil (progn (load {} nil t) 'done) (quit 'quit))", file.lisp());
    let (value, latency) = quit_after(&mut vm, &signal, &source, &marker.0, Duration::from_millis(20));
    assert_eq!(value, "quit");
    assert!(latency < BOUND, "load: ended {latency:?} after C-g");
    assert_eq!(eval(&mut vm, "compile-quit-loaded"), "nil");
    assert_eq!(eval(&mut vm, &format!("(progn (load {} nil t) compile-quit-loaded)", file.lisp())), "8");
}

/// Presses at spread moments of a long compile's walk: each ends it; the
/// latencies, printed (`--nocapture`), all within `BOUND`.
#[test]
fn compile_quit_latencies() {
    let (mut vm, signal) = busy_vm();
    let marker = Scratch::new("latency");
    eval(&mut vm, "(defvar compile-quit-wide-form (cons 'progn (make-list 1000000 1)))");
    let source = format!("(condition-case nil (progn (write-region \"\" nil {}) (eval compile-quit-wide-form) 'done) (quit 'quit))", marker.lisp());
    let mut latencies: Vec<Duration> = (0..12u64).map(|n| {
        let _ = std::fs::remove_file(&marker.0);
        let (value, latency) = quit_after(&mut vm, &signal, &source, &marker.0, Duration::from_millis(7 * n));
        assert_eq!(value, "quit", "press {n}");
        latency
    }).collect();
    latencies.sort();
    println!("compile quit latency over {}: min {:?} median {:?} worst {:?}", latencies.len(), latencies[0], latencies[latencies.len() / 2], latencies[latencies.len() - 1]);
    assert!(latencies[latencies.len() - 1] < BOUND, "{latencies:?}");
}
