//! First-class obarrays over the VM's stable symbol-slot arena.
//! The initial name table remains authoritative; its Lisp wrapper is lazy.
use super::*;
use crate::data::Object;
#[cfg(test)]
#[path = "obarray_tests.rs"]
mod tests;

#[derive(Clone, romacs_snapshot::Snapshot)]
pub(super) struct Entry {
    bytes: Vec<u8>,
    chars: usize,
    pub(super) symbol: Value,
    next: Option<u64>,
    present: bool,
}
#[derive(Clone, romacs_snapshot::Snapshot)]
// GC_PUBLIC: obarray accessors
pub(super) struct Obarray {
    pub(super) initial: bool,
    buckets: Vec<Option<u64>>,
    entries: HashMap<u64, Entry>,
    count: usize,
}
impl Obarray {
    pub(super) fn new(bits: u32, initial: bool) -> Self {
        Self { initial, buckets: vec![None; 1usize << bits], entries: HashMap::default(), count: 0 }
    }
    pub(super) fn len(&self) -> usize { self.count }
    pub(super) fn storage_bytes(&self, capacity: bool) -> usize {
        size_of::<Self>() + self.buckets.capacity() * size_of::<Option<u64>>()
            + self.entries.values().map(|e| size_of::<Entry>() + if capacity { e.bytes.capacity() } else { e.bytes.len() }).sum::<usize>()
    }
    pub(super) fn visit_values(&mut self, visit: &mut impl FnMut(&mut Value)) {
        for entry in self.entries.values_mut().filter(|e| e.present) { visit(&mut entry.symbol); }
    }
    pub(super) fn reclaim_removed(&mut self, live: &HashSet<usize>) {
        self.entries.retain(|_, e| e.present || live.contains(&(e.symbol.payload() as usize - 1)));
        self.entries.shrink_to_fit();
    }
    fn lookup(&self, bytes: &[u8], chars: usize) -> Option<Value> {
        let mut next = self.buckets[bucket(bytes, self.buckets.len())];
        while let Some(id) = next {
            let e = &self.entries[&id];
            if e.bytes == bytes && e.chars == chars { return Some(e.symbol); }
            next = e.next;
        }
        None
    }
    fn insert(&mut self, bytes: Vec<u8>, chars: usize, symbol: Value) {
        let i = bucket(&bytes, self.buckets.len());
        self.entries.insert(symbol.0, Entry { bytes, chars, symbol, next: self.buckets[i], present: true });
        self.buckets[i] = Some(symbol.0);
        self.count += 1;
        if self.count > self.buckets.len() {
            let size = self.buckets.len() * 2;
            let old = std::mem::replace(&mut self.buckets, vec![None; size]);
            for mut next in old {
                while let Some(id) = next {
                    let e = self.entries.get_mut(&id).unwrap();
                    next = e.next;
                    let i = bucket(&e.bytes, self.buckets.len());
                    e.next = self.buckets[i];
                    self.buckets[i] = Some(id);
                }
            }
        }
    }
    fn remove(&mut self, symbol: Value) -> bool {
        let Some(e) = self.entries.get(&symbol.0).filter(|e| e.present) else { return false };
        let i = bucket(&e.bytes, self.buckets.len());
        let successor = e.next;
        if self.buckets[i] == Some(symbol.0) { self.buckets[i] = successor; }
        else {
            let mut cursor = self.buckets[i];
            while let Some(id) = cursor {
                let e = self.entries.get_mut(&id).unwrap();
                if e.next == Some(symbol.0) { e.next = successor; break; }
                cursor = e.next;
            }
        }
        self.entries.get_mut(&symbol.0).unwrap().present = false;
        self.count -= 1;
        true
    }
    /// GNU `obarray-clear`: empty buckets of the default size; removed
    /// entries stay only while their symbols live (`reclaim_removed`).
    fn clear(&mut self) {
        self.buckets = vec![None; 1 << DEFAULT_BITS];
        for entry in self.entries.values_mut() { entry.present = false; entry.next = None; }
        self.count = 0;
    }
}

