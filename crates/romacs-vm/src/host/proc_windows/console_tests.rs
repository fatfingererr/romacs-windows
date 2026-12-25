//! Ctrl-C on a child's own console: heard by the child and by what it
//! started, as Ctrl-C and not Ctrl-Break, and by no child beside it.
use super::super::{children, job, spawn};
use super::*;
use std::io::{BufRead, BufReader};
use std::sync::mpsc;
use std::time::{Duration, Instant};
use windows_sys::Win32::System::Console::CTRL_BREAK_EVENT;
use windows_sys::Win32::System::Threading::{CREATE_NEW_PROCESS_GROUP, CREATE_NO_WINDOW};

/// What this test program is when it runs again as a child: a `recorder`.
const ROLE: &str = "ROMACS_CONSOLE_TEST_ROLE";
/// How long a child of this test program may take to start, on a loaded machine.
const START: Duration = Duration::from_mins(1);
/// How long an event may take to be heard.
const HEARD: Duration = Duration::from_secs(10);

fn test_name(name: &str) -> String {
    format!("{}::{name}", module_path!().split_once("::").unwrap().1)
}

/// The arguments that run this test program as the helper (`helper_role`).
pub(super) fn helper_args() -> Vec<OsString> {
    vec!["--exact".into(), test_name("helper_role").into(), "--nocapture".into()]
}

/// The helper itself, when `console::start` runs this program as it.
#[test]
fn helper_role() {
    if std::env::var_os(HANDLE_VAR).is_some() {
        std::process::exit(signal_console());
    }
}

/// A recorder child: READY, then C or B for each Ctrl-C or Ctrl-Break it hears.
#[test]
fn recorder_role() {
    extern "system" fn heard(event: u32) -> i32 {
        println!("{}", match event { CTRL_C_EVENT => "C", CTRL_BREAK_EVENT => "B", _ => "?" });
        1
    }
    if std::env::var(ROLE).as_deref() != Ok("recorder") { return; }
    // UNSAFE(std sets no console control routine)
    // SAFETY: a routine that lives as long as the program.
    unsafe { SetConsoleCtrlHandler(Some(heard), 1) };
    println!("READY");
    std::thread::sleep(Duration::from_mins(1));
    println!("TIMEOUT");
}

/// A child Romacs's spawn started, and its output by lines; its job ends it.
struct Recorder {
    process: OwnedHandle,
    pid: u32,
    lines: mpsc::Receiver<String>,
    _job: OwnedHandle,
}

impl Recorder {
    /// This test program started as a recorder by Romacs's spawn: directly,
    /// or with `through_shell` under `cmd.exe`, as `M-x shell` runs a program.
    fn start(through_shell: bool) -> Self {
        let program = std::env::current_exe().unwrap().to_str().unwrap().to_owned();
        let own = format!("--exact {} --nocapture", test_name("recorder_role"));
        let (program, args, verbatim) = if through_shell {
            (std::env::var("ComSpec").unwrap(), vec!["/c".to_owned(), format!("\"{program}\" {own}")], true)
        } else {
            (program, own.split(' ').map(str::to_owned).collect(), false)
        };
        let args: Vec<Vec<u8>> = args.into_iter().map(String::into_bytes).collect();
        let mut env: Vec<Vec<u8>> = vec![format!("{ROLE}=recorder").into_bytes()];
        env.extend(std::env::vars().map(|(name, value)| format!("{name}={value}").into_bytes()));
        let dir = std::env::current_dir().unwrap().to_str().unwrap().to_owned();
        let (reader, writer) = std::io::pipe().unwrap();
        let (input, output) = (OwnedHandle::from(std::fs::File::open("NUL").unwrap()), OwnedHandle::from(writer));
        let job = job::new().unwrap();
        let spec = spawn::Spawn { program: program.as_bytes(), args: &args, env: &env, dir: dir.as_bytes(),
                                  stdio: [&input, &output, &output], verbatim, apart: false };
        let (process, pid) = spawn::start(&spec, &job).unwrap();
        drop(output);
        let (send, lines) = mpsc::channel();
        std::thread::spawn(move || {
            for line in BufReader::new(reader).lines().map_while(Result::ok) {
                if send.send(line.trim().to_owned()).is_err() { break; }
            }
        });
        Self { process, pid, lines, _job: job }
    }

