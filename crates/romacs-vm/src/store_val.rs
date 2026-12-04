//! Counted handles for Lisp values stored inside `romacs-store`.
//!
//! `StoreVal` implements `romacs_store::Value`. Immediates (`nil`, fixnums) and
//! store-synthesized sticky key lists need no pool slot; every other Lisp
//! `Value` is deduplicated by `eq` into a slot of `StorePool`. Reference counts
//! live in an append-only `CountPool` behind an `Arc`, so `Clone` and `Drop`
//! work from any thread without touching the VM heap.
//!
//! Minor GC only traces slots added or revived since the last collection
//! (`added_since_gc`), keeping minor-GC work O(newly added) rather than O(pool
//! size). Dead slots from `added_since_gc` are reclaimed at `settle_minor`; all
//! dead slots are reclaimed at full collections before compaction rewrites live
//! values and rebuilds the `eq` table.

use crate::{HashMap, Value, Vm, coordinates::ByteOffset};
use romacs_store::{Key, PropSet, Runs, Typed};
use std::ops::Range;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, OnceLock};

const CHUNK_SHIFT: u32 = 10;
const CHUNK_LEN: usize = 1 << CHUNK_SHIFT;
const CHUNK_MASK: usize = CHUNK_LEN - 1;
const MAX_CHUNKS: usize = 2048;

/// Append-only backing chunks for `CountPool`; fresh copies start empty so
/// copied handles recount themselves into the snapshot's pool.
#[derive(Debug, romacs_snapshot::Snapshot)]
struct CountChunks {
    // CELL(Plain): atomic refcounts only, holds no Lisp Value.
    chunks: Box<[OnceLock<Box<[AtomicU32; CHUNK_LEN]>>]>,
}

impl Default for CountChunks {
    fn default() -> Self {
        let chunks = (0..MAX_CHUNKS).map(|_| OnceLock::new()).collect::<Vec<_>>().into_boxed_slice();
        Self { chunks }
    }
}

/// Append-only atomic reference counts shared by all `StoreVal::Handle`s of one VM.
#[derive(Debug, Default, romacs_snapshot::Snapshot)]
pub(crate) struct CountPool {
    /// A snapshot starts with zero counts; each copied `Handle` increments its
    /// slot on this shared copy so counts match live snapshot handles even when
    /// background readers hold clones of the source.
    #[snapshot(fresh)]
    inner: CountChunks,
}

impl CountPool {
    fn chunk(&self, idx: u32) -> &[AtomicU32; CHUNK_LEN] {
        let c = (idx as usize) >> CHUNK_SHIFT;
        self.inner.chunks[c].get_or_init(|| Box::new(std::array::from_fn(|_| AtomicU32::new(0))))
    }

    fn inc(&self, idx: u32) -> u32 {
        self.chunk(idx)[(idx as usize) & CHUNK_MASK].fetch_add(1, Ordering::Relaxed)
    }

    fn dec(&self, idx: u32) {
        self.chunk(idx)[(idx as usize) & CHUNK_MASK].fetch_sub(1, Ordering::Release);
    }

    pub(crate) fn load(&self, idx: u32) -> u32 {
        self.inner.chunks[(idx as usize) >> CHUNK_SHIFT]
            .get()
            .map_or(0, |c| c[(idx as usize) & CHUNK_MASK].load(Ordering::Acquire))
    }
}

/// Counted reference to one deduplicated slot of a VM's `StorePool`.
#[derive(Debug, romacs_snapshot::Snapshot)]
#[snapshot(copied = Handle::after_copy)]
pub(crate) struct Handle {
    idx: u32,
    counts: Arc<CountPool>,
}

impl Handle {
    #[inline]
    pub(crate) fn slot(&self) -> u32 {
        self.idx
    }

    fn after_copy(self) -> Self {
        self.counts.inc(self.idx);
        self
    }
}

impl Clone for Handle {
    fn clone(&self) -> Self {
        self.counts.inc(self.idx);
        Self { idx: self.idx, counts: Arc::clone(&self.counts) }
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        self.counts.dec(self.idx);
    }
}

impl PartialEq for Handle {
    fn eq(&self, other: &Self) -> bool {
        self.idx == other.idx && Arc::ptr_eq(&self.counts, &other.counts)
    }
}

impl Eq for Handle {}

/// A Lisp value stored in `romacs-store`.
#[derive(Clone, Debug, PartialEq, Eq, romacs_snapshot::Snapshot)]
pub(crate) enum StoreVal {
    Nil,
    Int(i64),
    KeyList(Arc<Vec<Key>>),
    Handle(Handle),
}

impl romacs_store::Value for StoreVal {
    fn is_nil(&self) -> bool {
        matches!(self, Self::Nil)
    }

    fn key_list(keys: &[Key]) -> Self {
        if keys.is_empty() { Self::Nil } else { Self::KeyList(Arc::new(keys.to_vec())) }
    }

    fn fixnum(n: u64) -> Self {
        Self::Int(n as i64)
    }
}

