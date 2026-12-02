//! GNU src/keyboard.c and src/macros.c: the command loop, its key reader,
//! the `read-event' family and keyboard macros.
//!
//! Tier: T2 (PRIMITIVE-DOCTRINE section 3), like prims/minibuf.rs. The
//! command loop's step (`command_loop_1`), its prologue and the key reader
//! (`read_key_sequence`, `read_char`) are Rust (`crate::command_loop`):
//! reading primitives (`Body::Reader`) that call the Lisp they keep (the
//! hooks, `command-execute`, input methods, filters). The shells around
//! them (the host's command, `command_loop_2`, the recursive edit) and
//! keyboard macros are lisp/vm/keyboard.el, the "Lisp half": each of those
//! entry points below enters it with one `Step::Call`. The VM's prelude
//! installs it; a bare `Vm::new()` that skipped the prelude installs it on
//! first use. This command's keys
//! (`this-command-keys` and its siblings) are the input stream's. The Rust
//! half also keeps `recent-keys` recording and `ding`.
use super::*;

/// The Lisp half, evaluated once per VM from the runtime tree, with the
/// prelude or else on first use, with minibuf.c's (prims/minibuf.rs), whose recursive edit is this
/// command loop. window.c's change functions, which the loop's redisplays
/// run, are the prelude's (prims/mod.rs `PRELUDES`): a session that reads
/// no key has them too, as GNU's are C.
const LISP_HALF: [&str; 3] = ["vm/hooks.el", "vm/keyboard.el", "vm/minibuf.el"];

/// Call HELPER of the Lisp half with ARGS, installing the half first.
pub(crate) fn enter(cx: &mut Leaf<'_>, helper: &str, args: Vec<Value>) -> Next {
    let f = cx.intern(helper);
    if cx.symbol_function(f)? != Value::NIL {
        return Ok(Step::Call { f, args, then: done, saved: vec![] });
    }
    let saved = std::iter::once(f).chain(args).collect();
    install(cx, installed, saved)
}

/// Evaluate the Lisp half, then continue with THEN and SAVED.
pub(crate) fn install(cx: &mut Leaf<'_>, then: Then, saved: Vec<Value>) -> Next {
    let form = half_form(cx)?;
    let eval = cx.intern("eval");
    Ok(Step::Call { f: eval, args: vec![form, Value::TRUE], then, saved })
}

/// The Lisp half as one `progn' form, for `eval'.
fn half_form(cx: &mut Leaf<'_>) -> std::result::Result<Value, Fault> {
    let mut forms = Value::NIL;
    for half in LISP_HALF.iter().rev() {
        let form = super::lisp_half(cx, half)?;
        forms = cx.cons(form, forms);
    }
    let progn = cx.intern("progn");
    Ok(cx.cons(progn, forms))
}

/// The Lisp half as one form, for the key reader to evaluate on first use
/// in a VM that skipped the prelude.
pub(crate) fn lisp_half_form(vm: &mut crate::Vm) -> std::result::Result<Value, Fault> {
    half_form(&mut Leaf::new(vm))
}

/// Whether the Lisp half is installed in this VM.
pub(crate) fn is_installed(cx: &mut Leaf<'_>) -> std::result::Result<bool, Fault> {
    let probe = cx.intern("romacs--recursive-edit-1");
    Ok(cx.symbol_function(probe)? != Value::NIL)
}

/// After the one-time install, enter the helper.
fn installed(_: &mut Leaf<'_>, _: Value, saved: &[Value]) -> Next {
    Ok(Step::Call { f: saved[0], args: saved[1..].to_vec(), then: done, saved: vec![] })
}

