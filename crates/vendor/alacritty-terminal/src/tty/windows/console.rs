//! Romacs: what a terminal's owner keeps of its pseudoconsole and its shell
//! once the event loop has the rest: what it ends them by, and what it asks of
//! them. The counterpart of the pty's master and the shell's pidfd on Unix.

use std::io::{Error, Result};
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::sync::{Arc, Mutex, PoisonError};
use std::{mem, ptr};

use windows_sys::Win32::Foundation::{HANDLE, S_OK};
use windows_sys::Win32::System::Console::{
    COORD, ClosePseudoConsole, CreatePseudoConsole, HPCON, ResizePseudoConsole,
};
use windows_sys::Win32::System::JobObjects::{
    CreateJobObjectW, JOB_OBJECT_LIMIT_BREAKAWAY_OK, JOBOBJECT_BASIC_ACCOUNTING_INFORMATION,
    JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectBasicAccountingInformation,
    JobObjectExtendedLimitInformation, QueryInformationJobObject, SetInformationJobObject,
};
use windows_sys::Win32::System::Threading::TerminateProcess;

use crate::thread::spawn_named;

/// A pseudoconsole, closed once: by `close`, or when its last owner goes.
#[derive(Debug)]
pub struct Console(Mutex<Option<HPCON>>);

impl Console {
    /// One of SIZE that reads INPUT and writes OUTPUT, which it has duplicates
    /// of: the caller closes its own.
    pub(super) fn new(size: COORD, input: &OwnedHandle, output: &OwnedHandle) -> Result<Self> {
        let mut handle: HPCON = 0;
        // SAFETY: two open pipe ends and a handle to fill; the call keeps none of them.
        let made = unsafe {
            CreatePseudoConsole(size, input.as_raw_handle(), output.as_raw_handle(), 0, &mut handle)
        };
        if made != S_OK {
            return Err(Error::from_raw_os_error(made));
        }
        Ok(Self(Mutex::new(Some(handle))))
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Option<HPCON>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// WITH its handle, while it is not closed: the lock keeps it open meanwhile.
    pub(super) fn with<T>(&self, with: impl FnOnce(HPCON) -> T) -> Option<T> {
        self.lock().map(with)
    }

    /// Give it SIZE. One Windows refuses, or of a console that is closed, changes nothing.
    pub(super) fn resize(&self, size: COORD) {
        // SAFETY: the handle is open while the lock is held.
        let resized = self.with(|handle| unsafe { ResizePseudoConsole(handle, size) });
        if let Some(error) = resized.filter(|&result| result != S_OK) {
            log::warn!("a pseudoconsole keeps its size: {}", Error::from_raw_os_error(error));
        }
    }

    /// Close it, which tells every program on it to end and then ends it. Before Windows 11 24H2 this
    /// returns only once they have and their last output is read: never call it where that is read.
    fn close(&self) {
        // Taken first: a resize meanwhile finds it closed and does not wait for the close.
        let handle = self.lock().take();
        if let Some(handle) = handle {
            // SAFETY: taken out of its one place, so closed once and used no more.
            unsafe { ClosePseudoConsole(handle) }
        }
    }

    /// `close`, on a thread of its own.
    pub(super) fn close_soon(self: &Arc<Self>) {
        let console = Arc::clone(self);
        drop(spawn_named("pseudoconsole close", move || console.close()));
    }
}

impl Drop for Console {
    fn drop(&mut self) {
        self.close();
    }
}

/// A terminal's shell, its console, and the job that counts what it runs.
#[derive(Debug)]
pub struct Session {
    pub(super) console: Arc<Console>,
    pub(super) process: OwnedHandle,
    pub(super) job: OwnedHandle,
}

impl Session {
    /// Close the console, as a pty's master is closed: the shell and every program on the console end, and
    /// what they wrote is still read. A program with a window, which is on no console, goes on.
    pub fn hang_up(&self) {
        self.console.close_soon();
    }

    /// End the shell at once.
    pub fn kill(&self) {
        // SAFETY: the shell's process handle, open, with every right `CreateProcessW` gives.
        unsafe { TerminateProcess(self.process.as_raw_handle(), 1) };
    }

    /// Whether the shell runs nothing: nothing it started, or what that started, still runs. A program
    /// with a window counts too, though the shell does not wait for it.
    pub fn is_alone(&self) -> bool {
        // SAFETY: plain numbers, all zero.
        let mut counts: JOBOBJECT_BASIC_ACCOUNTING_INFORMATION = unsafe { mem::zeroed() };
        // SAFETY: the job's handle, open, and a structure of the size given; its length is not asked.
        let told = unsafe {
            QueryInformationJobObject(
                self.job.as_raw_handle(),
                JobObjectBasicAccountingInformation,
                (&raw mut counts).cast(),
                mem::size_of_val(&counts) as u32,
                ptr::null_mut(),
            )
        };
        told != 0 && counts.ActiveProcesses == 1
    }
}

/// A job for the shell and all it starts, which only counts them: closing it ends nothing, and a program
/// that asks to leave it may.
pub(super) fn counting_job() -> Result<OwnedHandle> {
    // SAFETY: an anonymous job with the default security.
    let job: HANDLE = unsafe { CreateJobObjectW(ptr::null(), ptr::null()) };
    if job.is_null() {
        return Err(Error::last_os_error());
    }
    // SAFETY: a handle CreateJobObjectW returned, owned from here.
    let job = unsafe { OwnedHandle::from_raw_handle(job) };
    // SAFETY: plain numbers, all zero.
    let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = unsafe { mem::zeroed() };
    limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_BREAKAWAY_OK;
    // SAFETY: the job's handle, open, and a structure of the size given.
    let set = unsafe {
        SetInformationJobObject(
            job.as_raw_handle(),
            JobObjectExtendedLimitInformation,
            (&raw const limits).cast(),
            mem::size_of_val(&limits) as u32,
        )
    };
    if set == 0 { Err(Error::last_os_error()) } else { Ok(job) }
}
