//! A hook run natively, in GNU run_hook_with_args's order (eval.c:2829):
//! each member of the hook's value in turn, the default value's members at
//! a `t'. A built-in member whose definition, and its Lisp helpers', are
//! still the world's own (`romacs--written-p' nil) runs here when its
//! native twin can answer for it; a twin declines whenever the Lisp would
//! do anything at all, and every other member is called in Lisp in its
//! place. Lisp chooses (the hook's members), Rust carries out.
use super::*;
use crate::insdel::Typing;

// Registers of a walk between Lisp members:
//   [HOOK, TAIL, RESUME, IN-DEFAULT]
// TAIL is what is left of the list being walked; while IN-DEFAULT, the
// default value's list after a `t', with RESUME the rest of the hook's own
// list to go on with after it.
const HOOK: usize = 0;
const TAIL: usize = 1;
const RESUME: usize = 2;
const IN_DEFAULT: usize = 3;

/// Run HOOK's members with no arguments, as `run-hooks' does.
pub(crate) fn run_hook(cx: &mut Leaf<'_>, hook: Value) -> Next {
    let value = cx.variable_value(hook)?.unwrap_or(Value::NIL);
    if value == Value::NIL { return Ok(Step::Done(Value::NIL)); }
    // A function as the whole value: `run-hooks' itself calls it.
    if !member_list(cx, value) {
        let f = cx.typing_symbol(Typing::RunHooks);
        let args = cx.step_vec(&[hook]);
        return Ok(Step::Call { f, args, then: walked_done, saved: Vec::new() });
    }
    let saved = cx.step_vec(&[hook, value, Value::NIL, Value::NIL]);
    walk(cx, saved)
}

/// Whether VALUE is a list of members, not a lambda form called as one.
fn member_list(cx: &mut Leaf<'_>, value: Value) -> bool {
    let Some((head, _)) = cx.pair(value) else { return false };
    head != cx.typing_symbol(Typing::Lambda) && head != cx.typing_symbol(Typing::Closure)
}

fn walk(cx: &mut Leaf<'_>, mut saved: Vec<Value>) -> Next {
    loop {
        let Some((member, rest)) = cx.pair(saved[TAIL]) else {
            if saved[IN_DEFAULT] != Value::NIL {
                saved[TAIL] = saved[RESUME];
                saved[RESUME] = Value::NIL;
                saved[IN_DEFAULT] = Value::NIL;
                continue;
            }
            return Ok(Step::Done(Value::NIL));
        };
        // A member called in Lisp leaves TAIL at its cons: as GNU's walk,
        // the next one is that cons's cdr once the call returns (`walked').
        if member == Value::TRUE {
            // A `t' in the default list itself is skipped.
            if saved[IN_DEFAULT] != Value::NIL { saved[TAIL] = rest; continue; }
            let Some(global) = super::vars::default_value(cx, saved[HOOK])? else {
                return Err(Fault::VoidVariable(saved[HOOK]));
            };
            if member_list(cx, global) {
                saved[RESUME] = rest;
                saved[TAIL] = global;
                saved[IN_DEFAULT] = Value::TRUE;
                continue;
            }
            if global != Value::NIL {
                return Ok(Step::Call { f: global, args: Vec::new(), then: walked, saved });
            }
            saved[TAIL] = rest;
            continue;
        }
        if !twin(cx, member)? {
            return Ok(Step::Call { f: member, args: Vec::new(), then: walked, saved });
        }
        saved[TAIL] = rest;
    }
}

fn walked(cx: &mut Leaf<'_>, _: Value, saved: &[Value]) -> Next {
    let mut saved = cx.step_vec(saved);
    saved[TAIL] = cx.pair(saved[TAIL]).map_or(Value::NIL, |(_, rest)| rest);
    walk(cx, saved)
}

fn walked_done(_: &mut Leaf<'_>, _: Value, _: &[Value]) -> Next {
    Ok(Step::Done(Value::NIL))
}

