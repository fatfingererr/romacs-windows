//! The Windows reading of the engine's dispatch, `every_dispatch_is_a_jump`'s
//! counterpart for the optimized program Windows ships, read with MSVC's
//! `dumpbin` and the PDB beside it (`ROMACS_DISPATCH_BINARY`; `dumpbin` on
//! PATH or `ROMACS_DUMPBIN`).
//!
//! On Windows the rule is not that every dispatch is a jump: Windows passes
//! four arguments in registers, so a hand-over the compiler makes a call keeps
//! its caller's frame. What bounds the native stack is the checked tick:
//! entering a Lisp frame or taking a back edge lowers the engine's budget and
//! tests it, and every `POLL_TICKS` of those a poll returns to the driver
//! (`lend::after_poll`; `polled` returns only `At` or `Stop`), giving every
//! kept frame back. This reading establishes, for the program it reads:
//!
//! 1. no call through a handler slot outside the driver;
//! 2. every call of a dispatching function (one that jumps through a handler
//!    slot, or through a pointer it loads, or to such a function), itself
//!    included: each keeps its caller's frame, sized from the unwind table;
//! 3. no cycle that keeps frames and passes no checked tick (a decrement of
//!    the engine's `budget` whose value a conditional branch reads before the
//!    next call or jump); a decrement nothing checks counts for nothing; a
//!    cycle through a function of `FLOORED`, each of which must still reach
//!    `native_stack_failure`, is the native floor's to end, not the poll's;
//! 4. the poll entry resets the budget to `POLL_TICKS` and can return;
//! 5. (`POLL_TICKS` + 1) x the most kept between two checked ticks, with the
//!    largest dispatching frame and the driver's, fits the room an engine is
//!    given above its native floor;
//! 6. the PDB is the program's own (dumpbin's match), every branch target a
//!    function it names, and the listing whole.
//!
//! It reads machine code, not a model of it, and fails where it cannot
//! follow: a branch whose target it cannot resolve or the PDB does not name,
//! a listing cut short, no engine found. What it takes as given, and says:
//! an indirect call not through a slot calls native code that returns (it
//! lists the functions that make one); the transient stack of native code
//! below a handler is the floor's. It is no proof about the source: another
//! compiler or LTO choice is read again.
use super::{Code, DRIVER, branch_target, parts, reads_only, register, shape, successors};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::io::{BufRead, BufReader};
use std::process::{Command, Stdio};

/// What the reading needs of the build: the handler slots' offsets in an
/// instruction, the budget's in the engine, the ticks between polls, and the
/// room kept frames may take (the entry's room less the floor's headroom).
#[derive(Clone, Copy)]
struct Layout {
    slots: [u64; 2],
    budget: u64,
    poll_ticks: u64,
    room: u64,
}

fn layout() -> Layout {
    let size = std::mem::size_of::<super::Inst>() as u64;
    let handler = std::mem::offset_of!(super::Inst, handler) as u64;
    let floor = crate::eval_depth::NATIVE_STACK_HEADROOM as u64;
    Layout {
        slots: [handler, handler + size],
        budget: std::mem::offset_of!(super::super::Engine<'static>, budget) as u64,
        poll_ticks: u64::try_from(super::super::lend::POLL_TICKS).expect("a positive tick count"),
        // What an engine may keep between two polls: `execute_entry` runs one
        // with at least `ENTRY_ROOM` left (on a fresh segment otherwise), its
        // floor `floor` above the end, and a FLOORED hand-over asks for
        // `FLOORED_ROOM` above the floor. So that no ordinary run fails one,
        // the bound fits above that; so that what a chain of them leaves to
        // the next poll stays on the stack, it fits in that and the headroom.
        room: (super::super::entry::ENTRY_ROOM as u64 - floor - super::super::entry::FLOORED_ROOM as u64).min(super::super::entry::FLOORED_ROOM as u64 + floor),
    }
}

/// dumpbin's listing of a program: every function's label by address (a
/// label two functions share, as generic copies do, names neither), every
/// function's start, and the engine's functions' instructions as dumpbin
/// wrote them.
#[derive(Debug)]
struct Listing {
    by_label: BTreeMap<String, u64>,
    starts: BTreeSet<u64>,
    engine: Vec<(String, u64, Vec<(u64, String, String)>)>,
}

/// A Rust legacy-mangled name (`_ZN...17h<hash>E`) as a path, its hash and
/// LLVM's `.llvm.N` suffix dropped; another name as it is.
fn demangle(label: &str) -> String {
    let label = label.split(".llvm.").next().unwrap_or(label);
    let Some(mut rest) = label.strip_prefix("_ZN") else { return label.to_owned() };
    let mut parts = Vec::new();
    while let Some(digits) = rest.find(|c: char| !c.is_ascii_digit()).filter(|&n| n > 0) {
        let Ok(len) = rest[..digits].parse::<usize>() else { break };
        let Some(part) = rest.get(digits..digits + len) else { break };
        parts.push(part);
        rest = &rest[digits + len..];
    }
    if parts.last().is_some_and(|p| p.len() == 17 && p.starts_with('h') && p[1..].chars().all(|c| c.is_ascii_hexdigit())) {
        parts.pop();
    }
    parts.iter().map(|p| unescape(p)).collect::<Vec<_>>().join("::")
}

/// A mangled path part's escapes (`$LT$`, `$u7b$`, `..`) as the characters.
fn unescape(part: &str) -> String {
    let part = part.strip_prefix("_$").map_or_else(|| part.to_owned(), |p| format!("${p}"));
    let mut out = String::new();
    let mut rest = part.as_str();
    while let Some(at) = rest.find(['$', '.']) {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        if let Some(r) = rest.strip_prefix("..") {
            out.push_str("::");
            rest = r;
            continue;
        }
        if let Some(r) = rest.strip_prefix('.') {
            out.push('.');
            rest = r;
            continue;
        }
        let Some(end) = rest[1..].find('$') else { break };
        let code = &rest[1..=end];
        let named = [("LT", "<"), ("GT", ">"), ("RF", "&"), ("BP", "*"), ("C", ","), ("SP", "@"), ("LP", "("), ("RP", ")")];
        match named.iter().find(|(n, _)| *n == code) {
            Some((_, c)) => out.push_str(c),
            None => match code.strip_prefix('u').and_then(|h| u32::from_str_radix(h, 16).ok()).and_then(char::from_u32) {
                Some(c) => out.push(c),
                None => out.push_str(&rest[..=end + 1]),
            },
        }
        rest = &rest[end + 2..];
    }
    out.push_str(rest);
    out
}

/// The engine's name of LABEL, under `romacs_vm::threaded::`, as upstream's
/// reading keeps them: none for tests and validation (`code::`).
fn engine_name(label: &str) -> Option<String> {
    let name = demangle(label);
    if name.contains("tests::") { return None; }
    if let Some(rest) = name.strip_prefix("romacs_vm::threaded::") {
        return (!rest.starts_with("code::")).then(|| rest.to_owned());
    }
    // An engine type's trait method, and the brand's hand-over
    // (`romacs_brand::orchestrate`, which calls its continuation): either
    // may dispatch, so it is read as the engine is.
    (name.starts_with("<romacs_vm::threaded::") || name.starts_with("romacs_brand::")).then_some(name)
}

/// Read dumpbin's `/DISASM:NOBYTES` listing TEXT: it must be an executable
/// image's, end with its summary, and hold the engine.
fn read_listing(text: impl BufRead) -> Result<Listing, String> {
    let (mut by_label, mut engine, mut starts, mut shared) = (BTreeMap::new(), Vec::new(), BTreeSet::new(), BTreeSet::new());
    let (mut image, mut summary, mut pending): (bool, bool, Vec<String>) = (false, false, Vec::new());
    let mut current: Option<(String, u64, Vec<(u64, String, String)>)> = None;
    for line in text.lines() {
        let line = line.map_err(|e| format!("the listing could not be read: {e}"))?;
        if line.starts_with("File Type: ") {
            image = line.trim() == "File Type: EXECUTABLE IMAGE";
            if !image { return Err(format!("not an executable image: {}", line.trim())); }
        } else if line.trim() == "Summary" {
            summary = true;
        } else if !line.starts_with(' ') && line.ends_with(':') && !line.starts_with("Dump of file") {
            pending.push(line[..line.len() - 1].to_owned());
        } else if let Some((addr, mnemonic, operands)) = instruction(&line) {
            if !image { return Err("instructions before the file type: not dumpbin's listing of an image".into()); }
            if !pending.is_empty() {
                engine.extend(current.take());
                starts.insert(addr);
                for label in &pending {
                    if by_label.insert(label.clone(), addr).is_some_and(|other| other != addr) { shared.insert(label.clone()); }
                }
                current = pending.drain(..).find_map(|label| engine_name(&label)).map(|name| (name, addr, Vec::new()));
            }
            if let Some((_, _, code)) = current.as_mut() { code.push((addr, mnemonic, operands)); }
        }
    }
    engine.extend(current);
    if !summary { return Err("the listing ends before its summary: dumpbin stopped short".into()); }
    if engine.is_empty() { return Err("no function of the engine in the listing: no PDB, or another program".into()); }
    for label in shared { by_label.remove(&label); }
    Ok(Listing { by_label, starts, engine })
}

/// An instruction line `  ADDRESS: mnemonic   operands`.
fn instruction(line: &str) -> Option<(u64, String, String)> {
    let line = line.strip_prefix("  ")?;
    let (addr, rest) = line.split_once(": ")?;
    let addr = u64::from_str_radix(addr, 16).ok().filter(|_| addr.len() == 16)?;
    let rest = rest.trim();
    let (mnemonic, operands) = rest.split_once(char::is_whitespace).map_or((rest, ""), |(m, o)| (m, o.trim()));
    Some((addr, mnemonic.to_owned(), operands.to_owned()))
}

const REGISTERS: &[&str] = &[
    "rax", "rbx", "rcx", "rdx", "rsi", "rdi", "rbp", "rsp", "r8", "r9", "r10", "r11", "r12", "r13", "r14", "r15", "rip",
    "eax", "ebx", "ecx", "edx", "esi", "edi", "ebp", "esp", "r8d", "r9d", "r10d", "r11d", "r12d", "r13d", "r14d", "r15d",
    "ax", "bx", "cx", "dx", "si", "di", "bp", "sp", "r8w", "r9w", "r10w", "r11w", "r12w", "r13w", "r14w", "r15w",
    "al", "bl", "cl", "dl", "sil", "dil", "bpl", "spl", "r8b", "r9b", "r10b", "r11b", "r12b", "r13b", "r14b", "r15b",
    "ah", "bh", "ch", "dh",
];

/// dumpbin's number (`30h`, `0FFFFFFFFFFFFFFFEh`, `8`).
fn number(text: &str) -> Option<u64> {
    match text.strip_suffix('h') {
        Some(hex) => u64::from_str_radix(hex, 16).ok(),
        None => text.parse().ok(),
    }
}

/// An Intel operand as upstream's reading writes it (AT&T): `%rax`,
/// `0x30(%rdx)`, `(%rcx,%rax,8)`, `$0x30`; a memory operand addressed off no
/// register (a symbol, an absolute address) as off `%rip`. None when it
/// cannot be read.
fn operand(text: &str) -> Option<String> {
    let mut text = text.trim();
    for size in ["qword ptr ", "dword ptr ", "word ptr ", "byte ptr ", "xmmword ptr ", "ymmword ptr ", "zmmword ptr ", "tbyte ptr ", "fword ptr ", "oword ptr ", "mmword ptr "] {
        if let Some(rest) = text.strip_prefix(size) { text = rest; }
    }
    let segment = ["gs:", "fs:", "cs:", "ds:", "ss:", "es:"].iter().find_map(|s| text.strip_prefix(s).map(|rest| (&s[..2], rest)));
    if let Some((_, rest)) = segment { text = rest; }
    if REGISTERS.contains(&text) {
        return Some(format!("%{text}"));
    }
    if let Some(inner) = text.strip_prefix('[').and_then(|t| t.strip_suffix(']')) {
        let (mut base, mut index, mut disp, mut symbolic) = (None, None, 0i128, false);
        let mut sign = 1i128;
        for (i, term) in inner.split_inclusive(['+', '-']).enumerate() {
            let (term, next) = match term.strip_suffix('+') { Some(t) => (t, 1), None => term.strip_suffix('-').map_or((term, 1), |t| (t, -1)) };
            let term = term.trim();
            if term.is_empty() && i == 0 { sign = next; continue; }
            if let Some((r, s)) = term.split_once('*') {
                index = Some((r.to_owned(), s.to_owned()));
            } else if REGISTERS.contains(&term) {
                if base.is_none() { base = Some(term.to_owned()) } else { index = Some((term.to_owned(), "1".into())) }
            } else if let Some(n) = number(term) {
                disp += sign * i128::from(n);
            } else {
                symbolic = true;
            }
            sign = next;
        }
        let seg = segment.map_or(String::new(), |(s, _)| format!("{s}:"));
        if symbolic && base.is_none() {
            return Some(format!("{seg}0x0(%rip)"));
        }
        // An absolute address (a table, a static): RIP-relative in the code, kept by its value.
        if base.is_none() && index.is_none() {
            return Some(format!("{seg}0x{disp:x}(%rip)"));
        }
        let d = if disp == 0 { String::new() } else if disp < 0 { format!("-0x{:x}", -disp) } else { format!("0x{disp:x}") };
        return Some(match (base, index) {
            (Some(b), None) => format!("{seg}{d}(%{b})"),
            (Some(b), Some((i, s))) => format!("{seg}{d}(%{b},%{i},{s})"),
            (None, Some((i, s))) => format!("{seg}{d}(,%{i},{s})"),
            (None, None) => unreachable!("handled above"),
        });
    }
    number(text).map(|n| format!("$0x{n:x}"))
}

/// Split operands at the commas outside brackets.
fn operands(text: &str) -> Vec<&str> {
    let (mut out, mut depth, mut start) = (Vec::new(), 0, 0);
    for (i, c) in text.char_indices() {
        match c {
            '[' => depth += 1,
            ']' => depth -= 1,
            ',' if depth == 0 => {
                out.push(&text[start..i]);
                start = i + 1;
            }
            _ => {}
        }
    }
    if !text.trim().is_empty() { out.push(&text[start..]); }
    out
}

/// The target of a direct branch: a 16-digit address, or a label (and an
/// offset) the listing names.
fn target(text: &str, by_label: &BTreeMap<String, u64>) -> Option<u64> {
    let text = text.trim();
    if text.len() == 16 && let Ok(a) = u64::from_str_radix(text, 16) { return Some(a); }
    if let Some(&a) = by_label.get(text) { return Some(a); }
    let (name, off) = text.rsplit_once('+')?;
    Some(by_label.get(name)? + number(off)?)
}

/// One instruction as upstream's reading writes it (AT&T), or why it cannot
/// be: a branch must resolve, as the reading follows it.
fn at_and_t(mnemonic: &str, ops: &str, by_label: &BTreeMap<String, u64>) -> Result<String, String> {
    if mnemonic.contains('?') || ops.contains("???") { return Err(format!("{mnemonic} {ops}: an instruction dumpbin could not decode")); }
    let branch = mnemonic == "call" || mnemonic.starts_with('j');
    let list = operands(ops);
    if branch {
        let [op] = list.as_slice() else { return Err(format!("{mnemonic} {ops}: not one operand")) };
        let op = op.trim();
        let memory = op.contains('[');
        if memory || REGISTERS.contains(&op) {
            let o = operand(op).ok_or_else(|| format!("{mnemonic} {ops}: an operand not read"))?;
            return Ok(format!("{mnemonic} *{o}"));
        }
        let t = target(op, by_label).ok_or_else(|| format!("{mnemonic} {ops}: a target not resolved"))?;
        return Ok(format!("{mnemonic} {t:x}"));
    }
    let read: Vec<String> = list.iter().rev().map(|o| operand(o).unwrap_or_else(|| format!("?{}", o.trim()))).collect();
    Ok(if read.is_empty() { mnemonic.to_owned() } else { format!("{mnemonic} {}", read.join(",")) })
}

/// A function's frame as its unwind information gives it (dumpbin
/// `/UNWINDINFO`), by its start address: the bytes it holds while it calls,
/// its return address included, and whether it sets a frame pointer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Unwind {
    bytes: u64,
    frame_pointer: bool,
}

