//! L1's heap parts (P2-BUILD-PLAN §7 as built, owner-log's ruling): what a
//! heap's barrier slow path keeps of an entry's first store in a segment.
//!
//! A store site holds no `Vm`, so a first store's before-image stays beside
//! the heap's stamps, one per storage location and segment: `Cons`, `Cell`,
//! `Whole` (a fixed-size small object; a string, bool vector or byte array of
//! any size), `Closure`, `Sym` (a symbol slot), `Fn` (a function) or `Holder`.
//! A holder-only kind (a vector over `SMALL` slots, a record of any size, a
//! hash or char table, a buffer, a process, any other object) gives `Holder`
//! alone: its contents are the ordered receiver's, written by funnels that hold the `Vm` (`Vm::l1_slot_write` and its kin in
//! `stamps.rs`), so no storage location is logged twice. Every part is a
//! collector root, its targets and old values remapped by a compaction, and
//! every boundary empties it.
use crate::data::Object;
use crate::{Closure, Function, Value};
use std::sync::Arc;

/// The most slots a vector imaged whole may have.
pub(crate) const SMALL: usize = 64;

/// A first store's before-image.
#[derive(Clone, romacs_snapshot::Snapshot)]
pub(crate) enum Image {
    Cons(Value, Value),
    Cell(Value),
    Whole(Box<Object>),
    Closure(Box<Closure>),
    Sym(Box<SlotImage>),
    /// A function as it was: a copy the part alone holds, so a compaction
    /// may rewrite it in place as it does the table's.
    Fn(Arc<Function>),
    Holder,
}

impl std::fmt::Debug for Image {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Image::Cons(..) => "Cons",
            Image::Cell(_) => "Cell",
            Image::Whole(_) => "Whole",
            Image::Closure(_) => "Closure",
            Image::Sym(_) => "Sym",
            Image::Fn(_) => "Fn",
            Image::Holder => "Holder",
        })
    }
}

/// A symbol slot as it was, but its `version`, which only grows (L1
/// DESIGN §1.5).
#[derive(Clone, Debug, romacs_snapshot::Snapshot)]
pub(crate) struct SlotImage {
    pub(crate) value: Value,
    pub(crate) function: Value,
    pub(crate) plist: Value,
    pub(crate) localness: crate::Localness,
    pub(crate) declared_special: bool,
}

impl Image {
    /// Every Value the image holds, to mark or to rewrite.
    pub(crate) fn visit_values(&mut self, f: &mut impl FnMut(&mut Value)) {
        match self {
            Image::Cons(car, cdr) => {
                f(car);
                f(cdr);
            }
            Image::Cell(v) => f(v),
            Image::Whole(object) => visit_whole(object, f),
            Image::Closure(c) => {
                c.captures.iter_mut().chain(c.metadata.iter_mut()).for_each(&mut *f);
                f(&mut c.document);
            }
            Image::Sym(slot) => {
                f(&mut slot.value);
                f(&mut slot.function);
                f(&mut slot.plist);
            }
            // The part's alone by construction (`Functions::set`, `change`),
            // so this copies nothing.
            Image::Fn(function) => crate::gc::visit_function_values(Arc::make_mut(function), f),
            Image::Holder => {}
        }
    }
}

impl Image {
    /// Zero, where it lies, any text this image holds, spare capacity
    /// included: a wiped string's first-store image must keep no copy of the
    /// secret (`clear-string`), and no text image leaves one in freed memory
    /// (`Drop`).
    pub(crate) fn wipe(&mut self) {
        if let Image::Whole(object) = self {
            match &mut **object {
                Object::String(s) | Object::RawString(s) => s.wipe(),
                Object::Bytes(bytes) => zeroize::Zeroize::zeroize(bytes),
                _ => return,
            }
            #[cfg(test)]
            tests::WIPED.set(tests::WIPED.get() + 1);
        }
    }
}

/// A text image is zeroed as it is dropped, whichever path discards it: a
/// boundary, switching L1 off, a part cleared (P0A-8). Only an image's drop
/// runs this, never a store.
impl Drop for Image {
    fn drop(&mut self) {
        self.wipe();
    }
}

