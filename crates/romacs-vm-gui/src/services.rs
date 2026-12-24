//! What makes this process something other than an editor session, and the
//! services a live session attaches. The server's client, the restart
//! supervisor, a terminal's helper and a worker isolate run over Unix
//! sockets, descriptor passing and exec, and so do the browser and terminal
//! hosts. On Windows a terminal's helper runs over two pipes. The others are
//! not available there yet: their options refuse, and a session attaches no
//! browser host, so its primitives refuse; nothing pretends to run them.
use romacs_display_runtime::paint_host::PaintSender;
use romacs_vm::Vm;
use std::sync::Arc;

/// Run the process ARGV names when it is not a session: the server's client,
/// or the restart supervisor, each exiting with its status. Else catch the
/// user signals a session takes.
#[cfg(unix)]
pub fn before_session(argv: &[String]) -> Result<(), String> {
    if crate::client::selected(argv) { std::process::exit(crate::client::main(argv)); }
    if argv.first().map(String::as_str) == Some("--server-exited") { std::process::exit(crate::client::exited(argv)); }
    if argv.first().map(String::as_str) == Some("--restart-supervise") { std::process::exit(crate::restart::supervise(argv)); }
    romacs_vm::host::catch_user_signals().map_err(|e| format!("user signals: {e}"))
}

/// Windows: refuse the first option of ARGV, before any `--`, that names a
/// service not available there yet: the server and its client, session
/// restart, worker isolates, and world images with the compiled Lisp they key
/// (`world::World`). No user signal (SIGUSR1, SIGUSR2) is caught.
#[cfg(windows)]
pub fn before_session(argv: &[String]) -> Result<(), String> {
    argv.iter().take_while(|arg| *arg != "--").find_map(|option| refusal(option)).map_or(Ok(()), Err)
}

/// Why OPTION is refused on Windows, when it names a service not available
/// there yet ([`before_session`]).
#[cfg(windows)]
fn refusal(option: &str) -> Option<String> {
    let name = option.split_once('=').map_or(option, |(name, _)| name);
    matches!(name, "--server" | "--server-exited" | "--serve" | "--restart-supervise" | "--isolate"
                   | "--world-build" | "--world-census"
                   | "--world-reset" | "--world-store" | "--compile-lisp" | "--compile-lisp-tree")
        .then(|| format!("{name}: not available on Windows yet"))
}

/// This process as the helper OPTION names, given the rest of the command
/// line, ARGS; its end, when it has one to report: `--terminal-versions`
/// prints the versions of terminal helper this build's sessions read (what a
/// session about to restart into this build asks first); `--terminal-helper`
/// is a terminal's helper (terminal/helper.rs: no VM, no display);
/// `--isolate` a worker isolate, whose own end is its spawner's to report and
/// whose failure says why here. Windows has no isolate yet: `before_session`
/// refuses its option first, and were one to come here, its end says so.
pub fn helper(option: String, mut args: std::vec::IntoIter<String>) -> Option<crate::exit::Exit> {
    match option.as_str() {
        "--terminal-versions" => {
            let versions = romacs_vm_gui::terminal::proto::VERSIONS;
            println!("{} {}", versions.start(), versions.end());
            None
        }
        "--terminal-helper" => romacs_vm_gui::terminal::helper::run(&args.next().unwrap_or_default()).err()
                                   .map(|error| crate::exit::Exit::new("terminal-helper-error", error, 1)),
        #[cfg(windows)]
        _ => Some(crate::exit::Exit::new("unavailable", format!("{option}: not available on Windows yet"), 1)),
        #[cfg(unix)]
        _ => crate::isolate_worker::run(std::iter::once(option).chain(args).collect()).err()
                .map(|error| crate::exit::Exit::new("isolate-error", error, 1)),
    }
}

/// Attach a live session's services to VM: the termination signals, which
/// call WAKE (on Windows the close of its console, which first quits the
/// running command; Ctrl-C and Ctrl-Break typed there do not end it), and the
/// browser and terminal hosts, the
/// browser painting through SENDER. Windows has the terminal host alone:
/// the window's own close reaches the session through the display, and the
/// browser's primitives refuse.
pub fn attach_hosts(vm: &mut Vm, sender: &Arc<PaintSender>, wake: Arc<dyn Fn() + Send + Sync>) -> Result<(), String> {
    // Windows gives a console's close five seconds: a running command is
    // stopped as a C-g stops it, in its Lisp and at its waits, so `kill-emacs`
    // comes in time (GNU's `shutdown_handler` sets `quit-flag`). Not as a
    // native window close (`close_terminal`): that would stop `kill-emacs`'s
    // own waits too, which only that close's handler acknowledges first.
    #[cfg(windows)]
    let ended: Arc<dyn Fn() + Send + Sync> = {
        let (quit, wake) = (vm.quit_signal(), wake.clone());
        Arc::new(move || {
            quit.interrupt();
            wake();
        })
    };
    #[cfg(unix)]
    let ended = wake.clone();
    romacs_vm::host::catch_termination_signals(ended).map_err(|e| e.to_string())?;
    #[cfg(unix)]
    vm.set_browser_host(Some(Box::new(romacs_vm_gui::browser_service::Service::new(wake.clone()).with_frames(sender.clone()))));
    #[cfg(windows)]
    let _ = sender;
    vm.set_terminal_host(Some(Box::new(romacs_vm_gui::terminal::service::Service::with_wake(wake))))
}