/// dumpbin's `/UNWINDINFO` listing TEXT, by function start (BASE added to
/// each RVA): every function with a frame has an entry; one without is a
/// leaf, which keeps only its return address. A chained entry (a function's
/// cold part) is not a function's start.
fn read_unwind(text: impl BufRead, base: u64) -> Result<BTreeMap<u64, Unwind>, String> {
    let mut out = BTreeMap::new();
    let (mut current, mut chained, mut table) = (None::<(u64, Unwind)>, false, false);
    let flush = |out: &mut BTreeMap<u64, Unwind>, current: &mut Option<(u64, Unwind)>, chained: bool| {
        if let Some((at, u)) = current.take() && !chained { out.insert(at, u); }
    };
    for line in text.lines() {
        let line = line.map_err(|e| format!("the unwind listing could not be read: {e}"))?;
        let t = line.trim();
        if t.starts_with("Function Table") { table = true; continue; }
        let words: Vec<&str> = t.split_whitespace().collect();
        if table && words.len() >= 4 && words[..4].iter().all(|w| w.len() == 8 && u64::from_str_radix(w, 16).is_ok()) {
            flush(&mut out, &mut current, chained);
            let begin = u64::from_str_radix(words[1], 16).map_err(|e| e.to_string())?;
            current = Some((base + begin, Unwind { bytes: 8, frame_pointer: false }));
            chained = false;
        } else if let Some((_, u)) = current.as_mut() {
            if t.starts_with("Unwind flags:") && t.contains("CHAININFO") { chained = true; }
            let size = |t: &str| t.rsplit_once("size=0x").and_then(|(_, h)| u64::from_str_radix(h.trim(), 16).ok());
            if t.contains(": PUSH_NONVOL") { u.bytes += 8; }
            else if t.contains(": ALLOC_SMALL") || t.contains(": ALLOC_LARGE") { u.bytes += size(t).ok_or_else(|| format!("an allocation not read: {t}"))?; }
            else if t.contains(": PUSH_MACHFRAME") { u.bytes += 48; }
            else if t.contains(": SET_FPREG") { u.frame_pointer = true; }
        }
    }
    flush(&mut out, &mut current, chained);
    if out.is_empty() { return Err("no function table in the unwind listing".into()); }
    Ok(out)
}

/// The engine's functions in upstream's reading's form, each with its
/// address and frame, every direct branch target checked to be a function's
/// start or the function's own code: a target that is no function the PDB
/// names is refused, as the reading would lose what it reaches.
fn translate(listing: &Listing, unwind: &BTreeMap<u64, Unwind>) -> Result<Vec<(String, u64, Code, Unwind)>, String> {
    let mut pieces = Vec::new();
    for (name, _, code) in &listing.engine { pieces.extend(funclets(name, code, unwind)?); }
    let named: BTreeSet<u64> = listing.starts.iter().copied().chain(pieces.iter().map(|(_, a, _)| *a)).collect();
    pieces.iter().map(|(name, addr, code)| {
        let att = code.iter().map(|(a, m, o)| at_and_t(m, o, &listing.by_label).map(|i| (*a, i)).map_err(|e| format!("{name} at {a:x}: {e}"))).collect::<Result<Code, _>>()?;
        let own: BTreeSet<u64> = att.iter().map(|(a, _)| *a).collect();
        for (a, line) in &att {
            let (op, args) = parts(line);
            if (op == "call" || op.starts_with('j')) && let Some(t) = branch_target(args) && !own.contains(&t) && !named.contains(&t) {
                return Err(format!("{name} at {a:x}: {op} to {t:x}, no function the PDB names (an incomplete PDB, or a branch into a function)"));
            }
        }
        let frame = match unwind.get(addr) {
            Some(frame) => *frame,
            // A leaf with no unwind entry holds its return address alone; one that pushes or reserves does not.
            None if att.iter().take(6).any(|(_, l)| { let (op, a) = parts(l); op == "push" || (op == "sub" && a.ends_with(",%rsp")) }) =>
                return Err(format!("{name}: makes a frame and has no unwind entry")),
            None => Unwind { bytes: 8, frame_pointer: false },
        };
        Ok((name.clone(), *addr, att, frame))
    }).collect()
}

/// Whether CODE moves its stack by a register (`sub %R,%rsp`) that no
/// immediate just set: a frame whose size its unwind codes do not give. A
/// frame pointer alone does not say so: on Windows a function with a
/// cleanup sets one for its funclets, its frame still fixed, and a large
/// frame is reserved by `mov $SIZE,%eax`, `__chkstk`, `sub %rax,%rsp`.
fn dynamic_stack(code: &Code) -> bool {
    code.iter().enumerate().any(|(i, (_, l))| {
        let (op, a) = parts(l);
        let Some(reg) = a.strip_suffix(",%rsp").filter(|r| op == "sub" && r.starts_with('%')) else { return false };
        let reg = register(reg);
        !code[i.saturating_sub(4)..i].iter().any(|(_, l)| { let (op, a) = parts(l); op == "mov" && a.starts_with('$') && a.rsplit_once(',').is_some_and(|(_, d)| register(d) == reg) })
    })
}

/// The parts of NAME's CODE: split where the unwind table starts a function
/// inside it that is a funclet (a cleanup or catch block, entered by the
/// unwinder alone, on its parent's frame: `mov [rsp+10h],rdx` first), each a
/// function of its own; any other function the PDB should have named there
/// is refused.
type Part = (String, u64, Vec<(u64, String, String)>);
fn funclets(name: &str, code: &[(u64, String, String)], unwind: &BTreeMap<u64, Unwind>) -> Result<Vec<Part>, String> {
    let mut out: Vec<Part> = Vec::new();
    for (i, ins) in code.iter().enumerate() {
        if i == 0 || unwind.contains_key(&ins.0) {
            if i > 0 && !(ins.1 == "mov" && ins.2.replace(' ', "") == "qwordptr[rsp+10h],rdx") {
                return Err(format!("{name}: a function begins inside it at {:x}, which the PDB does not name", ins.0));
            }
            out.push((if i == 0 { name.to_owned() } else { format!("{name}::{{funclet@{:x}}}", ins.0) }, ins.0, Vec::new()));
        }
        out.last_mut().expect("a part begun at the first instruction").2.push(ins.clone());
    }
    Ok(out)
}

/// Whether the indirect jump at AT of CODE is a switch over the function's
/// own cases: an entry of a table read (`movsxd (%B,%I,4)`) within the
/// twelve instructions before, the table's address in B taken RIP-relative
/// (`lea`) anywhere before it (a loop hoists it). Any other jump through a
/// register or memory not RIP-relative is read as a dispatch, whatever
/// loaded its target (a handler, a kernel's entry); a RIP-relative one goes
/// through the import table to native code.
fn switch_jump(code: &Code, at: usize) -> bool {
    switch_table(code, at).is_some()
}

/// The functions whose indirect calls, neither through a handler slot nor
/// the import table, are taken as calls of native code that returns, and
/// why. Any other function that makes one is refused: the call may reach a
/// handler and keep its frame.
const INDIRECT_NATIVE: &[(&str, &str)] = &[
    ("cold::cold_lent", "the lend step of a watched bind or write (`bind_late_lent`, `unbind_late_lent`, `assign_lent`, `bind_lent`, `unbind_lent_at`, `write_late_lent`), chosen by the instruction and called by `orchestrate`: a step returns a `Continue` and cannot dispatch (romacs-brand's contract); `continue_at` dispatches after it"),
    ("entry::<impl romacs_vm::Vm>::reader_trampoline", "`GetProcessHeap` and `HeapFree` through registers loaded from the import table: a dropped buffer given back"),
    ("lend::<impl romacs_vm::threaded::Engine>::code_suspended", "the closure `Engine::suspended` runs with the engine suspended (a compile, `resolve_live`), through its vtable: native code, which enters Lisp only by a nested engine's own driver, and returns"),
    ("lend::<impl romacs_vm::threaded::Engine>::resume_code", "`GetProcessHeap` and `HeapFree` through registers loaded from the import table"),
    ("lend::restore_parked", "`GetProcessHeap` and `HeapFree` through registers loaded from the import table"),
    ("primitives::primitive_value", "a primitive's own body, through its descriptor: native code with no engine to dispatch with, which enters Lisp only by a nested engine's own driver, and returns"),
    ("program::Program::forget_code", "`GetProcessHeap` and `HeapFree` through registers loaded from the import table"),
];

/// Functions that call themselves a bounded number of times, by the source,
/// and why: the self-call is not a cycle; its frame is added to the bound
/// once for each time it may be made.
const BOUNDED_SELF_CALLS: &[(&str, u64, &str)] = &[
    ("signal_handlers::prepare", 1, "calls itself once at most: the inner call passes `debugger` false, which the self-call needs"),
];

/// Calls a path between two ticks makes at most once, by the source, and
/// why: each is left out of the cycles, and one crossing of it is counted in
/// the bound, with what comes before and after it to the ticks (as a
/// FLOORED function's).
const ONCE_EDGES: &[(&str, &str, &str)] = &[
    ("calls::resolve_entry", "calls::invoke_full", "`resolve_entry` hands `invoke_full` only a target that is no closure, generated primitive or value primitive; `invoke_full` resolves the whole alias chain first, so the `invoke_out` it reaches has a closure, whose entry ticks, or a value primitive, which `resolve_entry` sends to `cached_primitive`"),
];

/// Functions that give every kept frame back, and why: a call or jump to
/// one ends what the frames before it keep. The source's contract, which the
/// reading takes as given: `polled` continues only `At` or `Stop`, and on
/// Windows `after_poll` returns `At` to the driver.
const STOPS: &[(&str, &str)] = &[
    ("poll::poll_resume", "the poll: it resets the budget and returns to the driver, which resumes the instruction"),
];

/// Functions that check the engine's native floor before they hand on, and
/// why each may keep frames on a cycle: a cycle through one is bounded by the
/// floor, which ends it in a recoverable error (`native_stack_failure`), not
/// by the poll. Each asks for `entry::FLOORED_ROOM` above the floor, which
/// the room this reading checks the bound against leaves for it (`layout`):
/// no ordinary run fails one, and what a chain of them leaves to the next
/// poll stays on the stack. One crossing of its edge is counted in the
/// bound, with what comes before and after it to the ticks. The reading
/// requires that each still calls `native_stack_failure`.
const FLOORED: &[(&str, &str)] = &[
    ("slow_call::retry_call", "a call retried after its autoload loaded, or a `(lambda ...)` list's after it compiled: Win64 hands it on to `invoke_full`'s five arguments by a call, which keeps the frame. A list's call then enters its closure, a tick; an autoloaded primitive can fail into another autoload with no tick between, each round loading a file"),
    ("apply::apply", "`apply` hands its spread on to `invoke_full`'s five arguments by a call, which keeps the frame; `apply` of `apply` comes back with no tick between, one level an argument of the call"),
];