/// VM-owned pool deduplicating `eq` Lisp objects stored in `romacs-store`.
#[derive(Debug, Default, romacs_snapshot::Snapshot)]
pub(crate) struct StorePool {
    /// Slot table; `Value::NIL` marks a free slot (since `nil` is inline).
    values: Vec<Value>,
    /// Deduplication map from `Value` bit pattern to pool slot index.
    by_value: HashMap<u64, u32>,
    /// Free slot indices available for reuse.
    free: Vec<u32>,
    /// Slots allocated or revived since the last collection (minor-GC roots).
    added_since_gc: Vec<u32>,
    /// Shared atomic reference counts for all handles issued by this pool.
    counts: Arc<CountPool>,
}

impl StorePool {
    /// Intern `value` into a counted `StoreVal`, deduplicating by `eq`.
    pub(crate) fn intern(&mut self, value: Value) -> StoreVal {
        if value == Value::NIL {
            return StoreVal::Nil;
        }
        if let Some(n) = value.integer_value() {
            return StoreVal::Int(n);
        }
        if let Some(&idx) = self.by_value.get(&value.0) {
            if self.counts.inc(idx) == 0 {
                self.added_since_gc.push(idx);
            }
            return StoreVal::Handle(Handle { idx, counts: Arc::clone(&self.counts) });
        }
        let idx = self.alloc_slot(value);
        self.by_value.insert(value.0, idx);
        self.counts.inc(idx);
        self.added_since_gc.push(idx);
        StoreVal::Handle(Handle { idx, counts: Arc::clone(&self.counts) })
    }

    fn alloc_slot(&mut self, value: Value) -> u32 {
        if let Some(idx) = self.free.pop() {
            self.values[idx as usize] = value;
            return idx;
        }
        let max_slots = MAX_CHUNKS * CHUNK_LEN;
        assert!(self.values.len() < max_slots, "StorePool capacity exceeded ({max_slots} distinct objects)");
        let idx = self.values.len() as u32;
        self.values.push(value);
        idx
    }

    /// Resolve a `StoreVal` that needs no cons allocation (`None` only for `KeyList`).
    pub(crate) fn resolve_immediate(&self, val: &StoreVal) -> Option<Value> {
        match val {
            StoreVal::Nil => Some(Value::NIL),
            StoreVal::Int(n) => Value::fixnum(*n),
            StoreVal::Handle(h) => {
                debug_assert!(Arc::ptr_eq(&h.counts, &self.counts), "StoreVal resolved against another VM's pool");
                Some(self.values[h.idx as usize])
            }
            StoreVal::KeyList(_) => None,
        }
    }

    /// Resolve a VM-stored `StoreVal` back to its Lisp `Value` without mutation.
    #[inline]
    pub(crate) fn resolve(&self, val: &StoreVal) -> Value {
        match self.resolve_immediate(val) {
            Some(v) => v,
            None => unreachable!("VM buffer props hold only immediate/handle Values"),
        }
    }

    /// Trace live pool roots for minor GC (only `added_since_gc`, O(newly added)).
    pub(crate) fn mark_minor_roots(&self, out: &mut Vec<Value>) {
        for &idx in &self.added_since_gc {
            let v = self.values[idx as usize];
            if v != Value::NIL && self.counts.load(idx) > 0 {
                out.push(v);
            }
        }
    }

    /// Trace pool slots held outside `vm.objects` buffers (`counts > vm_owned`),
    /// so external handles (Rust locals, background snapshots) stay rooted while
    /// unreachable in-heap buffer cycles can be collected.
    pub(crate) fn mark_external_roots(&self, vm_owned: &[u32], out: &mut Vec<Value>) {
        for (i, &v) in self.values.iter().enumerate() {
            if v != Value::NIL && self.counts.load(i as u32) > vm_owned.get(i).copied().unwrap_or(0) {
                out.push(v);
            }
        }
    }

    /// Count handles owned by STORE's property sets (each distinct `PropSet` `Arc`
    /// counted once via SEEN_SETS) into VM_OWNED.
    pub(crate) fn count_store_handles(
        &self,
        store: &romacs_store::Buffer<StoreVal>,
        seen_sets: &mut crate::HashSet<usize>,
        vm_owned: &mut Vec<u32>,
    ) {
        if store.props_is_empty() {
            return;
        }
        if vm_owned.len() < self.values.len() {
            vm_owned.resize(self.values.len(), 0);
        }
        for (_, set) in store.prop_runs(0..store.text().len_bytes()) {
            if let Some(ptr) = set.arc_ptr()
                && seen_sets.insert(ptr)
            {
                for p in set.props() {
                    if let StoreVal::Handle(h) = &p.value {
                        vm_owned[h.slot() as usize] += 1;
                    }
                }
            }
        }
    }

