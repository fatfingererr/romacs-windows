//! Lowered code, validated once (lisp-speed.md §13.6 I3). A `Code` is made
//! only by `validate`: every register operand lies in its function's frame,
//! every argument window ends inside it, every closure site and landing
//! exists, every branch distance (`Inst::branch`, zero on other
//! instructions) lands inside the code, and the code ends with the core's
//! terminator. The handlers' raw reads rest on the first checks, the core's
//! `Pc` steps on the last two. Instructions are read through `Deref`, and
//! changed only through the methods here, which touch no operand.
//!
//! Validation alone installs a typed handler (`threaded_audited.rs` I3): it
//! writes the operands the handler reads from the operation it checked, and
//! refuses code that names one anywhere else. It also notes whether any
//! instruction touches the `&rest` register (`Code::reads_rest`).
use super::audited::{self, terminator};
use super::{k_inst, prim, Function, Handler, Inst, Op, Primitive, Value};
use std::fmt;
use std::ops::Deref;

/// A function's lowered instructions and the terminator after them; none
/// at all before its first lowering. A `Vec`, not a box: dispatch keeps raw
/// pointers into it (`entry`) while the collector writes its Values in place
/// through a borrow, and a `Vec`'s base pointer, unlike a box's, outlives
/// such a borrow and the moves of the `Vec` itself (`Vec::as_ptr`).
pub(super) struct Code(Vec<Inst>, bool);

/// Why lowered code was refused: AT is the instruction's index.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Refusal {
    /// A register operand past the frame's WIDTH.
    Register { at: usize, register: usize, width: usize },
    /// An argument window ending past the frame's WIDTH.
    Window { at: usize, end: usize, width: usize },
    /// A closure site the function does not have.
    Site { at: usize, site: usize, sites: usize },
    /// A branch or landing to TO, outside the LEN instructions.
    Target { at: usize, to: usize, len: usize },
    /// A typed handler that validation did not install.
    Typed { at: usize },
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match *self {
            Refusal::Register { at, register, width } => write!(f, "instruction {at}: register {register} outside a frame of {width}"),
            Refusal::Window { at, end, width } => write!(f, "instruction {at}: argument window ending at {end} outside a frame of {width}"),
            Refusal::Site { at, site, sites } => write!(f, "instruction {at}: closure site {site} of {sites}"),
            Refusal::Target { at, to, len } => write!(f, "instruction {at}: target {to} outside {len} instructions"),
            Refusal::Typed { at } => write!(f, "instruction {at}: a typed handler lowering chose"),
        }
    }
}

/// FUNCTION's lowered BODY as `Code`, its branch distances filled in and
/// the terminator after them, or why not. In one pass, each instruction
/// read in place; with room for the terminator in BODY, nothing moves.
pub(super) fn validate(function: &Function, body: Vec<Inst>) -> Result<Code, Refusal> {
    // A typed handler's window is 257 slots from its frame's base, which
    // `frame_room` holds in the file for a frame one register wide or more.
    if function.regs == 0 {
        return Err(Refusal::Register { at: 0, register: 0, width: 0 });
    }
    seal(body, |at, op| operands(function, at, op), |op| observes(function, op))
}