/// GNU lread.c `obarray_default_bits`.
pub(super) const DEFAULT_BITS: u32 = 3;

// GNU fns.c hash_char_array and lisp.h reduce_emacs_uint_to_hash_hash/knuth_hash.
fn bucket(bytes: &[u8], size: usize) -> usize {
    let mut hash = bytes.len() as u64;
    let combine = |x: u64, y: u64| x.rotate_left(4).wrapping_add(y);
    if bytes.len() >= 8 {
        let mut i = 0;
        while i + 8 <= bytes.len() {
            hash = combine(hash, u64::from_le_bytes(bytes[i..i + 8].try_into().unwrap()));
            i += 8.max(bytes.len() >> 3);
        }
        hash = combine(hash, u64::from_le_bytes(bytes[bytes.len() - 8..].try_into().unwrap()));
    } else {
        let mut tail = 0u64;
        let mut i = 0;
        if bytes.len() >= 4 { tail = u32::from_le_bytes(bytes[..4].try_into().unwrap()) as u64; i = 4; }
        if bytes.len() - i >= 2 { tail = (tail << 16) + u16::from_le_bytes(bytes[i..i+2].try_into().unwrap()) as u64; i += 2; }
        if i < bytes.len() { tail = (tail << 8) + bytes[i] as u64; }
        hash = combine(hash, tail);
    }
    let reduced = (hash ^ (hash >> 32)) as u32;
    ((reduced.wrapping_mul(2654435769) as u64) >> (32 - size.trailing_zeros())) as usize
}

