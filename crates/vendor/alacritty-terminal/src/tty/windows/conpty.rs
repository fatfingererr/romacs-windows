use log::warn;
use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;
use std::io::{Error, Result};
use std::os::windows::ffi::OsStrExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle, IntoRawHandle, OwnedHandle};
use std::sync::Arc;
use std::{mem, ptr};

use windows_sys::Win32::Foundation::HANDLE;
use windows_sys::Win32::System::Console::{COORD, SetConsoleCtrlHandler};
use windows_sys::core::PWSTR;

use windows_sys::Win32::System::Threading::{
    CREATE_UNICODE_ENVIRONMENT, CreateProcessW, DeleteProcThreadAttributeList,
    EXTENDED_STARTUPINFO_PRESENT, InitializeProcThreadAttributeList, LPPROC_THREAD_ATTRIBUTE_LIST,
    PROC_THREAD_ATTRIBUTE_JOB_LIST, PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE, PROCESS_INFORMATION,
    STARTF_USESTDHANDLES, STARTUPINFOEXW, STARTUPINFOW, UpdateProcThreadAttribute,
};

use crate::event::WindowSize;
use crate::tty::Options;
use crate::tty::windows::blocking::{UnblockedReader, UnblockedWriter};
use crate::tty::windows::child::ChildExitWatcher;
use crate::tty::windows::console::{Console, Session, counting_job};
use crate::tty::windows::{Pty, cmdline, win32_string};

const PIPE_CAPACITY: usize = crate::event_loop::READ_BUFFER_SIZE;

/// Romacs: the attribute list of one `CreateProcessW`, deleted when done with.
struct Attributes(Box<[usize]>);

impl Attributes {
    fn new(count: u32) -> Result<Self> {
        let mut size = 0;
        // SAFETY: the documented way to ask the size: no list, and a size to fill.
        unsafe { InitializeProcThreadAttributeList(ptr::null_mut(), count, 0, &mut size) };
        let mut list: Box<[usize]> = vec![0; size.div_ceil(mem::size_of::<usize>())].into();
        // SAFETY: a buffer of at least SIZE bytes, aligned as the list wants.
        let made = unsafe {
            InitializeProcThreadAttributeList(list.as_mut_ptr().cast(), count, 0, &mut size)
        };
        // No Attributes before it succeeds: only an initialized list is deleted.
        if made == 0 { Err(Error::last_os_error()) } else { Ok(Self(list)) }
    }

    fn list(&mut self) -> LPPROC_THREAD_ATTRIBUTE_LIST {
        self.0.as_mut_ptr().cast()
    }

    /// Set ATTRIBUTE to the SIZE bytes at VALUE, which stay there until the process is made.
    fn set(&mut self, attribute: u32, value: *const std::ffi::c_void, size: usize) -> Result<()> {
        // SAFETY: an initialized list with room for it; the callers' VALUEs outlive the list.
        let set = unsafe {
            UpdateProcThreadAttribute(
                self.list(),
                0,
                attribute as usize,
                value,
                size,
                ptr::null_mut(),
                ptr::null_mut(),
            )
        };
        if set == 0 { Err(Error::last_os_error()) } else { Ok(()) }
    }
}

impl Drop for Attributes {
    fn drop(&mut self) {
        // SAFETY: initialized in `new`, deleted only here.
        unsafe { DeleteProcThreadAttributeList(self.list()) }
    }
}

/// Romacs: whatever fails here is an error, and what was made before it is closed.
pub fn new(config: &Options, window_size: WindowSize) -> Result<Pty> {
    // Passing 0 as the size parameter allows the "system default" buffer
    // size to be used. There may be small performance and memory advantages
    // to be gained by tuning this in the future, but it's likely a reasonable
    // start point.
    let (conout, conout_pty) = miow::pipe::anonymous(0)?;
    let (conin_pty, conin) = miow::pipe::anonymous(0)?;
    // SAFETY: the raw handles of two pipe ends given up, owned from here.
    let (conin_pty, conout_pty) = unsafe {
        (
            OwnedHandle::from_raw_handle(conin_pty.into_raw_handle()),
            OwnedHandle::from_raw_handle(conout_pty.into_raw_handle()),
        )
    };

    let console = Arc::new(Console::new(window_size.into(), &conin_pty, &conout_pty)?);
    let job = counting_job()?;
    let process = start(config, &console, &job)?;
    // The console has its own: with ours open, its end would never be read.
    drop((conin_pty, conout_pty));

    // The shell runs now, so its console is never closed here, where nothing reads what it writes.
    let child_watcher = process
        .try_clone()
        .and_then(ChildExitWatcher::new)
        .inspect_err(|_| console.close_soon())?;
    let conin = UnblockedWriter::new(conin, PIPE_CAPACITY);
    let conout = UnblockedReader::new(conout, PIPE_CAPACITY);
    let session = Arc::new(Session { console, process, job });

    Ok(Pty::new(session, conout, conin, child_watcher))
}

