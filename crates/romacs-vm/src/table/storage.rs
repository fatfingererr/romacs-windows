//! A table's storage: its entries, colours or cards, in one `Vec`.
//!
//! Everything that reads or writes one element goes through `at`, `at_mut` or
//! `pair_mut` (and the `Index` impls built on them); everything that reads
//! the elements whole, or changes their number or address, goes through
//! `Deref` or the `Vec` methods this type forwards.
//!
//! With `owner-heaps`, two mutators on two threads may share one table's
//! storage (the twin, P2-BUILD-PLAN §3 P1): the master owns the `Vec`, and
//! the twin's table holds a view of it (`View`: the master's address and
//! length), never a `Vec` of its own. Neither may then make a reference to
//! the elements whole, since the other thread writes elements beside them,
//! so the single-element accessors reach their element through a raw
//! pointer, one element at a time, and every whole-elements or length path
//! asserts the storage is not shared. Each mutator writes only the entries
//! of its own heap (`owner_thread.rs` refuses the rest). Without the
//! feature the accessors index the `Vec`, as before.
use std::ops::{Deref, DerefMut, Index, IndexMut};

/// A table's elements.
#[derive(romacs_snapshot::Snapshot)]
pub(crate) struct Storage<T> {
    vec: Vec<T>,
    /// The master's elements, when this is a twin's view of them: `vec` is
    /// then empty.
    #[cfg(feature = "owner-heaps")]
    view: Option<View>,
    /// Another mutator shares these elements: nothing changes their length or
    /// address, or reads them whole.
    #[cfg(feature = "owner-heaps")]
    shared: bool,
    /// How many views of the master's elements live: kept by the master and
    /// each of its views, so neither its drop nor `unshare` can happen while
    /// one does.
    #[cfg(feature = "owner-heaps")]
    views: Option<std::sync::Arc<std::sync::atomic::AtomicUsize>>,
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
            view: None,
            #[cfg(feature = "owner-heaps")]
            shared: false,
            #[cfg(feature = "owner-heaps")]
            views: None,
        }
    }
}