    /// Trace every live property value (and uninterned keys when UNINTERNED) of a
    /// reachable buffer's STORE during full GC or `gc_check`.
    pub(crate) fn trace_store_props(
        &self,
        store: &romacs_store::Buffer<StoreVal>,
        uninterned: bool,
        mut push: impl FnMut(Value),
    ) {
        if store.props_is_empty() {
            return;
        }
        let mut seen = crate::HashSet::default();
        for (_, set) in store.prop_runs(0..store.text().len_bytes()) {
            let Some(ptr) = set.arc_ptr() else { continue };
            if !seen.insert(ptr) {
                continue;
            }
            for p in set.props() {
                if let StoreVal::Handle(h) = &p.value {
                    push(self.values[h.slot() as usize]);
                }
                if uninterned {
                    push(key_from_store(p.key).symbol());
                }
            }
        }
    }

    /// Trace all store property pools owned by a `ByteBuffer` (its main store,
    /// any held multibyte buffer, and its display mirror).
    pub(crate) fn trace_byte_buffer_props(
        &self,
        b: &crate::bytes::ByteBuffer,
        mut push: impl FnMut(Value),
    ) {
        self.trace_store_props(b.store(), b.has_uninterned_key, &mut push);
        if let Some(h) = &b.held {
            self.trace_store_props(h.store(), h.has_uninterned_key, &mut push);
        }
        if let Some(m) = b.shown() {
            self.trace_store_props(m.store(), m.has_uninterned_key, &mut push);
        }
    }

    /// Trace every slot with a non-zero reference count.
    #[cfg(test)]
    pub(crate) fn mark_roots(&self, minor: bool, out: &mut Vec<Value>) {
        if minor {
            self.mark_minor_roots(out);
            return;
        }
        self.trace_all_live(out);
    }

    /// Trace every slot with a non-zero reference count.
    #[cfg(test)]
    pub(crate) fn trace_all_live(&self, out: &mut Vec<Value>) {
        for (i, &v) in self.values.iter().enumerate() {
            if v != Value::NIL && self.counts.load(i as u32) > 0 {
                out.push(v);
            }
        }
    }

    /// Reclaim any slot added since the last collection whose count fell to 0,
    /// then clear `added_since_gc`. Runs in O(newly added).
    pub(crate) fn settle_minor(&mut self) {
        let mut added = std::mem::take(&mut self.added_since_gc);
        for idx in added.drain(..) {
            self.reclaim_slot(idx);
        }
        self.added_since_gc = added;
    }

    /// Reclaim all slots whose reference count is 0 and clear `added_since_gc`.
    pub(crate) fn reclaim_dead(&mut self) {
        self.added_since_gc.clear();
        for i in 0..self.values.len() {
            self.reclaim_slot(i as u32);
        }
    }

    fn reclaim_slot(&mut self, idx: u32) {
        let slot = &mut self.values[idx as usize];
        if *slot != Value::NIL && self.counts.load(idx) == 0 {
            let old = std::mem::replace(slot, Value::NIL);
            self.by_value.remove(&old.0);
            self.free.push(idx);
        }
    }

    /// Rewrite live values after compaction and rebuild the `eq` dedup map.
    pub(crate) fn rewrite(&mut self, rewrite: &mut impl FnMut(&mut Value)) {
        self.by_value.clear();
        for (i, slot) in self.values.iter_mut().enumerate() {
            if *slot != Value::NIL {
                rewrite(slot);
                self.by_value.insert(slot.0, i as u32);
            }
        }
    }

    /// Number of occupied slots in the pool (including dead ones pending GC).
    pub(crate) fn allocated_slots(&self) -> usize {
        self.by_value.len()
    }

    /// Number of slots with reference count > 0.
    pub(crate) fn live_slots(&self) -> usize {
        self.values.iter().enumerate().filter(|&(i, &v)| v != Value::NIL && self.counts.load(i as u32) > 0).count()
    }
}

/// Encode a VM property key (`nil`, `t`, or symbol) bijectively into a store `Key`.
/// Keys 0..=12 (`nil`, `t`, and all 11 built-in keys) sit strictly below 32 so
/// `PropSet`'s 64-bit mask gives them collision-free exact bits.
#[inline]
pub(crate) fn store_key(key: crate::properties::Key) -> Key {
    let v = key.symbol();
    if v == Value::NIL {
        Key(0)
    } else if v == Value::TRUE {
        Key(1)
    } else if let Some(slot) = v.index_if(7) {
        Key((slot + 1) as u32)
    } else {
        unreachable!("property key must be nil, t, or symbol")
    }
}

/// Decode a store `Key` back into the VM property key it came from.
#[inline]
pub(crate) fn key_from_store(key: Key) -> crate::properties::Key {
    let v = match key.0 {
        0 => Value::NIL,
        1 => Value::TRUE,
        n => Value::reference(n as usize - 1, 7),
    };
    match crate::properties::Key::of(v) {
        Some(k) => k,
        None => unreachable!("store key decodes to valid property key"),
    }
}

/// `Plist` view over one store property run at a byte offset (`display.rs`).
pub(crate) struct StoreRunAt<'a> {
    set: Option<&'a PropSet<StoreVal>>,
    pool: &'a StorePool,
    end: usize,
}

impl<'a> StoreRunAt<'a> {
    pub(crate) fn new(store: &'a romacs_store::Buffer<StoreVal>, pool: &'a StorePool, at: usize, limit: usize) -> Self {
        match store.props_ref_at(at) {
            Some((set, run)) => Self { set: Some(set), pool, end: run.end.min(limit) },
            None => Self { set: None, pool, end: limit },
        }
    }