/// BODY with its branch distances filled in and the terminator after it,
/// or the first refusal of CHECK or of a target outside it.
fn seal(
    mut body: Vec<Inst>,
    check: impl Fn(usize, &Op) -> Result<(), Refusal>,
    observes: impl Fn(&Op) -> bool,
) -> Result<Code, Refusal> {
    let len = body.len();
    let mut reads_rest = false;
    for (at, inst) in body.iter_mut().enumerate() {
        check(at, &inst.op)?;
        // Validation alone installs a typed handler (in `handler` or `kernel`).
        if audited::is_typed(inst.handler) || audited::is_typed(inst.kernel) {
            return Err(Refusal::Typed { at });
        }
        install_typed(inst);
        reads_rest |= observes(&inst.op);
        let target = |to: usize| if to < len { Ok(to) } else { Err(Refusal::Target { at, to, len }) };
        inst.branch = match inst.op {
            Op::Jump(to) | Op::Unless(_, to) | Op::MapCall(_, _, _, to) | Op::MapNext(_, to) => {
                let to = target(to)?;
                let distance = if to >= at { i32::try_from(to - at) } else { i32::try_from(at - to).map(|d| -d) };
                distance.map_err(|_| Refusal::Target { at, to, len })?
            }
            Op::Catch(_, _, to) | Op::Condition(_, _, to) | Op::Protect(_, to, _) => {
                target(to)?;
                0
            }
            _ => 0,
        };
    }
    body.push(k_inst(terminator));
    Ok(Code(body, reads_rest))
}

/// Whether OP, instruction AT of FUNCTION, names only registers and sites
/// FUNCTION has.
fn operands(function: &Function, at: usize, op: &Op) -> Result<(), Refusal> {
    let width = function.regs;
    let window = |start: usize, count: usize| match start.checked_add(count) {
        Some(end) if end <= width => Ok(()),
        _ => Err(Refusal::Window { at, end: start.saturating_add(count), width }),
    };
    if let Some((start, count)) = op.window() {
        window(start, count)?;
    }
    if let Op::Closure(_, _, site) = *op {
        let Some(captured) = function.sites.get(site) else {
            return Err(Refusal::Site { at, site, sites: function.sites.len() });
        };
        for &register in captured {
            window(register, 1)?;
        }
    }
    let mut highest = None;
    op.each_register(&mut |register| highest = highest.max(Some(register)));
    match highest {
        Some(register) if register >= width => Err(Refusal::Register { at, register, width }),
        _ => Ok(()),
    }
}