/// character.c char_resolve_modifier_mask.
pub(crate) fn resolve_modifier_mask(mut c: i64) -> i64 {
    const CHAR_SHIFT: i64 = 0x200_0000;
    const CHAR_CTL: i64 = 0x400_0000;
    const MODIFIER_MASK: i64 = 0xfc0_0000;
    if c & !MODIFIER_MASK >= 0x80 {
        return c;
    }
    if c & CHAR_SHIFT != 0 {
        let low = c & 0o377;
        if (b'A' as i64..=b'Z' as i64).contains(&low) {
            c &= !CHAR_SHIFT;
        } else if (b'a' as i64..=b'z' as i64).contains(&low) {
            c = (c & !CHAR_SHIFT) - (b'a' - b'A') as i64;
        } else if c & !MODIFIER_MASK <= 0x20 {
            c &= !CHAR_SHIFT;
        }
    }
    if c & CHAR_CTL != 0 {
        if c & 0o377 == b' ' as i64 {
            c &= !0o177 & !CHAR_CTL;
        } else if c & 0o377 == b'?' as i64 {
            c = 0o177 | (c & !0o177 & !CHAR_CTL);
        } else if (0o101..=0o132).contains(&(c & 0o137)) || (0o100..=0o137).contains(&(c & 0o177)) {
            c &= 0o37 | (!0o177 & !CHAR_CTL);
        }
    }
    c
}

fn done(_: &mut Leaf<'_>, value: Value, _: &[Value]) -> Next {
    Ok(Step::Done(value))
}

defsubr! { name = "execute-kbd-macro", gnu = "macros.c:276", effect = Global,
fn execute_kbd_macro(cx, macro_: Value; optional count: Value, loopfunc: Value) -> Step {
    enter(cx, "romacs--execute-kbd-macro", vec![macro_, count, loopfunc])
}}

defsubr! { name = "recursive-edit", gnu = "keyboard.c:781", effect = Global,
fn recursive_edit(cx) -> Step { enter(cx, "romacs--recursive-edit", vec![]) }}

// command_loop_2 one command at a time, for an embedder's loop (the GUI):
// `romacs--host-command' of the Lisp half, which says what ran.
defsubr! { name = "romacs--run-host-command", gnu = "keyboard.c:1158", effect = Global,
fn run_host_command(cx) -> Step { enter(cx, "romacs--host-command", vec![]) }}

// command_loop_2 one command for an embedder with no host keyboard, whose
// keys it queued: `romacs--transport-command' of the Lisp half, which ends
// input at once where a read finds the queues empty.
defsubr! { name = "romacs--run-transport-command", gnu = "romacs:keyboard", effect = Global,
fn run_transport_command(cx) -> Step { enter(cx, "romacs--transport-command", vec![]) }}

// Non-nil when the parked caller's wait can end this idle command read.
defsubr! { name = "romacs--owner-idle-ready-p", gnu = "romacs:keyboard", effect = Global,
fn owner_idle_ready_p(cx) { Ok(if cx.owner_idle_ready() { Value::TRUE } else { Value::NIL }) }}

// Count a callback's no-catch error when another owner turn is parked.
defsubr! { name = "romacs--note-owner-callback-no-catch", gnu = "romacs:keyboard", effect = Global,
fn note_owner_callback_no_catch(cx) {
    cx.note_owner_callback_no_catch();
    Ok(Value::NIL)
}}

// Queue COMMAND and PREFIX after the extended-command prompt in a busy buffer.
// Return non-nil if the command was deferred.
defsubr! { name = "romacs--defer-extended-owner-command", gnu = "romacs:keyboard", effect = Global,
fn defer_extended_owner_command(cx, command: Value, prefix: Value) {
    Ok(if cx.defer_extended_owner_command(command, prefix) { Value::TRUE } else { Value::NIL })
}}

// read_char's special events (focus-in, focus-out), for an embedder's loop:
// `romacs--special-event' of the Lisp half runs the event's binding.
defsubr! { name = "romacs--run-special-event", gnu = "keyboard.c:3113", effect = Global,
fn run_special_event(cx, event: Value) -> Step { enter(cx, "romacs--special-event", vec![event]) }}

// cmd_error's default report: `romacs--command-error-default-function' of
// the Lisp half.
defsubr! { name = "command-error-default-function", gnu = "keyboard.c:1049", effect = Global,
fn command_error_default_function(cx, data: Value, context: Value, signal: Value) -> Step {
    enter(cx, "romacs--command-error-default-function", vec![data, context, signal])
}}