    #[inline]
    pub(crate) fn end(&self) -> usize {
        self.end
    }
}

impl crate::properties::Plist for StoreRunAt<'_> {
    fn property(&self, key: crate::properties::Key) -> Option<Value> {
        self.set?.get(store_key(key)).map(|p| self.pool.resolve(&p.value))
    }
}

/// Cached single-key reader over a `StoreBuffer<StoreVal>` (`syntax_scan`, `regexp_syntax`).
pub(crate) struct StoreKeyReader<'a> {
    store: &'a romacs_store::Buffer<StoreVal>,
    pool: &'a StorePool,
    key: Key,
    // CELL(Passing): A reader borrowing its store, so no collection runs while it holds the run it read.
    cached: std::cell::Cell<(usize, usize, Option<Value>)>,
    /// Optional buffer-level plain cache `(gen, start, end)` for an absent span of `key`.
    shared_unset: Option<(&'a std::cell::Cell<(u64, usize, usize)>, u64)>,
}

impl<'a> StoreKeyReader<'a> {
    pub(crate) fn new(store: &'a romacs_store::Buffer<StoreVal>, pool: &'a StorePool, key: crate::properties::Key) -> Self {
        let store_k = store_key(key);
        let initial = if store.has_prop_key(store_k) { (0, 0, None) } else { (0, usize::MAX, None) };
        Self { store, pool, key: store_k, cached: std::cell::Cell::new(initial), shared_unset: None }
    }