/// An operand `Inst` keeps in 32 bits: a register, a count or a site.
pub(super) fn narrow(operand: usize) -> u32 {
    u32::try_from(operand).expect("an operand fits 32 bits")
}
/// Whether OP, an instruction of FUNCTION, reads or writes its `&rest`
/// register: a function none does gets nil there, not a list.
fn observes(function: &Function, op: &Op) -> bool {
    if !function.rest {
        return false;
    }
    let rest = function.captures + function.arity;
    let mut observes = false;
    op.each_register(&mut |register| observes |= register == rest);
    if let Some((start, count)) = op.window() {
        observes |= (start..start + count).contains(&rest);
    }
    if let Op::Closure(_, _, site) = *op {
        observes |= function.sites.get(site).is_some_and(|captured| captured.contains(&rest));
    }
    observes
}
/// The typed handler of INST's checked operation, if it has one, installed
/// with every operand its kind offers (`audited::Pc`) taken from that
/// operation, an unused one the operation's own register: whether it did.
fn install_typed(inst: &mut Inst) -> bool {
    match inst.op {
        Op::Const(a, _) => {
            (inst.a, inst.b, inst.d) = (a, a, a);
            bytes(inst, audited::t_constant, audited::t_constant_wide);
        }
        Op::Move(a, b) => {
            (inst.a, inst.b, inst.d) = (a, b, a);
            bytes(inst, audited::t_mov, audited::t_mov_wide);
        }
        Op::Unless(a, _) => {
            (inst.a, inst.b, inst.d) = (a, a, a);
            bytes(inst, audited::t_unless, audited::t_unless_wide);
        }
        Op::Jump(_) => inst.handler = audited::t_jump,
        // The cursor's window, which `operands` held inside the frame; a
        // turn's call is `t_call`'s, of one argument at START.
        Op::MapCall(a, b, start, _) => {
            (inst.a, inst.b, inst.c, inst.d) = (a, b, narrow(start), 1);
            inst.kernel = audited::t_call;
            inst.handler = audited::t_map_call;
        }
        Op::MapNext(start, _) => {
            inst.c = narrow(start);
            inst.handler = audited::t_map_next;
        }
        Op::Return(a) => {
            (inst.a, inst.b, inst.d) = (a, a, a);
            inst.handler = audited::t_return;
        }
        Op::Call(a, b, c, d) => {
            (inst.a, inst.b, inst.c, inst.d) = (a, b, narrow(c), d);
            inst.handler = audited::t_call;
        }
        Op::Closure(dest, function, site) => {
            (inst.a, inst.b, inst.c) = (dest, function, narrow(site));
            inst.handler = audited::t_closure;
        }
        Op::Catch(..) | Op::Condition(..) | Op::Protect(..) | Op::LeaveProtect(..)
        | Op::ResumeExit | Op::PopHandlers(..) | Op::Define(..) | Op::DefineMacro(..) => {
            inst.handler = audited::t_cold;
        }
        Op::Direct(..) | Op::Sealed(..) => return install_call(inst),
        _ => return install_vars(inst),
    }
    true
}
/// Install a `Vars` typed handler for binding, global-write, and cell ops.
fn install_vars(inst: &mut Inst) -> bool {
    match inst.op {
        Op::BindLate(slot, cell) => vars(inst, audited::t_bind_late, (cell, cell, slot)),
        Op::UnbindLate(cell) => vars(inst, audited::t_unbind_late, (cell, cell, 0)),
        Op::ReadLate(a, cell, slot) => vars(inst, audited::t_read_late, (a, cell, slot)),
        Op::LateForwarded(a, cell) => vars(inst, audited::t_late_forwarded, (a, cell, 0)),
        Op::WriteLate(cell, b, slot) => vars(inst, audited::t_write_late, (cell, b, slot)),
        Op::ReadCell(a, cell) => vars(inst, audited::t_read_cell, (a, cell, 0)),
        Op::WriteCell(cell, b) => vars(inst, audited::t_write_cell, (cell, b, 0)),
        Op::Cell(a) => vars(inst, audited::t_cell, (a, a, 0)),
        Op::SetGlobal(slot, reg) => vars(inst, audited::t_assign_global, (reg, reg, slot)),
        Op::Bind(slot, reg) => vars(inst, audited::t_bind, (reg, reg, slot)),
        Op::Unbind(n) => vars(inst, audited::t_unbind, (0, 0, n)),
        Op::Global(a, slot) => vars(inst, audited::t_global, (a, a, slot)),
        _ => return false,
    }
    true
}
/// Install a typed kernel handler for `Op::Sealed` or specialized `Op::Direct`.
fn install_call(inst: &mut Inst) -> bool {
    match inst.op {
        Op::Sealed(a, _, d, argc) => {
            (inst.a, inst.d, inst.e) = (a, d, narrow(argc));
            if let Some(typed) = typed_kernel(inst.value, argc) && kernel_bytes(inst, typed) {
                return true;
            }
            inst.handler = kernel(inst.value, argc).unwrap_or(audited::t_sealed_call);
            true
        }
        Op::Direct(a, b, d, argc) => {
            (inst.a, inst.b, inst.d, inst.e) = (a, b, d, narrow(argc));
            if let Some(k) = kernel(inst.value, argc) {
                inst.kernel = k;
                inst.handler = audited::t_direct_kernel;
            } else {
                inst.handler = audited::t_direct;
            }
            true
        }
        _ => false,
    }
}
/// OP's handler on a frame whose operands A, B and D fit a byte, that is
/// TYPED, else WIDE, either with the bytes `Inst` keeps for it.
fn bytes(i: &mut Inst, typed: Handler, wide: Handler) {
    match (u8::try_from(i.a), u8::try_from(i.b), u8::try_from(i.d)) {
        (Ok(a), Ok(b), Ok(d)) => {
            (i.a8, i.b8, i.d8) = (a, b, d);
            i.handler = typed;
        }
        _ => i.handler = wide,
    }
}
/// A `Vars` op's HANDLER, with its registers A and B and the slot C.
fn vars(i: &mut Inst, handler: Handler, (a, b, slot): (usize, usize, usize)) {
    (i.a, i.b, i.c) = (a, b, narrow(slot));
    i.handler = handler;
}
/// The specialized wide/direct typed handler (`Prim`) for calling primitive
/// TARGET with ARGC arguments, if one exists.
pub(super) fn kernel(target: Value, argc: usize) -> Option<Handler> {
    if let Some(d) = prim::generated(target) {
        return generated_kernel(d.name, argc);
    }
    legacy_kernel(prim::legacy(target)?, argc)
}
/// Wide/direct typed handler for a generated primitive NAME and ARGC.
fn generated_kernel(name: &str, argc: usize) -> Option<Handler> {
    Some(match (name, argc) {
        ("insert", 1) => audited::t_insert_string,
        ("listp", 1) => audited::t_listp,
        ("numberp", 1) => audited::t_numberp,
        ("%", 2) => audited::t_remainder,
        ("cdr-safe", 1) => audited::t_cdr_safe,
        ("nconc", 2) => audited::t_nconc2,
        ("plist-get", 2) => audited::t_plist_get,
        ("symbol-function", 1) => audited::t_symbol_function,
        (">", 2) => audited::t_greater_wide,
        ("<=", 2) => audited::t_less_equal_wide,
        (">=", 2) => audited::t_greater_equal_wide,
        ("nthcdr", 2) => audited::t_nthcdr,
        ("current-buffer", 0) => audited::t_current_buffer,
        ("point", 0) => audited::t_point,
        ("point-min", 0) => audited::t_point_min,
        ("point-max", 0) => audited::t_point_max,
        ("buffer-size", 0 | 1) => audited::t_buffer_size,
        ("goto-char", 1) => audited::t_goto_char,
        ("char-after", 0 | 1) => audited::t_char_after,
        ("char-before", 0 | 1) => audited::t_char_before,
        ("following-char", 0) => audited::t_following_char,
        ("preceding-char", 0) => audited::t_preceding_char,
        ("bobp", 0) => audited::t_bobp,
        ("eobp", 0) => audited::t_eobp,
        ("bolp", 0) => audited::t_bolp,
        ("eolp", 0) => audited::t_eolp,
        ("forward-char", 0 | 1) => audited::t_forward_char,
        ("backward-char", 0 | 1) => audited::t_backward_char,
        _ => return None,
    })
}
/// Wide/direct typed handler for a legacy `Primitive` P and ARGC.
fn legacy_kernel(p: Primitive, argc: usize) -> Option<Handler> {
    Some(match (p, argc) {
        (Primitive::Car, 1) => audited::t_car_wide,
        (Primitive::Cdr, 1) => audited::t_cdr_wide,
        (Primitive::Null, 1) => audited::t_null_wide,
        (Primitive::Eq, 2) => audited::t_eq_wide,
        (Primitive::Memq, 2) => audited::t_memq,
        (Primitive::Assq, 2) => audited::t_assq,
        (Primitive::Nth, 2) => audited::t_nth,
        (Primitive::Setcar, 2) => audited::t_setcar,
        (Primitive::Setcdr, 2) => audited::t_setcdr,
        (Primitive::Add, 2) => audited::t_add_wide,
        (Primitive::Sub, 2) => audited::t_sub_wide,
        (Primitive::Mul, 2) => audited::t_mul_wide,
        (Primitive::Inc, 1) => audited::t_inc_wide,
        (Primitive::Dec, 1) => audited::t_dec_wide,
        (Primitive::Less, 2) => audited::t_less_wide,
        (Primitive::Equal, 2) => audited::t_equal_wide,
        (Primitive::Cons, 2) => audited::t_cons,
        (Primitive::Div, 2) => audited::t_divide_wide,
        (Primitive::Max, 2) => audited::t_max,
        (Primitive::Min, 2) => audited::t_min,
        (Primitive::Aset, 3) => audited::t_aset,
        (Primitive::DeepEqual, 2) => audited::t_deep_equal,
        (Primitive::Member, 2) => audited::t_member,
        (Primitive::Get, 2) => audited::t_get,
        (Primitive::List, _) => audited::t_list,
        (Primitive::Consp, 1) => audited::t_consp_wide,
        (Primitive::Symbolp, 1) => audited::t_symbolp,
        (Primitive::Stringp, 1) => audited::t_stringp,
        (Primitive::Integerp, 1) => audited::t_integerp,
        (Primitive::CarSafe, 1) => audited::t_car_safe,
        (Primitive::SymbolValue, 1) => audited::t_symbol_value,
        (Primitive::Aref, 2) => audited::t_sequence_read,
        (Primitive::Length, 1) => audited::t_length,
        (Primitive::MatchBeginning, 1) => audited::t_match_beginning,
        (Primitive::MatchEnd, 1) => audited::t_match_end,
        _ => return None,
    })
}
/// The byte-window typed fast path (`Kernel`) of `kernel(TARGET, ARGC)`, if it
/// has one, X at D and Y at D+1 in a window, and the handler of its other
/// cases: the general path the kernel would reach after its own fast test,
/// so a case the typed handler leaves is not tested twice.
pub(super) fn typed_kernel(target: Value, argc: usize) -> Option<(Handler, Handler)> {
    if let Some(d) = prim::generated(target) {
        return Some(match (d.name, argc) {
            (">", 2) => (audited::t_greater, audited::t_not_fixnums_greater),
            ("<=", 2) => (audited::t_less_equal, audited::t_not_fixnums_less_equal),
            (">=", 2) => (audited::t_greater_equal, audited::t_not_fixnums_greater_equal),
            _ => return None,
        });
    }
    Some(match (prim::legacy(target)?, argc) {
        (Primitive::Car, 1) => (audited::t_car, audited::t_mapped_car),
        (Primitive::Cdr, 1) => (audited::t_cdr, audited::t_mapped_cdr),
        (Primitive::Null, 1) => (audited::t_null, audited::t_null_wide),
        (Primitive::Eq, 2) => (audited::t_eq, audited::t_eq_wide),
        (Primitive::Add, 2) => (audited::t_add, audited::t_not_fixnums_add),
        (Primitive::Sub, 2) => (audited::t_sub, audited::t_not_fixnums_sub),
        (Primitive::Mul, 2) => (audited::t_mul, audited::t_not_fixnums_mul),
        (Primitive::Inc, 1) => (audited::t_inc, audited::t_not_fixnums_add),
        (Primitive::Dec, 1) => (audited::t_dec, audited::t_not_fixnums_sub),
        (Primitive::Less, 2) => (audited::t_less, audited::t_not_fixnums_less),
        (Primitive::Equal, 2) => (audited::t_equal, audited::t_not_fixnums_equal),
        (Primitive::Div, 2) => (audited::t_divide, audited::t_not_fixnums_div),
        (Primitive::Consp, 1) => (audited::t_consp, audited::t_consp_wide),
        _ => return None,
    })
}
/// A sealed kernel call takes TYPED when its operands fit a byte, OTHER its
/// other cases (`Inst::kernel`), and says so; else it keeps the kernel it
/// was given.
fn kernel_bytes(i: &mut Inst, (typed, other): (Handler, Handler)) -> bool {
    let (Ok(a), Ok(d)) = (u8::try_from(i.a), u8::try_from(i.d)) else { return false };
    (i.a8, i.d8) = (a, d);
    i.kernel = other;
    i.handler = typed;
    true
}

