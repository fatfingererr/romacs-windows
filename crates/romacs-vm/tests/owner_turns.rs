#[path = "support/gnu_lisp.rs"]
mod gnu_lisp;
#[path = "support/own_test.rs"]
mod own_test;

use romacs_vm::{CommandEvent, Vm};

fn text(vm: &mut Vm, form: &str) -> String {
    vm.eval_source(form).and_then(romacs_vm::Local::display).unwrap()
}

fn bootstrap() -> Vm {
    let mut vm = gnu_lisp::gnu_lisp(&[]);
    vm.set_gc_threads(1);
    vm.set_frame_geometry(1000, 700, 20, 10).unwrap();
    text(&mut vm, r#"(progn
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
      (global-set-key [f8] 's1-after-read))"#);
    queue(&mut vm, &["f8"]);
    let outcome = vm.host_command().unwrap();
    assert_eq!(outcome.command.as_deref(), Some("eval-expression"), "{outcome:?}");
    assert!(outcome.signal.is_none(), "{outcome:?}");
    assert_eq!(vm.owner_turn_counts().0, 1, "{:?}", vm.owner_turn_counts());
    assert_eq!(vm.owner_turn_binding_depth(), 0);
    eprintln!("M-: depth={} turns={:?}", vm.owner_turn_binding_depth(), vm.owner_turn_counts());
    assert_eq!(text(&mut vm, "(list (car values) s1-events)"), "(\"200000000\" (s1-after-read))");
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