defsubr! { name = "top-level", gnu = "keyboard.c:1199", effect = Global,
fn top_level(cx) -> Step { enter(cx, "romacs--top-level", vec![]) }}

defsubr! { name = "exit-recursive-edit", gnu = "keyboard.c:1223", effect = Global,
fn exit_recursive_edit(cx) -> Step { enter(cx, "romacs--exit-recursive-edit", vec![Value::NIL]) }}

defsubr! { name = "abort-recursive-edit", gnu = "keyboard.c:1234", effect = Global,
fn abort_recursive_edit(cx) -> Step { enter(cx, "romacs--exit-recursive-edit", vec![Value::TRUE]) }}

// Fread_key_sequence: the keys read (crate::command_loop), as
// make_event_array gives them. DISABLE-TEXT-CONVERSION has no Romacs meaning.
defsubr! { name = "read-key-sequence", gnu = "keyboard.c:11961", effect = Global,
fn read_key_sequence(call, prompt: Value; optional continue_echo: Value, dont_downcase_last: Value,
                     can_return_switch_frame: Value, cmd_loop: Value, disable_text_conversion: Value) -> Reader {
    crate::command_loop::read_key_sequence_vs(call, true)
}}

defsubr! { name = "read-key-sequence-vector", gnu = "keyboard.c:12022", effect = Global,
fn read_key_sequence_vector(call, prompt: Value; optional continue_echo: Value, dont_downcase_last: Value,
                            can_return_switch_frame: Value, cmd_loop: Value, disable_text_conversion: Value) -> Reader {
    crate::command_loop::read_key_sequence_vs(call, false)
}}

// One pass of keyboard.c command_loop_1 (crate::command_loop, step.rs):
// the keys read, or nil at the end of an executing keyboard macro.
defsubr! { name = "romacs--command-loop-step", gnu = "keyboard.c:1318", effect = Global,
fn command_loop_step(call) -> Reader { crate::command_loop::command_loop_step(call) }}

// command_loop_1's top, which a host runs after each command: no command
// running, the selected window's buffer current. Value: nil.
defsubr! { name = "romacs--command-loop-top", gnu = "keyboard.c:1363", effect = Global,
fn command_loop_top(cx) {
    cx.command_loop_top()?;
    Ok(Value::NIL)
}}

// The number of the input stream current on this mutator, which its steps
// and Lisp read (command-loop DESIGN §2.1; GNU's `current_kboard`).
defsubr! { name = "romacs--input-stream", gnu = "romacs:input-stream", effect = Reads,
fn input_stream(cx) {
    Value::integer(i64::try_from(cx.input_stream_current()).unwrap_or(i64::MAX)).map_err(Fault::Error)
}}

// A new input stream (command-loop DESIGN §2.1; GNU makes a KBOARD per
// terminal): its number, a fixnum. Signals while a read is in progress, a
// command step runs or a world is built (`Vm::input_stream_open`).
defsubr! { name = "romacs--input-stream-open", gnu = "romacs:input-stream", effect = Global,
fn input_stream_open(cx) {
    Value::integer(i64::try_from(cx.input_stream_open()?).unwrap_or(i64::MAX)).map_err(Fault::Error)
}}

// Make the input stream numbered ID current on this mutator: its steps and
// Lisp read that stream's command context. Value: the previous stream's
// number. Signals while a read is in progress, a command step runs or a
// world is built.
defsubr! { name = "romacs--input-stream-select", gnu = "romacs:input-stream", effect = Global,
fn input_stream_select(cx, id: Value) {
    let n = id.integer_value().and_then(|n| usize::try_from(n).ok()).ok_or_else(|| Fault::Wrong("natnump", id))?;
    Value::integer(i64::try_from(cx.input_stream_select(n)?).unwrap_or(i64::MAX)).map_err(Fault::Error)
}}