impl Code {
    /// A test's hand-made BODY, its operands unchecked: there is no function.
    #[cfg(test)]
    pub(super) fn for_test(body: Vec<Inst>) -> Code {
        seal(body, |_, _| Ok(()), |_| false).expect("a test's branches land in its code")
    }
    /// No code: its function was not lowered yet, or was released.
    pub(super) fn none() -> Code {
        Code(Vec::new(), false)
    }
    /// Whether an instruction touches the `&rest` register: else a call
    /// leaves it nil and conses nothing (`enter_closure`).
    #[inline]
    pub(super) fn reads_rest(&self) -> bool {
        self.1
    }
    /// Whether this is `none`.
    pub(super) fn is_none(&self) -> bool {
        self.0.is_empty()
    }
    /// The first instruction, the terminator's if the body is empty: the
    /// `Vec`'s own base pointer, which materializes no reference.
    #[inline]
    pub(super) fn entry(&self) -> *const Inst {
        Vec::as_ptr(&self.0)
    }
    /// Instruction AT of the body, from the `Vec`'s own base as `entry`.
    #[inline]
    pub(super) fn at(&self, at: usize) -> Option<*const Inst> {
        (at < self.len()).then(|| Vec::as_ptr(&self.0).wrapping_add(at))
    }
    /// Every Value the instructions hold, in place, for the collector.
    pub(super) fn visit_values(&mut self, visit: &mut impl FnMut(&mut Value)) {
        let body = self.0.len().saturating_sub(1);
        for inst in &mut self.0[..body] {
            inst.visit_values(visit);
        }
    }
    /// Every instruction's entry-cache site, in place, to renumber them.
    pub(super) fn sites_mut(&mut self) -> impl Iterator<Item = &mut usize> {
        let body = self.0.len().saturating_sub(1);
        self.0[..body].iter_mut().map(|inst| &mut inst.site)
    }
}