/// Whether every path through CODE from its entry to a return passes one of
/// TICKS: a call of it spends a tick.
fn always_ticks(code: &Code, ticks: &BTreeSet<usize>) -> bool {
    let index: BTreeMap<u64, usize> = code.iter().enumerate().map(|(i, (a, _))| (*a, i)).collect();
    let mut seen = BTreeSet::new();
    let mut work: Vec<usize> = if code.is_empty() { vec![] } else { vec![0] };
    while let Some(at) = work.pop() {
        if ticks.contains(&at) || !seen.insert(at) { continue; }
        let (op, args) = parts(&code[at].1);
        if op.starts_with("ret") || op == "jmp" && (args.starts_with('*') || branch_target(args).is_some_and(|t| !index.contains_key(&t))) { return false; }
        work.extend(successors(code, &index, at));
    }
    !code.is_empty()
}

/// Whether the tick lowered at AT of CODE is checked: before the next call,
/// jump or return, a conditional branch reads flags that say what the
/// budget now is: those of the lowering itself (FLAGS: a `dec` of the field
/// or of a register), or of a `test`/`cmp` of the field or of a register
/// holding the budget or the budget lowered (HELD). A tick nothing checks
/// is no tick: the poll it should bring does not come.
fn checked(code: &Code, at: usize, held: &BTreeSet<String>, flags: bool, (budget, polls): (u64, &BTreeSet<u64>)) -> bool {
    let field = format!("0x{budget:x}(%");
    let mut flags = flags;
    let mut held = held.clone();
    for (k, (_, line)) in code.iter().enumerate().skip(at + 1).take(24) {
        let (op, args) = parts(line);
        if op.starts_with('j') && op != "jmp" {
            if flags { return leads_to_stop(code, k, polls); }
            continue;
        }
        if op == "jmp" || op == "call" || op.starts_with("ret") { return false; }
        let about = |a: &str| a.split(',').all(|o| held.contains(&register(o)) || o == "$0x0") || a.contains(&field);
        if (op == "test" || op == "cmp") && about(args) {
            flags = true;
        } else if ["add", "sub", "and", "or", "xor", "inc", "dec", "neg", "cmp", "test", "shl", "shr", "sar", "sbb", "adc", "imul", "bt", "bts", "btr"].contains(&op) {
            flags = false;
        }
        if let Some((_, dst)) = args.rsplit_once(',') && op != "test" && op != "cmp" { held.remove(&register(dst)); }
    }
    false
}

/// Whether OP, its source SRC, lowers its destination by a positive amount
/// (`dec`, `sub $K`, `add $-K`): a checked decrement of the budget by K
/// spends at least one tick, so it is one (two ticks merged are `add $-2`).
fn lowers(op: &str, src: &str) -> bool {
    let imm = |s: &str| s.strip_prefix("$0x").and_then(|h| u64::from_str_radix(h, 16).ok());
    op == "dec" || (op == "sub" && imm(src).is_some_and(|k| (1..1 << 31).contains(&k))) || (op == "add" && imm(src).is_some_and(|k| k >= 0xffff_ffff_8000_0000))
}

/// Whether the budget lowered (`lowers`), stored from LOWER at AT of CODE, is checked:
/// from the instruction that lowered it, when that set the flags (`dec %rax`
/// then the store, then `js`), else from the store; the budget's old value
/// (HELD) may be what is tested.
fn stored_checked(code: &Code, at: usize, lower: &str, held: &BTreeSet<String>, budget: (u64, &BTreeSet<u64>)) -> bool {
    let regs: BTreeSet<String> = held.iter().cloned().chain([lower.to_owned()]).collect();
    let writer = (at.saturating_sub(8)..at).rev().find(|&i| parts(&code[i].1).1.rsplit_once(',').map_or_else(|| register(parts(&code[i].1).1) == lower, |(_, d)| register(d) == lower));
    let lowering = writer.filter(|&i| { let (op, a) = parts(&code[i].1); lowers(op, a.split_once(',').map_or("", |(src, _)| src)) });
    match lowering {
        Some(i) => checked(code, i, &regs, true, budget),
        None => checked(code, at, &regs, false, budget),
    }
}

/// Whether the conditional branch at AT of CODE leads, taken or not, to a
/// stop within a few instructions: a return to the driver (`ret`), or a call
/// or jump to the poll (POLLS). A branch that leads to neither checks
/// nothing. Calls on the way are taken to return; another branch ends the
/// path.
fn leads_to_stop(code: &Code, at: usize, polls: &BTreeSet<u64>) -> bool {
    let index: BTreeMap<u64, usize> = code.iter().enumerate().map(|(i, (a, _))| (*a, i)).collect();
    let taken = branch_target(parts(&code[at].1).1).and_then(|t| index.get(&t).copied());
    [taken, Some(at + 1)].into_iter().flatten().any(|start| {
        let mut i = start;
        for _ in 0..16 {
            let Some((_, line)) = code.get(i) else { return false };
            let (op, args) = parts(line);
            if op.starts_with("ret") { return true; }
            match (op, branch_target(args)) {
                (_, Some(t)) if (op == "jmp" || op == "call") && polls.contains(&t) => return true,
                ("jmp", Some(t)) => match index.get(&t) { Some(&j) => { i = j; continue; } None => return false },
                ("call", _) => {}
                _ if op.starts_with('j') => return false,
                _ => {}
            }
            i += 1;
        }
        false
    })
}

/// The instructions of CODE at which a checked tick is spent (`checked`): a
/// decrement of the engine's budget, in place (`dec`, `sub $K`, `add $-K`)
/// or by a register loaded from it, lowered and stored back. The engine is
/// the first argument (`%rcx`) and the registers it is copied to.
fn ticks(code: &Code, budget: u64, polls: &BTreeSet<u64>, image: Option<&Image>) -> BTreeSet<usize> {
    let index: BTreeMap<u64, usize> = code.iter().enumerate().map(|(i, (a, _))| (*a, i)).collect();
    let switch = |at: usize| { let (op, args) = parts(&code[at].1); op == "jmp" && args.starts_with('*') && switch_jump(code, at) };
    let bases = table_bases(code, &switch);
    let field = |op: &str, engine: &BTreeSet<String>| -> bool {
        let Some((disp, base)) = op.split_once("(%") else { return false };
        let Some(base) = base.strip_suffix(')') else { return false };
        disp.strip_prefix("0x").and_then(|h| u64::from_str_radix(h, 16).ok()) == Some(budget) && engine.contains(&format!("%{base}"))
    };
    // Per instruction: (registers holding the engine, holding the budget, holding the budget lowered).
    type State = (BTreeSet<String>, BTreeSet<String>, BTreeSet<String>);
    let mut entry: Vec<Option<State>> = vec![None; code.len()];
    if code.is_empty() { return BTreeSet::new(); }
    entry[0] = Some(([String::from("%rcx")].into_iter().collect(), BTreeSet::new(), BTreeSet::new()));
    let mut work: VecDeque<usize> = [0].into_iter().collect();
    while let Some(at) = work.pop_front() {
        let Some((mut eng, mut held, mut less)) = entry[at].clone() else { continue };
        let (op, args) = parts(&code[at].1);
        let (src, dst) = args.rsplit_once(',').map_or(("", args), |(s, d)| (s, d));
        let dst_reg = register(dst);
        if op == "call" {
            for r in super::CALL_CLOBBERED { eng.remove(*r); held.remove(*r); less.remove(*r); }
        } else if op == "mov" && eng.contains(&register(src)) {
            eng.insert(dst_reg.clone());
            held.remove(&dst_reg);
            less.remove(&dst_reg);
        } else if op == "mov" && field(src, &eng) {
            held.insert(dst_reg.clone());
            eng.remove(&dst_reg);
            less.remove(&dst_reg);
        } else if op == "mov" && less.contains(&register(src)) {
            less.insert(dst_reg.clone());
            eng.remove(&dst_reg);
            held.remove(&dst_reg);
        } else if lowers(op, src) && held.contains(&dst_reg) {
            held.remove(&dst_reg);
            less.insert(dst_reg);
        } else if op == "lea" && src.strip_prefix("-0x").and_then(|r| r.split_once("(%")).is_some_and(|(k, base)| u64::from_str_radix(k, 16).is_ok_and(|k| k >= 1) && held.contains(&format!("%{}", base.trim_end_matches(')')))) {
            less.insert(dst_reg.clone());
            eng.remove(&dst_reg);
            held.remove(&dst_reg);
        } else if !reads_only(op) && !dst.is_empty() {
            eng.remove(&dst_reg);
            held.remove(&dst_reg);
            less.remove(&dst_reg);
        }
        let state = (eng, held, less);
        // A switch goes to its table's cases, or, its table unread, to any
        // instruction: what holds after it holds there too.
        let nexts = if switch(at) { switch_cases(code, &index, at, image, &bases).unwrap_or_else(|| (0..code.len()).collect()) } else { successors(code, &index, at) };
        for next in nexts {
            let merged = match &entry[next] {
                None => Some(state.clone()),
                Some(old) => {
                    // A must-analysis: what holds on every path.
                    let m = (old.0.intersection(&state.0).cloned().collect(), old.1.intersection(&state.1).cloned().collect(), old.2.intersection(&state.2).cloned().collect());
                    (m != *old).then_some(m)
                }
            };
            if let Some(m) = merged {
                entry[next] = Some(m);
                work.push_back(next);
            }
        }
    }
    // The ticks, read from the states the walk settled on: the state an
    // instruction is first reached with may hold more than every path does.
    (0..code.len()).filter(|&at| entry[at].as_ref().is_some_and(|(eng, held, less)| {
        let (op, args) = parts(&code[at].1);
        let (src, dst) = args.rsplit_once(',').map_or(("", args), |(s, d)| (s, d));
        let lowered = lowers(op, src) && field(dst, eng);
        let stored = op == "mov" && field(dst, eng) && less.contains(&register(src));
        (lowered && checked(code, at, &BTreeSet::new(), true, (budget, polls))) || (stored && stored_checked(code, at, &register(src), held, (budget, polls)))
    })).collect()
}

/// What a reading of a program establishes, or why it fails.
#[derive(Debug)]
struct Report {
    /// Each call that keeps a frame: caller, callee, the caller's frame.
    kept: Vec<(String, String, u64)>,
    /// The most bytes kept between two ticks.
    per_tick: u64,
    /// The largest frame of a dispatching function, running.
    running: u64,
    /// The driver's chain of frames, once a run.
    driving: u64,
    /// The frames of self-calls the source bounds (`BOUNDED_SELF_CALLS`).
    recursion: u64,
    bound: u64,
    room: u64,
    /// The functions whose indirect calls (not through a slot) are taken as
    /// calls of native code, which returns: the reading's assumption.
    assumed: Vec<String>,
    /// The functions of `FLOORED` found, each checking the floor (the cycles
    /// through them are bounded by it, not by the poll), and the edges of
    /// `ONCE_EDGES` found: what the reading cuts from its cycles.
    floored: Vec<String>,
    /// The most kept on a path that crosses one of those cut edges.
    crossing: u64,
}