    pub(crate) fn new_cached(
        store: &'a romacs_store::Buffer<StoreVal>,
        pool: &'a StorePool,
        key: crate::properties::Key,
        shared: (&'a std::cell::Cell<(u64, usize, usize)>, u64),
    ) -> Self {
        let store_k = store_key(key);
        let initial = if !store.has_prop_key(store_k) {
            (0, usize::MAX, None)
        } else {
            let (g, s, e) = shared.0.get();
            if g == shared.1 && s < e { (s, e, None) } else { (0, 0, None) }
        };
        Self { store, pool, key: store_k, cached: std::cell::Cell::new(initial), shared_unset: Some(shared) }
    }

    #[inline]
    pub(crate) fn get(&self, byte: usize) -> Option<Value> {
        let (start, end, val) = self.cached.get();
        if byte >= start && byte < end {
            return val;
        }
        if self.shared_unset.is_some() {
            if self.unset_until(byte) > byte {
                return None;
            }
            return self.cached.get().2;
        }
        let (run_start, run_end, found) = match self.store.props_ref_at(byte) {
            Some((set, run)) => (run.start, run.end, set.get(self.key).map(|p| self.pool.resolve(&p.value))),
            None => (byte, usize::MAX, None),
        };
        self.cached.set((run_start, run_end, found));
        found
    }

    #[inline]
    pub(crate) fn unset_until(&self, byte: usize) -> usize {
        let (start, end, val) = self.cached.get();
        if byte >= start && byte < end {
            return if val.is_some() { byte } else { end };
        }
        let len = self.store.text().len_bytes();
        if byte >= len {
            self.cached.set((len, usize::MAX, None));
            return usize::MAX;
        }
        let bit = romacs_store::props::key_bit(self.key);
        let exact = romacs_store::props::key_is_exact_bit(self.key);
        match self.store.props().find_first_in(byte..len, bit, |s| exact || s.get(self.key).is_some()) {
            None => {
                self.cached.set((byte, usize::MAX, None));
                if let Some((cell, epoch)) = self.shared_unset {
                    cell.set((epoch, byte, usize::MAX));
                }
                usize::MAX
            }
            Some((r, _)) if r.start > byte => {
                self.cached.set((byte, r.start, None));
                if let Some((cell, epoch)) = self.shared_unset {
                    cell.set((epoch, byte, r.start));
                }
                r.start
            }
            Some((r, set)) => {
                let found = set.get(self.key).map(|p| self.pool.resolve(&p.value));
                self.cached.set((r.start, r.end, found));
                byte
            }
        }
    }
}

/// Convert `Properties` (from a `LispString`) over `0..len` into store `Runs<PropSet<StoreVal>>`.
pub(crate) fn properties_to_store_runs(
    pool: &mut StorePool,
    props: &crate::properties::Properties,
    len: usize,
) -> Runs<PropSet<StoreVal>> {
    if len == 0 || props.is_empty() {
        return Runs::new(len, PropSet::default());
    }
    let runs = props.runs(ByteOffset(0)..ByteOffset(len));
    let mut built: Vec<(usize, PropSet<StoreVal>)> = Vec::with_capacity(runs.len());
    let mut covered = 0usize;
    for (r, pairs) in runs {
        let seg_len = r.end.0 - r.start.0;
        if seg_len == 0 {
            continue;
        }
        covered += seg_len;
        let set = if pairs.is_empty() {
            PropSet::default()
        } else {
            let store_pairs: Vec<_> = pairs.into_iter().map(|(k, v)| (store_key(k), pool.intern(v), Typed::None)).collect();
            PropSet::from_pairs(&store_pairs)
        };
        built.push((seg_len, set));
    }
    if covered < len {
        built.push((len - covered, PropSet::default()));
    }
    Runs::from_runs(built)
}

/// Convert store property runs over RANGE into `Properties` (for `buffer-substring` strings).
pub(crate) fn store_runs_to_properties(
    pool: &StorePool,
    store: &romacs_store::Buffer<StoreVal>,
    range: Range<usize>,
) -> crate::properties::Properties {
    let mut out = crate::properties::Properties::new();
    if range.is_empty() || store.props_is_empty() {
        return out;
    }
    for (r, set) in store.prop_runs(range.clone()) {
        if set.is_empty() {
            continue;
        }
        let rel = ByteOffset(r.start - range.start)..ByteOffset(r.end - range.start);
        for p in set.props().iter().rev() {
            out.put(rel.clone(), key_from_store(p.key), pool.resolve(&p.value));
        }
    }
    out
}

/// Merge per-key sorted `properties::Runs` layers over `0..len` into `Runs<PropSet<StoreVal>>`.
pub(crate) fn layers_to_store_runs(
    pool: &mut StorePool,
    len: usize,
    layers: Vec<(crate::properties::Key, crate::properties::Runs)>,
) -> Runs<PropSet<StoreVal>> {
    if len == 0 || layers.is_empty() {
        return Runs::new(len, PropSet::default());
    }
    let mut cursors: Vec<(Key, Vec<(Range<usize>, u32, Value)>, usize)> = layers
        .into_iter()
        .map(|(k, r)| (store_key(k), r.present_runs().collect::<Vec<_>>(), 0))
        .filter(|(_, v, _)| !v.is_empty())
        .collect();
    if cursors.is_empty() {
        return Runs::new(len, PropSet::default());
    }
    let mut out = Vec::new();
    let mut at = 0usize;
    let mut active: Vec<(u32, Key, Value)> = Vec::with_capacity(cursors.len());
    while at < len {
        let mut next = len;
        active.clear();
        for (key, runs, idx) in &mut cursors {
            while *idx < runs.len() && runs[*idx].0.end <= at {
                *idx += 1;
            }
            if let Some((r, rank, val)) = runs.get(*idx) {
                if r.start <= at {
                    active.push((*rank, *key, *val));
                    next = next.min(r.end);
                } else {
                    next = next.min(r.start);
                }
            }
        }
        let set = if active.is_empty() {
            PropSet::default()
        } else {
            active.sort_unstable_by_key(|&(rank, _, _)| std::cmp::Reverse(rank));
            let pairs: Vec<_> = active.iter().map(|&(_, k, v)| (k, pool.intern(v), Typed::None)).collect();
            PropSet::from_pairs(&pairs)
        };
        out.push((next - at, set));
        at = next;
    }
    Runs::from_runs(out)
}

/// Merge inherited sticky pairs under any own properties on RANGE in STORE
/// (GNU `merge_properties`: inherited wins where own lacks the key; own's
/// remaining keys stay on top in own's order).
pub(crate) fn merge_sticky_props(
    store: &mut romacs_store::Buffer<StoreVal>,
    range: Range<usize>,
    inherited: &[(crate::properties::Key, StoreVal)],
) {
    let base_pairs: Vec<_> = inherited
        .iter()
        .map(|(k, v)| (store_key(*k), v.clone(), Typed::None))
        .collect();
    let base_set = PropSet::from_pairs(&base_pairs);
    store.map_props_direct(range, |_, own| {
        if own.is_empty() {
            return base_set.clone();
        }
        let extra: Vec<_> = own
            .props()
            .iter()
            .filter(|p| base_set.get(p.key).is_none())
            .map(|p| (p.key, p.value.clone(), p.typed.clone()))
            .collect();
        if extra.is_empty() {
            base_set.clone()
        } else {
            base_set.put_many(&extra)
        }
    });
}

impl Vm {
    /// Whether KEY is a collectible (uninterned or private-obarray) symbol.
    #[inline]
    pub(crate) fn is_uninterned_key(&self, key: crate::properties::Key) -> bool {
        !key.is_builtin()
            && !self.own_symbol_names.is_empty()
            && key.symbol().index_if(7).is_some_and(|slot| self.own_symbol_names.contains_key(&(slot - 1)))
    }

    /// Intern a Lisp value into a counted `StoreVal`.
    pub(crate) fn intern_store_val(&mut self, value: Value) -> StoreVal {
        self.store_pool.intern(value)
    }