impl Deref for Code {
    type Target = [Inst];
    /// The instructions, the terminator left out.
    fn deref(&self) -> &[Inst] {
        &self.0[..self.0.len().saturating_sub(1)]
    }
}

#[cfg(test)]
mod tests {
    use super::super::{lower, Vm};
    use super::*;

    /// The function `defun` gave NAME, lowered as `lower_function` lowers it.
    fn function(vm: &mut Vm, source: &str, name: &str) -> (Function, Vec<Inst>) {
        vm.eval_source_raw(source).unwrap();
        let closure = vm.slots[vm.names[name]].function;
        let id = vm.closures[usize::try_from(closure.payload()).unwrap()].function;
        vm.materialize_pending_function(id).unwrap();
        let function = Function::clone(&vm.functions[id]);
        let body = function.code.iter().map(|&op| lower(vm, op)).collect();
        (function, body)
    }

    #[test]
    fn validated_code_holds_its_branches_and_ends_in_the_terminator() {
        let mut vm = Vm::new();
        let (f, body) = function(&mut vm, "(defun st-loop (x) (while x (setq x (cdr x))) 7)", "st-loop");
        let code = validate(&f, body).unwrap();
        assert_eq!(code.len(), f.code.len());
        let mut branches = 0;
        for (at, inst) in code.iter().enumerate() {
            match inst.op {
                Op::Jump(to) | Op::Unless(_, to) | Op::MapCall(_, _, _, to) | Op::MapNext(_, to) => {
                    branches += 1;
                    assert_eq!(at.checked_add_signed(inst.branch as isize), Some(to));
                }
                _ => assert_eq!(inst.branch, 0, "a branch distance off a branch"),
            }
        }
        assert!(branches >= 2, "the loop branches back and out");
        let terminator: Handler = terminator;
        assert!(std::ptr::fn_addr_eq(code.0[code.len()].handler, terminator));
    }