impl Vm {
    /// The value of `obarray`, the variable: the obarray a nil OBARRAY
    /// argument means.
    pub(super) fn initial_obarray(&mut self) -> Value {
        let slot = self.obarray_slot();
        self.var(slot)
    }
    /// The slot of `obarray`, the variable: kept since the symbol was made
    /// (`Vm::slot`, which installs the initial obarray), else made now, so
    /// a VM makes the obarray only when something asks for it. Kept, it
    /// survives `obarray-clear` and an `unintern` of `obarray` itself.
    fn obarray_slot(&mut self) -> usize {
        if self.obarray_slot == usize::MAX { self.obarray_slot = self.slot("obarray"); }
        self.obarray_slot
    }
    pub(super) fn resolve_obarray(&mut self, mut value: Value) -> std::result::Result<Value, prim::Fault> {
        if value == Value::NIL { value = self.initial_obarray(); }
        if matches!(self.object_if(value), Some(Object::Obarray(_))) { return Ok(value); }
        let first = match self.object_if(value) { Some(Object::Vector(v)) => v.first().copied(), _ => None };
        if let Some(first) = first {
            if matches!(self.object_if(first), Some(Object::Obarray(_))) { return Ok(first); }
            if first.integer_value() == Some(0) {
                let table = self.allocate_object(Object::Obarray(Box::new(Obarray::new(0, false))));
                if Self::image_value(value) { return Err(self.read_only_fault(value)); }
                let i = self.writable_object(value).map_err(prim::Fault::Error)?;
                // Through the slot-write seam (a big vector's slot 0).
                self.update_element(i, 0, table).map_err(|_| prim::Fault::Wrong("obarrayp", value))?;
                return Ok(table);
            }
        }
        Err(prim::Fault::Wrong("obarrayp", value))
    }
    pub(super) fn obarray_lookup_value(&self, table: Value, bytes: &[u8], chars: usize, multibyte: bool) -> Option<Value> {
        let Object::Obarray(table) = self.object_if(table)? else { return None };
        if table.initial { self.initial_lookup(bytes, chars, multibyte) } else { table.lookup(bytes, chars) }
    }
    /// `intern' and `intern-soft''s common case, NAME a string looked up in
    /// the initial obarray (OBARRAY nil while `obarray' holds it, or that
    /// obarray itself): Some of what the obarray holds by NAME, with no
    /// resolve, fault or text. None sends any other case the general way.
    #[inline]
    pub(super) fn initial_name_lookup(&self, name: Value, obarray: Value) -> Option<Option<Value>> {
        let table = match obarray {
            Value::NIL if self.obarray_slot != usize::MAX => self.var(self.obarray_slot),
            Value::NIL => return None,
            table => table,
        };
        let Some(Object::Obarray(table)) = self.object_if(table) else { return None };
        if !table.initial { return None; }
        let view = self.str_view(name)?;
        Some(self.initial_lookup(view.bytes, view.chars, view.multibyte))
    }
    /// The symbol the initial obarray holds by the name of BYTES, by the
    /// name's own bytes: no text is made for a lookup.
    /// A name that is its own key, the common case, makes no key at all.
    #[inline(always)]
    fn initial_lookup(&self, bytes: &[u8], chars: usize, multibyte: bool) -> Option<Value> {
        if multibyte || chars < bytes.len() { self.initial_key_lookup(bytes) } else { self.initial_unibyte_lookup(bytes, chars) }
    }
    /// `initial_lookup' of a unibyte name: its key once its bytes are scanned.
    fn initial_unibyte_lookup(&self, bytes: &[u8], chars: usize) -> Option<Value> {
        self.initial_key_lookup(&crate::names::key_of(bytes, chars, false))
    }
    /// The symbol the initial obarray holds by KEY: nil and t are no names'.
    #[inline(always)]
    fn initial_key_lookup(&self, key: &[u8]) -> Option<Value> {
        if key.len() <= 3 {
            match key {
                b"nil" => return Some(Value::NIL),
                b"t" => return Some(Value::TRUE),
                _ => {}
            }
        }
        self.names.get_bytes(key).map(|&s| Value::reference(s + 1, 7))
    }
    pub(super) fn obarray_intern(&mut self, table: Value, name: Value) -> std::result::Result<Value, prim::Fault> {
        let initial = matches!(self.object_if(table), Some(Object::Obarray(t)) if t.initial);
        let view = self.str_view(name).ok_or_else(|| prim::Fault::Wrong("stringp", name))?;
        // Looked up in place: the name is copied only for a new symbol.
        let found = if initial {
            self.initial_lookup(view.bytes, view.chars, view.multibyte)
        } else {
            self.obarray_lookup_value(table, view.bytes, view.chars, view.multibyte)
        };
        if let Some(found) = found { return Ok(found); }
        let (bytes, chars) = (view.bytes.to_vec(), view.chars);
        let text = symbol_key(&bytes, chars).ok_or_else(|| prim::Fault::NotUnicode(name))?;
        // The initial obarray's names are the VM's own (`Vm::names`); its
        // Obarray object holds none of them. The lookup above missed (and
        // answers nil and t), so the new symbol takes the key it used.
        if initial {
            let key = crate::names::key_of(&bytes, chars, false).into_owned().into_boxed_slice();
            return Ok(Value::reference(self.new_slot(&text, key) + 1, 7));
        }
        let text = &*text;
        let symbol = {
            let id = expand::generated_id();
            let slot = if let Some(slot) = self.obarray_free_slots.pop() {
                self.allocation.consed.reused_symbols += 1;
                // Born, as a pushed slot is, before anything writes it: no
                // image of the dead symbol it was (P22).
                self.slots.reborn(slot);
                slot
            } else {
                let slot = self.slots.len();
                self.slots.push(Slot::new()); self.symbol_names.push(String::new()); slot
            };
            self.l1_born_symbol(slot);
            self.generated_slots.insert(slot, id);
            self.generated_symbols.insert(id, slot);
            let symbol = Value::reference(slot + 1, 7);
            let slot = symbol.payload() as usize - 1;
            self.symbol_names[slot] = text.to_owned();
            self.obarray_symbol_names.insert(slot, name);
            self.names_added.push(name);
            symbol
        };
        if Self::image_value(table) { return Err(self.read_only_fault(table)); }
        if let Object::Obarray(t) = self.object_mut(table).map_err(prim::Fault::Error)? { t.insert(bytes, chars, symbol); }
        Ok(symbol)
    }
    pub(super) fn obarray_unintern(&mut self, table: Value, symbol: Value) -> bool {
        let initial = matches!(self.object_if(table), Some(Object::Obarray(t)) if t.initial);
        if initial {
            let name = if symbol == Value::NIL { "nil".to_owned() } else if symbol == Value::TRUE { "t".to_owned() } else { self.symbol_names[symbol.payload() as usize - 1].clone() };
            if let Some(&slot) = self.names.get(&name).filter(|&&slot| Value::reference(slot + 1, 7) == symbol) {
                self.names.remove(&name);
                self.special_changes += 1;
                self.set_initial_obarray(slot, false);
                return true;
            }
            return false;
        }
        // A frozen obarray holds what it holds: nothing to remove.
        if Self::image_value(table) { return false; }
        if let Ok(Object::Obarray(t)) = self.object_mut(table) { t.remove(symbol) } else { false }
    }
    pub(super) fn obarray_clear(&mut self, table: Value) -> std::result::Result<(), prim::Fault> {
        if Self::image_value(table) { return Err(self.read_only_fault(table)); }
        let initial = matches!(self.object_if(table), Some(Object::Obarray(t)) if t.initial);
        if initial {
            // Found before the names go (a code image's names were not made
            // through `Vm::slot`), so the variable keeps its obarray.
            self.obarray_slot();
            let slots = self.names.take_slots();
            for slot in slots { self.set_initial_obarray(slot, false); }
            return Ok(());
        }
        if let Object::Obarray(t) = self.object_mut(table).map_err(prim::Fault::Error)? { t.clear(); }
        Ok(())
    }
    /// How many symbols TABLE, an obarray, holds, as `obarray_next` walks
    /// them: the initial obarray's are `nil`, `t` and the VM's other names,
    /// counted without a walk (a backing slot named "nil" or "t" is not
    /// walked).
    pub(super) fn obarray_count(&self, table: &Obarray) -> usize {
        if !table.initial { return table.len(); }
        2 + self.names.len() - ["nil", "t"].iter().filter(|name| self.names.contains_key(**name)).count()
    }
    pub(super) fn obarray_next(&self, table: Value, bucket_index: usize, current: Value) -> Option<(usize, Value)> {
        let Object::Obarray(t) = self.object_if(table)? else { return None };
        if t.initial {
            // Stable slot cursor: removal of an earlier name cannot shift it.
            if bucket_index == 0 { return Some((1, Value::NIL)); }
            if bucket_index == 1 { return Some((2, Value::TRUE)); }
            for slot in bucket_index - 2..self.slots.len() {
                if self.in_initial_obarray(slot) && !matches!(self.symbol_names[slot].as_str(), "nil" | "t") {
                    return Some((slot + 3, Value::reference(slot + 1, 7)));
                }
            }
            return None;
        }
        if current != Value::UNBOUND {
            if let Some(symbol) = t.entries.get(&current.0).and_then(|e| e.next).and_then(|id| t.entries.get(&id)).map(|e| e.symbol) { return Some((bucket_index, symbol)); }
        }
        for i in bucket_index..t.buckets.len() {
            if let Some(id) = t.buckets[i] { return Some((i + 1, t.entries[&id].symbol)); }
        }
        None
    }
}

/// The key text (symkey.rs) of a name's BYTES (CHARS characters): the
/// name's own bytes, borrowed, when they are their key text (ASCII, or
/// multibyte Unicode text without the key's escape); escaped otherwise. A
/// unibyte name's bytes above 127 are raw-byte characters.
pub(super) fn symbol_key(bytes: &[u8], chars: usize) -> Option<std::borrow::Cow<'_, str>> {
    use std::borrow::Cow;
    if bytes.is_ascii() { return std::str::from_utf8(bytes).ok().map(Cow::Borrowed); }
    // A unibyte name: its bytes above 127 name raw-byte characters, though
    // they may read as UTF-8 (romacs#326).
    if chars == bytes.len() { return Some(Cow::Owned(crate::symkey::from_internal(&crate::text::octets_to_multibyte(bytes)))); }
    if let Ok(text) = std::str::from_utf8(bytes) && !text.contains(crate::symkey::ESC) { return Some(Cow::Borrowed(text)); }
    Some(Cow::Owned(crate::symkey::from_internal(bytes)))
}
