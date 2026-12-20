//! A terminal on another machine, by `romacs-remote-open-term`, ssh and a real
//! helper. It wants a host that answers, so it runs only when asked for:
//! `ROMACS_TEST_REMOTE=/ssh:HOST:` names one that takes a key with no question,
//! where /tmp can be written; `ROMACS_TEST_REMOTE_VIA=/ssh:GATE|ssh:HOST:` one
//! that is reached through another.
#[path = "support/evaluator.rs"]
mod evaluator;
#[path = "support/home.rs"]
mod home;
use evaluator::on_evaluator;
use romacs_vm::Vm;
use romacs_vm_gui::startup;
use std::time::{Duration, Instant};

fn eval(vm: &mut Vm, form: &str) -> String {
    vm.eval_source(form).and_then(|value| value.display()).unwrap()
}

fn session() -> Vm {
    let mut vm = Vm::new();
    vm.set_frame_geometry(1600, 800, 20, 10).unwrap();
    vm.set_terminal_host(Some(Box::new(romacs_vm_gui::terminal::service::Service::new()))).unwrap();
    home::private_home(&mut vm, "terminal-remote");
    let started = startup::initialize_loadup(&mut vm, startup::Launch::Loadup, None).unwrap();
    eval(&mut vm, "(setq inhibit-startup-screen t)");
    startup::finish_loadup(&mut vm, &started).unwrap();
    eval(&mut vm, "(progn (setq romacs-keeper-enabled nil) (require 'romacs-remote-term) (setq romacs-remote-term-persistent nil) t)");
    // A plain Windows, where what quotes for the shell here does not quote for the one there.
    #[cfg(windows)]
    eval(&mut vm, "(progn (setq shell-file-name (getenv \"ComSpec\")) (or (w32-shell-dos-semantics) (error \"not cmd\")) t)");
    vm
}

/// The terminal shown says TEXT, on a line by itself.
fn says(vm: &mut Vm, text: &str) {
    let deadline = Instant::now() + Duration::from_secs(40);
    let shown = loop {
        vm.poll_terminal_output().unwrap();
        let shown = eval(vm, "(with-current-buffer (window-buffer (selected-window)) (buffer-substring-no-properties (point-min) (point-max)))");
        let shown: String = serde_json::from_str(&shown).unwrap_or(shown);
        if shown.lines().any(|line| line.trim_end() == text) { return; }
        if Instant::now() > deadline { break shown; }
        std::thread::sleep(Duration::from_millis(10));
    };
    panic!("{text:?} was not said: {shown}");
}

fn send(vm: &mut Vm, id: u64, line: &str) {
    vm.terminal_send(id, format!("{line}\r").as_bytes()).unwrap();
}

/// Open a terminal in DIRECTORY, which answers at once whatever the host does; its session.
fn open(vm: &mut Vm, directory: &str) -> u64 {
    let asked = Instant::now();
    let form = format!("(progn (romacs-remote-open-term nil {} '(4)) romacs-term-session)", serde_json::to_string(directory).unwrap());
    let id = eval(vm, &form).parse().unwrap();
    assert!(asked.elapsed() < Duration::from_secs(5), "opening {directory} held the editor for {:?}", asked.elapsed());
    id
}

fn close(vm: &mut Vm) {
    eval(vm, "(let ((buffer (window-buffer (selected-window)))) (with-current-buffer buffer (setq-local kill-buffer-query-functions nil)) (kill-buffer buffer))");
}

#[test]
#[ignore = "wants a host: ROMACS_TEST_REMOTE=/ssh:HOST:"]
fn a_remote_terminal_types_resizes_interrupts_and_ends() {
    let Ok(far) = std::env::var("ROMACS_TEST_REMOTE") else { panic!("ROMACS_TEST_REMOTE names no host") };
    on_evaluator(move || {
        let mut vm = session();
        let id = open(&mut vm, &format!("{far}/tmp/"));
        send(&mut vm, id, "pwd; echo \"IN:$TERM:$((40+2))\"");
        says(&mut vm, "/tmp");
        says(&mut vm, "IN:xterm-256color:42");
        assert_eq!(eval(&mut vm, "default-directory"), format!("{:?}", format!("{far}/tmp/")));
        send(&mut vm, id, "printf '漢字 é 😀\\n'");
        says(&mut vm, "漢字 é 😀");
        // The size the window has, then another.
        for (width, columns) in [(1600, 160), (1000, 100)] {
            vm.set_frame_geometry(width, 800, 20, 10).unwrap();
            drop(vm.frame_snapshot(width, 800).unwrap());
            let size = eval(&mut vm, "(window-text-width)");
            assert!(size.parse::<u32>().is_ok_and(|size| size.abs_diff(columns) < 8), "{size}");
            send(&mut vm, id, "sleep 0.5; echo \"W:$(stty size | cut -d' ' -f2)\"");
            says(&mut vm, &format!("W:{size}"));
        }
        send(&mut vm, id, "echo ASLEEP; sleep 1000; echo WO''KE");
        says(&mut vm, "ASLEEP");
        std::thread::sleep(Duration::from_millis(300));
        vm.terminal_send(id, &[3]).unwrap();
        send(&mut vm, id, "echo INTER''RUPTED:$?");
        says(&mut vm, "INTERRUPTED:130");
        send(&mut vm, id, "exit");
        let deadline = Instant::now() + Duration::from_secs(20);
        while vm.terminal_input_state(id).unwrap().running {
            assert!(Instant::now() < deadline, "the terminal did not end with its shell");
            vm.poll_terminal_output().unwrap();
            std::thread::sleep(Duration::from_millis(10));
        }
        close(&mut vm);
    });
}