    /// Sol's S3 probe: lowering hands validation a constant whose wide
    /// operand was forged, or a preinstalled typed handler/kernel; validation
    /// rewrites operands from `op` and refuses any preinstalled typed pointer.
    #[test]
    fn a_typed_handler_runs_only_the_operands_validation_checked() {
        let mut vm = Vm::new();
        let (f, body) = function(&mut vm, "(defun st-plain (x y) (if x (cons x y) y))", "st-plain");
        let mut forged = body.clone();
        forged[0] = lower(&vm, Op::Const(0, Value::NIL));
        forged[0].a = usize::MAX;
        let code = validate(&f, forged).unwrap();
        let t_constant: Handler = audited::t_constant;
        assert!(std::ptr::fn_addr_eq(code[0].handler, t_constant), "validation chose the handler");
        assert_eq!((code[0].a, code[0].a8), (0, 0), "and the operand it reads");
        // Any preinstalled typed handler or kernel is refused, even on an op with a typed handler.
        let mut preinstalled = body.clone();
        preinstalled[0] = lower(&vm, Op::Const(0, Value::NIL));
        preinstalled[0].handler = audited::t_constant_wide;
        assert_eq!(validate(&f, preinstalled).err(), Some(Refusal::Typed { at: 0 }));
        let mut stray = body.clone();
        stray[0] = lower(&vm, Op::Direct(0, 0, 0, 0));
        stray[0].handler = audited::t_constant_wide;
        assert_eq!(validate(&f, stray).err(), Some(Refusal::Typed { at: 0 }));
    }