// command_loop_1's start as one turn, with a shell's ENTRY: nil, (error
// DATA) or `top-level' (crate::command_loop, turn.rs). Value: nil.
defsubr! { name = "romacs--command-loop-prologue", gnu = "keyboard.c:1323", effect = Global,
fn command_loop_prologue(call, entry: Value) -> Reader { crate::command_loop::command_loop_prologue(call) }}

// keyboard.c command_loop at depth 0, which batch startup enters after a
// throw to `top-level' (src/batch.rs): command_loop_2 reporting errors.
defsubr! { name = "romacs--run-command-loop", gnu = "keyboard.c:1113", effect = Global,
fn run_command_loop(cx) -> Step { enter(cx, "romacs--command-loop-2", vec![Value::TRUE]) }}

// The command loop's own read, also the corpus's (keyseq.rs):
// the keys, or nil at the end of an executing macro, with the binding in
// `romacs--key-sequence-command' and its remapping in
// `romacs--key-sequence-remapped' (keyboard.c read_key_sequence_cmd and
// read_key_sequence_remapped).
defsubr! { name = "romacs--read-key-sequence", gnu = "keyboard.c:10901", effect = Global,
fn romacs_read_key_sequence(call, dont_downcase_last: Value; optional command: Value, can_return_switch_frame: Value) -> Reader {
    crate::command_loop::read_key_sequence(call)
}}

// keyboard.c read_filtered_event (NO-SWITCH-FRAME, ASCII-REQUIRED, ERROR-NONASCII).
defsubr! { name = "read-event", gnu = "keyboard.c:10749", effect = Global,
fn read_event(call; optional prompt: Value, inherit_input_method: Value, seconds: Value) -> Reader {
    crate::command_loop::read_filtered_event(call, false, false)
}}

// Fread_char: a character with its modifier bits resolved where they have a
// code of their own, or nil.
defsubr! { name = "read-char", gnu = "keyboard.c:10700", effect = Global,
fn read_char(call; optional prompt: Value, inherit_input_method: Value, seconds: Value) -> Reader {
    crate::command_loop::read_filtered_event(call, true, true)
}}

defsubr! { name = "read-char-exclusive", gnu = "keyboard.c:10784", effect = Global,
fn read_char_exclusive(call; optional prompt: Value, inherit_input_method: Value, seconds: Value) -> Reader {
    crate::command_loop::read_filtered_event(call, true, false)
}}

pub(crate) const CHAR_META: i64 = 0x800_0000;

/// alloc.c make_event_array: a unibyte string when every event is a
/// character that fits after discarding the meta bit (which moves to 0x80),
/// else a vector.
pub(crate) fn event_array(cx: &mut Leaf<'_>, events: &[Value]) -> Value {
    let bytes: Option<Vec<u8>> = events.iter().map(|e| {
        let c = e.integer_value()?;
        (c & (CHAR_META - 1) < 0o200).then_some((c as u8 & 0x7f) | if c & CHAR_META != 0 { 0x80 } else { 0 })
    }).collect();
    match bytes {
        Some(bytes) => cx.make_string(bytes, false),
        None => cx.vector(events),
    }
}

// keyboard.c record_char: the Lisp half records each event read, and the
// command loop each command as (nil . COMMAND).
defsubr! { name = "romacs--record-input", gnu = "keyboard.c:3476", effect = Global,
fn record_input(cx, event: Value; optional command: Value) {
    cx.record_recent_key(event, command != Value::NIL);
    Ok(Value::NIL)
}}

