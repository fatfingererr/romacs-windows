//! L1b SPEC §3.2, Sol S36: a load whose file fails to compile issues the
//! compiler's diagnostic, an escape, and then fails reading the source
//! before any Lisp runs. The nested run's resume commits that escape before
//! it routes the error: the handler's first form finds its segment opened by
//! the escape, and a site leaf after it runs.
use std::path::Path;
use std::process::Command;

#[test]
fn an_implicit_autoload_commits_its_compile_report_before_the_handler() {
    handler_finds_the_escape("call", "(progn (autoload 'l1b-broken-fn \"l1b-broken\")
        (condition-case nil (l1b-broken-fn) (error HANDLER)))");
}

#[test]
fn a_debugger_helper_whose_compile_fails_commits_its_report_before_the_handler() {
    // The signal path compiles a call of the debugger's Lisp test
    // (`run_in_signal`): here an autoloaded macro, so the load fails while
    // that form compiles. The inner clause alone asks for the debugger, so
    // the error that replaces its own asks for none.
    handler_finds_the_escape("signal", "(progn (fmakunbound 'romacs--call-debugger-p)
        (autoload 'romacs--call-debugger-p \"l1b-broken\" nil nil 'macro)
        (let ((debug-on-error t))
          (condition-case nil (condition-case nil (car 1) ((debug wrong-type-argument) 'inner))
            (error HANDLER))))");
}

/// FORM, which loads `l1b-broken` in a session NAMEd so, reaches its HANDLER
/// in the segment the compile report's escape opened.
fn handler_finds_the_escape(name: &str, form: &str) {
    let root = &std::env::temp_dir().join(format!("romacs-l1b-autoload-{name}-{}", std::process::id()));
    let lib = root.join("lib");
    for dir in [lib.as_path(), &root.join("config"), &root.join("cache/romacs/worlds"), &root.join("tmp")] {
        std::fs::create_dir_all(dir).unwrap();
    }
    let broken = lib.join("l1b-broken.el");
    std::fs::write(&broken, ";;; -*- lexical-binding: t -*-\n(defun l1b-broken-fn (\n").unwrap();
    let handler = "(list (plist-get (plist-get (romacs-turn-log-summary) :start) :kind) (symbol-name 'ok))";
    let output = session(root, &lib, &format!("(prin1 {})", form.replace("HANDLER", handler)));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{stderr}");
    // The compile ran and its diagnostic was issued: else this proves nothing.
    assert!(stderr.contains(&format!("romacs-compile: {}: ", broken.display())), "{stderr}");
    assert_eq!(String::from_utf8_lossy(&output.stdout), "(escape \"ok\")", "{stderr}");
    let _ = std::fs::remove_dir_all(root);
}

/// A batch session with compiled Lisp on over ROOT's store, LIB on its load
/// path, evaluating FORM.
fn session(root: &Path, lib: &Path, form: &str) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_romacs-vm-gui"))
        .args(["-Q", "--batch", "-L"]).arg(lib).args(["--eval", form])
        .env_clear().env("PATH", "/usr/bin:/bin").env("HOME", root).env("XDG_CONFIG_HOME", root.join("config"))
        .env("XDG_CACHE_HOME", root.join("cache")).env("TMPDIR", root.join("tmp")).env("LANG", "C.UTF-8")
        .env("ROMACS_COMPILED_LISP", "on").env("ROMACS_COMPILED_LISP_STORE", root.join("store"))
        .envs(["ROMACS_RUNTIME_ROOT", "ROMACS_LISP_DIR", "LD_LIBRARY_PATH"].iter()
              .filter_map(|name| Some((name, std::env::var_os(name)?))))
        .output().unwrap()
}