/// FUNCTIONS (name, address, code, frame) read under LAYOUT: what it
/// establishes, or the first reason it cannot.
fn verify(functions: &[(String, u64, Code, Unwind)], layout: Layout, image: Option<&Image>) -> Result<Report, String> {
    let slots: BTreeSet<u64> = layout.slots.into_iter().collect();
    let shapes: BTreeMap<u64, super::Shape> = functions.iter().map(|(_, a, c, _)| (*a, shape(c, &slots))).collect();
    // A dispatch: a jump through a handler slot (upstream's reading), or
    // through a pointer loaded from memory (a kernel's entry, a handler
    // reached by another table): both reach some handler.
    let dispatch_at = |code: &Code, at: usize| -> bool {
        let (op, args) = parts(&code[at].1);
        op == "jmp" && args.strip_prefix('*').is_some_and(|t| slot_operand(t, &slots) || (!t.contains("(%rip)") && !switch_jump(code, at)))
    };
    let mut dispatching: BTreeSet<u64> = functions.iter().filter(|(_, a, c, _)| shapes[a].jumps_through_slot || shapes[a].calls_through_slot || (0..c.len()).any(|i| dispatch_at(c, i))).map(|(_, a, _, _)| *a).collect();
    loop {
        let more: Vec<u64> = shapes.iter().filter(|(a, s)| !dispatching.contains(a) && s.jumps.iter().any(|t| dispatching.contains(t))).map(|(a, _)| *a).collect();
        if more.is_empty() { break; }
        dispatching.extend(more);
    }
    let by_addr: BTreeMap<u64, usize> = functions.iter().enumerate().map(|(i, (_, a, _, _))| (*a, i)).collect();
    let driver = |i: usize| DRIVER.contains(&functions[i].0.as_str());
    for &(required, _) in super::super::audited::TYPED_HANDLERS {
        if !functions.iter().any(|(n, a, _, _)| n == required && dispatching.contains(a)) {
            return Err(format!("{required} was not found dispatching: the reading, or the layout it was given, is wrong"));
        }
    }
    // 1: a call through a slot keeps a frame for one instruction: none outside the driver.
    for (i, (name, addr, _, _)) in functions.iter().enumerate() {
        if shapes[addr].calls_through_slot && !driver(i) { return Err(format!("{name} calls through a handler slot: a plain hand-over keeps a frame")); }
    }
    // 4: the poll entry resets the budget and can return.
    let poll = functions.iter().find(|(n, _, _, _)| n == "poll::poll_resume").ok_or("poll::poll_resume not found: the poll this bound rests on")?;
    let (reset, field) = (format!("$0x{:x},", layout.poll_ticks), format!("0x{:x}(%", layout.budget));
    if !poll.2.iter().any(|(_, l)| { let (op, a) = parts(l); op == "mov" && a.starts_with(&reset) && a.contains(&field) }) {
        return Err(format!("poll::poll_resume does not reset the budget at 0x{:x} to {}: the layout or the poll changed", layout.budget, layout.poll_ticks));
    }
    if !poll.2.iter().any(|(_, l)| l.starts_with("ret")) { return Err("poll::poll_resume never returns".into()); }
    // FLOORED's functions found must check the floor: a call or jump to the failure.
    let failure = functions.iter().find(|(n, _, _, _)| n == "unwind::native_stack_failure").map(|(_, a, _, _)| *a);
    let floored: Vec<usize> = (0..functions.len()).filter(|&i| FLOORED.iter().any(|(n, _)| *n == functions[i].0)).collect();
    for &i in &floored {
        let (name, _, code, _) = &functions[i];
        let checks = code.iter().any(|(_, l)| { let (op, a) = parts(l); (op == "call" || op.starts_with('j')) && failure.is_some() && branch_target(a) == failure });
        if !checks { return Err(format!("{name} is FLOORED but never reaches unwind::native_stack_failure: the floor it is bounded by is gone")); }
    }
    // 2, 3: the frames kept between two checked ticks, as a graph. Its
    // nodes: each function's entry, ANY (a dispatch, which reaches every
    // dispatching function's entry) and RESET (just after a checked tick).
    // A call of a dispatching function, or of a helper that reaches a
    // dispatch, keeps the caller's frame: an edge of that weight. A cycle
    // that keeps bytes is unmetered; otherwise the most kept is the longest
    // path, read over the strongly connected components.
    let polls: BTreeSet<u64> = functions.iter().filter(|(n, _, _, _)| n.starts_with("poll::")).map(|(_, a, _, _)| *a).collect();
    let tick_sets: Vec<BTreeSet<usize>> = functions.iter().map(|(_, _, c, _)| ticks(c, layout.budget, &polls, image)).collect();
    let spends: Vec<bool> = functions.iter().zip(&tick_sets).map(|((_, _, c, _), t)| always_ticks(c, t)).collect();
    let indices: Vec<BTreeMap<u64, usize>> = functions.iter().map(|(_, _, c, _)| c.iter().enumerate().map(|(i, (a, _))| (*a, i)).collect()).collect();
    let calls: Vec<BTreeSet<usize>> = functions.iter().map(|(_, _, c, _)| c.iter().filter_map(|(_, l)| {
        let (op, a) = parts(l);
        (op == "call" || op.starts_with('j')).then(|| branch_target(a)).flatten().and_then(|t| by_addr.get(&t).copied())
    }).collect()).collect();
    let mut reaches: BTreeSet<usize> = (0..functions.len()).filter(|i| dispatching.contains(&functions[*i].1) && !driver(*i)).collect();
    loop {
        let more: Vec<usize> = (0..functions.len()).filter(|i| !reaches.contains(i) && !driver(*i) && calls[*i].iter().any(|g| reaches.contains(g))).collect();
        if more.is_empty() { break; }
        reaches.extend(more);
    }
    let n = functions.len();
    let (any, reset) = (n, n + 1);
    let mut edges: Vec<(usize, usize, u64)> = Vec::new();
    // The edges left out of the graph, each with its kind: into a FLOORED
    // function (by its place in `floored`), or one of ONCE_EDGES (after them).
    let mut cut: Vec<(usize, usize, u64, usize)> = Vec::new();
    let mut recursion = 0u64;
    // The first dispatch each function reaches before a tick: where a cycle's witness leaves.
    let mut untick: BTreeMap<usize, u64> = BTreeMap::new();
    let (mut kept, mut assumed): (BTreeMap<(String, String), u64>, BTreeSet<String>) = (BTreeMap::new(), BTreeSet::new());
    for &f in &reaches {
        let (name, entry, code, unwind) = &functions[f];
        if dispatching.contains(entry) && !code.is_empty() { edges.push((any, f, 0)); }
        let spend = |at: usize| {
            let (op, args) = parts(&code[at].1);
            op == "call" && branch_target(args).and_then(|t| by_addr.get(&t)).is_some_and(|&g| spends[g])
        };
        let switch = |at: usize| {
            let (op, args) = parts(&code[at].1);
            op == "jmp" && args.strip_prefix('*').is_some_and(|t| !t.contains("(%rip)") && !slot_operand(t, &slots) && switch_jump(code, at))
        };
        let (pre, post) = phases(code, &indices[f], &tick_sets[f], spend, switch, image);
        for at in 0..code.len() {
            let from: Vec<usize> = [(pre[at], f), (post[at], reset)].into_iter().filter_map(|(on, node)| on.then_some(node)).collect();
            if from.is_empty() { continue; }
            let (op, args) = parts(&code[at].1);
            let mut to: Option<(usize, u64)> = None;
            if args.starts_with('*') {
                if op == "jmp" && dispatch_at(code, at) {
                    to = Some((any, 0));
                    if pre[at] { untick.entry(f).or_insert(code[at].0); }
                }
            } else if let Some(t) = branch_target(args).filter(|t| !indices[f].contains_key(t) || (op == "call" && t == entry))
                && let Some(&g) = by_addr.get(&t) && reaches.contains(&g) {
                // A frame that grows past what the unwind table says (`alloca`) keeps more than it.
                if op == "call" && unwind.frame_pointer && dynamic_stack(code) { return Err(format!("{name} keeps a frame whose size is not fixed (a frame pointer and a stack adjusted by a register), calling {}", functions[g].0)); }
                let w = if op == "call" { unwind.bytes } else { 0 };
                if op == "call" && dispatching.contains(&t) {
                    let e = kept.entry((name.clone(), functions[g].0.clone())).or_default();
                    *e = (*e).max(w);
                }
                let bounded = (g == f && op == "call").then(|| BOUNDED_SELF_CALLS.iter().find(|(n, _, _)| *n == name.as_str()).map(|(_, times, _)| times * w)).flatten();
                if let Some(bytes) = bounded { recursion = recursion.max(bytes); }
                let kind = floored.iter().position(|&x| x == g).or_else(|| ONCE_EDGES.iter().position(|(a, b, _)| a == name && *b == functions[g].0).map(|k| floored.len() + k));
                let unfollowed = bounded.is_some() || STOPS.iter().any(|(callee, _)| functions[g].0 == *callee) || kind.is_some();
                if let Some(kind) = kind.filter(|_| op == "call" || op.starts_with('j')) { cut.extend(from.iter().map(|&u| (u, g, w, kind))); }
                if (op == "call" || op.starts_with('j')) && !unfollowed { to = Some((g, w)); }
            }
            if let Some((g, w)) = to { edges.extend(from.into_iter().map(|u| (u, g, w))); }
        }
    }
    let label = |u: usize| if u == any { "a dispatch".to_owned() } else if u == reset { "a tick".to_owned() } else { functions[u].0.clone() };
    let (component, order) = components(n + 2, &edges);
    let unmetered: Vec<String> = edges.iter().filter(|(u, v, w)| *w > 0 && component[*u] == component[*v]).take(12).map(|(u, v, w)| format!("{} -> {} ({w})", label(*u), label(*v))).collect();
    if !unmetered.is_empty() {
        let witness = edges.iter().find(|(u, v, w)| *w > 0 && component[*u] == component[*v]).map(|&(u, v, _)| cycle(&edges, &component, u, v)).unwrap_or_default();
        let path: Vec<String> = witness.iter().map(|&(a, w)| match untick.get(&a) { Some(at) if a < n => format!("{} ({w}, a dispatch before a tick at {at:x})", label(a)), _ => format!("{} ({w})", label(a)) }).collect();
        return Err(format!("frames kept on a cycle that passes no checked tick (unmetered): {}; a cycle: {}", unmetered.join(", "), path.join(" -> ")));
    }
    let mut out: Vec<Vec<(usize, u64)>> = vec![Vec::new(); n + 2];
    for &(u, v, w) in &edges { out[u].push((v, w)); }
    let mut members: Vec<Vec<usize>> = vec![Vec::new(); order.len()];
    for (u, &c) in component.iter().enumerate() { members[c].push(u); }
    // The most kept on a path to each component between two ticks, by the
    // kinds of cut edge the path has crossed (a mask, each kind at most once):
    // none starts in a FLOORED function, which only its cut edges reach, but
    // one the reading sees no way into is counted from itself.
    let kinds = floored.len() + ONCE_EDGES.len();
    assert!(kinds <= 12, "the reading's masks are 2^kinds wide: FLOORED and ONCE_EDGES are lists of a few");
    let mut by_mask: Vec<Vec<Option<u64>>> = vec![vec![None; order.len()]; 1 << kinds];
    for c in 0..order.len() { if !members[c].iter().all(|u| floored.contains(u)) { by_mask[0][c] = Some(0); } }
    let raise = |slot: &mut Option<u64>, v: u64| *slot = Some(slot.map_or(v, |x| x.max(v)));
    for (j, &f) in floored.iter().enumerate() { raise(&mut by_mask[1 << j][component[f]], 0); }
    for mask in 0..by_mask.len() {
        for &c in order.iter().rev() {
            let Some(at) = by_mask[mask][c] else { continue };
            for &u in &members[c] {
                for &(v, w) in &out[u] {
                    if component[v] != c { raise(&mut by_mask[mask][component[v]], at + w); }
                }
            }
        }
        for &(u, v, w, kind) in &cut {
            if mask & (1 << kind) == 0 && let Some(at) = by_mask[mask][component[u]] { raise(&mut by_mask[mask | (1 << kind)][component[v]], at + w); }
        }
    }
    let most = |masks: &[Vec<Option<u64>>]| masks.iter().flatten().flatten().copied().max().unwrap_or(0);
    let crossing = most(&by_mask[1..]);
    let per_tick = most(&by_mask);
    let running = functions.iter().filter(|(_, a, _, _)| dispatching.contains(a)).map(|(_, _, _, u)| u.bytes).max().unwrap_or(0);
    // The driver's chain below the room's measure (`entry::execute_args_on`
    // and the driver itself, each once a run), and a nested run's.
    let driving: u64 = functions.iter().enumerate().filter(|(i, (n, _, _, _))| driver(*i) || n == "entry::execute_args_on").map(|(_, (_, _, _, u))| u.bytes).sum();
    let bound = (layout.poll_ticks + 1) * per_tick + running + driving + recursion;
    for (i, (name, _, code, _)) in functions.iter().enumerate() {
        if driver(i) { continue; }
        if code.iter().any(|(_, l)| { let (op, a) = parts(l); op == "call" && a.strip_prefix('*').is_some_and(|t| !t.contains("(%rip)") && !slot_operand(t, &slots)) }) {
            assumed.insert(name.clone());
        }
    }
    let unknown: Vec<&String> = assumed.iter().filter(|n| !INDIRECT_NATIVE.iter().any(|(k, _)| k == n)).collect();
    if !unknown.is_empty() {
        return Err(format!("indirect calls not known to reach native code alone (INDIRECT_NATIVE): {unknown:?}"));
    }
    let once: BTreeSet<usize> = cut.iter().filter(|c| c.3 >= floored.len()).map(|c| c.3 - floored.len()).collect();
    let floored = floored.iter().map(|&i| functions[i].0.clone()).chain(once.iter().map(|&k| format!("{} -> {} (once)", ONCE_EDGES[k].0, ONCE_EDGES[k].1))).collect();
    let report = Report { kept: kept.into_iter().map(|((a, b), f)| (a, b, f)).collect(), per_tick, running, driving, recursion, bound, room: layout.room, assumed: assumed.into_iter().collect(), floored, crossing };
    if bound > layout.room { return Err(format!("{report:?}: the kept frames may exceed the room above the native floor")); }
    Ok(report)
}