/// A folder's name is a name, whatever a shell there or here would make of it.
#[test]
#[ignore = "wants a host: ROMACS_TEST_REMOTE=/ssh:HOST:"]
fn a_remote_folder_s_name_is_never_run() {
    let Ok(far) = std::env::var("ROMACS_TEST_REMOTE") else { panic!("ROMACS_TEST_REMOTE names no host") };
    on_evaluator(move || {
        let mut vm = session();
        let place = format!("/tmp/romacs-term-{}", std::process::id());
        let id = open(&mut vm, &format!("{far}/tmp/"));
        let names = ["$(touch MARK)", "`touch MARK`", "a;touch MARK;", "a&touch MARK&", "a|touch MARK", "it's", "say \"hi\"", "back\\slash",
                     "%PATH%", "^caret", "two  words", "漢字", "-n", "~", "a\\\" & touch MARK & \""];
        for name in names {
            let quoted = format!("'{}'", name.replace('\'', r"'\''"));
            send(&mut vm, id, &format!("mkdir -p {place}/{quoted}"));
        }
        send(&mut vm, id, "echo MADE''-ALL");
        says(&mut vm, "MADE-ALL");
        for name in names {
            let folder = format!("{place}/{name}");
            let id = open(&mut vm, &format!("{far}{folder}/"));
            send(&mut vm, id, "pwd");
            says(&mut vm, &folder);
            close(&mut vm);
        }
        let id = open(&mut vm, &format!("{far}/tmp/"));
        send(&mut vm, id, &format!("find ~ {place} -maxdepth 3 -newer {place} -name 'MARK*' | wc -l | sed 's/^ */FOUND:/'; rm -rf {place}"));
        says(&mut vm, "FOUND:0");
    });
}

/// A host that never answers holds its own terminal, and nothing else.
#[test]
#[ignore = "wants ssh, and a network that loses what goes to 192.0.2.1"]
fn a_host_that_never_answers_holds_no_editor() {
    on_evaluator(|| {
        let mut vm = session();
        for directory in ["/ssh:192.0.2.1:/tmp/", "/ssh:192.0.2.1:"] {
            open(&mut vm, directory);
            let asked = Instant::now();
            assert_eq!(eval(&mut vm, "(progn (switch-to-buffer \"*scratch*\") (+ 40 2))"), "42");
            vm.poll_terminal_output().unwrap();
            assert!(asked.elapsed() < Duration::from_secs(2));
        }
        eval(&mut vm, "(dolist (buffer (buffer-list)) (with-current-buffer buffer (when romacs-term-session (setq-local kill-buffer-query-functions nil) (kill-buffer buffer))))");
    });
}

#[test]
#[ignore = "wants a host that only its gate reaches: ROMACS_TEST_REMOTE_VIA=/ssh:GATE|ssh:HOST:"]
fn a_remote_terminal_goes_through_the_gate_its_name_says() {
    let Ok(far) = std::env::var("ROMACS_TEST_REMOTE_VIA") else { panic!("ROMACS_TEST_REMOTE_VIA names no way") };
    let host = far.rsplit(':').nth(1).unwrap();
    let direct = std::process::Command::new("ssh").args(["-o", "BatchMode=yes", "-o", "ConnectTimeout=5", host, "true"]).status().unwrap();
    assert!(!direct.success(), "{host} answers without its gate: going round it would not be seen");
    on_evaluator(move || {
        let mut vm = session();
        let id = open(&mut vm, &format!("{far}/tmp/"));
        send(&mut vm, id, "echo ARR''IVED; pwd");
        says(&mut vm, "ARRIVED");
        says(&mut vm, "/tmp");
        close(&mut vm);
    });
}
