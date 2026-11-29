//! A table's storage: its entries, colours or cards, in one `Vec`.
//!
//! Everything that reads or writes one element goes through `at` or `at_mut`
//! (and the `Index` impls built on them; without owner heaps, also
//! `pair_mut`); everything that reads
//! the elements whole, or changes their number or address, goes through
//! `Deref` or the `Vec` methods this type forwards.
//!
//! With `owner-heaps`, two mutators on two threads may share one table's
//! storage (the twin, P2-BUILD-PLAN §3 P1). Exclusive, a storage is its
//! `Vec`, and every accessor indexes it as without the feature, beta's code
//! exactly. Shared, the master parks its `Vec` in the storage's `Share`
//! (`park`: the header moves, the buffer stays) and the twin's table holds a
//! view of it (`View`: the buffer's address and length): both own `vec`s
//! are then empty, so every access of either takes the cold path, which
//! reaches its element through a raw pointer, one element at a time, and
//! where a table's reader check runs. No reference to the elements whole is
//! formed while shared: every whole-elements or length path asserts the
//! storage is not shared. Each mutator writes only the entries of its own
//! heap (`owner_thread.rs` refuses the rest).
use std::ops::{Deref, DerefMut, Index, IndexMut};

/// A table's elements.
#[derive(romacs_snapshot::Snapshot)]
#[snapshot(check = "Storage::exclusive")]
pub(crate) struct Storage<T> {
    vec: Vec<T>,
    /// Another mutator shares these elements, or this is a twin's view of
    /// the master's: nothing changes their length or address, or reads them
    /// whole. Out of line, so an exclusive storage is its `Vec` and one null
    /// pointer, and every accessor's hot path is the `Vec`'s.
    #[cfg(feature = "owner-heaps")]
    share: Option<Box<Share<T>>>,
}

/// What a shared storage, or a view, keeps beside its `Vec`, which is then
/// empty: a shared master's elements are parked here, so its own `vec`
/// indexes nothing and every access, the master's too, takes the cold path.
#[cfg(feature = "owner-heaps")]
#[derive(romacs_snapshot::Snapshot)]
struct Share<T> {
    /// A shared master's elements. Moving a `Vec` moves only its header
    /// (pointer, length, capacity): the buffer, and so every view's
    /// address, stays where it was.
    parked: Vec<T>,
    /// The master's elements, when this is a twin's view of them: `vec` is
    /// then empty.
    view: Option<View>,
    /// How many views of the master's elements live: kept by the master and
    /// each of its views, so neither its drop nor `unshare` can happen while
    /// one does.
    views: std::sync::Arc<std::sync::atomic::AtomicUsize>,
}

/// Another table's elements: the address of the first, its provenance
/// exposed when the view was made, and how many there are.
#[cfg(feature = "owner-heaps")]
#[derive(Clone, Copy, romacs_snapshot::Snapshot)]
struct View {
    address: usize,
    len: usize,
}

impl<T> Default for Storage<T> {
    fn default() -> Self {
        Self::from(Vec::new())
    }
}

impl<T> From<Vec<T>> for Storage<T> {
    fn from(vec: Vec<T>) -> Self {
        Self {
            vec,
            #[cfg(feature = "owner-heaps")]
            share: None,
        }
    }
}