defsubr! { name = "ding", gnu = "dispnew.c:6854", effect = Global,
fn ding(cx; optional arg: Value) -> Step {
    // dispnew.c Fding and bitch_at_user: batch writes BEL to stdout. A
    // display with a keyboard macro running ends the macro with a
    // `user-error', unless ARG.
    let noninteractive = cx.intern("noninteractive");
    if cx.variable_value(noninteractive)?.unwrap_or(Value::NIL) != Value::NIL {
        use std::io::Write;
        // HOST(escape): `ding`'s BEL on stdout: a send
        std::io::stdout().write_all(b"\x07").map_err(|e| Fault::Error(e.to_string()))?;
        return Ok(Step::Done(Value::NIL));
    }
    let macro_ = cx.intern("executing-kbd-macro");
    if arg == Value::NIL && cx.variable_value(macro_)?.unwrap_or(Value::NIL) != Value::NIL {
        let message = cx.string("Keyboard macro terminated by a command ringing the bell");
        let data = cx.cons(message, Value::NIL);
        return Err(Fault::Signal(cx.intern("user-error"), data));
    }
    // ring_bell: `ring-bell-function' when set; VM2's displays have no
    // audible or visible bell of their own.
    let function = cx.intern("ring-bell-function");
    let f = cx.variable_value(function)?.unwrap_or(Value::NIL);
    if f == Value::NIL {
        return Ok(Step::Done(Value::NIL));
    }
    Ok(Step::Call { f, args: vec![], then: done_nil, saved: vec![] })
}}

fn done_nil(_: &mut Leaf<'_>, _: Value, _: &[Value]) -> Next {
    Ok(Step::Done(Value::NIL))
}

// VM2 queues no host input of its own: the Lisp half ends a macro being
// defined and drops `unread-command-events'.
defsubr! { name = "discard-input", gnu = "keyboard.c:12400", effect = Global,
fn discard_input(cx) -> Step { enter(cx, "romacs--discard-input", vec![]) }}

// macros.c: defining a keyboard macro, whose events read_char stores
// (lisp/vm/keyboard.el `romacs--store-kbd-macro-char').
defsubr! { name = "start-kbd-macro", gnu = "macros.c:43", effect = Global,
fn start_kbd_macro(cx, append: Value; optional no_exec: Value) -> Step {
    enter(cx, "romacs--start-kbd-macro", vec![append, no_exec])
}}

defsubr! { name = "end-kbd-macro", gnu = "macros.c:137", effect = Global,
fn end_kbd_macro(cx; optional repeat: Value, loopfunc: Value) -> Step {
    enter(cx, "romacs--end-kbd-macro-command", vec![repeat, loopfunc])
}}

defsubr! { name = "call-last-kbd-macro", gnu = "macros.c:228", effect = Global,
fn call_last_kbd_macro(cx; optional prefix: Value, loopfunc: Value) -> Step {
    enter(cx, "romacs--call-last-kbd-macro", vec![prefix, loopfunc])
}}

defsubr! { name = "store-kbd-macro-event", gnu = "macros.c:219", effect = Global,
fn store_kbd_macro_event(cx, event: Value) -> Step {
    enter(cx, "romacs--store-kbd-macro-char", vec![event])
}}

defsubr! { name = "cancel-kbd-macro-events", gnu = "macros.c:210", effect = Global,
fn cancel_kbd_macro_events(cx) -> Step { enter(cx, "romacs--cancel-kbd-macro-events", vec![]) }}

defsubr! { name = "current-idle-time", gnu = "keyboard.c:4949", effect = Reads,
fn current_idle_time(cx) {
    // timer_idleness_start_time is valid only while the command loop waits
    // idle for a key (`romacs--timer-start-idle'); a running command sees nil.
    match cx.idle_since() {
        Some(since) => super::time::lisp_time(cx, since.elapsed().as_nanos() as i128),
        None => Ok(Value::NIL),
    }
}}

/// keyboard.c decode_timer: when TIMER, a timer.el vector, fires, in
/// nanoseconds since the epoch; None for anything else, or one triggered.
fn decode_timer(cx: &Leaf<'_>, timer: Value) -> Option<i128> {
    let fields = cx.vector_values(timer).ok().filter(|v| v.len() == 10)?;
    if fields[0] != Value::NIL {
        return None;
    }
    // list4_to_timespec: (HIGH LOW USEC PSEC) in picoseconds, floored to ns.
    let [high, low, usec, psec] = [fields[1], fields[2], fields[3], fields[8]].map(|v| v.integer_value().map(i128::from));
    let ps = ((high? * 65536 + low?) * 1_000_000 + usec?) * 1_000_000 + psec?;
    Some(ps.div_euclid(1000))
}

