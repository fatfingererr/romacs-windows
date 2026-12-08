//! A keeper that does not answer stops no command: C-g ends any wait on
//! it, as it ends every other wait of a busy evaluator (`quit_async.rs`),
//! and leaves the session attached with what it holds.
use romacs_vm::{QuitSignal, Vm};
use std::io::{Read, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// How soon after the press the wait must have ended.
const PROMPT: Duration = Duration::from_millis(250);

fn busy_vm() -> (Vm, Arc<QuitSignal>) {
    let mut vm = Vm::new();
    vm.install_lisp_prelude().unwrap();
    let signal = Arc::new(QuitSignal::new());
    vm.share_quit_signal(signal.clone());
    vm.enter_busy();
    (vm, signal)
}

fn eval(vm: &mut Vm, source: &str) -> String {
    vm.eval_source(source).and_then(|v| v.display()).unwrap_or_else(|e| format!("ERROR {e}"))
}

/// SOURCE's printed value, C-g pressed 200 ms into it; asserts that the
/// evaluation ended within `PROMPT` of the press.
fn quit_into(vm: &mut Vm, signal: &Arc<QuitSignal>, source: &str) -> String {
    let signal = signal.clone();
    let presser = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(200));
        assert!(signal.interrupt(), "a busy evaluator takes the press");
        Instant::now()
    });
    let value = eval(vm, source);
    let ended = Instant::now();
    let latency = ended.saturating_duration_since(presser.join().unwrap());
    assert!(latency < PROMPT, "{source}: ended {latency:?} after C-g");
    value
}

fn socket(name: &str) -> (PathBuf, UnixListener) {
    let base = std::env::var_os("XDG_RUNTIME_DIR").map_or_else(std::env::temp_dir, PathBuf::from);
    let path = base.join(format!("vm-keeper-quit-{name}-{}.sock", std::process::id()));
    let _ = std::fs::remove_file(&path);
    let listener = UnixListener::bind(&path).unwrap();
    (path, listener)
}

/// A keeper that greets as pid 4242 and then answers nothing.
fn greet_then_stall(conn: &mut UnixStream) {
    let mut wire = Vec::new();
    let hello = romacs_record::Hello { epoch: 7, pid: 4242, classes: vec![romacs_keeper::proto::class()] };
    hello.record().encode_into(&mut wire);
    conn.write_all(&wire).unwrap();
    let mut buffer = [0u8; 4096];
    while conn.read(&mut buffer).is_ok_and(|read| read > 0) {}
}

#[test]
fn a_keeper_that_never_greets_is_quit() {
    let (path, _listener) = socket("greet");
    let (mut vm, signal) = busy_vm();
    let form = format!("(condition-case nil (romacs--keeper-call 'attach {:?}) (quit 'quit))", path.display().to_string());
    assert_eq!(quit_into(&mut vm, &signal, &form), "quit");
    assert_eq!(eval(&mut vm, "(romacs--keeper-call 'attached)"), "nil");
    let _ = std::fs::remove_file(&path);
}

#[test]
fn a_keeper_that_stops_answering_is_quit_and_the_session_stays_attached() {
    let (path, listener) = socket("silent");
    let keeper = std::thread::spawn(move || {
        let (mut conn, _) = listener.accept().unwrap();
        greet_then_stall(&mut conn);
        listener
    });
    let (mut vm, signal) = busy_vm();
    let attach = format!("(plist-get (romacs--keeper-call 'attach {:?}) :pid)", path.display().to_string());
    assert_eq!(eval(&mut vm, &attach), "4242");
    assert_eq!(quit_into(&mut vm, &signal, "(condition-case nil (romacs--keeper-call 'list) (quit 'quit))"), "quit");
    assert_eq!(eval(&mut vm, "(romacs--keeper-call 'attached)"), "4242", "the link and its descriptors stay");
    // Still listening, accepting nothing: a timer's drain of events tries
    // to heal the link once, briefly, and fails as an error.
    let _listener = keeper.join().unwrap();
    let started = Instant::now();
    assert_eq!(eval(&mut vm, "(condition-case nil (romacs--keeper-call 'events) (error 'failed))"), "failed");
    assert!(started.elapsed() < PROMPT, "events waited {:?}", started.elapsed());
    let _ = std::fs::remove_file(&path);
}