/// The Values of an object imaged whole (`HeapEntry for Object`).
fn visit_whole(object: &mut Object, f: &mut impl FnMut(&mut Value)) {
    match object {
        Object::Vector(values) => values.iter_mut().for_each(f),
        Object::Window(w) => w.visit_values(f),
        Object::Frame(w) => w.visit_values(f),
        Object::WindowConfiguration(c) => c.visit_values(f),
        Object::Marker(m) => m.visit_values(f),
        Object::Overlay(o) => o.visit_values(f),
        Object::String(s) | Object::RawString(s) => s.properties.visit_values(f),
        _ => {}
    }
}

/// What a table's entries are to its barrier.
pub(crate) trait HeapEntry {
    /// The Value naming entry I of this kind's table.
    fn target(i: usize) -> Value;
    /// The entry a TARGET names.
    fn index(target: Value) -> usize;
    /// The before-image of this entry's first store in a segment.
    fn image(&self) -> Image;
}

impl HeapEntry for (Value, Value) {
    fn target(i: usize) -> Value {
        Value::reference(i, 3)
    }
    fn index(target: Value) -> usize {
        target.payload() as usize
    }
    fn image(&self) -> Image {
        Image::Cons(self.0, self.1)
    }
}

impl HeapEntry for Value {
    fn target(i: usize) -> Value {
        Value::reference(i, 5)
    }
    fn index(target: Value) -> usize {
        target.payload() as usize
    }
    fn image(&self) -> Image {
        Image::Cell(*self)
    }
}

impl HeapEntry for Closure {
    fn target(i: usize) -> Value {
        Value::reference(i, 4)
    }
    fn index(target: Value) -> usize {
        target.payload() as usize
    }
    fn image(&self) -> Image {
        Image::Closure(Box::new(self.clone()))
    }
}

impl HeapEntry for Object {
    fn target(i: usize) -> Value {
        Value::reference(i + 1, 0)
    }
    fn index(target: Value) -> usize {
        target.payload() as usize - 1
    }
    /// A fixed-size small object whole, and a string, bool vector or byte
    /// array whole at any size (none has a seam of its own for a slot, so one
    /// image is its one authority, its size changing or not: S24); anything
    /// else `Holder`. A buffer's scalars are L1b's to define (its `Scalars`);
    /// until then it is a holder like the rest, as a process is (L1b logs its
    /// fields from their setters).
    fn image(&self) -> Image {
        let whole = match self {
            Object::Vector(values) => values.len() <= SMALL,
            Object::String(_) | Object::RawString(_) | Object::BoolVector(_) | Object::Bytes(_) => true,
            Object::Float(_) | Object::Bignum(_) | Object::Marker(_) | Object::Overlay(_) | Object::Window(_)
            | Object::Frame(_) | Object::WindowConfiguration(_) => true,
            _ => false,
        };
        if whole { Image::Whole(Box::new(self.clone())) } else { Image::Holder }
    }
}

/// A copy of FUNCTION owning all it holds, its lazy body included: nothing
/// of the table's is shared with it.
pub(crate) fn detached(function: &Function) -> Function {
    let mut copy = function.clone();
    if let Some(lazy) = &mut copy.lazy {
        *lazy = Arc::new((**lazy).clone());
    }
    copy
}

impl crate::Vm {
    /// L1's function images, rooted as a table function is: each image's id,
    /// and what its own body holds and names (`gc_mark::function_edges`),
    /// onto a mark's VALUES and CODE.
    pub(crate) fn part_function_roots(&self, in_obarray: &[bool], values: &mut Vec<Value>, code: &mut Vec<usize>) {
        for (id, function) in self.functions.images() {
            code.push(id);
            crate::gc_mark::function_edges(function, in_obarray, &self.generated_symbols, values, code);
        }
    }
}

#[cfg(test)]
#[path = "heap_part_tests.rs"]
mod tests;