    /// The same for a late binding's or a capture cell's op: its handler and
    /// registers are what validation took from the op, and a symbol slot is
    /// never a register operand.
    #[test]
    fn a_vars_handler_runs_only_the_operands_validation_checked() {
        let mut vm = Vm::new();
        let (f, body) = function(&mut vm, "(defun st-plain (x y) (if x (cons x y) y))", "st-plain");
        let typed = |op: Op| {
            let mut changed = body.clone();
            changed[0] = lower(&vm, op);
            (changed[0].a, changed[0].b, changed[0].c) = (usize::MAX, usize::MAX, u32::MAX);
            let code = validate(&f, changed).unwrap();
            (code[0].handler, code[0].a, code[0].b, code[0].c)
        };
        let read_cell: Handler = audited::t_read_cell;
        let (handler, a, b, c) = typed(Op::ReadCell(0, 1));
        assert!(std::ptr::fn_addr_eq(handler, read_cell), "validation chose the handler");
        assert_eq!((a, b, c), (0, 1, 0));
        let bind_late: Handler = audited::t_bind_late;
        let (handler, a, b, c) = typed(Op::BindLate(9_999, 1));
        assert!(std::ptr::fn_addr_eq(handler, bind_late));
        assert_eq!((a, b, c), (1, 1, 9_999), "the slot is no register");
        let width = f.regs;
        let mut outside = body.clone();
        outside[0] = lower(&vm, Op::WriteLate(width, 0, 0));
        assert_eq!(validate(&f, outside).err(), Some(Refusal::Register { at: 0, register: width, width }));
        // A preinstalled typed `kernel` is refused on both typed and unspecialized ops.
        for op in [Op::Return(0), Op::Direct(0, 0, 0, 0)] {
            let mut stray_kernel = body.clone();
            stray_kernel[0] = lower(&vm, op);
            stray_kernel[0].kernel = audited::t_cons;
            assert_eq!(validate(&f, stray_kernel).err(), Some(Refusal::Typed { at: 0 }));
        }
    }

