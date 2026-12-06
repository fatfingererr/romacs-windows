// The threaded engine's audited core and hot handlers, compiled as they are
// in the crate (`src/threaded_audited.rs`, `src/threaded_hot.rs`) over a
// stand-in engine with the same shape: what the core's types allow a body
// does not depend on the engine behind them. Each `fail/` program includes
// this and adds one body, `misuse::body`, under `forbid(unsafe_code)` as the
// hot handlers are.
#[path = "../../src/threaded_audited.rs"]
mod audited;
#[path = "../../src/threaded_hot.rs"]
mod hot;

#[derive(Clone, Copy, PartialEq, Eq)]
struct Value(u64);
impl Value {
    const NIL: Value = Value(2);
    const TRUE: Value = Value(10);
    const UNBOUND: Value = Value(18);
    fn tag_is(self, tag: u64) -> bool {
        self.0 & 7 == tag
    }
    fn payload(self) -> u64 {
        self.0 >> 3
    }
}
type Handler = unsafe fn(Eng<'_, '_>, *mut Value, *const Inst) -> Value;
#[derive(Clone, Copy)]
struct Inst {
    kernel: Handler,
    a: usize,
    b: usize,
    c: u32,
    a8: u8,
    b8: u8,
    d8: u8,
    branch: i32,
    value: Value,
}
struct Vm {
    stack: Vec<Value>,
    conses: Vec<(Value, Value)>,
}
// The VM's reads and writes `Hot` offers beyond conses.
impl Vm {
    fn slot_is_special(&self, slot: usize) -> bool {
        slot < self.stack.len()
    }
    fn read_capture_cell(&self, i: usize) -> Value {
        self.stack[i]
    }
    fn unpaired_cell(&self, i: usize) -> Option<Value> {
        self.stack.get(i).copied()
    }
    fn write_capture_cell(&mut self, i: usize, value: Value) {
        self.stack[i] = value;
    }
}
struct Engine<'a> {
    vm: &'a mut Vm,
    budget: i64,
}
struct Eng<'x, 'a>(&'x mut Engine<'a>);
impl<'a> std::ops::Deref for Eng<'_, 'a> {
    type Target = Engine<'a>;
    fn deref(&self) -> &Engine<'a> {
        self.0
    }
}
impl std::ops::DerefMut for Eng<'_, '_> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        self.0
    }
}
// The engine's three raw entries the core calls, as `Handler`s; never run here.
fn stub(_: Eng<'_, '_>, _: *mut Value, _: *const Inst) -> Value {
    Value::NIL
}
#[allow(non_upper_case_globals, reason = "named as the engine's functions are")]
const next: Handler = stub;
#[allow(non_upper_case_globals, reason = "named as the engine's functions are")]
const poll_resume: Handler = stub;
#[allow(non_upper_case_globals, reason = "named as the engine's functions are")]
const cold: Handler = stub;
fn fail(_: &mut Engine<'_>, _: &str) -> Value {
    Value::NIL
}
// The engine's cons reader, which `Hot::cons` calls.
mod traversal {
    pub(super) fn pair(vm: &super::Vm, _: super::Value) -> Option<(super::Value, super::Value)> {
        vm.conses.first().copied()
    }
}

/// A body as the core's entries take one: generic over its call's brand,
/// its `Pc` of one kind.
fn check<K, F>(_: F)
where
    F: for<'f, 'x, 'a> FnOnce(audited::Hot<'f, 'x, 'a>, audited::Regs<'f>, audited::Pc<'f, K>) -> Value,
{
}

fn main() {
    use audited::*;
    let _: [Handler; 29] = [
        t_mov, t_mov_wide, t_constant, t_constant_wide, t_unless, t_unless_wide, t_jump, t_map_call, t_map_next,
        t_car, t_cdr, t_add, t_sub, t_inc, t_dec, t_less, t_greater, t_equal, t_null, t_consp, t_eq,
        t_bind_late, t_unbind_late, t_read_late, t_late_forwarded, t_write_late, t_read_cell, t_write_cell, terminator,
    ];
    check(misuse::body);
    let _ = is_typed(stub);
    // The engine's file, which only `file_read_under_window` reads.
    let vm = Vm { stack: Vec::new(), conses: Vec::new() };
    let _ = vm.stack.len() + vm.conses.len();
}
