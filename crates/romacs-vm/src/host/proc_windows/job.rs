//! A child's job: the counterpart of the process group `setsid` gives a child
//! on Linux. Closing it ends the processes still in it (kill-on-close), so a
//! killed child's managed descendants end with it, and so do a live child's
//! when the editor ends. A process may break away when it asks, so a job
//! contains only the descendants that stay assigned to it. After a normal
//! exit the job lets go (`release`): Linux leaves what an exited child
//! started running. Where Windows refuses that, the job is kept open
//! instead, and what it holds ends with the session (`children::ended`).
use std::io;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use windows_sys::Win32::System::JobObjects::{
    CreateJobObjectW, IsProcessInJob, JOB_OBJECT_LIMIT_BREAKAWAY_OK, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE, JOB_OBJECT_LIMIT_SILENT_BREAKAWAY_OK,
    JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation, QueryInformationJobObject, SetInformationJobObject, TerminateJobObject,
};
use windows_sys::Win32::System::Threading::GetCurrentProcess;

/// A new job that ends its processes when its last handle closes, and lets a
/// process break away when it asks.
pub(super) fn new() -> io::Result<OwnedHandle> {
    // UNSAFE(std has no job objects)
    // SAFETY: an anonymous job with the default security.
    let job = unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) };
    if job.is_null() { return Err(io::Error::last_os_error()); }
    // UNSAFE(std owns a handle only from a raw one)
    // SAFETY: a handle CreateJobObjectW returned, owned from here.
    let job = unsafe { OwnedHandle::from_raw_handle(job) };
    limit(&job, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE | JOB_OBJECT_LIMIT_BREAKAWAY_OK)?;
    Ok(job)
}

/// A new job for one process alone: it ends that one when its last handle
/// closes, and what the process starts is in no job of ours.
pub(super) fn lone() -> io::Result<OwnedHandle> {
    let job = new()?;
    limit(&job, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE | JOB_OBJECT_LIMIT_SILENT_BREAKAWAY_OK)?;
    Ok(job)
}

/// Closing JOB no longer ends what is in it: after the child's normal exit.
pub(super) fn release(job: &OwnedHandle) -> io::Result<()> {
    limit(job, JOB_OBJECT_LIMIT_BREAKAWAY_OK)
}

/// End every process in JOB now, with exit code CODE.
pub(super) fn kill(job: &OwnedHandle, code: u32) -> io::Result<()> {
    // UNSAFE(std has no job objects)
    // SAFETY: the job's handle, open.
    if unsafe { TerminateJobObject(job.as_raw_handle(), code) } == 0 { return Err(io::Error::last_os_error()); }
    Ok(())
}

/// Whether a child let go of outlives this process: not where whoever
/// started Romacs put it in a job that ends all it holds when closed (a build
/// tool, a service's runner), as the child is in that job too. Only the
/// innermost such job can be asked of; one further out goes unseen.
// HOST(pure): asks of this process's own job
pub(crate) fn outlived() -> io::Result<bool> {
    let mut inside = 0;
    // UNSAFE(std has no job objects)
    // SAFETY: this process's pseudo-handle, no job named (any), and INSIDE, a live local the call fills.
    if unsafe { IsProcessInJob(GetCurrentProcess(), std::ptr::null_mut(), &raw mut inside) } == 0 { return Err(io::Error::last_os_error()); }
    if inside == 0 { return Ok(true); }
    let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
    let size = u32::try_from(std::mem::size_of_val(&limits)).map_err(io::Error::other)?;
    // UNSAFE(std has no job objects)
    // SAFETY: no job named, so this process's own; LIMITS is a live local of the size given, and the length is not asked.
    if unsafe { QueryInformationJobObject(std::ptr::null_mut(), JobObjectExtendedLimitInformation, (&raw mut limits).cast(), size, std::ptr::null_mut()) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let flags = limits.BasicLimitInformation.LimitFlags;
    Ok(flags & JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE == 0 || flags & JOB_OBJECT_LIMIT_SILENT_BREAKAWAY_OK != 0)
}

fn limit(job: &OwnedHandle, flags: u32) -> io::Result<()> {
    let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
    limits.BasicLimitInformation.LimitFlags = flags;
    let size = u32::try_from(std::mem::size_of_val(&limits)).map_err(io::Error::other)?;
    // UNSAFE(std has no job objects)
    // SAFETY: the job's handle, open, and a limit structure of the size given.
    if unsafe { SetInformationJobObject(job.as_raw_handle(), JobObjectExtendedLimitInformation, (&raw const limits).cast(), size) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}
