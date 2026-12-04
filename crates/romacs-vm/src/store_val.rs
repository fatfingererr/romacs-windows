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

use crate::{HashMap, Value, Vm};
use romacs_store::Key;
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

    /// Trace live pool roots for GC. Minor collections only inspect `added_since_gc`.
    pub(crate) fn mark_roots(&self, minor: bool, out: &mut Vec<Value>) {
        if minor {
            for &idx in &self.added_since_gc {
                let v = self.values[idx as usize];
                if v != Value::NIL && self.counts.load(idx) > 0 {
                    out.push(v);
                }
            }
            return;
        }
        self.trace_all_live(out);
    }

    /// Trace every slot with a non-zero reference count (full mark and `gc_check`).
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
    } else {
        let slot = v.index_if(7).expect("property key must be nil, t, or symbol");
        Key(u32::try_from(slot + 1).expect("symbol slot fits in u32"))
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
    crate::properties::Key::of(v).expect("store key decodes to valid property key")
}

impl Vm {
    /// Intern a Lisp value into a counted `StoreVal`.
    #[cfg_attr(not(test), expect(dead_code, reason = "Row 7 moves text properties onto Buffer<StoreVal>"))]
    pub(crate) fn intern_store_val(&mut self, value: Value) -> StoreVal {
        self.store_pool.intern(value)
    }

    /// Resolve a `StoreVal` back to a Lisp `Value`, allocating a list for `KeyList`.
    #[cfg_attr(not(test), expect(dead_code, reason = "Row 7 moves text properties onto Buffer<StoreVal>"))]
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
}
