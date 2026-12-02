//! The save arena: where a copy of the live VM is made (`world::save`), to
//! be written as a session image. It is reserved as a builder's arena is,
//! in BUILD, a shared mapping of a memory file, so its image is copied from
//! the file by the kernel (`write_save`); and opened for one copy, then
//! unmapped whole once the copy is written or abandoned, by a thread of its
//! own: giving back a few hundred megabytes takes tens of milliseconds.
//!
//! Only a thread that asks allocates there (`Routing`): the VM's thread
//! while a copy steps, the writer's while it settles the copy. Every other
//! thread, and those two the rest of the time, allocate as before. A
//! thread that panics allocates as before too: what its panic reports
//! outlives the arena. A block of the arena is freed into it whichever
//! thread frees it (`owner`), and nothing outside the copy refers into it,
//! so unmapping it frees the copy whole.
use super::*;

/// The save arena's lock: its own, so a copy's steps, which allocate there
/// alone, never wait on a thread that took the allocator's and was
/// preempted (`LockedOn`).
static SAVE_LOCK: AtomicBool = AtomicBool::new(false);
/// The save arena, while one is open.
pub(super) static SAVE_ARENA: Slot = Slot::new();

/// The save arena's lock, as a type (`Lock`).
pub(super) struct Saving;

impl Lock for Saving {
    #[inline]
    fn lock() -> &'static AtomicBool {
        &SAVE_LOCK
    }
}
/// Its memory file, while it is open.
static SAVE_BACKING: std::sync::Mutex<Option<OwnedFd>> = std::sync::Mutex::new(None);
/// The thread giving back the last arena closed, until it is joined: the
/// next one is opened once its range is given back.
static CLOSING: std::sync::Mutex<Option<std::thread::JoinHandle<()>>> = std::sync::Mutex::new(None);