/// The instructions of CODE reached from its entry before any of TICKS
/// (the first), and those reached after one (the second): a call of a
/// function that always ticks (SPEND) is one. A jump through a switch
/// (SWITCH) goes to the cases of its table in IMAGE that the index's known
/// values pick, or, the table unread, to any instruction of the function.
fn phases(code: &Code, index: &BTreeMap<u64, usize>, ticks: &BTreeSet<usize>, spend: impl Fn(usize) -> bool, switch: impl Fn(usize) -> bool, image: Option<&Image>) -> (Vec<bool>, Vec<bool>) {
    let (mut pre, mut post) = (vec![false; code.len()], vec![false; code.len()]);
    // The registers the function's switches are indexed by, and the values
    // each may hold along each path (absent: any), so that a switch goes
    // only to the cases those values pick.
    let tracked: BTreeSet<String> = (0..code.len()).filter(|&at| switch(at)).filter_map(|at| switch_table(code, at)).map(|(_, r)| r).collect();
    let bases = table_bases(code, &switch);
    let room = |table: u64| room(&bases, table);
    type Known = BTreeMap<String, Values>;
    let key = |known: &Known| -> Vec<(String, bool, Vec<u64>)> { known.iter().map(|(r, (k, v))| (r.clone(), *k, v.iter().copied().collect())).collect() };
    let mut seen: BTreeSet<(usize, bool, Vec<(String, bool, Vec<u64>)>)> = BTreeSet::new();
    let mut work: Vec<(usize, bool, Known)> = vec![(0, false, Known::new())];
    while let Some((at, after, known)) = work.pop() {
        if at >= code.len() || !seen.insert((at, after, key(&known))) { continue; }
        if after { post[at] = true } else { pre[at] = true }
        let next = after || ticks.contains(&at) || spend(at);
        let (op, args) = parts(&code[at].1);
        if switch(at) {
            let cases = switch_table(code, at).zip(image).and_then(|((table, r), image)| image.cases(table, room(table), known.get(&r), (code[0].0, code[code.len() - 1].0)).map(|targets| (r, targets)));
            match cases {
                // Each case is reached with its index the values that pick it.
                Some((r, targets)) => {
                    let mut by: BTreeMap<u64, BTreeSet<u64>> = BTreeMap::new();
                    for (v, t) in targets { by.entry(t).or_default().insert(v); }
                    for (t, vs) in by {
                        let Some(&i) = index.get(&t) else { continue };
                        let mut k = known.clone();
                        k.insert(r.clone(), (true, vs));
                        work.push((i, next, k));
                    }
                }
                None => work.extend((0..code.len()).map(|i| (i, next, Known::new()))),
            }
            continue;
        }
        // The table read (`movsxd (%B,%I,4),%I`, then `add %B,%I`) keeps what is known of the index it read.
        let near_switch = (at + 1..(at + 5).min(code.len())).any(&switch);
        let preamble = |r: &str| near_switch && ((op.starts_with("movs") && args.contains(&format!(",{r},4)"))) || (op == "add" && args.ends_with(&format!(",{r}"))));
        let mut known = known;
        for r in &tracked { if writes(op, args, r) && !preamble(r) { known.remove(r); } }
        let taken = branch_target(args).and_then(|t| index.get(&t).copied());
        'next: for i in successors(code, index, at) {
            let mut k = known.clone();
            if op.starts_with('j') && op != "jmp" {
                for r in &tracked {
                    match refine(code, at, r, k.get(r).cloned().unwrap_or_default(), Some(i) == taken) {
                        None => continue 'next,
                        Some((false, except)) if except.is_empty() => { k.remove(r); }
                        Some(v) => { k.insert(r.clone(), v); }
                    }
                }
            }
            work.push((i, next, k));
        }
    }
    (pre, post)
}

/// Whether OP with ARGS writes the register R (a call clobbers the volatile ones).
fn writes(op: &str, args: &str, r: &str) -> bool {
    if op == "call" { return super::CALL_CLOBBERED.contains(&r); }
    !reads_only(op) && args.rsplit_once(',').map_or(!args.is_empty() && register(args) == r, |(_, d)| register(d) == r)
}

/// The most entries a switch's table is read for; a table that long is
/// taken as unknown.
const LIMIT: u64 = 256;

/// What is known of a register's value: exactly one of a set (true), or
/// anything but a set (false; nothing known: an empty one).
type Values = (bool, BTreeSet<u64>);

/// VALUES of the register R after the conditional branch at AT of CODE,
/// TAKEN or not, as the compare before it says (`test %r,%r`, `cmp $K,%r`);
/// None for a path no value can take. What is unknown stays unknown unless
/// the compare bounds it from above, so no path a value can take is pruned.
fn refine(code: &Code, at: usize, r: &str, (known, set): Values, taken: bool) -> Option<Values> {
    let k = at.checked_sub(1).and_then(|b| {
        let (op, a) = parts(&code[b].1);
        let (src, dst) = a.split_once(',')?;
        match op {
            "test" if register(src) == r && register(dst) == r => Some(0),
            "cmp" if register(dst) == r => src.strip_prefix("$0x").and_then(|h| u64::from_str_radix(h, 16).ok()),
            _ => None,
        }
    });
    let Some(k) = k else { return Some((known, set)) };
    let (op, _) = parts(&code[at].1);
    // The relation the path takes, as (below k, at k, above k) allowed.
    let (below, equal, above) = match (op, taken) {
        ("je" | "jz", true) | ("jne" | "jnz", false) => (false, true, false),
        ("je" | "jz", false) | ("jne" | "jnz", true) => (true, false, true),
        ("ja", true) | ("jbe", false) => (false, false, true),
        ("ja", false) | ("jbe", true) => (true, true, false),
        ("jae" | "jnb", true) | ("jb", false) => (false, true, true),
        ("jae" | "jnb", false) | ("jb", true) => (true, false, false),
        _ => return Some((known, set)),
    };
    let keep = |v: u64| (v < k && below) || (v == k && equal) || (v > k && above);
    if known || (!above && k < LIMIT) {
        let all: BTreeSet<u64> = if known { set } else { (0..=k).filter(|v| !set.contains(v)).collect() };
        let left: BTreeSet<u64> = all.into_iter().filter(|&v| keep(v)).collect();
        return (!left.is_empty()).then_some((true, left));
    }
    // Unknown and unbounded above: only an excluded value can be learnt.
    let mut except = set;
    if !equal { except.insert(k); }
    Some((false, except))
}

/// The tables of CODE's switches (SWITCH), by address: they lie one after
/// another, none running past the next (`room`).
fn table_bases(code: &Code, switch: impl Fn(usize) -> bool) -> BTreeSet<u64> {
    (0..code.len()).filter(|&at| switch(at)).filter_map(|at| switch_table(code, at)).map(|(t, _)| t).collect()
}

/// The entries a table at TABLE may have: to the next of BASES, else `LIMIT`.
fn room(bases: &BTreeSet<u64>, table: u64) -> u64 {
    bases.range(table + 1..).next().map_or(LIMIT, |next| (next - table) / 4)
}

/// The instructions the switch at AT of CODE goes to by its table in IMAGE,
/// every entry read (to the function's next table of BASES); None when the
/// table cannot be read, or an entry is no instruction of CODE.
fn switch_cases(code: &Code, index: &BTreeMap<u64, usize>, at: usize, image: Option<&Image>, bases: &BTreeSet<u64>) -> Option<Vec<usize>> {
    let (table, _) = switch_table(code, at)?;
    let targets = image?.cases(table, room(bases, table), None, (code[0].0, code[code.len() - 1].0))?;
    targets.iter().map(|(_, t)| index.get(t).copied()).collect()
}

/// The table of the switch whose jump is at AT of CODE, and the register
/// that indexes it: `lea TABLE(%rip),%B`, then `movsxd (%B,%I,4),…`.
fn switch_table(code: &Code, at: usize) -> Option<(u64, String)> {
    let near = at.saturating_sub(12);
    let jump = register(parts(&code[at].1).1.strip_prefix('*')?);
    let (read, (base, index)) = code[near..at].iter().enumerate().rev().find_map(|(i, (_, l))| {
        let (op, a) = parts(l);
        if !op.starts_with("movs") { return None; }
        let (src, dst) = a.rsplit_once(',')?;
        let inner = src.split_once('(')?.1.split_once(')')?.0;
        let mut it = inner.split(',');
        let (b, ix, scale) = (it.next()?, it.next()?, it.next()?);
        (scale == "4" && register(dst) == jump).then(|| (near + i, (register(b), register(ix))))
    })?;
    // The jump goes where the entry read plus the table says: the last write
    // to its register is `add %B,%R`.
    let last = code[read + 1..at].iter().rev().map(|(_, l)| parts(l)).find(|(_, a)| a.rsplit_once(',').is_some_and(|(_, d)| register(d) == jump));
    if !last.is_some_and(|(op, a)| op == "add" && a.split_once(',').is_some_and(|(s, _)| register(s) == base)) { return None; }
    let table = code[..read].iter().rev().find_map(|(_, l)| {
        let (op, a) = parts(l);
        let (src, dst) = a.rsplit_once(',')?;
        (op == "lea" && register(dst) == base).then(|| src.strip_suffix("(%rip)").and_then(|d| d.strip_prefix("0x")).and_then(|h| u64::from_str_radix(h, 16).ok())).flatten()
    })?;
    Some((table, index))
}

/// The program's bytes by address, as its PE headers place its sections:
/// what a switch's table holds.
struct Image {
    sections: Vec<(u64, u64, usize)>,
    bytes: Vec<u8>,
}

