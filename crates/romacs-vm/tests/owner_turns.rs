#[path = "support/gnu_lisp.rs"]
mod gnu_lisp;
#[path = "support/own_test.rs"]
mod own_test;

use romacs_vm::{CommandEvent, HostEvent, HostFrame, HostInput, Vm, WindowEnd};
use std::time::Duration;

fn text(vm: &mut Vm, form: &str) -> String {
    vm.eval_source(form).and_then(romacs_vm::Local::display).unwrap()
}

fn bootstrap() -> Vm {
    let mut vm = gnu_lisp::gnu_lisp(&[]);
    vm.set_gc_threads(1);
    vm.set_frame_geometry(1000, 700, 20, 10).unwrap();
    text(&mut vm, r#"(progn
      (setq romacs-owner-turns t)
      (defvar s1-special 'outer)
      (defvar s1-local 'global)
      (defvar s1-default 'default-outer)
      (make-variable-buffer-local 's1-default)
      (defvar s1-events nil)
      (defvar s1-errors nil)
      (get-buffer-create "turn-A")
      (with-current-buffer "turn-A"
        (set (make-local-variable 's1-local) 'local-outer)
        (set (make-local-variable 'fill-column) 71))
      (switch-to-buffer (get-buffer-create "turn-B"))
      (defun s1-b () (interactive)
        (push (list s1-special (buffer-name) (kill-buffer "turn-A")
                    s1-default inhibit-modification-hooks
                    (with-current-buffer "turn-A" (list s1-local fill-column))) s1-events)
        (setq s1-special 'b inhibit-modification-hooks t)
        (set-default 's1-default 'default-b)
        (with-current-buffer "turn-A" (setq s1-local 'local-b fill-column 50))
        (insert "typed by B")
        (garbage-collect)
        (switch-to-buffer (get-buffer-create "turn-C")))
      (defun s1-c () (interactive)
        (push (buffer-name) s1-events)
        (throw 's1-a 'wrong-turn))
      (defun s1-signal () (interactive) (error "B's signal"))
      (setq command-error-function (lambda (error _context _caller)
                                     (push (car error) s1-errors)))
      (global-set-key [f5] 's1-b)
      (global-set-key [f6] 's1-c)
      (global-set-key [f7] 's1-signal))"#);
    vm
}

fn queue(vm: &mut Vm, keys: &[&str]) {
    vm.push_owner_input(keys.iter().map(|name| CommandEvent::Named((*name).into())));
}

#[test]
fn a_lend_runs_commands_with_independent_bindings_and_handlers() {
    for (moving, verify, stress) in [(false, false, 0), (true, true, 0), (true, true, 3), (true, true, 1)] {
        let mut vm = bootstrap();
        vm.set_gc_moving(moving);
        vm.set_gc_verify(verify);
        vm.set_gc_stress(stress);
        queue(&mut vm, &["f5", "f6", "f7"]);
        let got = vm.run_owner_form("turn-A", r#"(let ((s1-special 'a) (n 0) (s1-default 'default-a)
                                                        (s1-local 'local-a) (fill-column 39)
                                                        (inhibit-modification-hooks 'a))
          (catch 's1-a
            (dotimes (i 12000000) (setq n (1+ n)))
            (list n s1-special (buffer-name) (buffer-live-p (current-buffer))
                  s1-default s1-local fill-column inhibit-modification-hooks)))"#).unwrap();
        assert_eq!(got, "(12000000 a \"turn-A\" t default-a local-a 39 t)");
        assert_eq!(vm.owner_turn_counts().0, 3, "{moving} {verify} {stress}");
        assert_eq!(text(&mut vm, r#"(list s1-special s1-events s1-errors
            s1-default s1-local fill-column inhibit-modification-hooks
            (with-current-buffer "turn-B" (buffer-string)))"#),
            "(b (\"turn-C\" (outer \"turn-B\" nil default-outer nil (local-outer 71))) (error no-catch) default-b local-b 50 t \"typed by B\")");
        eprintln!("moving={moving} verify={verify} stress={stress} turns={:?}", vm.owner_turn_counts());
    }
}

#[test]
fn eval_expression_parks_in_its_real_command_step() {
    let mut vm = bootstrap();
    text(&mut vm, r#"(progn
      (switch-to-buffer "turn-A")
      (setq noninteractive nil)
      (advice-add 'romacs--minibuf-enter-check :around
        (lambda (original)
          (let ((executing-kbd-macro (or executing-kbd-macro
                                         (and unread-command-events t))))
            (funcall original))))
      (setq unread-command-events
        (append (kbd "M-:")
          (string-to-list "(let ((n 0)) (dotimes (i 200000000) (setq n (1+ n))) (message \"%d\" n))")
          (list 13)))
      (defun s1-after-read () (interactive) (setq s1-events (list this-command)))
      (push 's1-after-read romacs-busy-buffer-commands)
      (add-hook 'post-command-hook
        (lambda () (when (eq this-command 'eval-expression)
                     (push this-command s1-events))))
      (global-set-key [f8] 's1-after-read))"#);
    queue(&mut vm, &["f8"]);
    let outcome = vm.host_command().unwrap();
    assert_eq!(outcome.command.as_deref(), Some("eval-expression"), "{outcome:?}");
    assert!(outcome.signal.is_none(), "{outcome:?}");
    assert_eq!(vm.owner_turn_counts().0, 1, "{:?}", vm.owner_turn_counts());
    assert_eq!(vm.owner_turn_binding_depth(), 0);
    eprintln!("M-: depth={} turns={:?}", vm.owner_turn_binding_depth(), vm.owner_turn_counts());
    assert_eq!(text(&mut vm, "(list (car values) s1-events)"), "(\"200000000\" (eval-expression s1-after-read))");
}

#[test]
fn kill_emacs_unwinds_the_outer_turn_before_the_host_exits() {
    const CHILD: &str = "ROMACS_NESTED_EXIT_CHILD";
    if std::env::var_os(CHILD).is_some() {
        let mut vm = bootstrap();
        vm.set_session_host(Some(Box::new(|code| std::process::exit(code))));
        text(&mut vm, "(global-set-key [f8] (lambda () (interactive) (kill-emacs 47)))");
        queue(&mut vm, &["f8"]);
        let outcome = vm.run_owner_form("turn-A", r#"(unwind-protect
          (let ((n 0)) (dotimes (i 12000000) (setq n (1+ n))))
          (princ "outer cleanup ran"))"#);
        panic!("the session host did not exit: {outcome:?}");
    }
    let child = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", &own_test::name(module_path!(), "kill_emacs_unwinds_the_outer_turn_before_the_host_exits"), "--nocapture"])
        .env(CHILD, "1")
        .output().unwrap();
    let stdout = String::from_utf8_lossy(&child.stdout);
    let stderr = String::from_utf8_lossy(&child.stderr);
    assert_eq!(child.status.code(), Some(47), "{stdout}\n{stderr}");
    assert!(stdout.contains("outer cleanup ran"), "{stdout}\n{stderr}");
}

#[test]
fn a_long_nested_command_services_input_before_returning_to_its_caller() {
    let mut vm = bootstrap();
    text(&mut vm, r#"(progn
      (global-set-key [f5] (lambda () (interactive)
        (push 'b-start s1-events)
        (switch-to-buffer (get-buffer-create "turn-C"))
        (let ((n 0)) (dotimes (i 12000000) (setq n (1+ n))))
        (push 'b-end s1-events)))
      (global-set-key [f6] (lambda () (interactive) (push 'c s1-events))))"#);
    queue(&mut vm, &["f5", "f6"]);
    let result = vm.run_owner_form("turn-A", r#"(let ((n 0))
      (dotimes (i 12000000) (setq n (1+ n)))
      (reverse s1-events))"#).unwrap();
    assert_eq!(result, "(b-start c b-end)");
    assert_eq!(vm.owner_turn_counts().0, 2);
}

fn pumping_waits() -> Vm {
    let mut vm = bootstrap();
    text(&mut vm, r#"(progn
      (defvar s1-pa (make-process :name "s1-pa" :command '("cat")
                       :connection-type 'pipe :noquery t :filter #'ignore))
      (defvar s1-pb (make-process :name "s1-pb" :command '("cat")
                       :connection-type 'pipe :noquery t :filter #'ignore))
      (global-set-key [f8] (lambda () (interactive)
        (push 'b-start s1-events)
        (accept-process-output s1-pb 1)
        (push 'b-end s1-events))))"#);
    vm
}

#[test]
fn an_independent_pumping_wait_finishes_above_an_outer_wait() {
    let mut vm = pumping_waits();
    queue(&mut vm, &["f8"]);
    let got = vm.run_owner_form("turn-A", "(progn (accept-process-output s1-pa 10) (reverse s1-events))").unwrap();
    assert_eq!(got, "(b-start b-end)");
    assert!(vm.owner_turn_pumping_overlaps() > 0);
}

#[test]
fn functions_defined_by_a_nested_turn_run_in_the_waiting_one() {
    let mut vm = pumping_waits();
    text(&mut vm, r#"(global-set-key [f8] (lambda () (interactive)
      (defun s1-nested-new () 'nested)
      (push (s1-nested-new) s1-events)))"#);
    queue(&mut vm, &["f8"]);
    let got = vm.run_owner_form("turn-A", r#"(progn (accept-process-output s1-pa 1)
                                               (defun s1-outer-new () 'outer)
                                               (list (s1-nested-new) (s1-outer-new) s1-events))"#).unwrap();
    assert_eq!(got, "(nested outer (nested))");
    assert_eq!(vm.owner_turn_counts().0, 1, "the key ran in the wait");
}

#[test]
fn the_inner_pump_credits_output_to_the_restored_wait() {
    let mut vm = pumping_waits();
    text(&mut vm, r#"(global-set-key [f8] (lambda () (interactive)
      (process-send-string s1-pa "data\n")
      (push (accept-process-output s1-pa 1) s1-events)))"#);
    queue(&mut vm, &["f8"]);
    let got = vm.run_owner_form("turn-A", "(list (accept-process-output s1-pa 10) s1-events)").unwrap();
    assert_eq!(got, "(t (t))");
    let (count, total, longest) = vm.owner_turn_ready_while_buried();
    assert_eq!(count, 1);
    assert_eq!(total, longest);
    eprintln!("buried-ready count={count} total={total:?} longest={longest:?}");
}

#[test]
fn a_throw_from_the_inner_pump_does_not_reach_the_outer_catch() {
    let mut vm = pumping_waits();
    text(&mut vm, r#"(progn
      (set-process-filter s1-pa (lambda (_process _data)
        (push 'filter s1-events)
        (throw 's1-outer 'wrong-turn)))
      (global-set-key [f8] (lambda () (interactive)
        (process-send-string s1-pa "data\n")
        (accept-process-output s1-pa 1)
        (push 'b-end s1-events))))"#);
    queue(&mut vm, &["f8"]);
    let got = vm.run_owner_form("turn-A", "(catch 's1-outer (list (accept-process-output s1-pa 10) (reverse s1-events)))").unwrap();
    assert_eq!(got, "(t (filter b-end))");
    assert_eq!(vm.owner_turn_callback_no_catch(), 1);
}

struct IdleKeyboard(Option<CommandEvent>);

impl HostInput for IdleKeyboard {
    fn input_pending(&mut self) -> bool { self.0.is_some() }

    fn redisplay(&mut self, _: HostFrame<'_>) -> Result<Vec<WindowEnd>, String> { Ok(Vec::new()) }

    fn next_event(&mut self, timeout: Option<Duration>) -> Result<HostEvent, String> {
        if let Some(key) = self.0.take() { return Ok(HostEvent::Key(key)); }
        std::thread::sleep(timeout.unwrap_or(Duration::from_millis(40)));
        Ok(HostEvent::Timeout)
    }
}

#[test]
fn consecutive_nested_commands_keep_prefix_and_kill_history() {
    let mut vm = bootstrap();
    text(&mut vm, r#"(progn (insert "killed\nretained\n") (goto-char (point-min)) (setq kill-ring nil))"#);
    vm.push_owner_input([21, 52, 120, 11, 11, 25].map(CommandEvent::Character));
    vm.run_owner_form("turn-A", r#"(call-process "sleep" nil nil nil "0.12")"#).unwrap();
    assert_eq!(text(&mut vm, r#"(list (with-current-buffer "turn-B" (buffer-string)) kill-ring)"#),
        r#"("xxxxkilled\nretained\n" ("killed\n"))"#);
}

#[test]
fn a_keyboard_macro_waits_before_taking_its_next_event() {
    let mut vm = bootstrap();
    text(&mut vm, r#"(progn
      (switch-to-buffer "turn-A")
      (global-set-key [f8] (lambda () (interactive)
        (let ((before executing-kbd-macro-index))
          (call-process "sleep" nil nil nil "0.12")
          (push (list before executing-kbd-macro-index) s1-events)))))"#);
    vm.set_host_input(Some(Box::new(IdleKeyboard(None))));
    assert_eq!(text(&mut vm, r#"(progn (execute-kbd-macro [f8 ?x]) (list s1-events (buffer-string)))"#),
        r#"(((1 1)) "x")"#);
}

#[test]
fn session_exit_cancels_the_parked_silent_child() {
    const MARKER: &str = "ROMACS_NESTED_SILENT_MARKER";
    if let Some(marker) = std::env::var_os(MARKER) {
        let mut vm = bootstrap();
        vm.set_session_host(Some(Box::new(|code| std::process::exit(code))));
        text(&mut vm, "(global-set-key [f8] (lambda () (interactive) (kill-emacs 47)))");
        queue(&mut vm, &["f8"]);
        let form = format!(r#"(unwind-protect
          (call-process "sh" nil nil nil "-c" "sleep 2; printf ran > \"$1\"" "romacs-test" {:?})
          (princ "outer cleanup ran"))"#, marker.to_string_lossy());
        panic!("the session host did not exit: {:?}", vm.run_owner_form("turn-A", &form));
    }
    let marker = std::env::temp_dir().join(format!("romacs-s1-silent-{}", std::process::id()));
    let child = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", &own_test::name(module_path!(), "session_exit_cancels_the_parked_silent_child"), "--nocapture"])
        .env(MARKER, &marker)
        .output().unwrap();
    let ran = marker.exists();
    if ran { std::fs::remove_file(marker).unwrap(); }
    let stdout = String::from_utf8_lossy(&child.stdout);
    let stderr = String::from_utf8_lossy(&child.stderr);
    assert_eq!(child.status.code(), Some(47), "{stdout}\n{stderr}");
    assert!(stdout.contains("outer cleanup ran"), "{stdout}\n{stderr}");
    assert!(!ran, "the restored caller let its silent child return normally");
}

struct ClosingKeyboard;

impl HostInput for ClosingKeyboard {
    fn input_pending(&mut self) -> bool { true }
    fn redisplay(&mut self, _: HostFrame<'_>) -> Result<Vec<WindowEnd>, String> { Ok(Vec::new()) }
    fn next_event(&mut self, _: Option<Duration>) -> Result<HostEvent, String> {
        std::thread::sleep(Duration::from_millis(10));
        Ok(HostEvent::Closed)
    }
}

#[test]
fn last_window_closing_cancels_the_parked_silent_child() {
    let mut vm = bootstrap();
    let marker = std::env::temp_dir().join(format!("romacs-s1-closed-{}", std::process::id()));
    vm.set_host_input(Some(Box::new(ClosingKeyboard)));
    let form = format!(r#"(call-process "sh" nil nil nil "-c" "sleep 2; printf ran > \"$1\"" "romacs-test" {:?})"#,
        marker.to_string_lossy());
    let got = vm.run_owner_form("turn-A", &form);
    let ran = marker.exists();
    if ran { std::fs::remove_file(marker).unwrap(); }
    assert!(!ran, "the restored caller let its child return after the window closed: {got:?}");
}

struct QuitDuringChild {
    stage: u8,
    ready: std::path::PathBuf,
}

impl HostInput for QuitDuringChild {
    fn input_pending(&mut self) -> bool { self.stage == 0 || self.stage == 1 && self.ready.exists() }
    fn peek_input(&mut self) -> romacs_vm::PendingInput {
        let keys = match self.stage {
            0 => vec![CommandEvent::Named("f8".into())],
            1 if self.ready.exists() => vec![CommandEvent::Character(romacs_vm::QUIT_CHAR)],
            _ => Vec::new(),
        };
        romacs_vm::PendingInput { keys, ..Default::default() }
    }

    fn redisplay(&mut self, _: HostFrame<'_>) -> Result<Vec<WindowEnd>, String> { Ok(Vec::new()) }
    fn next_event(&mut self, timeout: Option<Duration>) -> Result<HostEvent, String> {
        match self.stage {
            0 => {
                self.stage = 1;
                Ok(HostEvent::Key(CommandEvent::Named("f8".into())))
            }
            1 if self.ready.exists() => {
                self.stage = 2;
                Ok(HostEvent::Key(CommandEvent::Character(romacs_vm::QUIT_CHAR)))
            }
            _ => {
                std::thread::sleep(timeout.unwrap_or(Duration::from_millis(10)).min(Duration::from_millis(10)));
                Ok(HostEvent::Timeout)
            }
        }
    }
}

#[test]
fn a_second_control_g_reaches_the_nested_child_stop() {
    let mut vm = bootstrap();
    let signal = vm.quit_signal();
    vm.share_quit_signal(signal.clone());
    let seed = std::process::id();
    let [ready, stopping, committed] = ["ready", "stopping", "committed"].map(|part| {
        std::env::temp_dir().join(format!("romacs-s1-quit-{seed}-{part}"))
    });
    text(&mut vm, &format!(r#"(global-set-key [f8] (lambda () (interactive)
      (condition-case nil
          (call-process "sh" nil nil nil "-c"
            "trap 'printf int > \"$2\"' INT; printf go > \"$1\"; i=0; while [ \"$i\" -lt 100 ]; do i=$((i + 1)); sleep .025; done; printf ran > \"$3\""
            "romacs-test" {:?} {:?} {:?})
        (quit (push 'b-quit s1-events)))))"#,
        ready.to_string_lossy(), stopping.to_string_lossy(), committed.to_string_lossy()));
    vm.set_host_input(Some(Box::new(QuitDuringChild { stage: 0, ready: ready.clone() })));
    let press = std::thread::spawn({
        let stopping = stopping.clone();
        move || {
            let end = std::time::Instant::now() + Duration::from_secs(5);
            while !stopping.exists() && std::time::Instant::now() < end {
                std::thread::sleep(Duration::from_millis(5));
            }
            stopping.exists() && signal.interrupt_from_host()
        }
    });
    let got = vm.run_owner_form("turn-A", r#"(progn (call-process "sleep" nil nil nil "4") s1-events)"#);
    let delivered = press.join().unwrap();
    let child_returned = committed.exists();
    for path in [ready, stopping, committed] {
        if path.exists() { std::fs::remove_file(path).unwrap(); }
    }
    assert!(delivered, "the host did not route the second C-g to the stopping child: {got:?}");
    assert!(!child_returned, "the nested child reached its normal exit");
    assert_eq!(got.unwrap(), "(b-quit)");
}

#[derive(Clone)]
struct PhysicalKeyboard(std::sync::Arc<std::sync::Mutex<std::collections::VecDeque<CommandEvent>>>);

impl PhysicalKeyboard {
    fn new(command: &str) -> Self {
        Self(std::sync::Arc::new(std::sync::Mutex::new([CommandEvent::Named(command.into())].into())))
    }

    fn control_g(&self, signal: &romacs_vm::QuitSignal) -> bool {
        let delivered = signal.interrupt_from_host();
        if !delivered {
            self.0.lock().unwrap().push_back(CommandEvent::Character(romacs_vm::QUIT_CHAR));
            signal.note_busy_input();
        }
        delivered
    }
}

impl HostInput for PhysicalKeyboard {
    fn input_pending(&mut self) -> bool { !self.0.lock().unwrap().is_empty() }

    fn peek_input(&mut self) -> romacs_vm::PendingInput {
        romacs_vm::PendingInput { keys: self.0.lock().unwrap().iter().cloned().collect(), ..Default::default() }
    }

    fn redisplay(&mut self, _: HostFrame<'_>) -> Result<Vec<WindowEnd>, String> { Ok(Vec::new()) }

    fn next_event(&mut self, _: Option<Duration>) -> Result<HostEvent, String> {
        Ok(self.0.lock().unwrap().pop_front().map_or(HostEvent::Timeout, HostEvent::Key))
    }
}

fn wait_for_marker(path: &std::path::Path) -> bool {
    let end = std::time::Instant::now() + Duration::from_secs(5);
    while !path.exists() && std::time::Instant::now() < end {
        std::thread::sleep(Duration::from_millis(5));
    }
    path.exists()
}

fn nested_child_host_stop(close: bool) -> (bool, bool, bool) {
    let mut vm = bootstrap();
    let signal = vm.quit_signal();
    vm.share_quit_signal(signal.clone());
    let keyboard = PhysicalKeyboard::new("f8");
    vm.set_host_input(Some(Box::new(keyboard.clone())));
    let seed = std::process::id();
    let [ready, stopping, committed] = ["ready", "stopping", "committed"].map(|part| {
        std::env::temp_dir().join(format!("romacs-s1-native-host-{seed}-{close}-{part}"))
    });
    text(&mut vm, &format!(r#"(global-set-key [f8] (lambda () (interactive)
      (call-process "sh" nil nil nil "-c"
        "trap 'printf int > \"$2\"' INT; printf go > \"$1\"; i=0; while [ \"$i\" -lt 100 ]; do i=$((i + 1)); sleep .025; done; printf ran > \"$3\""
        "romacs-test" {:?} {:?} {:?})))"#,
        ready.to_string_lossy(), stopping.to_string_lossy(), committed.to_string_lossy()));
    let stop = std::thread::spawn({
        let (ready, stopping) = (ready.clone(), stopping.clone());
        move || {
            let first = wait_for_marker(&ready) && keyboard.control_g(&signal);
            let next = if close {
                let cleaning = wait_for_marker(&stopping);
                signal.close_terminal();
                cleaning
            } else {
                keyboard.control_g(&signal)
            };
            (first, next)
        }
    });
    vm.enter_busy();
    let _ = vm.run_owner_form("turn-A", r#"(call-process "sleep" nil nil nil "3.5")"#);
    let (first, next) = stop.join().unwrap();
    let child_returned = committed.exists();
    for path in [ready, stopping, committed] {
        if path.exists() { std::fs::remove_file(path).unwrap(); }
    }
    (first, next, child_returned)
}

#[test]
fn two_physical_control_g_presses_reach_the_running_child_with_an_owner_parked() {
    assert_eq!(nested_child_host_stop(false), (true, true, false));
}

#[test]
fn closing_the_last_window_stops_nested_child_cleanup() {
    assert_eq!(nested_child_host_stop(true), (true, true, false));
}

#[test]
fn a_physical_control_g_quits_macro_playback_with_an_owner_parked() {
    let mut vm = bootstrap();
    let signal = vm.quit_signal();
    vm.share_quit_signal(signal.clone());
    let keyboard = PhysicalKeyboard::new("f8");
    vm.set_host_input(Some(Box::new(keyboard.clone())));
    let ready = std::env::temp_dir().join(format!("romacs-s1-macro-quit-{}", std::process::id()));
    text(&mut vm, &format!(r#"(progn
      (global-set-key [f7] (lambda () (interactive)
        (with-temp-file {:?} (insert "running"))
        (let ((n 0)) (dotimes (i 40000000) (setq n (1+ n))))
        (push 'completed s1-events)))
      (global-set-key [f8] (lambda () (interactive)
        (condition-case nil (execute-kbd-macro [f7]) (quit (push 'quit s1-events))))))"#,
        ready.to_string_lossy()));
    let press = std::thread::spawn({
        let ready = ready.clone();
        move || wait_for_marker(&ready) && keyboard.control_g(&signal)
    });
    vm.enter_busy();
    let got = vm.run_owner_form("turn-A", r#"(progn (call-process "sleep" nil nil nil "0.7") s1-events)"#);
    let delivered = press.join().unwrap();
    if ready.exists() { std::fs::remove_file(ready).unwrap(); }
    assert!(delivered, "C-g waited for a reader during macro playback: {got:?}");
    assert_eq!(got.unwrap(), "(quit)");
}

#[test]
fn selection_routes_physical_control_g_to_the_parked_command() {
    let mut vm = bootstrap();
    select_a_and_show_b(&mut vm);
    let signal = vm.quit_signal();
    vm.share_quit_signal(signal.clone());
    let keyboard = PhysicalKeyboard::new("f8");
    vm.set_host_input(Some(Box::new(keyboard.clone())));
    let ready = std::env::temp_dir().join(format!("romacs-s1-parked-quit-{}", std::process::id()));
    text(&mut vm, &format!(r#"(progn
      (defvar s1-window-a (selected-window))
      (other-window 1)
      (global-set-key [f8] (lambda () (interactive)
        (select-window s1-window-a)
        (with-temp-file {:?} (insert "running"))
        (let ((n 0)) (dotimes (i 40000000) (setq n (1+ n))))
        (push 'b-completed s1-events))))"#, ready.to_string_lossy()));
    let press = std::thread::spawn({
        let ready = ready.clone();
        move || wait_for_marker(&ready) && keyboard.control_g(&signal)
    });
    vm.enter_busy();
    let got = vm.run_owner_form("turn-A", r#"(list
      (condition-case nil (call-process "sleep" nil nil nil "2") (quit 'a-quit))
      s1-events)"#);
    let delivered = press.join().unwrap();
    if ready.exists() { std::fs::remove_file(ready).unwrap(); }
    assert!(delivered, "C-g waited for a reader to pick the parked owner: {got:?}");
    assert_eq!(got.unwrap(), "(a-quit (b-completed))");
}

// A child cannot exit normally before a nested command or filter releases it.
fn run_held_child(vm: &mut Vm, observation: &str) -> String {
    vm.run_owner_form("turn-A", &format!(r#"
      (let ((s1-wait-extent 'caller))
        (unwind-protect
            (list (call-process "sh" nil nil nil "-c"
                    "i=0; while [ -e \"$1\" ] && [ \"$i\" -lt 300 ]; do i=$((i + 1)); sleep 0.1; done; test ! -e \"$1\""
                    "romacs-test" s1-release-file)
                  {observation})
          (when (file-exists-p s1-release-file) (delete-file s1-release-file))))"#)).unwrap()
}

#[test]
fn a_non_pumping_wait_runs_the_keyboard_idle_round_after_a_command() {
    let mut vm = bootstrap();
    text(&mut vm, r#"(defvar s1-wait-extent 'reader)
      (defvar s1-release-file (make-temp-file "romacs-held-child-"))
      (global-set-key [f8] (lambda () (interactive)
      (push 'command s1-events)
      (let ((process (make-process :name "idle-output" :command '("cat")
                       :connection-type 'pipe :noquery t
                       :filter (lambda (_process output)
                                 (push (list output s1-wait-extent) s1-events)
                                 (delete-file s1-release-file)))))
        (run-at-time 0.02 nil (lambda ()
          (push (list 'idle-timer s1-wait-extent) s1-events)
          (process-send-string process "idle output"))))))"#);
    vm.set_host_input(Some(Box::new(IdleKeyboard(Some(CommandEvent::Named("f8".into()))))));
    let got = run_held_child(&mut vm, "(list s1-wait-extent (reverse s1-events))");
    assert_eq!(got, r#"(0 (caller (command (idle-timer reader) ("idle output" reader))))"#);
}

fn select_a_and_show_b(vm: &mut Vm) {
    text(vm, r#"(progn (switch-to-buffer "turn-A")
       (set-window-buffer (split-window-right) "turn-B")
       (global-set-key [f9] 'other-window))"#);
}

#[test]
fn a_resumed_command_keeps_its_last_command_event() {
    let mut vm = bootstrap();
    select_a_and_show_b(&mut vm);
    text(&mut vm, r#"(global-set-key [f8] (lambda () (interactive)
      (call-process "sleep" nil nil nil "0.12")
      (push last-command-event s1-events)))"#);
    vm.set_host_input(Some(Box::new(PeekKeyboard::new([
        CommandEvent::Named("f8".into()), CommandEvent::Named("f9".into()), CommandEvent::Character(120),
    ]))));
    let outcome = vm.host_command().unwrap();
    assert!(outcome.signal.is_none(), "{outcome:?}");
    assert_eq!(text(&mut vm, r#"(list s1-events (with-current-buffer "turn-B" (buffer-string)))"#),
        r#"((f8) "x")"#);
}

// notmuch-hello's shape: a command erases a buffer and redraws it around a
// process wait, and a nested turn redraws the same buffer during that wait.
fn redraw_around_a_wait(lends: bool) -> String {
    let mut vm = bootstrap();
    select_a_and_show_b(&mut vm);
    text(&mut vm, &format!(r#"(progn
      (setq romacs-owner-turns {})
      (global-set-key [f8] (lambda () (interactive)
        (with-current-buffer (get-buffer-create "s1-hello")
          (erase-buffer)
          (insert "Welcome. You have ")
          (insert (progn (call-process "sleep" nil nil nil "0.2") "7 messages.\n"))
          (insert "searches\n"))
        (push 'waiter s1-events)))
      (global-set-key [f10] (lambda () (interactive)
        (with-current-buffer (get-buffer-create "s1-hello")
          (erase-buffer)
          (insert "Welcome. You have 7 messages.\nsearches\n"))
        (push 'redraw s1-events))))"#, if lends { "t" } else { "nil" }));
    vm.set_host_input(Some(Box::new(PeekKeyboard::new([
        CommandEvent::Named("f8".into()), CommandEvent::Named("f9".into()), CommandEvent::Named("f10".into()),
    ]))));
    // A lend runs all three keys inside f8's command; without one, each key is
    // its own command.  A call with no key left would wait forever.
    for _ in 0..3 {
        if text(&mut vm, "(input-pending-p)") != "t" { break; }
        vm.host_command().unwrap();
    }
    text(&mut vm, r#"(list s1-events (with-current-buffer "s1-hello" (buffer-string)))"#)
}

#[test]
fn a_redraw_during_a_lent_wait_duplicates_the_waiting_command_s_text() {
    assert_eq!(redraw_around_a_wait(true),
        r#"((waiter redraw) "Welcome. You have 7 messages.\nsearches\n7 messages.\nsearches\n")"#);
}

#[test]
fn with_owner_turns_off_a_waiting_command_finishes_before_the_next_key() {
    assert_eq!(redraw_around_a_wait(false),
        r#"((redraw waiter) "Welcome. You have 7 messages.\nsearches\n")"#);
}

fn refusals(vm: &Vm, reason: &str) -> usize {
    vm.owner_turn_counts().1.into_iter().find(|&(name, _)| name == reason).map_or(0, |(_, count)| count)
}

#[test]
fn with_owner_turns_off_a_long_computation_runs_no_queued_key() {
    let mut vm = bootstrap();
    text(&mut vm, r#"(progn (setq romacs-owner-turns nil)
      (global-set-key [f6] (lambda () (interactive) (push 'c s1-events))))"#);
    queue(&mut vm, &["f6"]);
    let result = vm.run_owner_form("turn-A", r#"(let ((end (+ (float-time) 1.5)))
      (while (< (float-time) end))
      s1-events)"#).unwrap();
    assert_eq!(result, "nil");
    // The computation reached the lend and was refused.
    assert!(refusals(&vm, "owner-turns-off") >= 1);
}

#[test]
fn with_owner_turns_off_control_g_quits_a_wait() {
    let mut vm = bootstrap();
    text(&mut vm, "(setq romacs-owner-turns nil)");
    let signal = vm.quit_signal();
    vm.share_quit_signal(signal.clone());
    let seed = std::process::id();
    let [ready, ran] = ["ready", "ran"].map(|part| std::env::temp_dir().join(format!("romacs-s1-off-quit-{seed}-{part}")));
    let press = std::thread::spawn({
        let ready = ready.clone();
        move || {
            let end = std::time::Instant::now() + Duration::from_secs(5);
            while !ready.exists() && std::time::Instant::now() < end { std::thread::sleep(Duration::from_millis(5)); }
            ready.exists() && signal.interrupt_from_host()
        }
    });
    text(&mut vm, &format!(r#"(global-set-key [f8] (lambda () (interactive)
      (push (condition-case nil
                (progn (call-process "sh" nil nil nil "-c" "printf go > \"$1\"; sleep 3; printf ran > \"$2\""
                                     "romacs-test" {:?} {:?})
                       'completed)
              (quit 'quit))
            s1-events)))"#, ready.to_string_lossy(), ran.to_string_lossy()));
    vm.set_host_input(Some(Box::new(PeekKeyboard::new([CommandEvent::Named("f8".into())]))));
    // As the GUI's loop does before each command (romacs-vm-gui main.rs).
    vm.enter_busy();
    let outcome = vm.host_command();
    let pressed = press.join().unwrap();
    let child_finished = ran.exists();
    for path in [ready, ran] {
        if path.exists() { std::fs::remove_file(path).unwrap(); }
    }
    assert!(pressed, "the busy command did not take the host's C-g: {outcome:?}");
    assert!(!child_finished, "the wait ran to its end");
    assert_eq!(text(&mut vm, "s1-events"), "(quit)");
}

#[test]
fn a_timer_selecting_the_parked_owner_holds_the_next_physical_key() {
    let mut vm = bootstrap();
    select_a_and_show_b(&mut vm);
    text(&mut vm, r#"(progn
      (defvar s1-window-a (selected-window))
      (defvar s1-release-file (make-temp-file "romacs-owner-admission-"))
      (other-window 1)
      (global-set-key [f8] (lambda () (interactive)
        (run-at-time 0 nil (lambda () (select-window s1-window-a) (push 'selected-a s1-events)))
        (run-at-time 0.05 nil (lambda () (delete-file s1-release-file))))))"#);
    vm.set_host_input(Some(Box::new(PeekKeyboard::new([
        CommandEvent::Named("f8".into()), CommandEvent::Character(120),
    ]))));
    let got = run_held_child(&mut vm, r#"(list s1-events (buffer-string)
          (with-current-buffer "turn-B" (buffer-string)))"#);
    assert_eq!(got, r#"(0 ((selected-a) "" ""))"#);
    assert_eq!(vm.host_command().unwrap().command.as_deref(), Some("self-insert-command"));
    assert_eq!(text(&mut vm, r#"(with-current-buffer "turn-A" (buffer-string))"#), r#""x""#);
}

#[test]
fn a_focus_event_uses_its_special_binding_before_busy_navigation() {
    let mut vm = bootstrap();
    select_a_and_show_b(&mut vm);
    text(&mut vm, r#"(progn
      (define-key special-event-map [focus-in]
        (lambda () (interactive) (push 'focused s1-events)))
      (global-set-key [focus-in] 'other-window)
      (global-set-key (kbd "C-x o") 'other-window))"#);
    vm.set_host_input(Some(Box::new(PeekKeyboard::new([
        CommandEvent::Named("focus-in".into()),
        CommandEvent::Character(24), CommandEvent::Character(111), CommandEvent::Character(120),
    ]))));
    let got = vm.run_owner_form("turn-A", r#"(progn
      (call-process "sleep" nil nil nil "0.12")
      (list s1-events (with-current-buffer "turn-B" (buffer-string))))"#).unwrap();
    assert_eq!(got, r#"((focused) "x")"#);
}

#[test]
fn the_parked_callers_read_takes_raw_typeahead() {
    let mut vm = bootstrap();
    select_a_and_show_b(&mut vm);
    text(&mut vm, r#"(progn
      (defvar s1-waiting t)
      (setq-local input-method-function
        (lambda (key)
          (push (list key s1-waiting) s1-events)
          (list (if s1-waiting ?z key)))))"#);
    vm.push_owner_input([CommandEvent::Character(i64::from(b'x')), CommandEvent::Named("f9".into())]);
    let got = vm.run_owner_form("turn-A", r#"(progn
      (call-process "sleep" nil nil nil "0.12")
      (setq s1-waiting nil)
      (list (read-event nil t 0) s1-events (buffer-name (window-buffer (selected-window)))))"#).unwrap();
    assert_eq!(got, r#"(120 ((120 nil)) "turn-A")"#);
    let next = vm.command_keys(&[]).unwrap();
    assert_eq!(next.command.as_deref(), Some("other-window"), "{next:?}");
}

#[test]
fn an_idle_lend_with_a_pending_message_waits_for_input_or_the_child() {
    struct Waiting(std::rc::Rc<std::cell::Cell<usize>>);

    impl HostInput for Waiting {
        fn input_pending(&mut self) -> bool { false }
        fn next_event(&mut self, _: Option<Duration>) -> Result<HostEvent, String> { Ok(HostEvent::Timeout) }
        fn redisplay(&mut self, _: HostFrame<'_>) -> Result<Vec<WindowEnd>, String> { Ok(Vec::new()) }

        fn wait_turn_arrival(&mut self, _: Option<Duration>, _: &[(std::os::fd::RawFd, i16)]) -> bool {
            self.0.set(self.0.get() + 1);
            false
        }
    }

    let mut vm = bootstrap();
    select_a_and_show_b(&mut vm);
    let waited = std::rc::Rc::new(std::cell::Cell::new(0));
    vm.set_host_input(Some(Box::new(Waiting(waited.clone()))));
    text(&mut vm, r#"(progn (setq noninteractive nil romacs--echo-shown nil)
                            (message "pending echo"))"#);
    vm.run_owner_form("turn-A", r#"(call-process "sleep" nil nil nil "0.12")"#).unwrap();
    assert!(waited.get() > 0, "the pending echo must not keep the scheduler running");
}

#[test]
fn held_input_waits_for_the_owner_without_stopping_idle_work() {
    for (moving, verify, stress) in [(false, false, 0), (true, true, 0), (true, true, 3), (true, true, 1)] {
        let mut vm = bootstrap();
        select_a_and_show_b(&mut vm);
        text(&mut vm, r#"(defvar s1-release-file (make-temp-file "romacs-held-child-"))
          (run-at-time 0.02 nil
            (lambda ()
              (make-process :name "held-input-output" :command '("printf" "release")
                            :connection-type 'pipe :noquery t
                            :filter (lambda (_ bytes)
                              (push bytes s1-events)
                              (delete-file s1-release-file)))))"#);
        vm.set_host_input(Some(Box::new(PeekKeyboard::new([
            CommandEvent::Character(97), CommandEvent::Character(122),
            CommandEvent::Named("f9".into()), CommandEvent::Character(98),
        ]))));
        vm.set_gc_moving(moving);
        vm.set_gc_verify(verify);
        vm.set_gc_stress(stress);
        let got = run_held_child(&mut vm, r#"(list (buffer-string) (with-current-buffer "turn-B" (buffer-string)))"#);
        assert_eq!(got, r#"(0 ("" ""))"#, "{moving} {verify} {stress}");
        assert_eq!(text(&mut vm, "s1-events"), r#"("release")"#);
        for _ in 0..4 { vm.host_command().unwrap(); }
        assert_eq!(text(&mut vm, r#"(list (with-current-buffer "turn-A" (buffer-string))
                                         (with-current-buffer "turn-B" (buffer-string)))"#), r#"("az" "b")"#);
    }
}

struct PeekKeyboard(std::collections::VecDeque<CommandEvent>);

impl PeekKeyboard {
    fn new(keys: impl IntoIterator<Item = CommandEvent>) -> Self {
        Self(keys.into_iter().collect())
    }
}

impl HostInput for PeekKeyboard {
    fn input_pending(&mut self) -> bool { !self.0.is_empty() }

    fn peek_input(&mut self) -> romacs_vm::PendingInput {
        romacs_vm::PendingInput { keys: self.0.iter().cloned().collect(), ..Default::default() }
    }

    fn redisplay(&mut self, _: HostFrame<'_>) -> Result<Vec<WindowEnd>, String> { Ok(Vec::new()) }

    fn next_event(&mut self, _: Option<Duration>) -> Result<HostEvent, String> {
        Ok(match self.0.pop_front() {
            Some(CommandEvent::Named(name)) if name == "focus-in" => HostEvent::Focus(true),
            Some(event) => HostEvent::Key(event),
            None => HostEvent::Timeout,
        })
    }
}

#[test]
fn a_failing_command_reporter_leaves_the_physical_input_in_order() {
    let mut vm = bootstrap();
    select_a_and_show_b(&mut vm);
    text(&mut vm, r#"(progn
      (global-set-key [f8] (lambda () (interactive)
                              (call-process "sleep" nil nil nil "0.12")
                              (error "command failed")))
      (setq command-error-function (lambda (&rest _) (error "reporter failed"))))"#);
    vm.set_host_input(Some(Box::new(PeekKeyboard::new([
        CommandEvent::Named("f8".into()), CommandEvent::Character(120),
        CommandEvent::Named("f9".into()), CommandEvent::Character(98),
    ]))));
    let error = vm.host_command().unwrap_err();
    assert!(error.contains("reporter failed"), "{error}");
    for _ in 0..3 { vm.host_command().unwrap(); }
    assert_eq!(text(&mut vm, r#"(list (with-current-buffer "turn-A" (buffer-string))
                                     (with-current-buffer "turn-B" (buffer-string)))"#), r#"("x" "b")"#);
}

#[test]
fn admitted_navigation_preserves_the_physical_read_and_macro_recording() {
    let mut vm = bootstrap();
    select_a_and_show_b(&mut vm);
    text(&mut vm, r#"(progn
      (setq keyboard-translate-table (make-char-table nil))
      (aset keyboard-translate-table 25 24)
      (global-set-key (kbd "C-x o") 'other-window)
      (start-kbd-macro nil))"#);
    vm.set_host_input(Some(Box::new(PeekKeyboard::new(
        [25, i64::from(b'o'), i64::from(b'x')].map(CommandEvent::Character),
    ))));
    let observed = vm.run_owner_form("turn-A", r#"(progn
        (call-process "sleep" nil nil nil "0.12")
        (let ((last-kbd-macro nil))
          (end-kbd-macro nil)
          (list (append last-kbd-macro nil) (with-current-buffer "turn-B" (buffer-string)))))"#).unwrap();
    assert_eq!(observed, r#"((24 111 120) "x")"#);
}

#[test]
fn control_g_in_a_reaches_the_parked_wait() {
    for (moving, verify, stress) in [(false, false, 0), (true, true, 0), (true, true, 3), (true, true, 1)] {
        let mut vm = bootstrap();
        select_a_and_show_b(&mut vm);
        vm.set_gc_moving(moving);
        vm.set_gc_verify(verify);
        vm.set_gc_stress(stress);
        vm.push_owner_input([CommandEvent::Character(romacs_vm::QUIT_CHAR)]);
        let got = vm.run_owner_form("turn-A", r#"(condition-case nil
            (progn (shell-command "sleep 1") 'completed)
          (quit 'quit))"#).unwrap();
        assert_eq!(got, "quit", "{moving} {verify} {stress}");
        assert_eq!(text(&mut vm, r#"(with-current-buffer "turn-B" (buffer-string))"#), "\"\"");
    }
}

#[test]
fn control_g_reaches_the_owner_after_the_real_eval_minibuffer_closed() {
    let mut vm = bootstrap();
    select_a_and_show_b(&mut vm);
    text(&mut vm, r#"(progn
      (setq noninteractive nil)
      (advice-add 'romacs--minibuf-enter-check :around
        (lambda (original)
          (let ((executing-kbd-macro (or executing-kbd-macro (and unread-command-events t))))
            (funcall original))))
      (setq unread-command-events
        (append (kbd "M-:")
          (string-to-list "(condition-case nil (progn (shell-command \"sleep 1\") 'completed) (quit 'owner-quit))")
          (list 13))))"#);
    vm.push_owner_input([CommandEvent::Character(romacs_vm::QUIT_CHAR)]);
    let outcome = vm.host_command().unwrap();
    assert_eq!(outcome.command.as_deref(), Some("eval-expression"));
    assert_eq!(text(&mut vm, "(car values)"), "owner-quit");
}

#[test]
fn extended_command_and_its_prompt_keys_wait_together() {
    let mut vm = bootstrap();
    select_a_and_show_b(&mut vm);
    text(&mut vm, r#"(progn
      (setq noninteractive nil)
      (advice-add 'romacs--minibuf-enter-check :around
        (lambda (original)
          (let ((executing-kbd-macro (or executing-kbd-macro unread-command-events
                                         unread-post-input-method-events)))
            (funcall original))))
      (defun s1-late () (interactive) (insert "late"))
      (global-set-key [f8] 'execute-extended-command))"#);
    let reads = "s1-late\r".chars().map(|c| CommandEvent::Character(i64::from(u32::from(c))));
    vm.push_owner_input(std::iter::once(CommandEvent::Named("f8".into())).chain(reads));
    assert_eq!(vm.run_owner_form("turn-A", r#"(progn (shell-command "sleep 1") (buffer-string))"#).unwrap(), "\"\"");
    let next = vm.command_keys(&[]).unwrap();
    assert!(next.signal.is_none(), "{next:?}");
    assert_eq!(text(&mut vm, r#"(with-current-buffer "turn-A" (buffer-string))"#), "\"late\"");
}