impl<T> Storage<T> {
    /// How many elements there are.
    #[inline(always)]
    pub(crate) fn len(&self) -> usize {
        // A view's `vec` is empty: only then is its length elsewhere.
        #[cfg(feature = "owner-heaps")]
        if self.vec.is_empty() {
            return self.viewed_len();
        }
        self.vec.len()
    }
    #[inline(always)]
    pub(crate) fn is_empty(&self) -> bool {
        self.len() == 0
    }
    /// Element I.
    #[inline(always)]
    pub(crate) fn at(&self, i: usize) -> &T {
        #[cfg(not(feature = "owner-heaps"))]
        return &self.vec[i];
        #[cfg(feature = "owner-heaps")]
        {
            // Exclusive (a shared or viewing storage's `vec` is empty): beta's indexing.
            if i < self.vec.len() {
                return &self.vec[i];
            }
            let element = self.parked_or_viewed(i);
            // SAFETY: ELEMENT is element I of a live allocation, in bounds
            // (checked against `vec`'s length, or the view's in `viewed`);
            // the master outlives every view (`Share::views`). No reference to the
            // elements whole exists while they are shared (`exclusive`). By
            // `view`'s contract element I is on this storage's side or on the
            // nobody's-to-write side, decided before this call, so no other
            // storage forms a `&mut` to it: the shared borrow aliases none.
            // UNSAFE(raw element access: two threads share one table's elements, and no crate in Cargo.lock reaches one element of a Vec another thread writes beside without a whole-slice reference)
            unsafe { &*element }
        }
    }
    /// Element I, to change.
    #[inline(always)]
    pub(crate) fn at_mut(&mut self, i: usize) -> &mut T {
        #[cfg(not(feature = "owner-heaps"))]
        return &mut self.vec[i];
        #[cfg(feature = "owner-heaps")]
        {
            if i < self.vec.len() {
                return &mut self.vec[i];
            }
            let element = self.viewed_mut(i);
            // SAFETY: ELEMENT is element I of a live allocation, in bounds,
            // its pointer taken from `&mut self` (or the view's exposed
            // address); the master outlives every view (`Share::views`). No
            // reference to the elements whole exists while they are shared.
            // By `view`'s contract element I is on this storage's side,
            // decided before this call, so no other storage forms any
            // reference to it, and `&mut self` makes this the only one here.
            // UNSAFE(raw element access: two threads share one table's elements, and no crate in Cargo.lock reaches one element of a Vec another thread writes beside without a whole-slice reference)
            unsafe { &mut *element }
        }
    }
    /// Element TARGET to change, beside element SOURCE to read: two
    /// different elements. Without owner heaps only: with them, no two
    /// elements are borrowed at once (callers copy the source first).
    #[cfg(not(feature = "owner-heaps"))]
    pub(crate) fn pair_mut(&mut self, target: usize, source: usize) -> (&mut T, &T) {
        assert_ne!(target, source, "two different elements");
        if source < target {
            let (low, high) = self.vec.split_at_mut(target);
            (&mut high[0], &low[source])
        } else {
            let (low, high) = self.vec.split_at_mut(source);
            (&mut low[target], &high[0])
        }
    }
    /// The view's element I, or a panic past it: a pointer only, with the
    /// view's provenance.
    #[cfg(feature = "owner-heaps")]
    #[cold]
    #[inline(never)]
    #[track_caller]
    fn viewed(&self, i: usize) -> *mut T {
        match self.share.as_deref().map(|share| share.view) {
            Some(Some(view)) if i < view.len => std::ptr::with_exposed_provenance_mut::<T>(view.address).wrapping_add(i),
            _ => panic!("index out of bounds: the len is {} but the index is {i}", self.len()),
        }
    }
    /// Element I of a view or of a shared master's parked elements, to read:
    /// a pointer only.
    #[cfg(feature = "owner-heaps")]
    #[cold]
    #[inline(never)]
    #[track_caller]
    fn parked_or_viewed(&self, i: usize) -> *const T {
        match self.share.as_deref() {
            Some(share) if share.view.is_none() && i < share.parked.len() => share.parked.as_ptr().wrapping_add(i),
            _ => self.viewed(i).cast_const(),
        }
    }
    /// As `parked_or_viewed`, to change: a parked element's pointer taken
    /// from `&mut self` (`Vec::as_mut_ptr`, no reference to the elements).
    #[cfg(feature = "owner-heaps")]
    #[cold]
    #[inline(never)]
    #[track_caller]
    fn viewed_mut(&mut self, i: usize) -> *mut T {
        match self.share.as_deref_mut() {
            Some(share) if share.view.is_none() && i < share.parked.len() => return share.parked.as_mut_ptr().wrapping_add(i),
            _ => {}
        }
        self.viewed(i)
    }
    /// The view's length, or an empty storage's 0.
    #[cfg(feature = "owner-heaps")]
    #[cold]
    #[inline(never)]
    fn viewed_len(&self) -> usize {
        self.share.as_deref().map_or(0, |share| share.view.map_or(share.parked.len(), |view| view.len))
    }
    /// Element I, if there is one.
    #[inline(always)]
    pub(crate) fn get(&self, i: usize) -> Option<&T> {
        #[cfg(not(feature = "owner-heaps"))]
        return (i < self.len()).then(|| self.at(i));
        #[cfg(feature = "owner-heaps")]
        if i < self.vec.len() { Some(&self.vec[i]) } else { self.viewed_get(i) }
    }
    /// A view's element I, if there is one.
    #[cfg(feature = "owner-heaps")]
    #[cold]
    #[inline(never)]
    fn viewed_get(&self, i: usize) -> Option<&T> {
        (i < self.len()).then(|| self.at(i))
    }
    /// The elements may change length or be read whole: the storage is
    /// neither shared nor a view.
    #[inline(always)]
    #[track_caller]
    fn exclusive(&self) {
        #[cfg(feature = "owner-heaps")]
        assert!(self.share.is_none(), "a shared table's elements changed length or were read whole");
    }
    /// Whether the elements are this storage's alone: neither shared nor a
    /// view, with no view of them living. What a world image's capture and
    /// census require before they walk a table (`Vm::tables_exclusive`).
    pub(crate) fn is_exclusive(&self) -> bool {
        #[cfg(feature = "owner-heaps")]
        return self.share.is_none();
        #[cfg(not(feature = "owner-heaps"))]
        true
    }
    /// The `Vec`, to change its length or reservation.
    #[track_caller]
    fn vec_mut(&mut self) -> &mut Vec<T> {
        self.exclusive();
        &mut self.vec
    }
    /// The elements this storage indexes inline, as a slice, with no check:
    /// all of them while exclusive, none while shared or a view.
    #[cfg(feature = "owner-heaps")]
    #[inline(always)]
    pub(crate) fn exclusive_slice_mut(&mut self) -> &mut [T] {
        &mut self.vec
    }
    /// The elements whole, as a slice: never while shared.
    #[track_caller]
    pub(crate) fn as_slice(&self) -> &[T] {
        self
    }
    pub(crate) fn capacity(&self) -> usize {
        self.vec.capacity()
    }
    pub(crate) fn as_ptr(&self) -> *const T {
        self.vec.as_ptr()
    }
    pub(crate) fn as_mut_ptr(&mut self) -> *mut T {
        self.vec_mut().as_mut_ptr()
    }
    pub(crate) fn push(&mut self, value: T) {
        self.vec_mut().push(value);
    }
    pub(crate) fn reserve(&mut self, additional: usize) {
        self.vec_mut().reserve(additional);
    }
    pub(crate) fn try_reserve_exact(&mut self, additional: usize) -> Result<(), std::collections::TryReserveError> {
        self.vec_mut().try_reserve_exact(additional)
    }
    pub(crate) fn shrink_to(&mut self, min_capacity: usize) {
        self.vec_mut().shrink_to(min_capacity);
    }
    pub(crate) fn truncate(&mut self, len: usize) {
        self.vec_mut().truncate(len);
    }
    pub(crate) fn extend(&mut self, values: impl IntoIterator<Item = T>) {
        self.vec_mut().extend(values);
    }
    pub(crate) fn splice(&mut self, range: std::ops::Range<usize>, values: impl IntoIterator<Item = T>) {
        self.vec_mut().splice(range, values);
    }
    pub(crate) fn retain_mut(&mut self, keep: impl FnMut(&mut T) -> bool) {
        self.vec_mut().retain_mut(keep);
    }
}