thread_local! {
    /// Whether this thread asked for the save arena (`Routing`).
    static ROUTED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// The save arena, when it holds AT: what a free or a resize of a block no
/// other arena holds asks while one is open (`ROUTE`'s `SAVING`).
#[inline]
pub(super) fn holding(at: usize) -> Option<Published> {
    SAVE_ARENA.published().filter(|saved| saved.holds(at))
}

/// Whether this thread's new blocks come from the save arena, which is open
/// (`ROUTE`'s `SAVING`, which alone a process off a pass reads): it asked,
/// and it is not panicking.
#[inline]
pub(super) fn routed() -> bool {
    ROUTED.get() && !std::thread::panicking()
}

/// A block for LAYOUT from the save arena, zeroed when ZEROED: null when
/// it is spent.
pub(super) fn allocate_saved(layout: Layout, zeroed: bool) -> *mut u8 {
    let Some(arena) = SAVE_ARENA.published() else { return std::ptr::null_mut() };
    let (at, zero) = allocate_with(&mut LockedOn::<Saving>::take(), arena, layout);
    // Memory at or above the old zero mark was never handed out.
    if zeroed && at != 0 && at < zero {
        // UNSAFE(a new block is raw memory until it is returned; no type owns it)
        // SAFETY: AT is the block just taken for LAYOUT, LAYOUT.size() bytes
        // this call alone holds.
        unsafe { std::ptr::write_bytes(at as *mut u8, 0, layout.size().min(zero - at)) };
    }
    at as *mut u8
}

/// While this lives, this thread's new blocks come from the save arena.
pub struct Routing(());

impl Routing {
    /// Route this thread's blocks to the save arena, or None when none is
    /// open.
    #[must_use]
    pub fn begin() -> Option<Self> {
        SAVE_ARENA.get()?;
        ROUTED.set(true);
        Some(Routing(()))
    }
}

impl Drop for Routing {
    fn drop(&mut self) {
        ROUTED.set(false);
    }
}

/// Open the save arena: a memory file mapped shared at a random address in
/// BUILD, as large as an arena reserves. Why not, when one is open, the
/// last one is still being given back (a wait the caller never makes: it
/// tries again later), the heap is no arena, or no range could be had.
pub fn open_save() -> Result<(), String> {
    {
        let mut closing = CLOSING.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if closing.as_ref().is_some_and(|thread| !thread.is_finished()) {
            return Err("the last save arena is still being given back".into());
        }
        if let Some(closed) = closing.take() {
            let _ = closed.join();
        }
    }
    if state() != ARENA {
        return Err("the heap is no arena".into());
    }
    let reserve = reserve().ok_or("no room under the address-space limit")?;
    let flags = rustix::fs::MemfdFlags::CLOEXEC;
    // HOST(rustix::file, pure): in-process memory: the save arena's memory file, which no other process
    // sees; no Lisp value depends on it
    let fd = rustix::fs::memfd_create(c"romacs-save-arena", flags).map_err(|e| format!("save arena: {e}"))?;
    // HOST(rustix::file, pure): in-process memory: sizing the save arena's memory file
    rustix::fs::ftruncate(&fd, reserve as u64).map_err(|e| format!("save arena: {e}"))?;
    let mut locked = LockedOn::<Saving>::take();
    if SAVE_ARENA.get().is_some() {
        return Err("a save arena is open".into());
    }
    for _ in 0..8 {
        let mut random = [0u8; size_of::<usize>()];
        // HOST(rustix::query, pure): a random address for the save arena; no Lisp value depends on it
        if rustix::rand::getrandom(&mut random, rustix::rand::GetRandomFlags::empty()) != Ok(random.len()) {
            break;
        }
        let base = map::base_in(BUILD.0, BUILD.1, reserve, usize::from_ne_bytes(random));
        if let Ok(mapping) = map::map(&map::place(base, reserve), base, reserve, &map::Of::File { fd: fd.as_fd(), shared: true }) {
            mapping.keep();
            SAVE_ARENA.publish(base, reserve);
            ROUTE.fetch_or(SAVING, Ordering::Release);
            let Some(mut heap) = locked.heap(&SAVE_ARENA) else { break };
            heap.magic = MAGIC;
            heap.base = base;
            heap.reserve = reserve;
            heap.top = base + HEADER_BYTES;
            heap.zero = heap.top;
            heap.dirty = heap.top;
            drop(locked);
            *SAVE_BACKING.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(fd);
            return Ok(());
        }
    }
    Err("save arena: no range in the window".into())
}

/// Close the save arena: no thread routes to it from now on, and a thread
/// of its own, at idle priority, unmaps it and closes its memory file. What
/// it holds is given up with it: nothing outside the copy it holds refers
/// into it.
pub fn close_save() {
    let mut locked = LockedOn::<Saving>::take();
    let used = locked.heap(&SAVE_ARENA).map(|heap| heap.top);
    let closed = SAVE_ARENA.get();
    if closed.is_some() {
        ROUTE.fetch_and(!SAVING, Ordering::Release);
        SAVE_ARENA.unpublish();
    }
    drop(locked);
    let backing = SAVE_BACKING.lock().unwrap_or_else(std::sync::PoisonError::into_inner).take();
    let Some((base, reserve)) = closed else { return };
    let used = used.unwrap_or(base + reserve);
    // HOST(pure): starts a thread of this process, no outside resource (rule 5)
    let closing = std::thread::Builder::new().name("romacs-save-arena".into()).spawn(move || {
        crate::host::lower_priority(crate::host::Priority::Idle);
        give_up_in_pieces(base, used, base + reserve);
        drop(backing);
    });
    match closing {
        Ok(closing) => *CLOSING.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(closing),
        // The memory file went with the closure; the mapping holds its pages.
        Err(_) => map::give_up(base, reserve),
    }
}

/// How much of a save arena's used part is given up at once: an unmap holds
/// the process's address-space lock for writing while it runs, and the
/// render thread's faults and mappings wait on it.
const PIECE: usize = 32 << 20;

/// Give up the save arena from BASE to END, its used part, to USED, a
/// piece at a time with a yield between, then the rest at once.
fn give_up_in_pieces(base: usize, used: usize, end: usize) {
    let mut at = base;
    while at < used.min(end) {
        let len = PIECE.min(end - at);
        map::give_up(at, len);
        at += len;
        std::thread::yield_now();
    }
    if at < end {
        map::give_up(at, end - at);
    }
}

/// Whether AT lies in the open save arena.
pub(super) fn in_save(at: usize) -> bool {
    SAVE_ARENA.holds(at)
}

/// The save arena's census (`Census`), and the bytes its memory file
/// holds: None when none is open.
#[must_use]
pub fn save_census() -> Option<(Census, u64)> {
    let census = census_of::<Saving>(&[&SAVE_ARENA])?;
    let backing = SAVE_BACKING.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    // HOST(rustix::file, pure): the bytes the save arena's memory file holds
    let held = backing.as_ref().and_then(|fd| rustix::fs::fstat(fd).ok()).map_or(0, |stat| stat.st_blocks as u64 * 512);
    SAVE_ARENA.get().map(|_| (census, held))
}

/// Write the save arena to FILE as an image with FIELDS (its length is set
/// here), as `write_image` writes a builder's: free blocks zeroed, holes
/// where no page was touched. Nothing allocates in the arena meanwhile, its
/// copy being done, so the file is copied without the allocator's lock.
///
/// # Safety
/// FIELDS.root must be the address of a live allocation of the arena the
/// image's reader takes ownership of.
// UNSAFE(only the caller knows what FIELDS.root holds, which the reader takes)
pub unsafe fn write_save(file: &std::fs::File, mut fields: ImageFields) -> std::io::Result<usize> {
    let backing = SAVE_BACKING.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let Some(fd) = backing.as_ref() else { return Err(std::io::Error::other("no save arena is open")) };
    let mut locked = LockedOn::<Saving>::take();
    let Some(mut heap) = locked.heap(&SAVE_ARENA) else { return Err(std::io::Error::other("no save arena is open")) };
    super::write::scrub(&mut heap);
    fields.len = heap.top - heap.base;
    heap.image = fields;
    drop(locked);
    super::write::copy_extents(fd.as_fd(), file.as_fd(), fields.len).map(|()| fields.len)
}