/// Whether MEMBER's native twin answered for it: true when the member, as
/// its Lisp would, does nothing now.
fn twin(cx: &mut Leaf<'_>, member: Value) -> std::result::Result<bool, Fault> {
    type Idle = fn(&mut Leaf<'_>) -> std::result::Result<bool, Fault>;
    let twins: [(Typing, &[Typing], Idle); 4] = [
        (Typing::ElectricIndentPostSelfInsertFunction, &[Typing::ElectricAfterCharPos], electric_indent_idle),
        (Typing::BlinkParenPostSelfInsertFunction, &[], blink_paren_idle),
        (Typing::ElectricPairPostSelfInsertFunction,
         &[Typing::ElectricPairPsif1, Typing::ElectricPairSyntaxInfo, Typing::ElectricAfterCharPos, Typing::UseRegionP],
         electric_pair_idle),
        (Typing::ElectricPairOpenNewlineBetweenPairsPsif, &[], open_newline_idle),
    ];
    for (name, helpers, idle) in twins {
        if member != cx.typing_symbol(name) { continue; }
        for &symbol in std::iter::once(&name).chain(helpers.iter()) {
            if !cx.typing_function_own(symbol) { return Ok(false); }
        }
        return idle(cx);
    }
    Ok(false)
}

fn value_of(cx: &mut Leaf<'_>, name: Typing) -> std::result::Result<Option<Value>, Fault> {
    let symbol = cx.typing_symbol(name);
    cx.variable_value(symbol)
}

/// `memq' of ITEM in LIST: None for a list too long or not proper.
fn memq(cx: &Leaf<'_>, item: Value, mut list: Value) -> Option<bool> {
    for _ in 0..4096 {
        if list == Value::NIL { return Some(false); }
        let (head, rest) = cx.pair(list)?;
        if head == item { return Some(true); }
        list = rest;
    }
    None
}

/// electric.el `electric-indent-post-self-insert-function' indents only
/// with the mode on and an indenting answer: from
/// `electric-indent-functions' (none here) or the character's membership
/// of `electric-indent-chars'.
fn electric_indent_idle(cx: &mut Leaf<'_>) -> std::result::Result<bool, Fault> {
    let Some(mode) = value_of(cx, Typing::ElectricIndentMode)? else { return Ok(false) };
    if mode == Value::NIL { return Ok(true); }
    let (Some(functions), Some(event), Some(chars)) = (
        value_of(cx, Typing::ElectricIndentFunctions)?,
        value_of(cx, Typing::LastCommandEvent)?,
        value_of(cx, Typing::ElectricIndentChars)?,
    ) else { return Ok(false) };
    if functions != Value::NIL { return Ok(false); }
    Ok(memq(cx, event, chars) == Some(false))
}

/// simple.el `blink-paren-post-self-insert-function' blinks only after a
/// character of close or paired-delimiter syntax.
fn blink_paren_idle(cx: &mut Leaf<'_>) -> std::result::Result<bool, Fault> {
    let Some(event) = value_of(cx, Typing::LastCommandEvent)? else { return Ok(false) };
    if !is_character(event) { return Ok(false); }
    let syntax = cx.char_syntax(event)?.integer_value();
    Ok(!matches!(syntax, Some(c) if c == ')' as i64 || c == '$' as i64))
}

/// elec-pair.el `electric-pair-post-self-insert-function' pairs, skips or
/// wraps only where `electric-pair-syntax-info' answers: never for a
/// character of no delimiter syntax in either table, in no pair of
/// `electric-pair-pairs' or `electric-pair-text-pairs'.
fn electric_pair_idle(cx: &mut Leaf<'_>) -> std::result::Result<bool, Fault> {
    let Some(event) = value_of(cx, Typing::LastCommandEvent)? else { return Ok(false) };
    if !is_character(event) { return Ok(false); }
    let delimiter = |c: Option<i64>| matches!(c, Some(c) if [b'"', b'(', b')', b'$'].iter().any(|&d| c == d as i64));
    if delimiter(cx.char_syntax(event)?.integer_value()) { return Ok(false); }
    let Some(text_table) = value_of(cx, Typing::ElectricPairTextSyntaxTable)? else { return Ok(false) };
    if !matches!(cx.kind(text_table), Kind::CharTable | Kind::SyntaxTable)
        || cx.char_table_subtype(text_table)? != cx.typing_symbol(Typing::SyntaxTable) {
        return Ok(false);
    }
    if delimiter(cx.char_syntax_with(text_table, event)?.integer_value()) { return Ok(false); }
    for name in [Typing::ElectricPairPairs, Typing::ElectricPairTextPairs] {
        let Some(mut pairs) = value_of(cx, name)? else { return Ok(false) };
        let mut proper = false;
        for _ in 0..4096 {
            if pairs == Value::NIL { proper = true; break; }
            let Some((pair, rest)) = cx.pair(pairs) else { break };
            let Some((open, close)) = cx.pair(pair) else { return Ok(false) };
            if open == event || close == event || matches!(cx.kind(open), Kind::String | Kind::Bytes) { return Ok(false); }
            pairs = rest;
        }
        if !proper { return Ok(false); }
    }
    Ok(true)
}

/// elec-pair.el `electric-pair-open-newline-between-pairs-psif' acts only
/// on a newline, with the option on (t or nil here; a function is Lisp's).
fn open_newline_idle(cx: &mut Leaf<'_>) -> std::result::Result<bool, Fault> {
    let Some(option) = value_of(cx, Typing::ElectricPairOpenNewlineBetweenPairs)? else { return Ok(false) };
    if option == Value::NIL { return Ok(true); }
    if option != Value::TRUE { return Ok(false); }
    let Some(event) = value_of(cx, Typing::LastCommandEvent)? else { return Ok(false) };
    Ok(event.integer_value() != Some('\n' as i64))
}

fn is_character(v: Value) -> bool {
    v.integer_value().is_some_and(|c| (0..=crate::lstring::MAX_CHAR as i64).contains(&c))
}