impl Storage<u8> {
    /// Set card byte I. Shared, a byte already set is only read: the cards a
    /// shared phase admits are set before it begins (PLAN §2), so two mutators
    /// storing into one card's entries never write its byte.
    #[inline(always)]
    pub(crate) fn dirty(&mut self, i: usize) {
        #[cfg(feature = "owner-heaps")]
        if i >= self.vec.len() {
            return self.dirty_shared(i);
        }
        *self.at_mut(i) = 1;
    }
    /// `dirty`, shared: a set byte is only read.
    #[cfg(feature = "owner-heaps")]
    #[cold]
    #[inline(never)]
    fn dirty_shared(&mut self, i: usize) {
        if *self.at(i) == 0 {
            *self.at_mut(i) = 1;
        }
    }
}

impl<T: Clone> Storage<T> {
    pub(crate) fn resize(&mut self, len: usize, value: T) {
        self.vec_mut().resize(len, value);
    }
}

#[cfg(feature = "owner-heaps")]
impl<T> Storage<T> {
    /// A view of these elements for a twin mutator's table: shared from now
    /// until `unshare`, so neither side changes their length or address, and
    /// the master can be neither dropped nor unshared while the view lives
    /// (both abort or panic: `Share::views`).
    ///
    /// # Safety
    /// From this call until the last view of these elements is dropped, the
    /// caller gives every element index exactly one of three sides, and keeps
    /// to it:
    /// - **the master's**: reached, by any reference, only through this
    ///   `Storage` (`self`), never through a view;
    /// - **one view's**: reached, by any reference, only through that one
    ///   view, never through `self` or another view;
    /// - **nobody's to write**: read through `self` or any view, written by
    ///   none of them.
    ///
    /// No `&mut` is ever formed for an index on the nobody's-to-write side,
    /// even to read through it: only `at` reaches such an index.
    ///
    /// The side is decided before the first reference to the element is
    /// formed, from data that no other side writes, and never changes while a
    /// view lives. For a table's entries and colours, owner_thread.rs gives
    /// it by the entry's heap: the master's home heap to the master, the
    /// twin's home heap to the twin's view, the world's and frozen entries
    /// to nobody's to write, and every other heap to no side at all (no
    /// reference is formed). An `H_BUF` entry (a buffer handle) and its
    /// colour go to the side of the handle's owner instead, read before
    /// either is borrowed from metadata no mutator writes while a view lives
    /// (the buffer's heap, fixed at its first turn, in each mutator's own
    /// copy of its owner turns); a handle owned by neither home is no side. For its cards, every index is nobody's to write:
    /// the phase's cards are set before it, and `dirty` only reads a set one.
    /// A payload read on the nobody's-to-write side must have no state its
    /// shared reference writes (a `Cell`, a cache, a backing allocation
    /// another entry shares): PLAN §5.3's census proves each, or guards it.
    // UNSAFE(raw element access: a view shares another table's elements, and its safety is the caller's partition of them, which no type here can state)
    pub(crate) unsafe fn view(&mut self) -> Self {
        let share = self.parked_share();
        assert!(share.view.is_none(), "a view of a view");
        let views = share.views.clone();
        views.fetch_add(1, std::sync::atomic::Ordering::AcqRel);
        let view = View { address: share.parked.as_mut_ptr().expose_provenance(), len: share.parked.len() };
        Self { vec: Vec::new(), share: Some(Box::new(Share { parked: Vec::new(), view: Some(view), views })) }
    }
    /// Park the elements: shared from now until `unshare`, this storage's
    /// own `vec` empty, so every access takes the cold path. The `Vec`'s
    /// header moves into the `Share`; its buffer does not.
    pub(crate) fn park(&mut self) {
        self.parked_share();
    }
    /// `park`, and the `Share` the elements are parked in.
    fn parked_share(&mut self) -> &mut Share<T> {
        let vec = &mut self.vec;
        self.share.get_or_insert_with(|| Box::new(Share { parked: std::mem::take(vec), view: None, views: Default::default() }))
    }
    /// Every view is gone: the elements are this mutator's alone again.
    pub(crate) fn unshare(&mut self) {
        let Some(share) = &self.share else { return };
        assert!(share.view.is_none(), "a view is never unshared, only dropped");
        // Leaving shared mode needs zero live views (`Share::views`): the
        // parked elements' header moves back, and no view points at them.
        assert_eq!(self.live_views(), 0, "unshared while a view of the elements lives");
        if let Some(mut share) = self.share.take() {
            self.vec = std::mem::take(&mut share.parked);
        }
    }
    /// How many elements this storage indexes inline: all while exclusive,
    /// none while shared or a view (`vec` is then empty).
    #[inline(always)]
    pub(crate) fn exclusive_len(&self) -> usize {
        self.vec.len()
    }
    /// Element I if this storage indexes it inline (exclusive): beta's `get`.
    #[inline(always)]
    pub(crate) fn exclusive_get(&self, i: usize) -> Option<&T> {
        self.vec.get(i)
    }
    /// How many views of these elements live.
    fn live_views(&self) -> usize {
        self.share.as_ref().map_or(0, |share| share.views.load(std::sync::atomic::Ordering::Acquire))
    }
}