impl Image {
    /// The program at BINARY, its image based at BASE.
    fn read(binary: &str, base: u64) -> Result<Image, String> {
        let bytes = std::fs::read(binary).map_err(|e| format!("the program could not be read: {e}"))?;
        let u16at = |o: usize| bytes.get(o..o + 2).map(|b| u16::from_le_bytes([b[0], b[1]]));
        let u32at = |o: usize| bytes.get(o..o + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
        let pe = u32at(0x3c).and_then(|o| usize::try_from(o).ok()).ok_or("no PE header")?;
        let (count, optional) = (u16at(pe + 6).ok_or("no PE header")?, u16at(pe + 20).ok_or("no PE header")?);
        let first = pe + 24 + usize::from(optional);
        let sections = (0..usize::from(count)).map(|i| {
            let s = first + 40 * i;
            let (size, va, raw, at) = (u32at(s + 8)?, u32at(s + 12)?, u32at(s + 16)?, u32at(s + 20)?);
            Some((base + u64::from(va), base + u64::from(va) + u64::from(size.min(raw)), usize::try_from(at).ok()?))
        }).collect::<Option<Vec<_>>>().ok_or("a section header cut short")?;
        Ok(Image { sections, bytes })
    }
    /// The 32-bit entry at address AT.
    fn i32_at(&self, at: u64) -> Option<i32> {
        let &(start, _, offset) = self.sections.iter().find(|(s, e, _)| *s <= at && at + 4 <= *e)?;
        let o = offset + usize::try_from(at - start).ok()?;
        self.bytes.get(o..o + 4).map(|b| i32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }
    /// The cases of the switch on TABLE (each entry the case's offset from
    /// it) that VALUES pick, or, with none known, every entry until one
    /// leaves the function's RANGE or ROOM entries are read (where the
    /// function's next table begins); None when the table cannot be read.
    fn cases(&self, table: u64, room: u64, values: Option<&Values>, (start, end): (u64, u64)) -> Option<Vec<(u64, u64)>> {
        let target = |v: u64| self.i32_at(table + 4 * v).map(|d| table.wrapping_add_signed(i64::from(d))).filter(|t| (start..=end).contains(t));
        // The table's entries: those from the first that land in the function.
        let len = u64::try_from((0..room.min(LIMIT)).map_while(target).count()).unwrap_or(0);
        if len == 0 || len == LIMIT { return None; }
        let pick = |v: u64| match values { Some((true, set)) => set.contains(&v), Some((false, except)) => !except.contains(&v), None => true };
        Some((0..len).filter(|&v| pick(v)).filter_map(|v| target(v).map(|t| (v, t))).collect())
    }
}

/// A cycle through the edge U -> V within one component: the nodes from U
/// round to U again, each with the weight of the edge it leaves by (a
/// breadth-first path from V back to U).
fn cycle(edges: &[(usize, usize, u64)], component: &[usize], u: usize, v: usize) -> Vec<(usize, u64)> {
    let mut back: BTreeMap<usize, (usize, u64)> = BTreeMap::new();
    let mut queue: VecDeque<usize> = [v].into_iter().collect();
    while let Some(x) = queue.pop_front() {
        if x == u { break; }
        for &(a, b, w) in edges.iter().filter(|(a, b, _)| *a == x && component[*b] == component[u]) {
            if b != v && !back.contains_key(&b) { back.insert(b, (a, w)); queue.push_back(b); }
        }
    }
    let first = edges.iter().find(|(a, b, _)| *a == u && *b == v).map_or(0, |e| e.2);
    let (mut path, mut at) = (Vec::new(), u);
    while at != v {
        let Some(&(from, w)) = back.get(&at) else { break };
        path.push((from, w));
        at = from;
    }
    path.reverse();
    std::iter::once((u, first)).chain(path).chain(std::iter::once((u, 0))).collect()
}

/// The strongly connected components of a graph of NODES and EDGES (Tarjan,
/// without recursion): each node's component, and the components in the
/// order found, a successor's before its predecessor's.
fn components(nodes: usize, edges: &[(usize, usize, u64)]) -> (Vec<usize>, Vec<usize>) {
    let mut out: Vec<Vec<usize>> = vec![Vec::new(); nodes];
    for &(u, v, _) in edges { out[u].push(v); }
    let (mut index, mut low, mut on) = (vec![usize::MAX; nodes], vec![0; nodes], vec![false; nodes]);
    let (mut component, mut order, mut stack, mut next) = (vec![usize::MAX; nodes], Vec::new(), Vec::new(), 0);
    for root in 0..nodes {
        if index[root] != usize::MAX { continue; }
        let mut frames: Vec<(usize, usize)> = vec![(root, 0)];
        index[root] = next; low[root] = next; next += 1; stack.push(root); on[root] = true;
        while let Some(&mut (u, ref mut i)) = frames.last_mut() {
            if let Some(&v) = out[u].get(*i) {
                *i += 1;
                if index[v] == usize::MAX {
                    index[v] = next; low[v] = next; next += 1; stack.push(v); on[v] = true;
                    frames.push((v, 0));
                } else if on[v] { low[u] = low[u].min(index[v]); }
                continue;
            }
            frames.pop();
            if let Some(&(p, _)) = frames.last() { low[p] = low[p].min(low[u]); }
            if low[u] == index[u] {
                let c = order.len();
                order.push(c);
                while let Some(w) = stack.pop() { on[w] = false; component[w] = c; if w == u { break; } }
            }
        }
    }
    (component, order)
}

/// Whether the indirect operand T reads a handler slot.
fn slot_operand(t: &str, slots: &BTreeSet<u64>) -> bool {
    super::slot_displacement(t).is_some_and(|d| slots.contains(&d))
}

/// dumpbin with ARGS on BINARY, its messages in English (`VSLANG`).
fn dumpbin(args: &[&str], binary: &str) -> Result<std::process::Child, String> {
    let tool = std::env::var("ROMACS_DUMPBIN").unwrap_or_else(|_| "dumpbin".into());
    Command::new(&tool).args(args).arg(binary).env("VSLANG", "1033").stdout(Stdio::piped()).stderr(Stdio::null()).spawn()
        .map_err(|e| format!("{tool} must be on PATH (or ROMACS_DUMPBIN) to read the program: {e}"))
}

/// What dumpbin wrote with ARGS on BINARY, read by READ; its failure is the reading's.
fn read_with<T>(args: &[&str], binary: &str, read: impl FnOnce(BufReader<std::process::ChildStdout>) -> Result<T, String>) -> Result<T, String> {
    let mut child = dumpbin(args, binary)?;
    let out = read(BufReader::new(child.stdout.take().ok_or("no output")?));
    let status = child.wait().map_err(|e| e.to_string())?;
    if !status.success() { return Err(format!("dumpbin {args:?} failed: {status}")); }
    out
}

/// What dumpbin's `/PDBPATH:VERBOSE` TEXT says of the program's PDB: found,
/// and no candidate on the way a mismatch; or why not.
fn own_pdb(text: &str) -> Result<(), String> {
    if text.contains("PDB file found at") && !text.contains("mismatch") { return Ok(()); }
    Err(format!("the program's own PDB was not found beside it, or did not match:\n{text}"))
}

/// The program at BINARY read: its PDB its own, its image base, its unwind
/// table and its listing whole.
fn read_binary(binary: &str) -> Result<(Vec<(String, u64, Code, Unwind)>, Image), String> {
    own_pdb(&read_with(&["/NOLOGO", "/PDBPATH:VERBOSE"], binary, |r| Ok(r.lines().map_while(std::result::Result::ok).collect::<Vec<_>>().join("\n")))?)?;
    let base = read_with(&["/NOLOGO", "/HEADERS"], binary, |r| {
        r.lines().map_while(std::result::Result::ok).find_map(|l| {
            let (hex, rest) = l.trim().split_once(' ')?;
            rest.trim_start().starts_with("image base").then(|| u64::from_str_radix(hex, 16).ok()).flatten()
        })
            .ok_or_else(|| "no image base in the headers".to_owned())
    })?;
    let unwind = read_with(&["/NOLOGO", "/UNWINDINFO"], binary, |r| read_unwind(r, base))?;
    let listing = read_with(&["/NOLOGO", "/DISASM:NOBYTES"], binary, read_listing)?;
    Ok((translate(&listing, &unwind)?, Image::read(binary, base)?))
}

#[test]
#[ignore = "reads an optimized program with dumpbin: run with --ignored, ROMACS_DISPATCH_BINARY and ROMACS_DUMPBIN"]
fn every_windows_dispatch_is_bounded() {
    let binary = std::env::var("ROMACS_DISPATCH_BINARY").unwrap_or_else(|_| std::env::current_exe().expect("this test's binary").display().to_string());
    let (functions, image) = read_binary(&binary).unwrap_or_else(|e| panic!("{binary}: {e}"));
    let report = verify(&functions, layout(), Some(&image)).unwrap_or_else(|e| panic!("{binary}: {e}"));
    println!("{binary}: {} engine functions; frames kept by calls (caller -> callee, bytes):", functions.len());
    for (a, b, f) in &report.kept { println!("  {a} -> {b}: {f}"); }
    println!("indirect calls taken as native code's (not dispatching): {}", report.assumed.join(", "));
    println!("cut from the cycles (FLOORED, ONCE_EDGES): {}; a path crossing them keeps at most {} bytes", report.floored.join(", "), report.crossing);
    println!("most kept between two checked ticks {} bytes; largest dispatching frame {}; driver {}; bounded self-calls {}; bound (POLL_TICKS + 1) x {} + {} + {} + {} = {} of {} bytes",
        report.per_tick, report.running, report.driving, report.recursion, report.per_tick, report.running, report.driving, report.recursion, report.bound, report.room);
}

/// A listing as dumpbin writes one: functions LABEL followed by `  ADDRESS: mnemonic operands`.
#[cfg(test)]
fn listing(functions: &[(&str, &[&str])], summary: bool) -> String {
    let mut out = String::from("Dump of file x.exe\n\nFile Type: EXECUTABLE IMAGE\n\n");
    for (label, lines) in functions {
        out.push_str(label);
        out.push_str(":\n");
        for l in *lines { out.push_str("  "); out.push_str(l); out.push('\n'); }
        out.push('\n');
    }
    if summary { out.push_str("  Summary\n\n        1000 .text\n"); }
    out
}

#[cfg(test)]
fn fixture_layout() -> Layout {
    Layout { slots: [0, 0x20], budget: 0x488, poll_ticks: 512, room: 128 * 1024 }
}

/// The typed handlers the reading requires, as fixture functions that dispatch by a jump.
#[cfg(test)]
fn handlers() -> Vec<(String, Vec<String>)> {
    super::super::audited::TYPED_HANDLERS.iter().enumerate().map(|(i, (name, _))| {
        (format!("romacs_vm::threaded::{name}"), vec![format!("{:016X}: mov         rax,qword ptr [r8+20h]", 0x1_4000_0000u64 + 0x1000 * i as u64), format!("{:016X}: jmp         rax", 0x1_4000_0004u64 + 0x1000 * i as u64)])
    }).collect()
}

/// A small engine: the typed handlers, a poll that resets and returns, and
/// EXTRA's functions, each with the frame its unwind information gives;
/// read as `read_binary` reads a program.
#[cfg(test)]
fn engine(extra: &[(&str, &[&str], u64)]) -> Result<Report, String> {
    let h = handlers();
    let mut all: Vec<(&str, Vec<&str>)> = h.iter().map(|(n, l)| (n.as_str(), l.iter().map(String::as_str).collect())).collect();
    all.push(("romacs_vm::threaded::poll::poll_resume", vec!["0000000150000000: mov         qword ptr [rcx+488h],200h", "0000000150000007: ret"]));
    all.extend(extra.iter().map(|(n, l, _)| (*n, l.to_vec())));
    let text: Vec<(&str, &[&str])> = all.iter().map(|(n, l)| (*n, l.as_slice())).collect();
    let unwind: BTreeMap<u64, Unwind> = extra.iter().map(|(_, l, b)| (u64::from_str_radix(&l[0][..16], 16).expect("an address"), Unwind { bytes: *b, frame_pointer: false })).collect();
    verify(&translate(&read_listing(listing(&text, true).as_bytes())?, &unwind)?, fixture_layout(), None)
}

/// A call that keeps a frame, to a function that spends a checked tick
/// before it dispatches: bounded, the frame the unwind table's.
#[test]
fn a_kept_frame_with_a_tick_is_bounded() {
    let report = engine(&[
        ("romacs_vm::threaded::calls::caller", &[
            "0000000160000000: push        rbx",
            "0000000160000001: sub         rsp,20h",
            "0000000160000005: call        0000000160001000",
            "000000016000000A: add         rsp,20h",
            "000000016000000E: pop         rbx",
            "000000016000000F: ret",
            "0000000160000010: jmp         qword ptr [r8+20h]",
        ], 48),
        ("romacs_vm::threaded::calls::callee", &[
            "0000000160001000: dec         qword ptr [rcx+488h]",
            "0000000160001007: js          0000000160001010",
            "0000000160001009: mov         rax,qword ptr [r8+20h]",
            "000000016000100D: jmp         rax",
            "0000000160001010: jmp         0000000150000000",
        ], 8),
    ]).expect("bounded");
    assert_eq!(report.kept, vec![("calls::caller".into(), "calls::callee".into(), 48)]);
    assert_eq!(report.per_tick, 48);
    assert_eq!(report.bound, 513 * 48 + 48);
}

/// The tick as LLVM also writes it: loaded, lowered, stored back, tested.
#[test]
fn a_tick_loaded_lowered_stored_and_tested_is_read() {
    let code: Code = vec![(0, "mov 0x488(%rcx),%rax".into()), (4, "dec %rax".into()), (7, "mov %rax,0x488(%rcx)".into()), (0xb, "test %rax,%rax".into()), (0xe, "js 10".into()), (0x10, "ret".into())];
    let none = BTreeSet::new();
    assert_eq!(ticks(&code, 0x488, &none, None), [2].into_iter().collect());
    let flagged: Code = vec![(0, "mov 0x488(%rcx),%rax".into()), (4, "dec %rax".into()), (7, "mov %rax,0x488(%rcx)".into()), (0xb, "js d".into()), (0xd, "ret".into())];
    assert_eq!(ticks(&flagged, 0x488, &none, None), [2].into_iter().collect(), "the flags of the lowering itself");
    let old: Code = vec![(0, "mov 0x488(%rcx),%rax".into()), (4, "lea -0x1(%rax),%rdx".into()), (8, "mov %rdx,0x488(%rcx)".into()), (0xc, "test %rax,%rax".into()), (0xf, "jle 11".into()), (0x11, "ret".into())];
    assert_eq!(ticks(&old, 0x488, &none, None), [2].into_iter().collect(), "the old value tested");
    let unchecked: Code = vec![(0, "mov 0x488(%rcx),%rax".into()), (4, "dec %rax".into()), (7, "mov %rax,0x488(%rcx)".into()), (0xb, "xor %eax,%eax".into()), (0xd, "js 20".into()), (0xf, "ret".into())];
    assert!(ticks(&unchecked, 0x488, &none, None).is_empty(), "flags another instruction set");
    let nowhere: Code = vec![(0, "dec 0x488(%rcx)".into()), (7, "js 9".into()), (9, "jmp *0x20(%r8)".into())];
    assert!(ticks(&nowhere, 0x488, &none, None).is_empty(), "a branch that leads to no poll and no return");
    let other: Code = vec![(0, "mov 0x488(%rdx),%rax".into()), (4, "dec %rax".into()), (7, "mov %rax,0x488(%rdx)".into()), (0xb, "test %rax,%rax".into()), (0xe, "js 20".into())];
    assert!(ticks(&other, 0x488, &none, None).is_empty(), "a field at the offset of another struct is no tick");
    // Two ticks merged, as an optimized build wrote a closure's entry: an
    // unchecked `lea -0x1` stored, then `add $-2` stored and tested.
    let merged: Code = vec![(0, "mov %rcx,%rsi".into()), (3, "mov 0x488(%rsi),%rax".into()), (0xa, "lea -0x1(%rax),%rcx".into()), (0xe, "mov %rcx,0x488(%rsi)".into()), (0x15, "add $0xfffffffffffffffe,%rax".into()), (0x19, "mov %rax,0x488(%rsi)".into()), (0x20, "js 22".into()), (0x22, "ret".into())];
    assert_eq!(ticks(&merged, 0x488, &none, None), [5].into_iter().collect(), "a decrement by two, checked, is a tick");
    let up: Code = vec![(0, "mov 0x488(%rcx),%rax".into()), (4, "add $0x2,%rax".into()), (8, "mov %rax,0x488(%rcx)".into()), (0xc, "js e".into()), (0xe, "ret".into())];
    assert!(ticks(&up, 0x488, &none, None).is_empty(), "a raise is no tick");
}

/// Refused: a decrement nothing checks (as the port's first native-call
/// count was) is no tick, so the frame kept before it is unmetered (the
/// review's B1).
#[test]
fn an_unchecked_tick_does_not_meter() {
    let e = engine(&[
        ("romacs_vm::threaded::calls::caller", &["0000000160000000: sub         rsp,28h", "0000000160000004: call        0000000160001000", "0000000160000009: add         rsp,28h", "000000016000000D: ret", "000000016000000E: jmp         qword ptr [r8+20h]"], 48),
        ("romacs_vm::threaded::calls::callee", &["0000000160001000: call        0000000160002000", "0000000160001005: jmp         qword ptr [r8+20h]"], 40),
        ("romacs_vm::threaded::lend::count", &["0000000160002000: dec         qword ptr [rcx+488h]", "0000000160002007: ret"], 8),
    ]).unwrap_err();
    assert!(e.contains("unmetered"), "{e}");
}

/// Refused: a plain hand-over made a call through the slot.
#[test]
fn a_dispatch_by_a_call_through_the_slot_is_refused() {
    let e = engine(&[("romacs_vm::threaded::audited::t_bad", &["0000000160000000: sub         rsp,28h", "0000000160000004: call        qword ptr [r8+20h]", "0000000160000008: add         rsp,28h", "000000016000000C: ret"], 48)]).unwrap_err();
    assert!(e.contains("calls through a handler slot"), "{e}");
}

/// Refused: a kept frame and no tick before the next dispatch.
#[test]
fn a_kept_frame_with_no_tick_is_refused() {
    let e = engine(&[
        ("romacs_vm::threaded::calls::caller", &["0000000160000000: sub         rsp,28h", "0000000160000004: call        0000000160001000", "0000000160000009: add         rsp,28h", "000000016000000D: ret", "000000016000000E: jmp         qword ptr [r8+20h]"], 48),
        ("romacs_vm::threaded::calls::callee", &["0000000160001000: mov         rax,qword ptr [r8+20h]", "0000000160001004: jmp         rax"], 8),
    ]).unwrap_err();
    assert!(e.contains("unmetered"), "{e}");
}

/// A cycle through a function that checks the native floor: bounded by the
/// floor, one crossing of its edge counted, with the frames before and after
/// it to the ticks; refused once the check is gone.
#[test]
fn a_cycle_through_the_floor_is_bounded_by_it() {
    let leaf: &[&str] = &["0000000160000000: sub         rsp,58h", "0000000160000004: call        0000000160001000", "0000000160000009: add         rsp,58h", "000000016000000D: ret", "000000016000000E: jmp         qword ptr [r8+20h]"];
    let checked: &[&str] = &[
        "0000000160001000: sub         rsp,68h",
        "0000000160001004: mov         rax,rsp",
        "0000000160001007: cmp         rax,qword ptr [rcx+470h]",
        "000000016000100E: jb          0000000160001020",
        "0000000160001010: call        0000000160000000",
        "0000000160001015: add         rsp,68h",
        "0000000160001019: ret",
        "0000000160001020: add         rsp,68h",
        "0000000160001024: jmp         0000000160002000",
    ];
    let failure: &[&str] = &["0000000160002000: ret"];
    let report = engine(&[
        ("romacs_vm::threaded::primitives::leaf", leaf, 88),
        ("romacs_vm::threaded::slow_call::retry_call", checked, 112),
        ("romacs_vm::threaded::unwind::native_stack_failure", failure, 8),
    ]).expect("bounded by the floor");
    assert_eq!(report.floored, vec!["slow_call::retry_call".to_owned()]);
    assert_eq!((report.crossing, report.per_tick), (200, 200), "the leaf's frame on the edge and the retry's after it");
    let unchecked: Vec<&str> = checked.iter().copied().filter(|l| !l.contains("jmp         0000000160002000")).collect();
    let e = engine(&[
        ("romacs_vm::threaded::primitives::leaf", leaf, 88),
        ("romacs_vm::threaded::slow_call::retry_call", &unchecked, 112),
        ("romacs_vm::threaded::unwind::native_stack_failure", failure, 8),
    ]).unwrap_err();
    assert!(e.contains("never reaches unwind::native_stack_failure"), "{e}");
    let e = engine(&[
        ("romacs_vm::threaded::primitives::leaf", leaf, 88),
        ("romacs_vm::threaded::slow_call::other_call", checked, 112),
        ("romacs_vm::threaded::unwind::native_stack_failure", failure, 8),
    ]).unwrap_err();
    assert!(e.contains("unmetered"), "a floor check alone is not enough off the list: {e}");
}

/// A cycle through an edge of ONCE_EDGES: cut from the cycles, the edge
/// counted once in the bound, with what comes before and after it; the same
/// cycle by another edge is refused.
#[test]
fn a_cycle_through_an_edge_taken_once_is_counted_once() {
    let full: &[&str] = &["0000000160000000: sub         rsp,8h", "0000000160000004: call        0000000160001000", "0000000160000009: add         rsp,8h", "000000016000000D: ret", "000000016000000E: jmp         qword ptr [r8+20h]"];
    let resolve: &[&str] = &["0000000160001000: sub         rsp,18h", "0000000160001004: call        0000000160000000", "0000000160001009: add         rsp,18h", "000000016000100D: ret"];
    let report = engine(&[
        ("romacs_vm::threaded::calls::invoke_full", full, 16),
        ("romacs_vm::threaded::calls::resolve_entry", resolve, 32),
    ]).expect("bounded: the edge back is taken once");
    assert_eq!(report.floored, vec!["calls::resolve_entry -> calls::invoke_full (once)".to_owned()]);
    assert_eq!((report.crossing, report.per_tick), (64, 64), "16 to reach resolve_entry, 32 on the edge, 16 after it");
    let e = engine(&[
        ("romacs_vm::threaded::calls::invoke_full", full, 16),
        ("romacs_vm::threaded::calls::resolve_other", resolve, 32),
    ]).unwrap_err();
    assert!(e.contains("unmetered"), "{e}");
}

/// Refused: a dispatching function that calls itself keeps a frame each time.
#[test]
fn a_dispatcher_calling_itself_keeps_frames() {
    let e = engine(&[("romacs_vm::threaded::calls::again", &[
        "0000000160000000: sub         rsp,28h",
        "0000000160000004: test        rdx,rdx",
        "0000000160000007: je          0000000160000011",
        "0000000160000009: call        0000000160000000",
        "000000016000000E: add         rsp,28h",
        "0000000160000010: ret",
        "0000000160000011: jmp         qword ptr [r8+20h]",
    ], 48)]).unwrap_err();
    assert!(e.contains("unmetered"), "{e}");
}

/// Refused: a kept frame whose size the unwind table does not fix.
#[test]
fn a_kept_frame_with_a_frame_pointer_is_refused() {
    let h = handlers();
    let mut all: Vec<(&str, Vec<&str>)> = h.iter().map(|(n, l)| (n.as_str(), l.iter().map(String::as_str).collect())).collect();
    all.push(("romacs_vm::threaded::poll::poll_resume", vec!["0000000150000000: mov         qword ptr [rcx+488h],200h", "0000000150000007: ret"]));
    all.push(("romacs_vm::threaded::calls::caller", vec!["0000000160000000: push        rbp", "0000000160000001: mov         rbp,rsp", "0000000160000004: sub         rsp,rdx", "0000000160000007: call        0000000160001000", "000000016000000C: mov         rsp,rbp", "000000016000000F: pop         rbp", "0000000160000010: ret", "0000000160000011: jmp         qword ptr [r8+20h]"]));
    all.push(("romacs_vm::threaded::calls::callee", vec!["0000000160001000: dec         qword ptr [rcx+488h]", "0000000160001007: js          0000000160001010", "0000000160001009: jmp         qword ptr [r8+20h]", "0000000160001010: jmp         0000000150000000"]));
    let text: Vec<(&str, &[&str])> = all.iter().map(|(n, l)| (*n, l.as_slice())).collect();
    let unwind: BTreeMap<u64, Unwind> = [(0x1_6000_0000, Unwind { bytes: 16, frame_pointer: true })].into_iter().collect();
    let e = verify(&translate(&read_listing(listing(&text, true).as_bytes()).unwrap(), &unwind).unwrap(), fixture_layout(), None).unwrap_err();
    assert!(e.contains("size is not fixed"), "{e}");
    let fixed: Code = vec![(0, "push %rbp".into()), (1, "mov $0x1a28,%eax".into()), (6, "call 140001000".into()), (0xb, "sub %rax,%rsp".into())];
    assert!(!dynamic_stack(&fixed), "a large frame reserved by __chkstk is fixed");
}

/// Refused: metered, but over the room above the floor.
#[test]
fn a_kept_frame_over_the_room_is_refused() {
    let e = engine(&[
        ("romacs_vm::threaded::calls::caller", &["0000000160000000: sub         rsp,1000h", "0000000160000007: call        0000000160001000", "000000016000000C: add         rsp,1000h", "0000000160000013: ret", "0000000160000014: jmp         qword ptr [r8+20h]"], 0x1008),
        ("romacs_vm::threaded::calls::callee", &["0000000160001000: dec         qword ptr [rcx+488h]", "0000000160001007: js          0000000160001010", "0000000160001009: jmp         qword ptr [r8+20h]", "0000000160001010: jmp         0000000150000000"], 8),
    ]).unwrap_err();
    assert!(e.contains("may exceed the room"), "{e}");
}

/// A switch reached on two paths, one of which ticks: each path goes only to
/// the cases its index can pick, so the path that does not tick (index 1)
/// never reaches the dispatch (case 0), and nothing is unmetered.
#[test]
fn a_switch_goes_only_to_the_cases_its_index_picks() {
    // The table at 0x200: case 0 at 0x40 (a dispatch), case 1 at 0x50 (a return).
    let mut bytes = vec![0u8; 0x400];
    bytes[0x3c..0x40].copy_from_slice(&0x80u32.to_le_bytes());
    bytes[0x80 + 6..0x80 + 8].copy_from_slice(&1u16.to_le_bytes());
    bytes[0x80 + 20..0x80 + 22].copy_from_slice(&0u16.to_le_bytes());
    let section = 0x80 + 24;
    for (o, v) in [(8, 0x300u32), (12, 0), (16, 0x300), (20, 0)] { bytes[section + o..section + o + 4].copy_from_slice(&v.to_le_bytes()); }
    for (i, target) in [0x40i64, 0x50].into_iter().enumerate() { bytes[0x200 + 4 * i..0x204 + 4 * i].copy_from_slice(&i32::try_from(target - 0x200).unwrap().to_le_bytes()); }
    let path = std::env::temp_dir().join(format!("romacs-dispatch-switch-{}.exe", std::process::id()));
    std::fs::write(&path, &bytes).unwrap();
    let image = Image::read(&path.display().to_string(), 0);
    let _ = std::fs::remove_file(&path);
    let image = image.unwrap();
    let code: Code = vec![
        (0x0, "test %rax,%rax".into()), (0x3, "jne 20".into()),
        (0x5, "dec 0x488(%rcx)".into()), (0xc, "js 60".into()),
        (0x20, "lea 0x200(%rip),%r9".into()), (0x27, "movsxd (%r9,%rax,4),%rax".into()), (0x2b, "add %r9,%rax".into()), (0x2e, "jmp *%rax".into()),
        (0x40, "jmp *0x20(%r8)".into()), (0x50, "ret".into()), (0x60, "ret".into()),
    ];
    let index: BTreeMap<u64, usize> = code.iter().enumerate().map(|(i, (a, _))| (*a, i)).collect();
    let none = BTreeSet::new();
    let ticks = ticks(&code, 0x488, &none, None);
    assert_eq!(ticks, [2].into_iter().collect(), "the decrement, checked, leading to a return");
    let switch = |at: usize| at == 7;
    let (pre, post) = phases(&code, &index, &ticks, |_| false, switch, Some(&image));
    assert!(!pre[8] && post[8], "the dispatch only after the tick");
    assert!(pre[9], "the untick'd path goes to its own case");
    let (pre, _) = phases(&code, &index, &ticks, |_| false, switch, None);
    assert!(pre[8], "without the table, every instruction may follow the switch");
    assert_eq!(image.cases(0x200, 1, None, (0, 0x60)), Some(vec![(0, 0x40)]), "a table ends where the next begins");
}

/// The engine kept in a stack slot across a path a switch is on: the switch
/// goes only to its table's cases, so what it holds does not reach the
/// reload on the other path, and the tick after the reload is read; with
/// the table unread the switch may go anywhere and the tick is not.
#[test]
fn a_switch_does_not_reach_what_its_table_does_not_name() {
    let mut bytes = vec![0u8; 0x400];
    bytes[0x3c..0x40].copy_from_slice(&0x80u32.to_le_bytes());
    bytes[0x80 + 6..0x80 + 8].copy_from_slice(&1u16.to_le_bytes());
    let section = 0x80 + 24;
    for (o, v) in [(8, 0x300u32), (12, 0), (16, 0x300), (20, 0)] { bytes[section + o..section + o + 4].copy_from_slice(&v.to_le_bytes()); }
    bytes[0x200..0x204].copy_from_slice(&i32::try_from(0x50i64 - 0x200).unwrap().to_le_bytes());
    let path = std::env::temp_dir().join(format!("romacs-dispatch-spill-{}.exe", std::process::id()));
    std::fs::write(&path, &bytes).unwrap();
    let image = Image::read(&path.display().to_string(), 0);
    let _ = std::fs::remove_file(&path);
    let image = image.unwrap();
    let code: Code = vec![
        (0x0, "test %rdx,%rdx".into()), (0x3, "jne 30".into()),
        (0x5, "mov %rcx,0x50(%rsp)".into()), (0xa, "mov %rdx,%rcx".into()),
        (0x10, "mov 0x50(%rsp),%rcx".into()), (0x15, "dec 0x488(%rcx)".into()), (0x1c, "js 60".into()), (0x1e, "ret".into()),
        (0x30, "lea 0x200(%rip),%r9".into()), (0x37, "movsxd (%r9,%rax,4),%rax".into()), (0x3b, "add %r9,%rax".into()), (0x3e, "jmp *%rax".into()),
        (0x50, "ret".into()), (0x60, "ret".into()),
    ];
    let none = BTreeSet::new();
    assert_eq!(ticks(&code, 0x488, &none, Some(&image)), [5].into_iter().collect(), "the reload gives the engine back");
    assert!(ticks(&code, 0x488, &none, None).is_empty(), "a switch read as going anywhere meets the reload with no engine");
}

/// Two tables of one function, one after the other, each switched on with
/// its index unknown and no tick: the first is read only to the second, so
/// its path does not reach the dispatch that the second's entry, read as the
/// first's, would point to.
#[test]
fn a_table_is_read_only_to_the_next() {
    let mut bytes = vec![0u8; 0x400];
    bytes[0x3c..0x40].copy_from_slice(&0x80u32.to_le_bytes());
    bytes[0x80 + 6..0x80 + 8].copy_from_slice(&1u16.to_le_bytes());
    let section = 0x80 + 24;
    for (o, v) in [(8, 0x300u32), (12, 0), (16, 0x300), (20, 0)] { bytes[section + o..section + o + 4].copy_from_slice(&v.to_le_bytes()); }
    // The first's one case, 0x50; the second's, 0x44, or 0x40 read from the first.
    for (at, target) in [(0x200usize, 0x50i64), (0x204, 0x40)] { bytes[at..at + 4].copy_from_slice(&i32::try_from(target - 0x200).unwrap().to_le_bytes()); }
    let path = std::env::temp_dir().join(format!("romacs-dispatch-tables-{}.exe", std::process::id()));
    std::fs::write(&path, &bytes).unwrap();
    let image = Image::read(&path.display().to_string(), 0);
    let _ = std::fs::remove_file(&path);
    let image = image.unwrap();
    let code: Code = vec![
        (0x0, "test %rdx,%rdx".into()), (0x3, "jne 30".into()),
        (0x5, "lea 0x200(%rip),%r9".into()), (0xc, "movsxd (%r9,%rax,4),%rax".into()), (0x10, "add %r9,%rax".into()), (0x13, "jmp *%rax".into()),
        (0x30, "lea 0x204(%rip),%r10".into()), (0x37, "movsxd (%r10,%rcx,4),%rcx".into()), (0x3b, "add %r10,%rcx".into()), (0x3e, "jmp *%rcx".into()),
        (0x40, "jmp *0x20(%r8)".into()), (0x44, "ret".into()), (0x50, "ret".into()),
    ];
    let index: BTreeMap<u64, usize> = code.iter().enumerate().map(|(i, (a, _))| (*a, i)).collect();
    let switch = |at: usize| at == 5 || at == 9;
    let (pre, _) = phases(&code, &index, &BTreeSet::new(), |_| false, switch, Some(&image));
    assert!(!pre[10] && pre[11] && pre[12], "each table goes to its own case alone");
    let (pre, _) = phases(&code, &index, &BTreeSet::new(), |_| false, switch, None);
    assert!(pre[10], "without the tables, every instruction may follow a switch");
}

/// A handler that hands on by a jump through a pointer it loads (a kernel's
/// entry from the cold table), or copies first, dispatches; one through a
/// switch's table of its own cases does not.
#[test]
fn a_jump_through_a_loaded_pointer_dispatches() {
    let code: Code = vec![(0, "mov 0x28(%rcx,%rsi,1),%r9".into()), (5, "mov %rax,%rcx".into()), (8, "jmp *%r9".into())];
    assert!(!switch_jump(&code, 2));
    let copied: Code = vec![(0, "mov 0x28(%rcx),%r9".into()), (4, "mov %r9,%r10".into()), (7, "jmp *%r10".into())];
    assert!(!switch_jump(&copied, 2));
    let switch: Code = vec![(0, "lea 0x0(%rip),%rax".into()), (7, "movslq (%rax,%rcx,4),%rcx".into()), (0xb, "add %rax,%rcx".into()), (0xe, "jmp *%rcx".into())];
    assert!(switch_jump(&switch, 3));
    let after: Code = vec![(0, "lea 0x0(%rip),%rax".into()), (7, "movslq (%rax,%rcx,4),%rcx".into()), (0xb, "add %rax,%rcx".into()), (0xe, "jmp *%rcx".into()), (0x10, "mov 0x20(%r8),%rcx".into()), (0x14, "jmp *%rcx".into())];
    assert!(!switch_jump(&after, 5), "a jump through a pointer just loaded, after a switch, dispatches");
}

/// Refused: an indirect call no list says reaches native code alone, which
/// may reach a handler and keep the caller's frame.
#[test]
fn an_unlisted_indirect_call_is_refused() {
    let e = engine(&[("romacs_vm::threaded::calls::through", &["0000000160000000: sub         rsp,28h", "0000000160000004: call        qword ptr [rax+10h]", "0000000160000008: add         rsp,28h", "000000016000000C: ret"], 48)]).unwrap_err();
    assert!(e.contains("INDIRECT_NATIVE") && e.contains("calls::through"), "{e}");
}

/// Refused: a listing with no PDB's names (no engine), another file type, a
/// listing cut short, a branch whose target does not resolve, a call of a
/// function the PDB does not name.
#[test]
fn what_cannot_be_read_is_refused() {
    let text = listing(&[("_RNvCs1_7unknown", &["0000000140000000: ret"])], true);
    assert!(read_listing(text.as_bytes()).unwrap_err().contains("no function of the engine"));
    let object = "Dump of file x.obj\n\nFile Type: COFF OBJECT\n\n  0000000000000000: ret\n";
    assert!(read_listing(object.as_bytes()).unwrap_err().contains("not an executable image"));
    let short = listing(&[("romacs_vm::threaded::calls::f", &["0000000140000000: ret"])], false);
    assert!(read_listing(short.as_bytes()).unwrap_err().contains("before its summary"));
    let unresolved = listing(&[("romacs_vm::threaded::calls::f", &["0000000140000000: call        _ZN7missing4name17h0123456789abcdefE"])], true);
    let e = translate(&read_listing(unresolved.as_bytes()).unwrap(), &BTreeMap::new()).unwrap_err();
    assert!(e.contains("not resolved"), "{e}");
    let unnamed = listing(&[("romacs_vm::threaded::calls::f", &["0000000140000000: call        0000000141234560", "0000000140000005: ret"])], true);
    let e = translate(&read_listing(unnamed.as_bytes()).unwrap(), &BTreeMap::new()).unwrap_err();
    assert!(e.contains("no function the PDB names"), "{e}");
    let undecoded = listing(&[("romacs_vm::threaded::calls::f", &["0000000140000000: ???", "0000000140000001: ret"])], true);
    let e = translate(&read_listing(undecoded.as_bytes()).unwrap(), &BTreeMap::new()).unwrap_err();
    assert!(e.contains("could not decode"), "{e}");
    let two = listing(&[("romacs_vm::threaded::calls::f", &["0000000140000000: ret", "0000000140000001: push        rbx", "0000000140000002: pop         rbx", "0000000140000003: ret"])], true);
    let inside: BTreeMap<u64, Unwind> = [(0x1_4000_0000, Unwind { bytes: 8, frame_pointer: false }), (0x1_4000_0001, Unwind { bytes: 16, frame_pointer: false })].into_iter().collect();
    let e = translate(&read_listing(two.as_bytes()).unwrap(), &inside).unwrap_err();
    assert!(e.contains("begins inside it"), "{e}");
    let cleanup = listing(&[("romacs_vm::threaded::calls::f", &["0000000140000000: ret", "0000000140000001: mov         qword ptr [rsp+10h],rdx", "0000000140000006: push        rbp", "0000000140000007: pop         rbp", "0000000140000008: ret"])], true);
    let pieces = translate(&read_listing(cleanup.as_bytes()).unwrap(), &inside).unwrap();
    assert_eq!(pieces.iter().map(|(n, a, _, u)| (n.as_str(), *a, u.bytes)).collect::<Vec<_>>(), [("calls::f", 0x1_4000_0000, 8), ("calls::f::{funclet@140000001}", 0x1_4000_0001, 16)]);
    let framed = listing(&[("romacs_vm::threaded::calls::f", &["0000000140000000: push        rbx", "0000000140000001: pop         rbx", "0000000140000002: ret"])], true);
    let e = translate(&read_listing(framed.as_bytes()).unwrap(), &BTreeMap::new()).unwrap_err();
    assert!(e.contains("no unwind entry"), "{e}");
}

/// Two generic copies under one label: a call of either by its address
/// resolves, a call by the label (which names neither) does not.
#[test]
fn a_label_two_functions_share_names_neither() {
    let copies = |call: &'static str| listing(&[
        ("core::ptr::drop_in_place<enum2$<romacs_vm::prim::Step> >", &["0000000140000000: ret"]),
        ("core::ptr::drop_in_place<enum2$<romacs_vm::prim::Step> >", &["0000000140000010: ret"]),
        ("romacs_vm::threaded::calls::f", &[call, "0000000140000105: ret"]),
    ], true);
    let by_address = read_listing(copies("0000000140000100: call        0000000140000000").as_bytes()).unwrap();
    assert!(translate(&by_address, &BTreeMap::new()).is_ok());
    let by_label = read_listing(copies("0000000140000100: call        core::ptr::drop_in_place<enum2$<romacs_vm::prim::Step> >").as_bytes()).unwrap();
    assert!(translate(&by_label, &BTreeMap::new()).unwrap_err().contains("not resolved"));
}

