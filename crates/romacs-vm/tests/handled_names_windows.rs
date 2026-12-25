//! A name Windows can be given no path for, as `/ssh:box:/f`, reaches its
//! file name handler from every primitive that makes a path first; a name no
//! handler answers for names no file (W32-NAMES-NO-FILE), and no other file.
#![cfg(windows)]
use romacs_vm::Vm;

const HANDLER: &str = "(progn
  (defun handled (op &rest args)
    (cond ((eq op 'expand-file-name) (car args))
          ((memq op '(file-name-directory file-name-as-directory)) (car args))
          ((eq op 'directory-file-name) (car args))
          (t (list 'handled op))))
  (setq default-directory \"c:/\" file-name-handler-alist '((\"\\\\`/ssh:\" . handled))))";

fn eval(vm: &mut Vm, form: &str) -> String {
    vm.eval_source(&format!("(condition-case e {form} (error (list 'signalled (car e) (nth 2 e))))")).unwrap().display().unwrap()
}

#[test]
fn every_primitive_asks_the_handler_of_a_name_with_no_path() {
    let mut vm = Vm::new();
    vm.install_lisp_prelude().unwrap();
    eval(&mut vm, HANDLER);
    let local = std::env::temp_dir().join("romacs-handled-names").to_str().unwrap().replace('\\', "/");
    let one = ["file-exists-p", "file-directory-p", "file-regular-p", "file-readable-p", "file-writable-p", "file-symlink-p", "file-attributes",
               "file-modes", "file-acl", "file-selinux-context", "file-accessible-directory-p", "file-name-case-insensitive-p"];
    for op in one {
        assert_eq!(eval(&mut vm, &format!("({op} \"/ssh:box:/f\")")), format!("(handled {op})"));
    }
    for op in ["rename-file", "copy-file", "add-name-to-file"] {
        for (from, to) in [("/ssh:box:/f", local.as_str()), (local.as_str(), "/ssh:box:/f")] {
            assert_eq!(eval(&mut vm, &format!("({op} {from:?} {to:?})")), format!("(handled {op})"), "{from} to {to}");
        }
    }
    assert_eq!(eval(&mut vm, "(make-symbolic-link \"f\" \"/ssh:box:/l\")"), "(handled make-symbolic-link)");
    assert_eq!(eval(&mut vm, "(insert-file-contents \"/ssh:box:/f\")"), "(handled insert-file-contents)");
    assert_eq!(eval(&mut vm, "(write-region \"x\" nil \"/ssh:box:/f\")"), "(handled write-region)");
    assert_eq!(eval(&mut vm, "(directory-files \"/ssh:box:/d\")"), "(handled directory-files)");
}

/// The handler set aside for its own call, the name is no file, as on Linux.
#[test]
fn a_handled_name_without_its_handler_is_no_file() {
    let mut vm = Vm::new();
    vm.install_lisp_prelude().unwrap();
    eval(&mut vm, HANDLER);
    let aside = |op: &str, form: &str| format!("(let ((inhibit-file-name-operation '{op}) (inhibit-file-name-handlers '(handled))) {form})");
    assert_eq!(eval(&mut vm, &aside("file-exists-p", "(file-exists-p \"/ssh:box:/f\")")), "nil");
    assert!(eval(&mut vm, &aside("insert-file-contents", "(insert-file-contents \"/ssh:box:/f\")")).starts_with("(signalled file-missing"));
    assert!(eval(&mut vm, &aside("write-region", "(write-region \"x\" nil \"/ssh:box:/f\")")).starts_with("(signalled file-missing"));
}