/// The nanoseconds since the epoch, as `current-time' reads them.
fn now_nanos() -> i128 {
    // The host's clock, which a world build pins.
    match crate::host::clock().duration_since(std::time::UNIX_EPOCH) {
        Ok(duration) => duration.as_nanos() as i128,
        Err(error) => -(error.duration().as_nanos() as i128),
    }
}

/// The valid timer of TIMERS that fires first (the first of equals), and
/// when. timer.el keeps the lists ordered, so it is GNU's first valid timer;
/// but the copy timer_check walks keeps a repeating timer that just ran at
/// its old place with its new time, where GNU's head-only walk lets it hide
/// the ripe timers behind it until the next wait round.
fn earliest(cx: &Leaf<'_>, mut timers: Value) -> Option<(Value, i128)> {
    let mut first: Option<(Value, i128)> = None;
    while let Some((timer, rest)) = cx.pair(timers) {
        if let Some(time) = decode_timer(cx, timer)
            && first.is_none_or(|(_, earliest)| time < earliest)
        {
            first = Some((timer, time));
        }
        timers = rest;
    }
    first
}

defsubr! { name = "romacs--timer-time", gnu = "keyboard.c:4735", effect = Reads,
fn timer_time(cx, timer: Value) {
    // decode_timer, as seconds: when TIMER fires, or nil.
    Ok(match decode_timer(cx, timer) {
        Some(nanos) => cx.float(nanos as f64 / 1e9),
        None => Value::NIL,
    })
}}

defsubr! { name = "romacs--timer-next", gnu = "keyboard.c:4763", effect = Reads,
fn timer_next(cx, timers: Value, idle_timers: Value) {
    // timer_check_2's choice between the earliest of the ordinary TIMERS
    // and of the IDLE-TIMERS: the timer to run, a ripe one, else the
    // seconds until the next becomes ripe, or nil if none is valid. Running it is the Lisp caller's (subprocess.el
    // `romacs--timer-check-2'). An idle timer's time counts from the start
    // of idleness, zero when Emacs is not idle.
    let now = now_nanos();
    let idleness = cx.idle_since().map_or(0, |since| since.elapsed().as_nanos() as i128);
    // (TIMER, ripe, distance from its clock) of each list's earliest timer.
    let head = |list, clock: i128| earliest(cx, list).map(|(timer, time)| (timer, time <= clock, (clock - time).abs()));
    let chosen = match (head(timers, now), head(idle_timers, idleness)) {
        (None, None) => return Ok(Value::NIL),
        (Some(timer), None) | (None, Some(timer)) => timer,
        (Some(ordinary), Some(idle)) => {
            let ordinary_first = idle.1 < ordinary.1
                || (idle.1 == ordinary.1 && if ordinary.1 { idle.2 < ordinary.2 } else { ordinary.2 < idle.2 });
            if ordinary_first { ordinary } else { idle }
        }
    };
    Ok(match chosen {
        (timer, true, _) => timer,
        (_, false, distance) => cx.float(distance as f64 / 1e9),
    })
}}

defsubr! { name = "romacs--set-idle", gnu = "keyboard.c:4695", effect = Global,
fn set_idle(cx, idle: Value) {
    // The state timer_start_idle (IDLE non-nil) and timer_stop_idle set;
    // lisp/vm/subprocess.el `romacs--timer-start-idle' is the rest.
    cx.set_idle_since((idle != Value::NIL).then(crate::host::monotonic));
    Ok(Value::NIL)
}}

// kbd_buffer_get_event's USER_SIGNAL_EVENT: a pending SIGUSR1 or SIGUSR2
// as the event read_char reads next, or nil. One `debug-on-event' names is
// no event: as GNU's handle_user_signal does, it sets `quit-flag' with
// `debug-on-quit', so the read returns the quit into the debugger.
defsubr! { name = "romacs--take-user-signal", gnu = "keyboard.c:8561", effect = Global,
fn take_user_signal(cx) {
    if !cx.process_signals() { return Ok(Value::NIL); }
    match crate::host::take_user_signal() {
        Some(event) if cx.debugs_on_event(event) => { cx.debug_event(); Ok(Value::NIL) }
        Some(event) => Ok(cx.intern(event)),
        None => Ok(Value::NIL),
    }
}}