/// The unwind table as dumpbin writes it: frames from its codes, a chained
/// part no function's start.
#[test]
fn frames_are_read_from_the_unwind_table() {
    let text = "File Type: EXECUTABLE IMAGE\n\nFunction Table (2)\n\n           Begin    End      Info      Function Name\n\n  00000000 00001000 000010E3 03C3BFC0\n    Unwind version: 1\n    Unwind flags: None\n    Size of prologue: 0x06\n    Count of codes: 3\n    Unwind codes:\n      06: ALLOC_SMALL, size=0x48\n      02: PUSH_NONVOL, register=rdi\n      01: PUSH_NONVOL, register=rsi\n\n  0000000C 00002000 00002100 03C3BFCC\n    Unwind version: 1\n    Unwind flags: CHAININFO\n    Unwind codes:\n      04: SET_FPREG, register=rbp, offset=0x40\n";
    let frames = read_unwind(text.as_bytes(), 0x1_4000_0000).unwrap();
    assert_eq!(frames.get(&0x1_4000_1000), Some(&Unwind { bytes: 8 + 0x48 + 16, frame_pointer: false }));
    assert!(!frames.contains_key(&0x1_4000_2000), "a chained part is no function's start");
}

/// Refused: a file that is no program with a PDB (dumpbin finds none).
#[test]
fn a_file_that_is_no_program_is_refused() {
    let bad = std::env::temp_dir().join(format!("romacs-dispatch-{}.exe", std::process::id()));
    std::fs::write(&bad, b"not a program").unwrap();
    let e = read_binary(&bad.display().to_string());
    let _ = std::fs::remove_file(&bad);
    assert!(e.is_err(), "a file that is no program with a PDB is refused");
}

