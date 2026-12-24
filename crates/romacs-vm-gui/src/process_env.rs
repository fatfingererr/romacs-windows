//! What the process's own environment is given before anything reads it.

/// Set it: the Vulkan driver reads `RADV_PERFTEST` when the display makes its
/// instance, and this program's own Rust finds the user's files under `HOME`,
/// which Windows starts a program without. On Windows first take the current
/// folder out of the library search, before the display loads any library by
/// name (wgpu's `vulkan-1.dll`). To be main's first statement.
pub fn prepare() {
    #[cfg(windows)]
    if let Err(error) = romacs_vm::host::library_search_without_current_directory() {
        eprintln!("romacs: the current folder stays in the library search: {error}");
    }
    let perftest = romacs_renderer_wgpu::gpu_policy::radv_perftest(std::env::var("RADV_PERFTEST").ok().as_deref()).map(Into::into);
    for (name, value) in [("RADV_PERFTEST", perftest), ("HOME", romacs_vm::host::missing_home())] {
        let Some(value) = value else { continue };
        // UNSAFE(setting a variable of the process: no crate sets one another thread may be reading)
        // SAFETY: main's first statement, so no thread this program
        // starts exists yet. Of what runs before main, only the
        // allocator's constructor can start a thread: it reads its
        // configuration from the environment on this thread and returns,
        // and the purge thread it can be asked to start
        // (`background_thread`) never reads or writes the environment.
        // So nothing touches it concurrently.
        unsafe { std::env::set_var(name, value) };
    }
}
