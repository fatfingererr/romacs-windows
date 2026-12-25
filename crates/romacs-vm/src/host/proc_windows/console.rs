//! Ctrl-C on a child's console: `interrupt-process`, and a quit's first stop
//! of a `call-process` child (`subprocess/windows.rs` `signal`). Each child
//! has a hidden console of its own (`spawn`), shared only with what it
//! starts. Windows raises a console event only on the caller's own console,
//! and the editor keeps its own: a short-lived helper, this program run as
//! `--console-signal` (`signal_console`), joins the child's console and
//! raises Ctrl-C there. Every process on that console hears it, as a
//! terminal's foreground group hears ^C, and no process on another console
//! does. GNU's w32proc.c `sys_kill` types Ctrl-C into the child's console
//! window to the same end; a console without a window takes no keys.
//!
//! A program that links this crate and interrupts children answers
//! `--console-signal` first thing, as `romacs-vm-gui` and `romacs-vm` do;
//! this crate's own tests run themselves as the helper (`tests`). The
//! other tools of the crate (`romacs-vm-load` and the like) interrupt
//! none.
//!
//! The helper is given an inherited handle to the child, not its pid: a
//! handle names that process alone, while a pid may be another's once the
//! process exits. It is also told the editor's pid, and raises nothing on a
//! console the editor is on: a window program that joined its parent's
//! console has no console of its own to interrupt.
use std::ffi::OsString;
use std::io;
use std::os::windows::io::{AsRawHandle, OwnedHandle};
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::Duration;
use windows_sys::Win32::Foundation::WAIT_OBJECT_0;
use windows_sys::Win32::System::Console::{AttachConsole, CTRL_C_EVENT, FreeConsole, GenerateConsoleCtrlEvent, GetConsoleProcessList, SetConsoleCtrlHandler};
use windows_sys::Win32::System::Threading::{DETACHED_PROCESS, GetProcessId, WaitForSingleObject};

/// The helper's option.
pub const OPTION: &str = "--console-signal";
/// What gives the helper the child's handle: its number.
const HANDLE_VAR: &str = "ROMACS_CONSOLE_SIGNAL";
/// What gives the helper the editor's pid.
const EDITOR_VAR: &str = "ROMACS_CONSOLE_SIGNAL_EDITOR";
/// How often, and how many times, the helper's end is looked for: it
/// starts, joins a console and raises one event, in some tens of
/// milliseconds; two seconds at most hold the session.
const HELPER_POLL: Duration = Duration::from_millis(10);
const HELPER_POLLS: u32 = 200;
/// The helper's exit codes: Ctrl-C raised, or the child had exited; no
/// handle given; the child's console could not be joined; Windows refused
/// the event; the child is on the editor's own console.
const RAISED: i32 = 0;
const NO_HANDLE: i32 = 2;
const NO_CONSOLE: i32 = 3;
const NOT_RAISED: i32 = 4;
const SHARED: i32 = 5;

/// Ctrl-C on PROCESS's console, through the helper, waited for two seconds
/// at most.
///
/// # Errors
/// The helper could not start, or did not end in time (it is then ended);
/// the child has no console of its own (a window program); Windows refused
/// the event.
pub(super) fn interrupt(process: &OwnedHandle) -> io::Result<()> {
    interrupt_as(process, std::process::id())
}

/// `interrupt`, the helper told that EDITOR is the editor.
fn interrupt_as(process: &OwnedHandle, editor: u32) -> io::Result<()> {
    let mut helper = start(process, editor)?;
    for _ in 0..HELPER_POLLS {
        if let Some(status) = helper.try_wait()? { return verdict(status.code(), process); }
        std::thread::sleep(HELPER_POLL);
    }
    let _ = helper.kill();
    let _ = helper.wait();
    Err(io::Error::new(io::ErrorKind::TimedOut, "The helper raising Ctrl-C on the process's console did not end"))
}

/// What the helper's exit CODE says of interrupting PROCESS.
fn verdict(code: Option<i32>, process: &OwnedHandle) -> io::Result<()> {
    match code {
        Some(RAISED) => Ok(()),
        // It exited meanwhile: nothing to interrupt, as Unix ignores kill's answer then.
        Some(NO_CONSOLE) if super::children::has_exited(process) => Ok(()),
        Some(NO_CONSOLE | SHARED) => Err(io::Error::new(io::ErrorKind::Unsupported,
            "The process has no console of its own to raise Ctrl-C on: a window program, or one on Romacs's own console")),
        code => Err(io::Error::other(format!("The helper raising Ctrl-C on the process's console ended with {code:?}"))),
    }
}