/// dumpbin's answers about a program's PDB, as it wrote them: only its own,
/// found, is taken.
#[test]
fn only_the_programs_own_pdb_is_taken() {
    let found = "File Type: EXECUTABLE IMAGE\n  PDB file found at 'C:\\t\\romacs_vm_gui.pdb'.\n\n  Summary";
    let missing = "File Type: EXECUTABLE IMAGE\n  PDB file 'C:\\t\\romacs_mcp.pdb' checked.  (File not found)\n  PDB file 'C:\\WINDOWS\\romacs_mcp.pdb' checked.  (File not found)\n\n  Summary";
    let foreign = "File Type: EXECUTABLE IMAGE\n  PDB file 'C:\\t\\romacs_mcp.pdb' checked.  (PDB signature mismatch)\n  PDB file 'C:\\WINDOWS\\romacs_mcp.pdb' checked.  (File not found)\n\n  Summary";
    assert!(own_pdb(found).is_ok());
    assert!(own_pdb(missing).is_err());
    assert!(own_pdb(foreign).is_err());
}

/// Names as dumpbin labels them: mangled, with LLVM's suffix, or plain.
#[test]
fn labels_are_read_as_paths() {
    assert_eq!(demangle("_ZN9romacs_vm8threaded4poll11poll_resume17h35c2d05b34ccbf8eE"), "romacs_vm::threaded::poll::poll_resume");
    assert_eq!(demangle("_ZN9romacs_vm8threaded12continuation7t2_call17h1ae9ecd54d692f70E.llvm.149"), "romacs_vm::threaded::continuation::t2_call");
    assert_eq!(demangle("_ZN9romacs_vm8threaded4lend6Nested3run28_$u7b$$u7b$closure$u7d$$u7d$17h0123456789abcdefE"), "romacs_vm::threaded::lend::Nested::run::{{closure}}");
    assert_eq!(demangle("romacs_vm::threaded::calls::direct_generic"), "romacs_vm::threaded::calls::direct_generic");
    assert_eq!(operand("qword ptr [rdx+30h]").as_deref(), Some("0x30(%rdx)"));
    assert_eq!(operand("[rsp+rcx*8-10h]").as_deref(), Some("-0x10(%rsp,%rcx,8)"));
    assert_eq!(operand("qword ptr [_ZN3foo17h0123456789abcdefE]").as_deref(), Some("0x0(%rip)"));
    assert_eq!(operand("0FFFFFFFFFFFFFFFFh").as_deref(), Some("$0xffffffffffffffff"));
}
