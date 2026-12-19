//! What an arena asks of the system, on Windows, where none starts yet: the
//! Windows twin of `sys.rs`, and of what Unix's `map.rs` and the module
//! above answer themselves.
//!
//! An arena is a range mapped readable and writable whole and touched page
//! by page, which Linux backs with memory as it is touched. Windows can
//! reserve a range without memory too, but a page of it is usable only once
//! committed, so an arena there commits as it grows, and an image is mapped
//! at its address over a placeholder: work not done. Until then this
//! process's blocks are the production allocator's, all of them, from the
//! first to the last: `STATE` is `SYSTEM` from the first allocation, `ROUTE`
//! stays 0, and no slot is ever published, so `alloc`, `dealloc` and
//! `realloc` reach `FALLBACK` alone and no block changes hands. An arena
//! that starts later than the first block, or an adopted image, would need
//! that looked at again.
use super::{Locked, Ordering, PAGE, STATE, SYSTEM, Words};
use crate::subprocess::endpoint::EndpointRef;

/// No world images, and no arena: the production allocator serves the heap
/// and a world refuses.
#[must_use]
pub fn images_possible() -> bool { false }

/// Who serves a process whose arena did not start: here, every process, so
/// the allocator a restored one has on Linux.
pub(super) const FALLBACK: romacs_allocator::PlatformAllocator = romacs_allocator::PLATFORM_ALLOCATOR;

/// No range is reserved.
pub fn reserved(_: usize, _: usize) -> bool {
    false
}

/// No arena: what Linux answers where no range could be had. Allocates
/// nothing.
pub(super) fn start(_: &mut Locked) -> u8 {
    SYSTEM
}

/// What every view of an arena carries here: a type without values, so there
/// is no view of one. The field is private, so the arena's own code, which
/// the later work needs as it is, compiles as it does on Unix.
#[derive(Clone, Copy)]
pub(super) struct Unmapped(std::convert::Infallible);

/// Give pages of an arena back: there are none.
pub(super) fn release(words: Words, _: usize, _: usize) -> usize {
    match words.none.0 {}
}

/// Refused: there is no memory file to punch.
pub(super) fn punch(_: EndpointRef<'_>, _: u64, _: u64) -> std::io::Result<()> {
    Err(std::io::ErrorKind::Unsupported.into())
}

/// Where this process's executable loaded, for an image's record: 0, as on
/// Linux when it cannot be read. No image is written.
#[must_use]
pub fn executable_base() -> usize {
    0
}

/// The kernel's page size, which is the arena's on x86-64.
pub(super) fn os_page() -> usize {
    PAGE
}

/// The whole pages (`os_page`) inside the LEN bytes at AT, as (start,
/// len), or None: as Unix asks of its kernel's page.
pub(super) fn whole_os_pages(at: usize, len: usize) -> Option<(usize, usize)> {
    let start = at.checked_next_multiple_of(PAGE)?;
    let end = at.checked_add(len)? / PAGE * PAGE;
    (end > start).then(|| (start, end - start))
}

/// Whether a heap table may take its one large reservation (`table.rs`):
/// never here. The reservation is an allocation, 8 GiB the table touches
/// slowly, and Windows charges a block to the system's commit limit whole
/// when an allocator takes it, touched or not. The table copies to grow, as
/// on Linux under an address-space limit. Temporary: a table that reserves
/// its range and commits it in steps would neither move nor be charged.
pub fn may_reserve() -> bool {
    false
}

/// Give the system the whole pages in spare capacity a table reserved: none
/// does (`may_reserve`), and the call is only advice.
pub(crate) fn release_spare<T>(_: &mut [std::mem::MaybeUninit<T>]) {}

/// Give back the production allocator's free pages in a process it serves,
/// as `trim` does once an image is adopted: `STATE` says so once a block was
/// asked for. It may say so too in a process of another allocator that only
/// asked whether an arena runs, where this gives back nothing.
pub(super) fn trim_fallback() {
    if STATE.load(Ordering::Acquire) == SYSTEM {
        romacs_allocator::release_free();
    }
}
