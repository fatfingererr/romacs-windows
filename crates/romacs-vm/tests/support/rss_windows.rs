//! This process's memory, for a test that reads `/proc` on Linux.
/// This process's resident memory in kB.
pub fn rss_kb() -> usize {
    use windows_sys::Win32::System::ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    let mut counters = PROCESS_MEMORY_COUNTERS::default();
    let size = u32::try_from(std::mem::size_of::<PROCESS_MEMORY_COUNTERS>()).unwrap();
    // UNSAFE(no crate in the lockfile reads a process's memory counters)
    // SAFETY: COUNTERS is this frame's, SIZE is its size, and the
    // pseudo-handle of this process is always valid.
    assert_ne!(unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), &raw mut counters, size) }, 0);
    counters.WorkingSetSize / 1024
}
