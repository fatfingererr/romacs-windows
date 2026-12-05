//! The hot handlers, about 85% of the ops a Lisp benchmark runs, as safe
//! Rust over the audited core's capabilities (`threaded_audited.rs`,
//! lisp-speed.md §13.6). A window is a `[Value; 257]` indexed by byte
//! operands, or one past a byte for a kernel's second argument, so no bounds
//! check is emitted; a frame whose operands do not
//! fit a byte takes the `_wide` handler, through the validated slot
//! (`Regs::slot`). Each handler ends in one dispatch in tail position, with
//! no `Drop` or address-taken local across it, so it compiles to a jump
//! (`tools/check_threading.py` checks).
#![forbid(unsafe_code)]
use super::audited::{go, invoke, legacy, poll, slow, Branch, Bytes, Hot, Kernel, Map, Pc, Regs, Vars, Wides};
use super::Value;

macro_rules! truth {
    ($c:expr) => {
        if $c { Value::TRUE } else { Value::NIL }
    };
}

#[inline]
pub(super) fn t_mov<'f>(mut e: Hot<'f, '_, '_>, mut r: Regs<'f>, pc: Pc<'f, Bytes>) -> Value {
    let regs = r.window(&mut e);
    regs[pc.a()] = regs[pc.b()];
    go(e, r, pc.next())
}
#[inline]
pub(super) fn t_mov_wide<'f>(mut e: Hot<'f, '_, '_>, mut r: Regs<'f>, pc: Pc<'f, Wides>) -> Value {
    let value = *r.slot(&mut e, pc.wide_b());
    *r.slot(&mut e, pc.wide_a()) = value;
    go(e, r, pc.next())
}
#[inline]
pub(super) fn t_constant<'f>(mut e: Hot<'f, '_, '_>, mut r: Regs<'f>, pc: Pc<'f, Bytes>) -> Value {
    r.window(&mut e)[pc.a()] = pc.value();
    go(e, r, pc.next())
}
#[inline]
pub(super) fn t_constant_wide<'f>(mut e: Hot<'f, '_, '_>, mut r: Regs<'f>, pc: Pc<'f, Wides>) -> Value {
    *r.slot(&mut e, pc.wide_a()) = pc.value();
    go(e, r, pc.next())
}
#[inline]
pub(super) fn t_unless<'f>(mut e: Hot<'f, '_, '_>, mut r: Regs<'f>, pc: Pc<'f, Bytes>) -> Value {
    let to = if r.window(&mut e)[pc.a()] == Value::NIL { pc.branch() } else { pc.next() };
    go(e, r, to)
}
#[inline]
pub(super) fn t_unless_wide<'f>(mut e: Hot<'f, '_, '_>, mut r: Regs<'f>, pc: Pc<'f, Wides>) -> Value {
    let to = if *r.slot(&mut e, pc.wide_a()) == Value::NIL { pc.branch() } else { pc.next() };
    go(e, r, to)
}
/// A backward jump spends the engine's budget, and polls when it is gone.
#[inline]
pub(super) fn t_jump<'f>(mut e: Hot<'f, '_, '_>, r: Regs<'f>, pc: Pc<'f, Branch>) -> Value {
    let to = pc.branch();
    if pc.is_back(&to) && e.spend() {
        return poll(e, r, to);
    }
    go(e, r, to)
}

/// `romacs--map-list`'s turn: while the count is a positive fixnum and the
/// tail a cons, the function on the tail's car, as `mapcar1` calls it;
/// else out of the loop. The tail moves on only after the call
/// (`t_map_next`), as GNU's does, so a callee that changes the cell it was
/// given changes what the loop visits next.
#[inline]
pub(super) fn t_map_call<'f>(mut e: Hot<'f, '_, '_>, mut r: Regs<'f>, pc: Pc<'f, Map>) -> Value {
    let count = *r.slot(&mut e, pc.count());
    let tail = *r.slot(&mut e, pc.tail());
    // A fixnum is tagged 1 in its low two bits; a positive one is above 1.
    if count.0 & 3 == 1 && count.0.cast_signed() > 1
        && let Some((car, _)) = e.cons(tail)
    {
        *r.slot(&mut e, pc.argument()) = car;
        return invoke(e, r, pc);
    }
    go(e, r, pc.branch())
}
/// `romacs--map-list`'s back edge: the tail to its cdr (a cons, as the turn
/// checked) and the count one less, then the jump back, which spends the
/// budget as any loop's does. A count that is not a fixnum (code no
/// `MapCall` checked) ends the walk rather than becoming another type.
#[inline]
pub(super) fn t_map_next<'f>(mut e: Hot<'f, '_, '_>, mut r: Regs<'f>, pc: Pc<'f, Map>) -> Value {
    let tail = *r.slot(&mut e, pc.tail());
    *r.slot(&mut e, pc.tail()) = e.cons(tail).map_or(Value::NIL, |(_, cdr)| cdr);
    let count = r.slot(&mut e, pc.count());
    *count = if count.0 & 3 == 1 { Value(count.0.wrapping_sub(4)) } else { Value(1) };
    let to = pc.branch();
    if e.spend() {
        return poll(e, r, to);
    }
    go(e, r, to)
}