    #[test]
    fn code_naming_what_its_function_lacks_is_refused() {
        let mut vm = Vm::new();
        let (f, body) = function(&mut vm, "(defun st-plain (x y) (if x (cons x y) y))", "st-plain");
        let width = f.regs;
        let len = body.len();
        let refusal = |op: Op| {
            let mut changed = body.clone();
            changed[0] = lower(&vm, op);
            validate(&f, changed).err()
        };
        assert_eq!(refusal(Op::Move(0, width)), Some(Refusal::Register { at: 0, register: width, width }));
        assert_eq!(refusal(Op::Return(width + 3)), Some(Refusal::Register { at: 0, register: width + 3, width }));
        assert_eq!(refusal(Op::Call(0, 0, width - 1, 2)), Some(Refusal::Window { at: 0, end: width + 1, width }));
        assert_eq!(refusal(Op::Closure(0, 0, f.sites.len())), Some(Refusal::Site { at: 0, site: f.sites.len(), sites: f.sites.len() }));
        assert_eq!(refusal(Op::Jump(len)), Some(Refusal::Target { at: 0, to: len, len }));
        assert_eq!(refusal(Op::Unless(0, len + 9)), Some(Refusal::Target { at: 0, to: len + 9, len }));
        assert_eq!(refusal(Op::Catch(0, 0, len)), Some(Refusal::Target { at: 0, to: len, len }));
        assert_eq!(refusal(Op::Call(0, 0, width, 0)), None, "an empty window may start at the frame's end");
    }

    /// `each_register` and `window` read what `map_registers` rewrites.
    #[test]
    fn the_register_visitors_agree() {
        let mut vm = Vm::new();
        let (f, _) = function(&mut vm, "(defun st-all (x &rest r) (let ((y (car x))) (catch 'k (lambda () (list y r (setq x 2))))))", "st-all");
        for op in &f.code {
            let mut rewritten = Vec::new();
            let mut copy = *op;
            copy.map_registers(&mut |r| {
                rewritten.push(r);
                r
            });
            let mut read = Vec::new();
            op.each_register(&mut |r| read.push(r));
            if let Some((start, _)) = op.window() {
                read.push(start);
            }
            rewritten.sort_unstable();
            read.sort_unstable();
            assert_eq!(read, rewritten, "{op:?}");
        }
    }

    #[test]
    fn running_off_the_end_signals() {
        let mut vm = Vm::new();
        vm.eval_source_raw("(defun st-cut (x) (setq x (car x)) x)").unwrap();
        let closure = vm.slots[vm.names["st-cut"]].function;
        let id = vm.closures[usize::try_from(closure.payload()).unwrap()].function;
        vm.materialize_pending_function(id).unwrap();
        assert!(matches!(std::sync::Arc::make_mut(vm.functions.change(id)).code.pop(), Some(Op::Return(_))));
        let error = vm.eval_source_raw("(st-cut '(1))").unwrap_err();
        assert!(error.contains("ran past the end of lowered code"), "{error}");
    }

    /// A frame wider than a byte runs the checked `_wide` handlers for the
    /// operands past 255, and the typed ones below it, to the same result.
    #[test]
    fn a_frame_wider_than_a_byte_runs_its_checked_handlers() {
        let mut vm = Vm::new();
        let bindings: Vec<String> = (0..300).map(|i| format!("(v{i} {i})")).collect();
        vm.eval_source_raw(&format!(
            "(defun st-wide (flag) (let* ({}) (setq v299 (if flag v298 nil)) (if v299 (list v0 v299) (list v1 'none))))",
            bindings.join(" ")
        ))
        .unwrap();
        for (call, expected) in [("(st-wide t)", "(0 298)"), ("(st-wide nil)", "(1 none)")] {
            let value = vm.eval_source_raw(call).unwrap();
            assert_eq!(vm.display(value).unwrap(), expected);
        }
        let closure = vm.slots[vm.names["st-wide"]].function;
        let id = vm.closures[usize::try_from(closure.payload()).unwrap()].function;
        let code = &vm.mutator_rest.execution.code[id];
        let has = |handler: Handler| code.iter().any(|i| std::ptr::fn_addr_eq(i.handler, handler));
        for (name, handler) in [
            ("constant", audited::t_constant as Handler), ("constant_wide", audited::t_constant_wide),
            ("mov_wide", audited::t_mov_wide), ("unless_wide", audited::t_unless_wide),
        ] {
            assert!(has(handler), "no {name} in a 300-register frame");
        }
    }
}