#[cfg(feature = "owner-heaps")]
impl<T> Drop for Share<T> {
    /// A view going counts itself out. A master going while a view of it lives
    /// would leave the view pointing at freed elements, so the process ends
    /// instead. (On `Share`, not `Storage`: an exclusive storage has none.)
    fn drop(&mut self) {
        let views = &self.views;
        if self.view.is_some() {
            views.fetch_sub(1, std::sync::atomic::Ordering::AcqRel);
        } else if views.load(std::sync::atomic::Ordering::Acquire) != 0 {
            // TODO(#436): no Vm in a drop; the abort ends every segment, so no rollback follows the send
            // HOST(escape): stderr is a send another process reads, the process's last word
            let _ = std::io::Write::write_all(&mut std::io::stderr(), b"a table's storage dropped while a view of it lives\n");
            std::process::abort();
        }
    }
}

impl<T> Index<usize> for Storage<T> {
    type Output = T;
    #[inline(always)]
    fn index(&self, i: usize) -> &T {
        self.at(i)
    }
}

impl<T> IndexMut<usize> for Storage<T> {
    #[inline(always)]
    fn index_mut(&mut self, i: usize) -> &mut T {
        self.at_mut(i)
    }
}

/// A copy of the elements, the table's own: never of a shared storage.
impl<T: Clone> Clone for Storage<T> {
    fn clone(&self) -> Self {
        Self::from(self.as_slice().to_vec())
    }
}

