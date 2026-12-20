//! Remote files beside Windows's own: a name with a drive stays on this
//! machine wherever it is expanded, and the file that keeps remote hosts'
//! tokens is this user's alone by its own rules, not by its folder's.
#![cfg(windows)]
#[path = "support/own_test.rs"]
mod own_test;
use romacs_remote::client::tailscale::{CachedEndpoint, EndpointState, load_endpoint_state, save_cached_endpoint};
use romacs_vm::Vm;
use std::process::Command;

fn eval(vm: &mut Vm, form: &str) -> String {
    vm.eval_source(form).and_then(|v| v.display()).unwrap()
}

#[test]
fn a_name_with_a_drive_stays_here_beside_a_remote_directory() {
    let mut vm = Vm::new();
    vm.install_lisp_prelude().unwrap();
    eval(&mut vm, r#"(progn (setq romacs-remote-mode t)
        (defun romacs-remote-file-name-handler (&rest args) (list 'lisp args))
        (setq file-name-handler-alist '(("\\`/ssh:[^/]*:" . romacs-remote-file-name-handler)) default-directory "/ssh:box:/tmp/"))"#);
    for (name, expanded) in [("c:/Users/../x", "c:/x"), (r"C:\\Users\\x", "c:/Users/x"), ("/etc/x", "/ssh:box:/etc/x"), ("x", "/ssh:box:/tmp/x"),
                             ("c:x", "/ssh:box:/tmp/c:x"), ("/ssh:other:/y", "/ssh:other:/y")] {
        assert_eq!(eval(&mut vm, &format!("(expand-file-name \"{name}\")")), format!("{expanded:?}"), "{name}");
        assert_eq!(eval(&mut vm, &format!("(expand-file-name \"{name}\" \"/ssh:box:/tmp/\")")), format!("{expanded:?}"), "{name}");
    }
}

/// A save of a remote file by replacement makes its temporary file so.
#[test]
fn a_temporary_name_can_be_one_that_windows_names_cannot_hold() {
    let mut vm = Vm::new();
    vm.install_lisp_prelude().unwrap();
    for prefix in ["/ssh:box:/tmp/x.tmp", " *log*", "c:/no such folder/x"] {
        assert_eq!(eval(&mut vm, &format!("(let ((n (make-temp-name {prefix:?}))) (list (equal (substring n 0 {}) {prefix:?}) (length n)))", prefix.len())),
                   format!("(t {})", prefix.len() + 6), "{prefix}");
    }
}

/// The folder lets everyone read, and gives that to what is made in it. Run
/// again alone with that folder for `%LOCALAPPDATA%`, which only a process
/// of its own can be given.
#[test]
fn the_tokens_are_the_users_alone_in_a_folder_that_is_everyones() {
    const FOLDER: &str = "ROMACS_TEST_TOKENS_FOLDER";
    let Some(folder) = std::env::var_os(FOLDER).map(std::path::PathBuf::from) else {
        let folder = tempfile::tempdir().unwrap();
        let told = Command::new("icacls").arg(folder.path()).args(["/grant", "*S-1-1-0:(OI)(CI)F"]).output().unwrap();
        assert!(told.status.success(), "{told:?}");
        let test = own_test::name(module_path!(), "the_tokens_are_the_users_alone_in_a_folder_that_is_everyones");
        let ran = Command::new(std::env::current_exe().unwrap()).args(["--exact", &test, "--nocapture"])
            .env(FOLDER, folder.path()).env("LOCALAPPDATA", folder.path()).output().unwrap();
        assert!(ran.status.success() && String::from_utf8_lossy(&ran.stdout).contains("1 passed"), "{}{}",
                String::from_utf8_lossy(&ran.stdout), String::from_utf8_lossy(&ran.stderr));
        return;
    };
    let file = folder.join("romacs").join("remote-endpoints.json");
    let kept = |host: &str| CachedEndpoint { addr: host.into(), port: 7, token_hex: "ab".repeat(32) };
    // Before any VM gave its calls, nothing is written.
    save_cached_endpoint("ssh:a", &kept("a"));
    assert!(!file.exists(), "a token was kept with no rules for it");
    let _vm = Vm::new();
    for host in ["a", "b"] { save_cached_endpoint(host, &kept(host)); }
    assert_eq!(load_endpoint_state("a"), EndpointState::Reachable(kept("a")));
    assert_eq!(load_endpoint_state("b"), EndpointState::Reachable(kept("b")));
    // In that folder a plain file is everyone's; this one is not.
    std::fs::write(folder.join("romacs").join("plain"), "").unwrap();
    let alone = |name: &str| romacs_vm::host::private_file(&folder.join("romacs").join(name)).unwrap();
    assert_eq!((alone("plain"), alone("remote-endpoints.json")), (false, true));
    // One that others were let into since is not believed, and is made anew.
    let told = Command::new("icacls").arg(&file).args(["/grant", "*S-1-1-0:F"]).output().unwrap();
    assert!(told.status.success(), "{told:?}");
    assert_eq!(load_endpoint_state("a"), EndpointState::Missing);
    save_cached_endpoint("c", &kept("c"));
    assert!(alone("remote-endpoints.json"));
    assert_eq!((load_endpoint_state("a"), load_endpoint_state("c")), (EndpointState::Missing, EndpointState::Reachable(kept("c"))));
}
