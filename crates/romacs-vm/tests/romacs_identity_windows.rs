//! `romacs_identity.rs`'s questions on Windows, where the user is an account
//! with a SID and a file is private by its access rules: who owns a file,
//! whom it is private to, and a visit found by its file's number.
#![cfg(windows)]
use romacs_vm::Vm;
use std::path::PathBuf;

/// A directory of this test's own, named with Lisp's slashes.
fn scratch(name: &str) -> (PathBuf, String) {
    let dir = std::env::temp_dir().join(format!("romacs-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let named = dir.to_str().unwrap().replace('\\', "/");
    (dir, named)
}

fn eval(vm: &mut Vm, source: &str) -> String {
    vm.eval_source(source).and_then(|v| v.display()).unwrap()
}

#[test]
fn identity_and_privacy_as_windows_has_them() {
    let (dir, d) = scratch("identity");
    for name in ["mine", "open"] { std::fs::write(dir.join(name), "x").unwrap(); }
    // The one is this user's alone, whatever its folder lets others do;
    // Everyone, by its SID, may read the other too.
    let user = format!("{}:F", std::env::var("USERNAME").unwrap());
    for (name, args) in [("mine", vec!["/inheritance:r", "/grant:r", &user]), ("open", vec!["/inheritance:r", "/grant:r", &user, "*S-1-1-0:R"])] {
        let told = std::process::Command::new("icacls").arg(dir.join(name)).args(args).output().unwrap();
        assert!(told.status.success(), "{told:?}");
    }
    let mut vm = Vm::new();
    vm.install_lisp_prelude().unwrap();
    let shown = eval(&mut vm, &format!(
        r#"(list (stringp (romacs-user-id))
                 (condition-case nil (user-uid) (error 'no-number))
                 (equal (nth 2 (file-attributes "{d}/mine")) (romacs-user-id))
                 (romacs-file-private-p "{d}/mine")
                 (romacs-file-private-p "{d}/open")
                 (condition-case nil (romacs-file-private-p "{d}/missing") (file-missing 'missing)))"#));
    assert_eq!(shown, "(t no-number t t nil missing)");
    std::fs::remove_dir_all(&dir).unwrap();
}

/// `file-ownership-preserved-p` as lisp/files.el defines it, its text taken
/// from the file and run.
#[test]
fn ownership_is_judged_as_files_el_has_it() {
    let (dir, d) = scratch("ownership");
    std::fs::write(dir.join("mine"), "x").unwrap();
    let files_el = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../lisp/files.el")).unwrap();
    let start = files_el.find("\n(defun file-ownership-preserved-p ").unwrap() + 1;
    let end = start + files_el[start..].find("\n(").unwrap();
    let mut vm = Vm::new();
    vm.install_lisp_prelude().unwrap();
    vm.eval_source(
        "(dolist (accessor '((file-attribute-user-id . 2) (file-attribute-group-id . 3) (file-attribute-modes . 8)))
           (unless (fboundp (car accessor))
             (fset (car accessor) `(lambda (attributes) (nth ,(cdr accessor) attributes)))))",
    )
    .unwrap();
    vm.eval_source(&files_el[start..end]).unwrap();
    // A program of Windows's own is its installer's, not this user's.
    let shown = eval(&mut vm, &format!(
        r#"(list (file-ownership-preserved-p "{d}/mine")
                 (file-ownership-preserved-p "{d}/mine" t)
                 (file-ownership-preserved-p "{d}/missing")
                 (file-ownership-preserved-p "c:/Windows/System32/cmd.exe"))"#));
    assert_eq!(shown, "(t t t nil)");
    std::fs::remove_dir_all(&dir).unwrap();
}

/// A visit is found by its file's number where Lisp says numbers are unique,
/// and not where files.el has it on Windows (`buffer-file-numbers-unique`
/// nil); void, nil here.
#[test]
fn a_visit_is_found_by_number_only_where_numbers_are_unique() {
    let (dir, d) = scratch("numbers");
    std::fs::write(dir.join("one"), "x").unwrap();
    std::fs::hard_link(dir.join("one"), dir.join("two")).unwrap();
    let mut vm = Vm::new();
    let shown = eval(&mut vm, &format!(
        r#"(progn
             (set-buffer (get-buffer-create "numbers"))
             (insert-file-contents "{d}/one" t)
             (list (romacs-find-buffer-visiting "{d}/two")
                   (progn (defvar buffer-file-numbers-unique t)
                          (setq buffer-file-numbers-unique nil)
                          (romacs-find-buffer-visiting "{d}/two"))
                   (progn (setq buffer-file-numbers-unique t)
                          (eq (romacs-find-buffer-visiting "{d}/two") (current-buffer)))))"#));
    assert_eq!(shown, "(nil nil t)");
    std::fs::remove_dir_all(&dir).unwrap();
}