defsubr! { name = "input-pending-p", gnu = "keyboard.c:12076", effect = Reads,
fn input_pending_p(cx; optional check_timers: Value) {
    // requeued_events_pending_p, then the host keyboard's readable events.
    let _ = check_timers;
    let unread = cx.intern("unread-command-events");
    let pending = cx.variable_value(unread)?.unwrap_or(Value::NIL) != Value::NIL || cx.host_input_pending();
    Ok(if pending { Value::TRUE } else { Value::NIL })
}}

// What the display saw of native key repeat since the last call, for the
// usage log (lisp/session/romacs-usage-log.el): (REPEATS AFTER-PRESS
// LONGEST-HOLD-MS), AFTER-PRESS a vector of counts by the usage log's
// doubling buckets; nil with no display.
defsubr! { name = "romacs--take-key-repeats", gnu = "romacs:display", effect = Global,
fn take_key_repeats(cx) { cx.take_key_repeats() }}

defsubr! { name = "current-input-mode", gnu = "keyboard.c:12967", effect = Reads,
fn current_input_mode(cx) {
    // A frame that is not a tty's, as every VM2 frame is (VM2-WIN5):
    // interrupt-driven input, no flow control, 8-bit Meta, C-g to quit.
    let items = [Value::TRUE, Value::NIL, Value::TRUE, Value::integer(7).map_err(Fault::Error)?];
    Ok(items.iter().rev().fold(Value::NIL, |tail, &v| cx.cons(v, tail)))
}}

defsubr! { name = "set-input-meta-mode", gnu = "keyboard.c:12852", effect = Reads,
fn set_input_meta_mode(_cx, meta: Value; optional terminal: Value) {
    // decode_tty_terminal finds no tty in VM2, so nothing changes.
    let _ = (meta, terminal);
    Ok(Value::NIL)
}}
#[cfg(test)]
mod tests {
    use crate::Vm;

    fn printed(vm: &mut Vm, source: &str) -> String {
        let value = vm.eval_source_raw(source).unwrap();
        vm.display(value).unwrap()
    }

    /// timer_check_2's choice: invalid and triggered timers are skipped, a
    /// ripe one is returned to run, an ordinary timer and an idle one are
    /// compared by ripeness and distance, and otherwise the seconds until
    /// the next one fires.
    #[test]
    fn timer_next_chooses_as_timer_check_2() {
        let mut vm = Vm::new();
        // A timer.el vector TRIGGERED-P HIGH LOW USEC REPEAT FUNCTION ARGS IDLE PSECS, firing at SECONDS (relative to NOW).
        vm.eval_source_raw("(defun at (seconds name &optional now) (let* ((s (+ (or now (float-time)) seconds)) (whole (floor s))) (vector nil (/ whole 65536) (% whole 65536) (floor (* 1e6 (- s whole))) nil name nil nil 0 nil)))").unwrap();
        assert_eq!(printed(&mut vm, "(list (romacs--timer-next nil nil) (romacs--timer-next '(junk [1 2]) nil))"), "(nil nil)");
        assert_eq!(printed(&mut vm, "(aref (romacs--timer-next (list 'junk (at -5 'past) (at 5 'later)) nil) 5)"), "past");
        assert_eq!(printed(&mut vm, "(let ((ripe (at -5 'triggered))) (aset ripe 0 t) (aref (romacs--timer-next (list ripe (at -1 'next)) nil) 5))"), "next");
        assert_eq!(printed(&mut vm, "(let ((wait (romacs--timer-next (list (at 30 'later)) nil))) (and (floatp wait) (< 29 wait 30.01)))"), "t");
        // A repeating timer that ran is re-armed in place in timer_check's
        // copy of the list; it must not hide the ripe timer behind it.
        assert_eq!(printed(&mut vm, "(aref (romacs--timer-next (list (at 0.4 'rearmed) (at -0.1 'ripe)) nil) 5)"), "ripe");
        // Not idle: idle timers count from zero idleness, so one due at
        // 0 s of idleness is ripe and one due at 10 s is not.
        assert_eq!(printed(&mut vm, "(aref (romacs--timer-next (list (at 60 'ordinary)) (list (vector nil 0 0 0 nil 'idle nil t 0 nil))) 5)"), "idle");
        assert_eq!(printed(&mut vm, "(let ((wait (romacs--timer-next (list (at 60 'ordinary)) (list (vector nil 0 10 0 nil 'idle nil t 0 nil))))) (and (floatp wait) (< 9.9 wait 10.01)))"), "t");
        // Both ripe: the one ripe longest runs first.
        assert_eq!(printed(&mut vm, "(aref (romacs--timer-next (list (at -1 'ordinary)) (list (vector nil 0 0 0 nil 'idle nil t 0 nil))) 5)"), "ordinary");
        assert_eq!(printed(&mut vm, "(romacs--timer-time (at 0 'x 1000.5))"), "1000.5");
        assert_eq!(printed(&mut vm, "(romacs--timer-time [t 0 1 0 nil x nil nil 0 nil])"), "nil");
    }
}

