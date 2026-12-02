//! The file compiler open-codes a call of a defsubst its own file defined
//! (lisp/emacs-lisp/romacs-compile.el, `romacs-compile--open-code'): a
//! file compiled so answers as its source does, through optional and rest
//! arguments, argument order, a closure, a docstring and a redefinition;
//! an argument named by a special variable is lexical, as GNU compiles
//! it.  A body reading a free variable the caller binds lexically is not
//! open-coded: the call still sees the global value, as GNU's inlined
//! bytecode does.
use std::path::Path;
use std::process::Command;

const CASES: &str = r#";;; -*- lexical-binding: t -*-
(defvar t-open-special 10)
(defsubst t-open-plain (x) (aref x 0))
(defsubst t-open-opt (a &optional b) (list a b))
(defsubst t-open-rest (a &rest r) (cons a r))
(defsubst t-open-special (x) (+ x t-open-special))
(defsubst t-open-free (x) (with-no-warnings (+ x t-open-undeclared)))
(defsubst t-open-order (a b) (list a b))
(defsubst t-open-dynamic (t-open-special) (t-open-read))
(defun t-open-read () t-open-special)
(defsubst t-open-closure (x) (lambda () x))
(defsubst t-open-doc (x) "Doc." (1+ x))
(defsubst t-open-redefined (x) (* x 2))
(defsubst t-open-redefined (x) (* x 3))
(defun t-open-cases ()
  (let ((t-open-undeclared 100) (i 0))
    (list (t-open-plain [7 8]) (t-open-opt 1) (t-open-opt 1 2) (t-open-rest 1) (t-open-rest 1 2 3)
          (let ((t-open-special 1)) (t-open-special 1))
          (t-open-free 1)
          (t-open-order (setq i (1+ i)) (setq i (* i 10)))
          (t-open-dynamic 5) (funcall (t-open-closure 4)) (t-open-doc 1) (t-open-redefined 2))))
(set 't-open-undeclared 1000)
(provide 't-open)
"#;

/// A batch session over ROOT's store, compiled Lisp on or off: what it prints.
fn session(root: &Path, compiled: bool) -> String {
    let home = root.join(if compiled { "on" } else { "off" });
    for dir in ["config", "cache/romacs/worlds", "tmp"] {
        std::fs::create_dir_all(home.join(dir)).unwrap();
    }
    let output = Command::new(env!("CARGO_BIN_EXE_romacs-vm-gui"))
        .args(["-Q", "--batch", "-L"]).arg(root.join("lib"))
        .args(["--eval", "(progn (require 't-open) (prin1 (t-open-cases)))"])
        .env_clear().env("PATH", "/usr/bin:/bin").env("HOME", &home).env("XDG_CONFIG_HOME", home.join("config"))
        .env("XDG_CACHE_HOME", home.join("cache")).env("TMPDIR", home.join("tmp")).env("LANG", "C.UTF-8")
        .env("ROMACS_COMPILED_LISP", if compiled { "on" } else { "off" }).env("ROMACS_COMPILED_LISP_STORE", root.join("store"))
        .envs(["ROMACS_RUNTIME_ROOT", "ROMACS_LISP_DIR", "LD_LIBRARY_PATH"].iter()
              .filter_map(|name| Some((name, std::env::var_os(name)?))))
        .output().unwrap();
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    String::from_utf8_lossy(&output.stdout).into_owned()
}

#[test]
fn an_open_coded_defsubst_answers_as_its_source() {
    let root = std::env::temp_dir().join(format!("romacs-compiled-open-code-{}", std::process::id()));
    std::fs::create_dir_all(root.join("lib")).unwrap();
    std::fs::write(root.join("lib/t-open.el"), CASES).unwrap();
    // A sibling `.elc`: GNU would load compiled code, so Romacs does.
    std::fs::write(root.join("lib/t-open.elc"), "").unwrap();
    // An argument named by a special variable binds it dynamically when
    // read as source and lexically when compiled, as in GNU (its `.elc'
    // answers 10 there): the one place the two answers differ.
    assert_eq!(session(&root, false), "(7 (1 nil) (1 2) (1) (1 2 3) 2 1001 (1 10) 5 4 2 6)");
    assert_eq!(session(&root, true), "(7 (1 nil) (1 2) (1) (1 2 3) 2 1001 (1 10) 10 4 2 6)");
    let artifacts = std::fs::read_dir(root.join("store")).unwrap().flatten()
        .filter(|g| g.file_name().len() == 16)
        .flat_map(|g| std::fs::read_dir(g.path()).unwrap().flatten())
        .flat_map(|key| std::fs::read_dir(key.path()).into_iter().flatten().flatten())
        .filter(|f| f.path().extension().is_some_and(|e| e == "rlc"))
        .count();
    assert!(artifacts >= 1, "no compiled artifact for t-open.el");
    let _ = std::fs::remove_dir_all(&root);
}