/// Romacs: CONFIG's program on CONSOLE, in JOB from its first moment.
fn start(config: &Options, console: &Console, job: &OwnedHandle) -> Result<OwnedHandle> {
    // SAFETY: plain numbers and pointers, all null.
    let mut startup_info_ex: STARTUPINFOEXW = unsafe { mem::zeroed() };
    startup_info_ex.StartupInfo.lpTitle = std::ptr::null_mut() as PWSTR;
    startup_info_ex.StartupInfo.cb = mem::size_of::<STARTUPINFOEXW>() as u32;

    // Setting this flag but leaving all the handles as default (null) ensures the
    // PTY process does not inherit any handles from this Alacritty process.
    startup_info_ex.StartupInfo.dwFlags |= STARTF_USESTDHANDLES;

    let jobs: [HANDLE; 1] = [job.as_raw_handle()];
    let mut attributes = Attributes::new(2)?;
    attributes.set(
        PROC_THREAD_ATTRIBUTE_JOB_LIST,
        jobs.as_ptr().cast(),
        mem::size_of_val(&jobs),
    )?;

    // Prepare child process creation arguments.
    let mut cmdline = win32_string(&cmdline(config));
    let cwd = config.working_directory.as_ref().map(win32_string);
    let mut creation_flags = EXTENDED_STARTUPINFO_PRESENT;
    let custom_env_block = convert_custom_env(&config.env);
    let custom_env_block_pointer = match &custom_env_block {
        Some(custom_env_block) => {
            creation_flags |= CREATE_UNICODE_ENVIRONMENT;
            custom_env_block.as_ptr() as *mut std::ffi::c_void
        },
        None => ptr::null_mut(),
    };

    // A process started in a group of its own, as this one is, hears no Ctrl-C, and what it starts
    // inherits that: no program in the terminal could be interrupted.
    // SAFETY: no handler, only this process's own flag.
    unsafe { SetConsoleCtrlHandler(None, 0) };

    let made = console.with(|handle| {
        // The attribute's value is the handle itself, not where it is.
        attributes.set(
            PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE,
            ptr::without_provenance(handle as usize),
            mem::size_of_val(&handle),
        )?;
        startup_info_ex.lpAttributeList = attributes.list();
        // SAFETY: plain numbers and pointers, all null.
        let mut made: PROCESS_INFORMATION = unsafe { mem::zeroed() };
        // SAFETY: a mutable NUL-terminated line, a terminated block and folder or none, an initialized
        // list, and the console and the job it names, all alive across the call; nothing is inherited.
        let success = unsafe {
            CreateProcessW(
                ptr::null(),
                cmdline.as_mut_ptr(),
                ptr::null_mut(),
                ptr::null_mut(),
                false as i32,
                creation_flags,
                custom_env_block_pointer,
                cwd.as_ref().map_or_else(ptr::null, |s| s.as_ptr()),
                &startup_info_ex.StartupInfo as *const STARTUPINFOW,
                &mut made,
            )
        };
        if success == 0 {
            return Err(Error::last_os_error());
        }
        // SAFETY: the two handles the call returned, owned from here; the thread's is closed at once.
        Ok(unsafe {
            drop(OwnedHandle::from_raw_handle(made.hThread));
            OwnedHandle::from_raw_handle(made.hProcess)
        })
    });
    made.unwrap_or_else(|| Err(Error::other("the pseudoconsole is closed")))
}

// Windows environment variables are case-insensitive, and the caller is responsible for
// deduplicating environment variables, so do that here while converting.
//
// https://learn.microsoft.com/en-us/previous-versions/troubleshoot/windows/win32/createprocess-cannot-eliminate-duplicate-variables#environment-variables
fn convert_custom_env(custom_env: &HashMap<String, String>) -> Option<Vec<u16>> {
    // Windows inherits parent's env when no `lpEnvironment` parameter is specified.
    if custom_env.is_empty() {
        return None;
    }

    let mut entries = Vec::new();
    let mut all_env_keys = HashSet::new();
    for (custom_key, custom_value) in custom_env {
        let custom_key_os = OsStr::new(custom_key);
        if all_env_keys.insert(custom_key_os.to_ascii_uppercase()) {
            entries.push((custom_key_os.to_owned(), OsStr::new(&custom_value).to_owned()));
        } else {
            warn!(
                "Omitting environment variable pair with duplicate key: \
                 '{custom_key}={custom_value}'"
            );
        }
    }

    // Pull the current process environment after, to avoid overwriting the user provided one.
    for (inherited_key, inherited_value) in std::env::vars_os() {
        if all_env_keys.insert(inherited_key.to_ascii_uppercase()) {
            entries.push((inherited_key, inherited_value));
        }
    }

    // Romacs: in the order Windows asks for, by name without regard to case.
    entries.sort_by_cached_key(|(key, _)| key.to_ascii_uppercase());
    let mut converted_block = Vec::new();
    for (key, value) in &entries {
        add_windows_env_key_value_to_block(&mut converted_block, key, value);
    }
    converted_block.push(0);
    Some(converted_block)
}

// According to the `lpEnvironment` parameter description:
// https://learn.microsoft.com/en-us/windows/win32/api/processthreadsapi/nf-processthreadsapi-createprocessa#parameters
//
// > An environment block consists of a null-terminated block of null-terminated strings. Each
// string is in the following form:
// >
// > name=value\0
fn add_windows_env_key_value_to_block(block: &mut Vec<u16>, key: &OsStr, value: &OsStr) {
    block.extend(key.encode_wide());
    block.push('=' as u16);
    block.extend(value.encode_wide());
    block.push(0);
}

impl From<WindowSize> for COORD {
    fn from(window_size: WindowSize) -> Self {
        let lines = window_size.num_lines;
        let columns = window_size.num_cols;
        // Romacs: a side past the longest is the longest. A console of 32,767 takes its shell down with it.
        let side = |cells: u16| i16::try_from(cells).unwrap_or(i16::MAX).min(i16::MAX - 1);
        COORD { X: side(columns), Y: side(lines) }
    }
}