// keyboard.c parse_modifiers: parse SYMBOL's name once, caching
// (BASE MASK) on its `event-symbol-element-mask' and (BASE MODIFIERS...)
// on its `event-symbol-elements', and return the latter.
defsubr! { name = "internal-event-symbol-parse-modifiers", gnu = "keyboard.c:7609", effect = Global,
fn internal_event_symbol_parse_modifiers(cx, symbol: Value) {
    cx.symbol_name(symbol)?;
    cx.cache_event_symbol_elements(symbol)?;
    let elements_key = cx.intern("event-symbol-elements");
    cx.symbol_property(symbol, elements_key)
}}

// keyboard.c Fevent_convert_list: (MODIFIER... BASE) as the event it
// denotes, `(control a)' as C-a and `(down click mouse-1)' as down-mouse-1;
// keymaps read list keys the same way (keymap.rs `key_event_from_list').
// mouse.el's `mouse--click-1-maybe-follows-link' calls it on every mouse-1.
defsubr! { name = "event-convert-list", gnu = "keyboard.c:7832", effect = Global,
fn event_convert_list(cx, event_desc: Value) {
    cx.event_convert_list(event_desc)
}}

// A deadline on one call the host admits, an agent's evaluation
// (lisp/agents/romacs-agent-tools.el): MILLISECONDS after it is armed the call is
// quit at its next safepoint, as by C-g, unless it ended first. GENERATION
// names the call; nil disarms.
// What a quit from C-g left pending when it interrupted a macro's
// expansion, taken at the form's reach or at the end of the body that was
// compiling (lib.rs `expansion_failed'): the escape deferred under ID is
// raised here, once, if it still waits; otherwise nil. With ID nil every
// one that waits is dropped, as at a worker's job's end.
defsubr! { name = "romacs--take-deferred-escape", gnu = "romacs:keyboard", effect = Global,
fn take_deferred_escape(cx, id: Value) { cx.take_deferred_escape(id) }}

// Arm the deadline of call GENERATION, a positive fixnum, to fall MILLISECONDS, a
// non-negative fixnum, from now, and return t; or with GENERATION nil disarm the current one
// and return nil.  A deadline that falls while its call still runs sets `quit-flag' at the
// next safepoint, as C-g does: it quits when `inhibit-quit' lets it.
defsubr! { name = "romacs--call-deadline", gnu = "romacs:keyboard", effect = Global,
fn call_deadline(cx, generation: Value; optional milliseconds: Value) { cx.call_deadline(generation, milliseconds) }}

defsubr! { name = "char-resolve-modifiers", gnu = "character.c:883", effect = Pure,
fn char_resolve_modifiers(_cx, character: Value) {
    let c = character.integer_value().ok_or_else(|| Fault::Wrong("fixnump", character))?;
    Ok(Value::integer(resolve_modifier_mask(c)).unwrap())
}}