/// `car' or `cdr' of a private cons or nil; the kernel takes the rest.
macro_rules! half {
    ($name:ident, $field:tt) => {
        #[inline]
        pub(super) fn $name<'f>(mut e: Hot<'f, '_, '_>, mut r: Regs<'f>, pc: Pc<'f, Kernel>) -> Value {
            let x = r.window(&mut e)[pc.d()];
            if x.0 & 7 == 3 {
                if let Some(pair) = e.pair((x.0 >> 3) as usize) {
                    let value = pair.$field;
                    r.window(&mut e)[pc.a()] = value;
                    return go(e, r, pc.next());
                }
            } else if x == Value::NIL {
                r.window(&mut e)[pc.a()] = Value::NIL;
                return go(e, r, pc.next());
            }
            legacy(e, r, pc)
        }
    };
}
half!(t_car, 0);
half!(t_cdr, 1);

/// A kernel's fixnum case: X at D, Y at D+1 (or 1 for the unary ones);
/// anything else, an overflow included, is the kernel's.
macro_rules! fixnums {
    ($name:ident, $y:expr, |$x:ident, $yv:ident| $body:expr) => {
        #[inline]
        pub(super) fn $name<'f>(mut e: Hot<'f, '_, '_>, mut r: Regs<'f>, pc: Pc<'f, Kernel>) -> Value {
            let regs = r.window(&mut e);
            let $x = regs[pc.d()];
            let $yv: Value = $y(regs, pc);
            // Both tags at once: a fixnum less one has clear low bits.
            if ($x.0.wrapping_sub(1) | $yv.0.wrapping_sub(1)) & 3 != 0 {
                return legacy(e, r, pc);
            }
            let result: Option<Value> = $body;
            match result {
                Some(v) => {
                    regs[pc.a()] = v;
                    go(e, r, pc.next())
                }
                None => legacy(e, r, pc),
            }
        }
    };
}
#[inline]
fn second(regs: &[Value; 257], pc: Pc<'_, Kernel>) -> Value {
    regs[pc.d() + 1]
}
#[inline]
fn one(_: &[Value; 257], _: Pc<'_, Kernel>) -> Value {
    Value(5)
}
fixnums!(t_add, second, |x, y| x.0.cast_signed().checked_add((y.0 - 1).cast_signed()).map(|n| Value(n.cast_unsigned())));
fixnums!(t_sub, second, |x, y| x.0.cast_signed().checked_sub((y.0 - 1).cast_signed()).map(|n| Value(n.cast_unsigned())));
fixnums!(t_inc, one, |x, _y| x.0.cast_signed().checked_add(4).map(|n| Value(n.cast_unsigned())));
fixnums!(t_dec, one, |x, _y| x.0.cast_signed().checked_sub(4).map(|n| Value(n.cast_unsigned())));
fixnums!(t_less, second, |x, y| Some(truth!(x.0.cast_signed() < y.0.cast_signed())));
fixnums!(t_greater, second, |x, y| Some(truth!(x.0.cast_signed() > y.0.cast_signed())));
fixnums!(t_equal, second, |x, y| Some(truth!(x == y)));

#[inline]
pub(super) fn t_null<'f>(mut e: Hot<'f, '_, '_>, mut r: Regs<'f>, pc: Pc<'f, Kernel>) -> Value {
    let regs = r.window(&mut e);
    regs[pc.a()] = truth!(regs[pc.d()] == Value::NIL);
    go(e, r, pc.next())
}
#[inline]
pub(super) fn t_consp<'f>(mut e: Hot<'f, '_, '_>, mut r: Regs<'f>, pc: Pc<'f, Kernel>) -> Value {
    let regs = r.window(&mut e);
    regs[pc.a()] = truth!(regs[pc.d()].0 & 7 == 3);
    go(e, r, pc.next())
}
#[inline]
pub(super) fn t_eq<'f>(mut e: Hot<'f, '_, '_>, mut r: Regs<'f>, pc: Pc<'f, Kernel>) -> Value {
    let regs = r.window(&mut e);
    regs[pc.a()] = truth!(regs[pc.d()] == regs[pc.d() + 1]);
    go(e, r, pc.next())
}