    /// Its next word (READY, C, B, ? or TIMEOUT) within WITHIN.
    fn next(&self, within: Duration) -> Option<String> {
        let end = Instant::now() + within;
        loop {
            let line = self.lines.recv_timeout(end.checked_duration_since(Instant::now())?).ok()?;
            if ["READY", "C", "B", "?", "TIMEOUT"].contains(&line.as_str()) { return Some(line); }
        }
    }
}

/// Ctrl-C reaches the child on its console, as Ctrl-C, each time; a child
/// beside it, on a console of its own, hears nothing.
#[test]
fn ctrl_c_reaches_the_child_on_its_console_and_no_other() {
    let (one, other) = (Recorder::start(false), Recorder::start(false));
    assert_eq!(one.next(START).as_deref(), Some("READY"));
    assert_eq!(other.next(START).as_deref(), Some("READY"));
    for time in ["first", "second"] {
        interrupt(&one.process).unwrap();
        assert_eq!(one.next(HEARD).as_deref(), Some("C"), "the {time} interrupt");
    }
    assert_eq!(other.next(Duration::from_secs(2)), None, "the child beside it heard nothing");
}

/// What the child started hears it too: a program under cmd.exe.
#[test]
fn ctrl_c_reaches_what_the_child_started() {
    let shell = Recorder::start(true);
    assert_eq!(shell.next(START).as_deref(), Some("READY"));
    interrupt(&shell.process).unwrap();
    assert_eq!(shell.next(HEARD).as_deref(), Some("C"));
}

/// Nothing is raised on a console the editor is on (a window program that
/// joined Romacs's console): here the child is named the editor, so its own
/// console is the editor's, and it hears nothing; the same child, the editor
/// being this test, hears Ctrl-C.
#[test]
fn nothing_is_raised_on_the_editor_s_own_console() {
    let child = Recorder::start(false);
    assert_eq!(child.next(START).as_deref(), Some("READY"));
    let refused = interrupt_as(&child.process, child.pid).unwrap_err();
    assert_eq!(refused.kind(), io::ErrorKind::Unsupported, "{refused}");
    assert_eq!(child.next(Duration::from_secs(2)), None, "the child on the editor's console heard nothing");
    interrupt(&child.process).unwrap();
    assert_eq!(child.next(HEARD).as_deref(), Some("C"));
}

/// Romacs started in a process group of its own (Ctrl-C off, which a child
/// inherits) still interrupts its children: spawn turns Ctrl-C back on before
/// the first (`spawn::hear_ctrl_c`). This program runs again as such an
/// editor, starts a recorder and interrupts it.
#[test]
fn an_editor_started_with_ctrl_c_off_still_interrupts_its_children() {
    if std::env::var(ROLE).as_deref() == Ok("editor") {
        let child = Recorder::start(false);
        let heard = child.next(START).as_deref() == Some("READY") && interrupt(&child.process).is_ok()
            && child.next(HEARD).as_deref() == Some("C");
        println!("{}", if heard { "EDITOR-HEARD" } else { "EDITOR-DEAF" });
        return;
    }
    let name = test_name("an_editor_started_with_ctrl_c_off_still_interrupts_its_children");
    let out = std::process::Command::new(std::env::current_exe().unwrap()).args(["--exact", &name, "--nocapture"])
        .env(ROLE, "editor").creation_flags(CREATE_NEW_PROCESS_GROUP | CREATE_NO_WINDOW).output().unwrap();
    let said = String::from_utf8_lossy(&out.stdout);
    assert!(said.contains("EDITOR-HEARD"), "{said}");
}

/// A child that has exited has nothing to interrupt, and that is no error.
#[test]
fn an_exited_child_is_no_error() {
    let shell = std::env::var("ComSpec").unwrap();
    let (args, env) = (vec![b"/c".to_vec(), b"exit 0".to_vec()], vec![b"SystemRoot=C:\\Windows".to_vec()]);
    let null = || OwnedHandle::from(std::fs::File::options().read(true).write(true).open("NUL").unwrap());
    let (input, output) = (null(), null());
    let job = job::new().unwrap();
    let spec = spawn::Spawn { program: shell.as_bytes(), args: &args, env: &env, dir: b"C:\\", stdio: [&input, &output, &output], verbatim: true, apart: false };
    let (process, _) = spawn::start(&spec, &job).unwrap();
    let end = Instant::now() + START;
    while !children::has_exited(&process) && Instant::now() < end { std::thread::sleep(Duration::from_millis(20)); }
    assert!(children::has_exited(&process));
    interrupt(&process).unwrap();
}