impl<T: std::fmt::Debug> std::fmt::Debug for Storage<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.as_slice().fmt(f)
    }
}

impl<T: PartialEq, const N: usize> PartialEq<[T; N]> for Storage<T> {
    fn eq(&self, other: &[T; N]) -> bool {
        self.as_slice() == other
    }
}

/// A range of the elements, as a slice: never while shared.
macro_rules! range_index {
    ($($range:ty),*) => {
        $(
            impl<T> Index<$range> for Storage<T> {
                type Output = [T];
                #[inline(always)]
                fn index(&self, range: $range) -> &[T] {
                    &(**self)[range]
                }
            }
            impl<T> IndexMut<$range> for Storage<T> {
                #[inline(always)]
                fn index_mut(&mut self, range: $range) -> &mut [T] {
                    &mut (**self)[range]
                }
            }
        )*
    };
}
range_index!(std::ops::Range<usize>, std::ops::RangeFrom<usize>, std::ops::RangeTo<usize>, std::ops::RangeFull,
    std::ops::RangeInclusive<usize>, std::ops::RangeToInclusive<usize>);

/// The elements whole: never while shared.
impl<T> Deref for Storage<T> {
    type Target = [T];
    #[inline(always)]
    fn deref(&self) -> &[T] {
        self.exclusive();
        &self.vec
    }
}

impl<T> DerefMut for Storage<T> {
    #[inline(always)]
    fn deref_mut(&mut self) -> &mut [T] {
        self.exclusive();
        &mut self.vec
    }
}

impl<'a, T> IntoIterator for &'a Storage<T> {
    type Item = &'a T;
    type IntoIter = std::slice::Iter<'a, T>;
    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}

impl<'a, T> IntoIterator for &'a mut Storage<T> {
    type Item = &'a mut T;
    type IntoIter = std::slice::IterMut<'a, T>;
    fn into_iter(self) -> Self::IntoIter {
        self.iter_mut()
    }
}