/// A capture cell's index, if V names one.
#[inline]
fn cell(v: Value) -> Option<usize> {
    v.tag_is(5).then(|| v.payload() as usize)
}
/// A late binding's value, V its register's: its cell's, or V itself where
/// the binding was unboxed (no closure shares it).
#[inline]
fn late_get(e: &Hot<'_, '_, '_>, v: Value) -> Value {
    cell(v).map_or(v, |i| e.capture_cell(i))
}
/// `late_get` without a call: V itself or an unpaired cell's value; None
/// for a paired cell, whose read is the general path's.
#[inline]
fn late_read(e: &Hot<'_, '_, '_>, v: Value) -> Option<Value> {
    match cell(v) {
        Some(i) => e.unpaired_cell(i),
        None => Some(v),
    }
}

// Late bindings (`Op::BindLate`): the common case, a binding made lexically,
// stays here; a dynamic one, or a paired cell, takes the general path.
#[inline]
pub(super) fn t_bind_late<'f>(e: Hot<'f, '_, '_>, r: Regs<'f>, pc: Pc<'f, Vars>) -> Value {
    if e.special(pc.slot()) {
        return slow(e, r, pc);
    }
    go(e, r, pc.next())
}
#[inline]
pub(super) fn t_unbind_late<'f>(mut e: Hot<'f, '_, '_>, mut r: Regs<'f>, pc: Pc<'f, Vars>) -> Value {
    let v = *r.slot(&mut e, pc.wide_a());
    if !late_read(&e, v).is_some_and(|v| v != Value::UNBOUND) {
        return slow(e, r, pc);
    }
    go(e, r, pc.next())
}
#[inline]
pub(super) fn t_read_late<'f>(mut e: Hot<'f, '_, '_>, mut r: Regs<'f>, pc: Pc<'f, Vars>) -> Value {
    let v = *r.slot(&mut e, pc.wide_b());
    match late_read(&e, v) {
        Some(v) if v != Value::UNBOUND => *r.slot(&mut e, pc.wide_a()) = v,
        _ => return slow(e, r, pc),
    }
    go(e, r, pc.next())
}
/// Whether a late binding is dynamic now: its register's value unbound.
#[inline]
pub(super) fn t_late_forwarded<'f>(mut e: Hot<'f, '_, '_>, mut r: Regs<'f>, pc: Pc<'f, Vars>) -> Value {
    let v = *r.slot(&mut e, pc.wide_b());
    let forwarded = truth!(late_get(&e, v) == Value::UNBOUND);
    *r.slot(&mut e, pc.wide_a()) = forwarded;
    go(e, r, pc.next())
}
#[inline]
pub(super) fn t_write_late<'f>(mut e: Hot<'f, '_, '_>, mut r: Regs<'f>, pc: Pc<'f, Vars>) -> Value {
    let binding = *r.slot(&mut e, pc.wide_a());
    if late_get(&e, binding) == Value::UNBOUND {
        return slow(e, r, pc);
    }
    let value = *r.slot(&mut e, pc.wide_b());
    match cell(binding) {
        Some(i) => e.set_capture_cell(i, value),
        None => *r.slot(&mut e, pc.wide_a()) = value,
    }
    go(e, r, pc.next())
}
#[inline]
pub(super) fn t_read_cell<'f>(mut e: Hot<'f, '_, '_>, mut r: Regs<'f>, pc: Pc<'f, Vars>) -> Value {
    let Some(i) = cell(*r.slot(&mut e, pc.wide_b())) else {
        return e.fail("cell required");
    };
    let value = e.capture_cell(i);
    *r.slot(&mut e, pc.wide_a()) = value;
    go(e, r, pc.next())
}
#[inline]
pub(super) fn t_write_cell<'f>(mut e: Hot<'f, '_, '_>, mut r: Regs<'f>, pc: Pc<'f, Vars>) -> Value {
    let Some(i) = cell(*r.slot(&mut e, pc.wide_a())) else {
        return e.fail("cell required");
    };
    let value = *r.slot(&mut e, pc.wide_b());
    e.set_capture_cell(i, value);
    go(e, r, pc.next())
}