impl<T> Storage<T> {
    /// How many elements there are.
    #[inline(always)]
    pub(crate) fn len(&self) -> usize {
        #[cfg(feature = "owner-heaps")]
        if let Some(view) = self.view {
            return view.len;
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
            let element = if i < self.vec.len() { self.vec.as_ptr().wrapping_add(i) } else { self.viewed(i).cast_const() };
            // SAFETY: ELEMENT is element I of a live allocation, in bounds
            // (checked against `vec`'s length, or the view's in `viewed`);
            // the master outlives every view (`views`). No reference to the
            // elements whole exists while they are shared (`exclusive`). And
            // by `view`'s contract the caller formed no reference to an
            // element the other mutator writes: element I's entry is this
            // mutator's, or a world or frozen entry no mutator writes, checked
            // before this call (the reader rule), so the shared borrow aliases
            // no `&mut`.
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
            let element = if i < self.vec.len() { self.vec.as_mut_ptr().wrapping_add(i) } else { self.viewed(i) };
            // SAFETY: ELEMENT is element I of a live allocation, in bounds,
            // its pointer taken from `&mut self` (or the view's exposed
            // address); the master outlives every view (`views`). No
            // reference to the elements whole exists while they are shared.
            // By `view`'s contract element I's entry is this mutator's,
            // checked before this call, and no other thread forms any
            // reference to it, so this is the only one.
            // UNSAFE(raw element access: two threads share one table's elements, and no crate in Cargo.lock reaches one element of a Vec another thread writes beside without a whole-slice reference)
            unsafe { &mut *element }
        }
    }
    /// Element TARGET to change, beside element SOURCE to read: two
    /// different elements.
    pub(crate) fn pair_mut(&mut self, target: usize, source: usize) -> (&mut T, &T) {
        assert_ne!(target, source, "two different elements");
        #[cfg(not(feature = "owner-heaps"))]
        if source < target {
            let (low, high) = self.vec.split_at_mut(target);
            return (&mut high[0], &low[source]);
        } else {
            let (low, high) = self.vec.split_at_mut(source);
            return (&mut low[target], &high[0]);
        }
        #[cfg(feature = "owner-heaps")]
        {
            let len = self.len();
            assert!(target < len && source < len, "elements past the storage");
            let base = if self.vec.is_empty() { self.viewed(0) } else { self.vec.as_mut_ptr() };
            let (target, source) = (base.wrapping_add(target), base.wrapping_add(source).cast_const());
            // SAFETY: TARGET and SOURCE are two different elements (asserted)
            // of one live allocation, both in bounds (asserted), so the two
            // borrows do not overlap. As in `at_mut` and `at`, by `view`'s
            // contract the caller checked TARGET's entry is this mutator's
            // and SOURCE's this mutator's or an unwritten world or frozen one
            // before this call, so neither borrow aliases another thread's.
            // UNSAFE(raw element access: two threads share one table's elements, and no crate in Cargo.lock reaches one element of a Vec another thread writes beside without a whole-slice reference)
            unsafe { (&mut *target, &*source) }
        }
    }
    /// The view's element I, or a panic past it: a pointer only, with the
    /// view's provenance.
    #[cfg(feature = "owner-heaps")]
    #[cold]
    #[inline(never)]
    #[track_caller]
    fn viewed(&self, i: usize) -> *mut T {
        match self.view {
            Some(view) if i < view.len => std::ptr::with_exposed_provenance_mut::<T>(view.address).wrapping_add(i),
            _ => panic!("index out of bounds: the len is {} but the index is {i}", self.len()),
        }
    }
    /// Element I, if there is one.
    #[inline(always)]
    pub(crate) fn get(&self, i: usize) -> Option<&T> {
        (i < self.len()).then(|| self.at(i))
    }
    /// The elements may change length or be read whole: the storage is
    /// neither shared nor a view.
    #[inline(always)]
    #[track_caller]
    fn exclusive(&self) {
        #[cfg(feature = "owner-heaps")]
        assert!(!self.shared && self.view.is_none(), "a shared table's elements changed length or were read whole");
    }
    /// Whether the elements are this storage's alone: neither shared nor a
    /// view, with no view of them living. What a world image's capture and
    /// census require before they walk a table (`Vm::tables_exclusive`).
    pub(crate) fn is_exclusive(&self) -> bool {
        #[cfg(feature = "owner-heaps")]
        return !self.shared && self.view.is_none() && self.live_views() == 0;
        #[cfg(not(feature = "owner-heaps"))]
        true
    }
    /// The `Vec`, to change its length or reservation.
    #[track_caller]
    fn vec_mut(&mut self) -> &mut Vec<T> {
        self.exclusive();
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
        if *self.at(i) != 0 {
            return;
        }
        *self.at_mut(i) = 1;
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
    /// (both abort or panic: `views`).
    ///
    /// # Safety
    /// The caller partitions the elements between the master and its views
    /// for as long as any view lives (owner_thread.rs's contract, PLAN §3 and
    /// §5): an element is reached, by a shared or a mutable reference, only
    /// by the one mutator whose heap holds its entry, or, read only, by any
    /// when its entry is the world's or frozen and no mutator writes it. That
    /// check precedes every reference the accessors form: the holder test's
    /// colour read, `pair_mut`'s source, and any read of a payload whose
    /// interior state (a `Cell`, a cache, a backing allocation another entry
    /// shares) is written through a shared reference.
    // UNSAFE(raw element access: a view shares another table's elements, and its safety is the caller's partition of them, which no type here can state)
    pub(crate) unsafe fn view(&mut self) -> Self {
        self.shared = true;
        let views = self.views.get_or_insert_with(Default::default).clone();
        views.fetch_add(1, std::sync::atomic::Ordering::AcqRel);
        let view = View { address: self.vec.as_mut_ptr().expose_provenance(), len: self.vec.len() };
        Self { vec: Vec::new(), view: Some(view), shared: true, views: Some(views) }
    }
    /// Every view is gone: the elements are this mutator's alone again.
    pub(crate) fn unshare(&mut self) {
        assert!(self.view.is_none(), "a view is never unshared, only dropped");
        assert_eq!(self.live_views(), 0, "unshared while a view of the elements lives");
        self.shared = false;
    }
    /// How many views of these elements live.
    fn live_views(&self) -> usize {
        self.views.as_ref().map_or(0, |v| v.load(std::sync::atomic::Ordering::Acquire))
    }
}

#[cfg(feature = "owner-heaps")]
impl<T> Drop for Storage<T> {
    /// A view going counts itself out. A master going while a view of it lives
    /// would leave the view pointing at freed elements, so the process ends
    /// instead.
    fn drop(&mut self) {
        let Some(views) = &self.views else { return };
        if self.view.is_some() {
            views.fetch_sub(1, std::sync::atomic::Ordering::AcqRel);
        } else if views.load(std::sync::atomic::Ordering::Acquire) != 0 {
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
