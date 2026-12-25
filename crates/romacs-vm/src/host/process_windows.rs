//! `process.rs`'s Windows half: how a live session ends when its console
//! closes, and where the process looks for a library it names alone. The
//! Windows calls are `sys_windows.rs`'s; what is noted here is
//! `process.rs`'s own termination.
use std::io;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use super::record::gate;
use super::sys;

/// What a close of the console is noted as: SIGHUP's number, a hangup's,
/// which `kill-emacs` then exits with.
const HANGUP: i32 = 1;

/// The live session's WAKE, which a close of the console calls.
static CONSOLE_WAKE: Mutex<Option<Arc<dyn Fn() + Send + Sync>>> = Mutex::new(None);

/// Whether the console routine is installed: once a process.
static CONSOLE_ROUTINE: OnceLock<()> = OnceLock::new();

/// Windows's `catch_termination_signals`: the console Romacs is started in
/// is the user's window, so Ctrl-C and Ctrl-Break typed there do not end
/// it (nor the programs it started, each on a hidden console of its own,
/// `proc_windows/spawn.rs`), and its close ends the session as a hangup
/// does on Unix. The
/// routine, on a thread Windows starts, runs no Lisp: it notes the close
/// and calls WAKE (the session's first quits the running command, as a C-g
/// does), then holds the close while the session runs `kill-emacs` (its
/// hook writes the checkpoint of unsaved text), until Windows ends the
/// process about five seconds after the close, whatever is left undone.
///
/// # Errors
/// A world build returns `EPERM`; else Windows's refusal of the routine.
// HOST(acquisition): the console control routine, and the wake it calls
pub fn catch_termination_signals(wake: Arc<dyn Fn() + Send + Sync>) -> io::Result<()> {
    gate(|| "handle the console's control events".into())?;
    *CONSOLE_WAKE.lock().unwrap_or_else(PoisonError::into_inner) = Some(wake);
    if CONSOLE_ROUTINE.get().is_none() {
        sys::handle_console_events(console_routine)?;
        let _ = CONSOLE_ROUTINE.set(());
    }
    Ok(())
}

/// The console control routine: nonzero for an event it took.
extern "system" fn console_routine(event: u32) -> i32 {
    match sys::console_event(event) {
        sys::ConsoleEvent::Interrupt => 1,
        sys::ConsoleEvent::Close => {
            super::process::note_termination(HANGUP);
            let wake = CONSOLE_WAKE.lock().unwrap_or_else(PoisonError::into_inner).clone();
            if let Some(wake) = wake { wake(); }
            std::thread::sleep(sys::CLOSE_HELD);
            1
        }
        sys::ConsoleEvent::Other => 0,
    }
}

/// No library a program names alone is looked for in the current directory
/// any more, where a file opened from a folder, or a shell's directory,
/// could have planted one (`vulkan-1.dll` on a system without it); the
/// program's folder, the system's and PATH stay. To be the first thing a
/// program does, before it loads a library by name.
///
/// # Errors
/// Windows's refusal.
// HOST(escape): the process's library search, which its children inherit at their start
pub fn library_search_without_current_directory() -> io::Result<()> {
    sys::library_search_without_current_directory()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::windows::process::CommandExt;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use windows_sys::Win32::System::Console::{CTRL_BREAK_EVENT, CTRL_C_EVENT, GenerateConsoleCtrlEvent, SetConsoleCtrlHandler};

    /// What the child is: `bare` (no routine) or `caught` (the session's).
    const ROLE: &str = "ROMACS_CONSOLE_ROUTINE_ROLE";

    /// Ctrl-C and Ctrl-Break, raised by Windows on a console of the child's
    /// own (`CREATE_NO_WINDOW`: no window, and no other process on it), end
    /// a process with the routine installed, and note no termination; and
    /// they end one without it, so the events did arrive.
    #[test]
    fn ctrl_c_and_ctrl_break_end_nothing_once_the_routine_is_in() {
        if let Ok(role) = std::env::var(ROLE) {
            // UNSAFE(std sets no console control flag)
            // SAFETY: the null routine with FALSE only clears this process's
            // inherited flag to ignore Ctrl-C, so the events are heard.
            unsafe { SetConsoleCtrlHandler(None, 0) };
            let woken = Arc::new(AtomicUsize::new(0));
            if role == "caught" {
                let counted = woken.clone();
                catch_termination_signals(Arc::new(move || { counted.fetch_add(1, Ordering::SeqCst); })).unwrap();
            }
            for event in [CTRL_C_EVENT, CTRL_BREAK_EVENT] {
                // UNSAFE(std raises no console event)
                // SAFETY: group 0, every process on this process's console, which is its own alone.
                unsafe { GenerateConsoleCtrlEvent(event, 0) };
                // Windows runs the routines on a thread it makes: time for a
                // loaded machine, so `bare` ends before it could say it lived.
                std::thread::sleep(std::time::Duration::from_secs(2));
            }
            println!("SURVIVED woken={} termination={:?}", woken.load(Ordering::SeqCst), super::super::process::termination_signal(true));
            return;
        }
        let test = format!("{}::ctrl_c_and_ctrl_break_end_nothing_once_the_routine_is_in", module_path!().split_once("::").unwrap().1);
        let run = |role: &str| {
            std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", &test, "--nocapture", "--test-threads", "1"]).env(ROLE, role)
                .creation_flags(0x0800_0000).output().unwrap()
        };
        let bare = run("bare");
        // STATUS_CONTROL_C_EXIT: Windows's own routine ended it.
        assert_eq!(bare.status.code(), Some(0xC000_013Au32.cast_signed()), "the events did not arrive: {}", String::from_utf8_lossy(&bare.stdout));
        let caught = run("caught");
        let said = String::from_utf8_lossy(&caught.stdout);
        assert!(caught.status.success(), "{said}{}", String::from_utf8_lossy(&caught.stderr));
        assert!(said.contains("SURVIVED woken=0 termination=None"), "{said}");
    }
}