    /// Resolve a `StoreVal` back to a Lisp `Value`, allocating a list for `KeyList`.
    #[cfg_attr(not(test), expect(dead_code, reason = "Allocating fallback for store-synthesized KeyList"))]
    pub(crate) fn resolve_store_val(&mut self, val: &StoreVal) -> Value {
        if let Some(v) = self.store_pool.resolve_immediate(val) {
            return v;
        }
        let StoreVal::KeyList(keys) = val else {
            return Value::NIL;
        };
        let mut list = Value::NIL;
        for &key in keys.iter().rev() {
            let sym = key_from_store(key).symbol();
            list = self.alloc_cons(sym, list);
        }
        list
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use romacs_snapshot::{Copier, Schema};
    use romacs_store::{Buffer, Op, Piece, Place, PropEdit, PropSet, Typed};

    #[test]
    fn dedup_keeps_one_slot_per_eq_object() {
        let mut vm = Vm::new();
        let sym = vm.intern("font-lock-keyword-face");
        let handles: Vec<StoreVal> = (0..10_000).map(|_| vm.intern_store_val(sym)).collect();
        assert_eq!(vm.store_pool.allocated_slots(), 1);
        assert_eq!(vm.store_pool.live_slots(), 1);
        assert!(handles.iter().all(|h| *h == handles[0]));
        assert_eq!(vm.resolve_store_val(&handles[0]), sym);

        // Immediates use zero pool slots.
        let nil = vm.intern_store_val(Value::NIL);
        let num = vm.intern_store_val(Value::fixnum(42).unwrap());
        assert_eq!(vm.store_pool.allocated_slots(), 1);
        assert_eq!(vm.resolve_store_val(&nil), Value::NIL);
        assert_eq!(vm.resolve_store_val(&num), Value::fixnum(42).unwrap());

        drop(handles);
        assert_eq!(vm.store_pool.live_slots(), 0);
        vm.collect(&mut []);
        assert_eq!(vm.store_pool.allocated_slots(), 0);
    }

    #[test]
    fn young_cons_survives_minor_gc_and_compaction_eq() {
        let mut vm = Vm::new();
        vm.gc_stress.verify = true;
        // Promote existing objects so a fresh cons is strictly young.
        vm.collect(&mut []);
        let payload = vm.intern("young-marker");
        let cons = vm.alloc_cons(payload, Value::fixnum(7).unwrap());
        let handle = vm.intern_store_val(cons);

        // Run minor GC with no external root for `cons`: only `handle` keeps it alive.
        assert!(vm.collect_minor(&[]));
        let after_minor = vm.resolve_store_val(&handle);
        assert_eq!(after_minor, cons);
        assert_eq!(vm.cons_pair(after_minor).unwrap().0, payload);

        // Allocate garbage before `cons` and compact: `cons` moves and stays `eq` through `handle`.
        let mut garbage = Vec::new();
        for i in 0..200 {
            garbage.push(vm.alloc_cons(Value::fixnum(i).unwrap(), Value::NIL));
        }
        drop(garbage);
        vm.collect_compacting();
        let after_compact = vm.resolve_store_val(&handle);
        assert_eq!(vm.cons_pair(after_compact).unwrap(), (payload, Value::fixnum(7).unwrap()));
        // Dedup map was rebuilt with the moved Value bits.
        let again = vm.intern_store_val(after_compact);
        assert_eq!(again, handle);
        assert_eq!(vm.store_pool.allocated_slots(), 1);
    }

    #[test]
    fn dropped_young_handle_reclaimed_at_minor_gc_without_stale_dedup() {
        let mut vm = Vm::new();
        vm.gc_stress.verify = true;
        vm.collect(&mut []);

        let c1 = vm.alloc_cons(Value::fixnum(1).unwrap(), Value::NIL);
        let h1 = vm.intern_store_val(c1);
        drop(h1);
        assert!(vm.collect_minor(&[]));
        // Dead young slot was reclaimed during settle_minor so c1's bits cannot alias a new cons.
        assert_eq!(vm.store_pool.allocated_slots(), 0);

        let c2 = vm.alloc_cons(Value::fixnum(2).unwrap(), Value::NIL);
        let h2 = vm.intern_store_val(c2);
        assert!(vm.collect_minor(&[]));
        let resolved = vm.resolve_store_val(&h2);
        assert_eq!(resolved, c2);
        assert_eq!(vm.cons_pair(resolved).unwrap().0, Value::fixnum(2).unwrap());
    }

    #[test]
    fn dropping_store_buffer_releases_handles_for_collection() {
        let mut vm = Vm::new();
        vm.gc_stress.verify = true;
        vm.collect(&mut []);

        let only_in_store = vm.alloc_cons(Value::fixnum(99).unwrap(), Value::NIL);
        let val = vm.intern_store_val(only_in_store);
        let mut buf: Buffer<StoreVal> = Buffer::new(&Piece::plain("hello"), true);
        let set = PropSet::default().put(Key(0), &val, &Typed::None);
        let mut place = Place::whole(5);
        buf.apply(
            Op::Props { range: 0..5, edit: PropEdit::Set { runs: Arc::from([(5, set)]) } },
            &mut place,
        )
        .unwrap();
        drop(val);

        // While buffer lives, `only_in_store` survives both minor and full GC.
        assert!(vm.collect_minor(&[]));
        vm.collect(&mut []);
        assert_eq!(vm.store_pool.live_slots(), 1);

        // Dropping the killed buffer's store releases the handle; full GC collects it.
        let before = vm.conses.live();
        drop(buf);
        assert_eq!(vm.store_pool.live_slots(), 0);
        vm.collect(&mut []);
        assert_eq!(vm.store_pool.allocated_slots(), 0);
        assert!(vm.conses.live() < before, "cons only referenced by dropped store buffer must be collected");
    }

    #[test]
    fn cross_thread_clone_and_drop_update_counts() {
        let mut vm = Vm::new();
        let sym = vm.intern("threaded-prop");
        let h = vm.intern_store_val(sym);
        let h_bg = h.clone();
        let t = std::thread::spawn(move || {
            let copies: Vec<StoreVal> = (0..64).map(|_| h_bg.clone()).collect();
            assert_eq!(copies.len(), 64);
            drop(copies);
            drop(h_bg);
        });
        t.join().unwrap();
        assert_eq!(vm.store_pool.live_slots(), 1);
        drop(h);
        assert_eq!(vm.store_pool.live_slots(), 0);
    }

    #[test]
    fn snapshot_copy_rebinds_counts_without_mutating_source() {
        let mut vm = Vm::new();
        let s1 = vm.intern("snap-a");
        let s2 = vm.intern("snap-b");
        let h1 = vm.intern_store_val(s1);
        let h1_extra_outside_snapshot = h1.clone();
        let h2 = vm.intern_store_val(s2);

        let mut copier = Copier::new();
        let copied_pool = vm.store_pool.copy(&mut copier);
        let copied_h1 = h1.copy(&mut copier);
        let copied_h2 = h2.copy(&mut copier);

        // Source pool still sees 2 refs for h1 (h1 + h1_extra_outside_snapshot),
        // while copied pool sees exact count 1 for copied_h1.
        assert_eq!(copied_pool.resolve_immediate(&copied_h1), Some(s1));
        assert_eq!(copied_pool.resolve_immediate(&copied_h2), Some(s2));
        assert_eq!(copied_pool.live_slots(), 2);
        drop(copied_h1);
        assert_eq!(copied_pool.live_slots(), 1);
        drop(copied_h2);
        assert_eq!(copied_pool.live_slots(), 0);

        // Source is unaffected by dropping copies.
        assert_eq!(vm.store_pool.live_slots(), 2);
        drop(h1_extra_outside_snapshot);
        drop(h1);
        drop(h2);
        assert_eq!(vm.store_pool.live_slots(), 0);
    }

    #[test]
    fn minor_gc_does_not_scale_with_pool_size() {
        let mut vm = Vm::new();
        // Fill pool with 20,000 distinct old cons cells.
        let mut held = Vec::with_capacity(20_000);
        for i in 0..20_000i64 {
            let c = vm.alloc_cons(Value::fixnum(i).unwrap(), Value::NIL);
            held.push(vm.intern_store_val(c));
        }
        // Promote everything to old generation.
        vm.collect(&mut []);
        assert_eq!(vm.store_pool.live_slots(), 20_000);
        assert!(vm.store_pool.added_since_gc.is_empty());

        // Minor GC with 20,000 old pool slots touches 0 pool slots.
        let mut out = Vec::new();
        vm.store_pool.mark_roots(true, &mut out);
        assert_eq!(out.len(), 0);
        assert!(vm.collect_minor(&[]));

        // Adding 1 young object causes minor GC to trace only that 1 slot.
        let young = vm.alloc_cons(Value::fixnum(777).unwrap(), Value::NIL);
        let h_young = vm.intern_store_val(young);
        vm.store_pool.mark_roots(true, &mut out);
        assert_eq!(out, vec![young]);
        assert!(vm.collect_minor(&[]));
        assert_eq!(vm.resolve_store_val(&h_young), young);
        drop(held);
    }

    #[test]
    fn key_list_round_trips_to_symbol_list() {
        let mut vm = Vm::new();
        let nil_k = crate::properties::Key::of(Value::NIL).unwrap();
        let true_k = crate::properties::Key::of(Value::TRUE).unwrap();
        let face_k = crate::properties::Key::FACE;
        assert_eq!(key_from_store(store_key(nil_k)), nil_k);
        assert_eq!(key_from_store(store_key(true_k)), true_k);
        assert_eq!(key_from_store(store_key(face_k)), face_k);
        assert!(store_key(face_k).0 < 32);

        let kl = <StoreVal as romacs_store::Value>::key_list(&[store_key(nil_k), store_key(true_k), store_key(face_k)]);
        let list = vm.resolve_store_val(&kl);
        let (first, tail) = vm.cons_pair(list).unwrap();
        assert_eq!(first, Value::NIL);
        let (second, tail) = vm.cons_pair(tail).unwrap();
        assert_eq!(second, Value::TRUE);
        let (third, end) = vm.cons_pair(tail).unwrap();
        assert_eq!(third, face_k.symbol());
        assert_eq!(end, Value::NIL);

        let empty = <StoreVal as romacs_store::Value>::key_list(&[]);
        assert!(romacs_store::Value::is_nil(&empty));
        assert_eq!(vm.resolve_store_val(&empty), Value::NIL);
    }

    #[test]
    fn young_cons_text_property_survives_minor_and_compacting_gc_eq() {
        let mut vm = Vm::new();
        vm.set_gc_moving(true);
        vm.eval_source_raw(
            "(progn
               (set-buffer (get-buffer-create \"*prop-minor-gc*\"))
               (insert \"abcdef\")
               (setq prop-cell (cons 'alpha 'beta))
               (put-text-property 1 5 'p prop-cell)
               (setq prop-cell nil))",
        )
        .unwrap();
        let before = vm.eval_source_raw("(get-text-property 2 'p)").unwrap();
        assert_eq!(vm.store_pool.live_slots(), 1);
        assert!(vm.collect_minor(&[]));
        let after_minor = vm.eval_source_raw("(get-text-property 2 'p)").unwrap();
        assert_eq!(after_minor, before, "young cons property must survive minor GC eq");
        vm.eval_source_raw("(garbage-collect)").unwrap();
        let ok = vm
            .eval_source_raw("(let ((c (get-text-property 2 'p))) (and (consp c) (eq (car c) 'alpha) (eq (cdr c) 'beta)))")
            .unwrap();
        assert_eq!(ok, Value::TRUE, "cons property must survive compacting full GC");
        // Removing the property releases its pool handle immediately.
        vm.eval_source_raw("(remove-text-properties 1 5 '(p nil))").unwrap();
        assert_eq!(vm.store_pool.live_slots(), 0);
        vm.eval_source_raw("(garbage-collect)").unwrap();
        assert_eq!(vm.store_pool.allocated_slots(), 0);
    }

    #[test]
    fn kill_buffer_releases_text_property_handles_and_uninterned_keys() {
        let mut vm = Vm::new();
        vm.eval_source_raw(
            "(progn
               (set-buffer (get-buffer-create \"*prop-kill*\"))
               (insert \"hello world\")
               (put-text-property 1 6 'face (list 'bold 'italic))
               (put-text-property 1 6 (make-symbol \"ephemeral-key\") (cons 1 2))
               (put-text-property 6 11 nil 'nil-key-val)
               (put-text-property 6 11 t 't-key-val))",
        )
        .unwrap();
        assert_eq!(vm.eval_source_raw("(get-text-property 7 nil)").unwrap(), vm.intern("nil-key-val"));
        assert_eq!(vm.eval_source_raw("(get-text-property 7 t)").unwrap(), vm.intern("t-key-val"));
        assert!(vm.store_pool.live_slots() >= 2);
        // Full GC while buffer is live preserves both values and uninterned key.
        vm.eval_source_raw("(garbage-collect)").unwrap();
        assert_eq!(vm.eval_source_raw("(car (get-text-property 2 'face))").unwrap(), vm.intern("bold"));
        // Killing the buffer drops all handles immediately and full GC reclaims every slot.
        vm.eval_source_raw("(kill-buffer \"*prop-kill*\")").unwrap();
        assert_eq!(vm.store_pool.live_slots(), 0);
        vm.eval_source_raw("(garbage-collect)").unwrap();
        assert_eq!(vm.store_pool.allocated_slots(), 0);
    }

    #[test]
    fn text_body_syntax_changes_track_store_property_writes_and_resets() {
        let mut pool = StorePool::default();
        let mut body = crate::text::Text::new(&vec![b'x'; 2000]).unwrap();
        let sk = crate::properties::Key::SYNTAX_TABLE;
        let fk = crate::properties::Key::FACE;
        let v = |n: i64| Value::integer(n).unwrap();

        body.prop_put(10..20, sk, pool.intern(v(2)), false);
        body.prop_put(20..30, sk, pool.intern(v(3)), false);
        body.prop_put(30..40, sk, pool.intern(v(2)), false);
        let log = body.take_syntax_changes();
        assert!(!log.all && !log.hull);
        assert_eq!(log.ranges, vec![10..40]);

        // Rewriting the same value or another key records no change.
        body.prop_put(10..20, sk, pool.intern(v(2)), false);
        body.prop_put(0..50, fk, pool.intern(Value::TRUE), false);
        assert!(!body.has_syntax_changes());

        // Overwriting across gaps and differing values notes only changed runs.
        body.prop_put(5..40, sk, pool.intern(v(2)), false);
        assert_eq!(body.take_syntax_changes().ranges, vec![5..10, 20..30]);

        // Removing notes only runs that had syntax-table.
        body.prop_remove(50..90, &[sk]);
        assert!(!body.has_syntax_changes());
        body.prop_put(60..70, sk, pool.intern(v(4)), false);
        body.take_syntax_changes();
        body.prop_remove(45..100, &[sk]);
        assert_eq!(body.take_syntax_changes().ranges, vec![60..70]);

        // Reset with syntax-table sets `all`.
        body.prop_put(60..70, sk, pool.intern(Value::NIL), false);
        body.take_syntax_changes();
        body.prop_reset();
        let reset = body.take_syntax_changes();
        assert!(reset.all && reset.ranges.is_empty());
        assert!(!body.has_syntax_changes());
    }
}