/// The helper, started on PROCESS for EDITOR: its handle inherited, while no other
/// spawn's is inheritable (`spawn::serial`); no console of its own, so it
/// can join the child's.
fn start(process: &OwnedHandle, editor: u32) -> io::Result<std::process::Child> {
    let (program, args) = helper_command()?;
    let _serial = super::spawn::serial();
    let inherited = super::spawn::inheritable(process)?;
    let mut command = Command::new(program);
    command.args(args).env(HANDLE_VAR, inherited.as_raw_handle().addr().to_string()).env(EDITOR_VAR, editor.to_string())
        .stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).creation_flags(DETACHED_PROCESS);
    command.spawn()
}

/// The helper's program and its arguments: this program with `OPTION`, or
/// in this crate's tests the test program running `tests::helper_role`.
fn helper_command() -> io::Result<(PathBuf, Vec<OsString>)> {
    let program = std::env::current_exe()?;
    #[cfg(test)]
    let args = tests::helper_args();
    #[cfg(not(test))]
    let args = vec![OsString::from(OPTION)];
    Ok((program, args))
}

/// This process as the helper (`--console-signal`): Ctrl-C raised on the
/// console of the child whose inherited handle `ROMACS_CONSOLE_SIGNAL`
/// names, unless the editor (`ROMACS_CONSOLE_SIGNAL_EDITOR`) is on it too.
/// Its exit code: 0 raised, or the child had exited; 2 no handle; 3 that
/// console could not be joined (the child has none, or it is gone); 4
/// Windows refused the event; 5 the editor is on that console. It ignores
/// Ctrl-C from before it joins, and it starts nothing that could inherit
/// that.
// HOST(escape): raises Ctrl-C on another process's console
#[must_use]
pub fn signal_console() -> i32 {
    let Some(raw) = std::env::var(HANDLE_VAR).ok().and_then(|value| value.parse::<usize>().ok()) else { return NO_HANDLE };
    let child = std::ptr::with_exposed_provenance_mut(raw);
    // UNSAFE(std has no process id from a handle)
    // SAFETY: a handle this process inherited; an invalid one yields 0.
    let pid = unsafe { GetProcessId(child) };
    if pid == 0 { return NO_HANDLE; }
    // UNSAFE(std waits on no inherited handle)
    // SAFETY: the inherited process handle, open; a zero timeout only looks.
    if unsafe { WaitForSingleObject(child, 0) } == WAIT_OBJECT_0 { return RAISED; }
    let editor = std::env::var(EDITOR_VAR).ok().and_then(|value| value.parse::<u32>().ok());
    // UNSAFE(std joins no console)
    // SAFETY: calls on this process's console state alone, from its one
    // thread; the routine is the null one, ignoring Ctrl-C in this process.
    unsafe {
        SetConsoleCtrlHandler(None, 1);
        FreeConsole();
        if AttachConsole(pid) == 0 { return NO_CONSOLE; }
    }
    // A console whose processes cannot be listed is taken for the editor's.
    let shared = editor.is_some_and(|editor| on_this_console().is_none_or(|ids| ids.contains(&editor)));
    // UNSAFE(std raises no console event)
    // SAFETY: an event on the console this process joined, and its leaving
    // that console, from its one thread.
    unsafe {
        let raised = !shared && GenerateConsoleCtrlEvent(CTRL_C_EVENT, 0) != 0;
        FreeConsole();
        if shared { SHARED } else if raised { RAISED } else { NOT_RAISED }
    }
}

/// The pids of the processes on this process's console; None when Windows
/// does not list them (this process is on it, so a list has one at least).
fn on_this_console() -> Option<Vec<u32>> {
    let mut ids = vec![0u32; 64];
    loop {
        let room = u32::try_from(ids.len()).unwrap_or(u32::MAX);
        // UNSAFE(std lists no console's processes)
        // SAFETY: a buffer of ROOM ids, written up to ROOM.
        let count = unsafe { GetConsoleProcessList(ids.as_mut_ptr(), room) } as usize;
        if count == 0 { return None; }
        if count <= ids.len() { ids.truncate(count); return Some(ids); }
        ids.resize(count, 0);
    }
}

#[cfg(test)]
#[path = "console_tests.rs"]
mod tests;
