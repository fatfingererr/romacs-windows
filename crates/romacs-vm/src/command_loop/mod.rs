//! GNU keyboard.c's command loop in Rust: `read_key_sequence` (`keyseq.rs`),
//! `read_char` (`read_char.rs`) with the keyremap scans (`keyremap.rs`),
//! over the input stream (`stream.rs`); one pass of `command_loop_1`
//! (`step.rs`) and the turn every command runs in (`turn.rs`). The hooks,
//! `command-execute`, input methods, filters, translation functions and the
//! error shells stay Lisp: the step and the reader call them.
//!
//! The reader is orchestration in the `crate::brand` style, as the host
//! wait is (`host_input.rs`): it holds the permission and never a `Value`
//! across a Lisp call. Its state lives in traced storage, the stream's
//! `KeyseqFrame`s and `Reads`, or a `RootFrame` its caller releases; leaves
//! read it back after each call. Each reading activation keeps its own
//! (`stream::Act`), so a read nested in its Lisp neither overwrites nor
//! drains it. The reader uses `Leaf` (`crate::prim`) as its toolkit of
//! Lisp-level operations on the VM. An escape out of a call comes back as
//! `Err(())` with the escape waiting in `propagated_escape`, and the exit
//! helper (`keyseq::read`) runs the read's cleanup before handing it on.
use crate::brand::{Gc, Mx};
use crate::gc::RootFrame;
use crate::prim::{Fault, ReadCall, land};
use crate::{Value, Vm, threaded};

pub(crate) mod stream;
mod dispatch;
mod idle;
mod keyremap;
mod keyseq;
mod read_char;
mod step;
mod turn;
#[cfg(test)]
mod reader_tests;

pub(crate) use keyseq::{read_key_sequence, read_key_sequence_vs};
pub(crate) use idle::idle_round;
pub use idle::IdleRound;
pub(crate) use read_char::read_filtered_event;
pub(crate) use step::{command_loop_step, reset};
pub(crate) use turn::command_loop_prologue;
pub(crate) use stream::{MAIN, Reads, Store, StreamId, Streams};
use stream::Act;

impl Vm {
    /// The input streams.
    #[inline]
    pub(crate) fn streams(&self) -> &Streams {
        &self.streams
    }
    /// The input streams, to write through `Streams::store`.
    pub(crate) fn streams_mut(&mut self) -> &mut Streams {
        &mut self.streams
    }
    /// The stream current on this mutator: the one its step reads, and the
    /// one Lisp outside a step reads (GNU's `current_kboard`).
    #[inline]
    pub(crate) fn stream(&self) -> StreamId {
        self.mutator.current_stream
    }
    /// STORE to the current stream (`Streams::store`).
    pub(crate) fn store_stream(&mut self, store: Store<'_>) {
        let id = self.stream();
        self.streams.store(id, store);
    }
    /// The number of the input stream current on this mutator.
    pub fn input_stream_current(&self) -> usize {
        self.stream().number()
    }
    /// A new input stream: its number. Refused, as a switch is, while a
    /// read is in progress, a command step runs or a world is built.
    ///
    /// # Errors
    /// A read in progress, a command step running or a world being built.
    pub fn input_stream_open(&mut self) -> std::result::Result<usize, String> {
        self.streams_idle()?;
        Ok(self.streams.open().number())
    }
    /// Whether streams may be opened or switched: no read in progress and
    /// no command step running, whose later writes would go to another
    /// stream, and no world being built. A build has no input streams to
    /// switch, and its tracking notes each access in the current stream
    /// only, so the stream a cell is saved from is always the current one
    /// there (a restriction for builds alone; P2's streams are not built).
    /// A command `Vm::command_event` runs has no step; C4 gives it one.
    fn streams_idle(&self) -> std::result::Result<(), String> {
        if !self.reads.idle() || self.typing_running() {
            return Err("Cannot open or switch input streams while a command is being read or run".into());
        }
        if self.tracking.is_some() {
            return Err("Cannot open or switch input streams while a world is built".into());
        }
        Ok(())
    }
    /// Where the single command's keys start in input stream N's keys
    /// (`this_single_command_key_start`), if there is such a stream.
    pub fn input_stream_single_key_start(&self, n: usize) -> Option<usize> {
        self.streams.id(n).map(|id| self.streams.single_key_start(id))
    }
    /// Make the input stream numbered N current on this mutator: the number
    /// of the one that was. Refused while a read is in progress or a
    /// command step runs, whose later writes would go to the other stream.
    /// No boundary settles the old stream yet (DESIGN §2.7: the switch's
    /// boundary lands with its consumer).
    ///
    /// # Errors
    /// No stream numbered N, a read in progress, a command step running or a
    /// world being built.
    pub fn input_stream_select(&mut self, n: usize) -> std::result::Result<usize, String> {
        let Some(id) = self.streams.id(n) else { return Err(format!("No input stream {n}")) };
        self.streams_idle()?;
        Ok(std::mem::replace(&mut self.mutator.current_stream, id).number())
    }
}

/// A step of the reader: `Err(())` when an escape waits in
/// `propagated_escape` for the reader's caller.
type Done<T> = std::result::Result<T, ()>;
/// The reader's orchestration over the VM.
type M<'m, 'b> = Mx<'m, 'b, Vm>;

/// ERROR, an engine's failure text, as the escape a Lisp caller sees; one
/// already pending stays.
fn escape(vm: &mut Vm, error: String) {
    if vm.mutator.propagated_escape.is_none() {
        signal(vm, Fault::Error(error));
    }
}
/// FAULT as the escape a Lisp caller sees.
fn signal(vm: &mut Vm, fault: Fault) {
    if !matches!(fault, Fault::Escape) {
        let (condition, data) = vm.fault(fault);
        vm.mutator.propagated_escape = Some(crate::threaded::Escape::Signal(condition, data));
    }
}
/// A variable or symbol's name: its text, looked up each time, or a
/// `Name`, whose slot is captured once (`slot_of`).
trait Named: Copy {
    fn slot(self, vm: &mut Vm) -> usize;
}
impl Named for &str {
    fn slot(self, vm: &mut Vm) -> usize { vm.slot(self) }
}
impl Named for Name {
    fn slot(self, vm: &mut Vm) -> usize { slot_of(vm, self) }
}
impl<T: Named> Named for &T {
    fn slot(self, vm: &mut Vm) -> usize { (*self).slot(vm) }
}
/// The current value of the variable NAME, nil when void.
fn var(vm: &mut Vm, name: impl Named) -> Value {
    let slot = name.slot(vm);
    match vm.variable_value(slot) {
        Ok(value) if value != Value::UNBOUND => value,
        _ => Value::NIL,
    }
}
/// The names the command step, its turn and its prologue read, write or
/// call, as `Name`s: their slots are captured once per VM, on the loop's
/// first use (`Reads::slots`), so a key looks no name up.
macro_rules! names {
    ($($(#[$doc:meta])* $id:ident = $name:expr,)*) => {
        #[derive(Clone, Copy, PartialEq, Eq, Debug)]
        pub(crate) enum Name { $($id,)* }
        /// How many names the loop captures.
        pub(crate) const NAME_COUNT: usize = [$($name,)*].len();
        /// Their text, in `Name`'s order.
        pub(crate) const NAMES: [&str; NAME_COUNT] = [$($name,)*];
    };
}
names! {
    ThisCommand = "this-command",
    RealThisCommand = "real-this-command",
    ThisOriginalCommand = "this-original-command",
    ThisCommandKeysShiftTranslated = "this-command-keys-shift-translated",
    DeactivateMark = "deactivate-mark",
    NumInputKeys = "num-input-keys",
    LastCommandEvent = "last-command-event",
    RomacsKeySequenceCommand = "romacs--key-sequence-command",
    RomacsKeySequenceRemapped = "romacs--key-sequence-remapped",
    CurrentPrefixArg = "current-prefix-arg",
    LastPrefixArg = "last-prefix-arg",
    PrefixArg = "prefix-arg",
    LastCommand = "last-command",
    RealLastCommand = "real-last-command",
    LastRepeatableCommand = "last-repeatable-command",
    DefiningKbdMacro = "defining-kbd-macro",
    MarkActive = "mark-active",
    // HOST(delayed-variable): read and written through variable_value and assign_variable, which check the fence
    TransientMarkMode = "transient-mark-mode",
    PreCommandHook = "pre-command-hook",
    PostCommandHook = "post-command-hook",
    RomacsReadingCommandKeys = "romacs--reading-command-keys",
    RomacsSafeRunHooks = "romacs--safe-run-hooks",
    Undefined = "undefined",
    UndoAutoAddBoundary = "undo-auto--add-boundary",
    RomacsCommandExecute = "romacs--command-execute",
    CommandExecute = "command-execute",
    CallInteractively = "call-interactively",
    RomacsDeleteSelectionBeforeCommand = "romacs-delete-selection-before-command",
    DeleteSelection = "delete-selection",
    Disabled = "disabled",
    ByteObsoleteInfo = "byte-obsolete-info",
    Autoload = "autoload",
    DebugOnNextCall = "debug-on-next-call",
    UndoAutoBoundaries = "undo-auto--boundaries",
    UndoAutoEnsureBoundary = "undo-auto--ensure-boundary",
    UndoAutoNeedsBoundaryP = "undo-auto--needs-boundary-p",
    AddToList = "add-to-list",
    UndoAutoThisCommandAmalgamating = "undo-auto--this-command-amalgamating",
    UndoAutoUndoablyChangedBuffers = "undo-auto--undoably-changed-buffers",
    BufferUndoList = "buffer-undo-list",
    RomacsFinalizeKbdMacroChars = "romacs--finalize-kbd-macro-chars",
    RunHooks = "run-hooks",
    ActivateMarkHook = "activate-mark-hook",
    Ignore = "ignore",
    OwnerTurnStart = "owner--turn-start",
    RomacsTurnEnd = "romacs-turn-end",
    Command = "command",
    CommandPrologue = "command-prologue",
    Identity = "identity",
    Only = "only",
    Normal = "normal",
    Throw = "throw",
    Quit = "quit",
    Error = "error",
    TopLevel = "top-level",
    RomacsCmdError = "romacs--cmd-error",
    RomacsTopLevel1 = "romacs--top-level-1",
    Keymap = "keymap",
    LocalMap = "local-map",
    Remap = "remap",
    EventKind = "event-kind",
    MouseClick = "mouse-click",
    SwitchFrame = "switch-frame",
    SelectWindow = "select-window",
    Message = "message",
    Noninteractive = "noninteractive",
    ExecutingKbdMacro = "executing-kbd-macro",
    InputDecodeMap = "input-decode-map",
    LocalFunctionKeyMap = "local-function-key-map",
    FunctionKeyMap = "function-key-map",
    KeyTranslationMap = "key-translation-map",
    LastNonmenuEvent = "last-nonmenu-event",
    QuitFlag = "quit-flag",
    UnreadCommandEvents = "unread-command-events",
    UnreadPostInputMethodEvents = "unread-post-input-method-events",
    UnreadInputMethodEvents = "unread-input-method-events",
    UnreadSwitchFrame = crate::frame::UNREAD_SWITCH_FRAME,
    EchoAreaMessage = crate::prim::ECHO_AREA_MESSAGE,
    ProcessAlist = crate::subprocess::PROCESS_ALIST,
    InhibitRecordChar = "inhibit--record-char",
    RomacsKbdMacroEvents = "romacs--kbd-macro-events",
    RomacsKeyReadFunctions = "romacs--key-read-functions",
    RomacsSequenceStartFunctions = "romacs--sequence-start-functions",
    RomacsSequenceEndFunctions = "romacs--sequence-end-functions",
    RomacsPrefixHelpFunctions = "romacs--prefix-help-functions",
    RomacsMenuFilter = "romacs--menu-filter",
    RunHookWithArgs = "run-hook-with-args",
    RunHookWithArgsUntilSuccess = "run-hook-with-args-until-success",
    TranslateUpperCaseKeyBindings = "translate-upper-case-key-bindings",
    HelpChar = "help-char",
    HelpEventList = "help-event-list",
    PrefixHelpCommand = "prefix-help-command",
    MinorModeOverridingMapAlist = "minor-mode-overriding-map-alist",
    MinorModeMapAlist = "minor-mode-map-alist",
    EmulationModeMapAlists = "emulation-mode-map-alists",
    OverridingTerminalLocalMap = "overriding-terminal-local-map",
    OverridingLocalMap = "overriding-local-map",
    // The idle round's (idle.rs).
    NoRecord = "no-record",
    AutoSaveInterval = "auto-save-interval",
    AutoSaveTimeout = "auto-save-timeout",
    NumNonmacroInputEvents = "num-nonmacro-input-events",
    SpecialEventMap = "special-event-map",
    RomacsMinibufLevel = "romacs--minibuf-level",
    RomacsLastAutoSave = "romacs--last-auto-save",
    RomacsLastNonMinibufferSize = "romacs--last-non-minibuffer-size",
    RomacsGcIdleDelay = "romacs-gc-idle-delay",
    RomacsGcIdleFactor = "romacs-gc-idle-factor",
    RomacsEchoShown = "romacs--echo-shown",
    RomacsTimersRun = "romacs--timers-run",
    RomacsTimerRun = "romacs--timer-run",
    RomacsTimerCheck = "romacs--timer-check",
    RomacsProcessDispatchReady = "romacs-process-dispatch-ready",
    RomacsFileNotifyDispatch = "romacs--file-notify-dispatch",
    RomacsFileNotifyIdle = "romacs--file-notify-idle",
    RomacsSpecialEvents = "romacs--special-events",
    RomacsInotifyWatchList = "romacs--inotify-watch-list",
    RomacsProcessIdle = "romacs--process-idle",
    RomacsIsolateIdle = "romacs--isolate-idle",
    RomacsIsolates = "romacs--isolates",
    RomacsIsolateWaiting = "romacs--isolate-waiting",
    RomacsAutoSave = "romacs--auto-save",
    RomacsCollectIdle = "romacs--collect-idle",
    RomacsSafepoint = "romacs--safepoint",
    InternalTimerStartIdle = "internal-timer-start-idle",
    RomacsHostEvent = "romacs--host-event",
    RomacsSpecialEvent = "romacs--special-event",
    RomacsPointer = "romacs-pointer",
    RomacsPointerEvent = "romacs--pointer-event",
    RomacsPointerLast = "romacs--pointer-last",
    AsciiCharacter = "ascii-character",
    EventSymbolElementMask = "event-symbol-element-mask",
    ExecutingKbdMacroIndex = "executing-kbd-macro-index",
    HelpEcho = "help-echo",
    InhibitInteraction = "inhibit-interaction",
    InhibitQuit = "inhibit-quit",
    InhibitedInteraction = "inhibited-interaction",
    InputMethodFunction = "input-method-function",
    InputMethodPreviousMessage = "input-method-previous-message",
    InputMethodUseEchoArea = "input-method-use-echo-area",
    KeyboardTranslateTable = "keyboard-translate-table",
    LastInputEvent = "last-input-event",
    RomacsClearEcho = "romacs--clear-echo",
    List = "list",
    RomacsHostInput = "romacs--host-input",
    RomacsReadBatchInput = "romacs--read-batch-input",
    RomacsStoreKbdMacroChar = "romacs--store-kbd-macro-char",
}

/// NAME's symbol slot, every name's captured on first use.
pub(crate) fn slot_of(vm: &mut Vm, name: Name) -> usize {
    if vm.reads.slots.is_none() {
        let slots = NAMES.map(|text| vm.slot(text));
        vm.reads.slots = Some(slots);
    }
    vm.reads.slots.as_ref().map_or(0, |slots| slots[name as usize])
}
/// NAME's symbol, as `intern` makes it from its slot (reader/build.rs).
pub(crate) fn symbol(vm: &mut Vm, name: Name) -> Value {
    Value::reference(slot_of(vm, name) + 1, 7)
}
/// The input-stream cell the variable at SLOT is, when its redirect is that
/// cell's: not while a world build tracks it, nor before its first access
/// resolves it, when the variable's own path reaches the same cell.
fn stream_cell(vm: &Vm, slot: usize) -> Option<u16> {
    match vm.variable_redirects.get(slot) {
        Some(Some(crate::VariableRedirect::Forwarded(crate::forwarded::Fwd::Stream(i)))) => Some(*i),
        _ => None,
    }
}
/// The value of the variable at SLOT in STREAM's cell, or the variable's
/// current value when it is not one (`stream_cell`); nil when void. A cell
/// a world build tracks takes the variable's path, in the current stream,
/// which is STREAM: a build switches no streams (`streams_idle`).
fn read_at(vm: &mut Vm, slot: usize, stream: StreamId) -> Value {
    if let Some(i) = stream_cell(vm, slot) { return vm.streams().cell(stream, i); }
    match vm.variable_value(slot) {
        Ok(value) if value != Value::UNBOUND => value,
        _ => Value::NIL,
    }
}
/// Set the variable at SLOT in STREAM's cell, or the variable when it is
/// not one (`stream_cell`), as GNU's C assigns it, telling no watcher; a
/// tracked cell as `read_at` reads it.
fn write_at(vm: &mut Vm, slot: usize, stream: StreamId, value: Value) -> crate::Result<()> {
    match stream_cell(vm, slot) {
        Some(i) => {
            vm.streams_mut().store(stream, Store::Cell(i, value));
            Ok(())
        }
        None => vm.assign_variable(slot, value),
    }
}
/// The current value of the variable NAME, nil when void: a context cell
/// read from the current stream.
fn get(vm: &mut Vm, name: Name) -> Value {
    let slot = slot_of(vm, name);
    let stream = vm.stream();
    read_at(vm, slot, stream)
}
/// Set the variable NAME as GNU's C assigns it, telling no watcher: the
/// command loop's own writes (DESIGN §2.3). A context cell is written in
/// the current stream through `Streams::store`, as GNU's `kset_*` and
/// `Vthis_command =` assign the KBOARD and the global.
fn put(vm: &mut Vm, name: Name, value: Value) -> Done<()> {
    put_raw(vm, name, value).map_err(|error| escape(vm, error))
}
/// `put`, its failure the engine's text.
fn put_raw(vm: &mut Vm, name: Name, value: Value) -> crate::Result<()> {
    let slot = slot_of(vm, name);
    let stream = vm.stream();
    write_at(vm, slot, stream, value)
}

/// `call-interactively`'s command variables (callint.c:282-299): read
/// from the current stream, and restored into the stream they were read
/// from, whatever stream the interactive spec made current
/// (`restore_command_context`).
const COMMAND_CONTEXT: [Name; 4] = [Name::ThisCommand, Name::ThisOriginalCommand, Name::RealThisCommand, Name::LastCommand];

impl Vm {
    /// `call-interactively`'s saved command variables and
    /// `current-prefix-arg`, from the current stream, and that stream.
    pub(crate) fn command_context(&mut self) -> ([Value; 5], StreamId) {
        let stream = self.stream();
        let mut values = [Value::NIL; 5];
        for (value, name) in values.iter_mut().zip(COMMAND_CONTEXT.iter().chain(&[Name::CurrentPrefixArg])) {
            let slot = slot_of(self, *name);
            *value = read_at(self, slot, stream);
        }
        (values, stream)
    }
    /// callint.c:792-795: the command variables restored into STREAM.
    pub(crate) fn restore_command_context(&mut self, stream: StreamId, values: [Value; 4]) -> crate::Result<()> {
        for (value, name) in values.into_iter().zip(COMMAND_CONTEXT) {
            let slot = slot_of(self, name);
            write_at(self, slot, stream, value)?;
        }
        Ok(())
    }
}
/// Whether NAME is a function, as `fboundp` answers.
fn fboundp_at(vm: &mut Vm, name: Name) -> bool {
    let symbol = symbol(vm, name);
    crate::prim::Leaf::new(vm).symbol_function(symbol).is_ok_and(|f| f != Value::NIL)
}
/// Set the variable NAME as GNU's C assigns it. A watched variable is set
/// by a request right after the leaf (`step`, `flush`), before anything else
/// happens, so its watchers run as they did when the reader was Lisp: a leaf
/// makes at most one such write, as its last effect.
fn store(vm: &mut Vm, at: usize, name: impl Named, value: Value) -> Done<()> {
    let slot = name.slot(vm);
    if vm.variable_trapped(vm.indirect_variable(slot)) {
        let act = vm.reads.act(at);
        assert!(act.write.is_none(), "one watched write per reader leaf");
        act.write = Some((slot, value));
        return Ok(());
    }
    if let Err(error) = vm.assign_variable(slot, value) {
        escape(vm, error);
        return Err(());
    }
    Ok(())
}
/// A leaf of the activation AT, then the watched write it left (`store`);
/// one that fails leaves none behind.
fn step<'b, A: crate::brand::Plain, R: crate::brand::Plain>(m: &mut M<'_, 'b>, gc: Gc<'_, 'b>, at: usize, a: A,
    f: impl FnOnce(&mut Vm, A) -> Done<R> + Copy + 'static) -> Done<R> {
    let out = m.leaf(a, f);
    if out.is_err() {
        m.leaf(at, |vm, at| vm.reads.act(at).write = None);
        return out;
    }
    flush(m, gc, at)?;
    out
}
/// The watched write the activation AT's last leaf left, a request whose
/// watchers may run Lisp.
fn flush<'b>(m: &mut M<'_, 'b>, gc: Gc<'_, 'b>, at: usize) -> Done<()> {
    let next = m.leaf(at, |vm, at| vm.reads.act(at).write.take().map(|(slot, value)| (slot, vm.root_frame(&[value]))));
    let Some((slot, frame)) = next else { return Ok(()) };
    let written = threaded::write_from(m, gc, slot, &frame, 0);
    m.leaf((frame, written), |vm, (frame, written)| {
        vm.drop_frame(frame);
        vm.reads.callouts += 1;
        written.map_err(|error| escape(vm, error))
    })
}
/// Call the function and arguments ARGS gives: its value in the activation
/// AT's result.
fn call<'b, A: crate::brand::Plain>(m: &mut M<'_, 'b>, gc: Gc<'_, 'b>, at: usize, a: A,
    args: impl FnOnce(&mut Vm, A) -> Done<Vec<Value>> + Copy + 'static) -> Done<()> {
    let frame = m.leaf(a, move |vm, a| args(vm, a).map(|values| vm.root_frame(&values)))?;
    called(m, gc, at, frame)
}
/// The function rooted first in FRAME called on the rest, FRAME released:
/// its value in the activation AT's result.
fn called<'b>(m: &mut M<'_, 'b>, gc: Gc<'_, 'b>, at: usize, frame: RootFrame) -> Done<()> {
    let outcome = threaded::call_frame(m, gc, &frame, at, |vm, at, value| match value {
        Ok(value) => {
            vm.reads.act(at).result = value;
            Ok(())
        }
        Err(error) => {
            escape(vm, error);
            Err(())
        }
    });
    m.leaf(frame, |vm, frame| {
        vm.drop_frame(frame);
        vm.reads.callouts += 1;
    });
    outcome
}
/// The function rooted first in ARGS called on the rest, ARGS released: its
/// value at SLOT of OUT, when OUT is given.
fn call_to<'b>(m: &mut M<'_, 'b>, gc: Gc<'_, 'b>, args: RootFrame, out: Option<(&RootFrame, usize)>) -> Done<()> {
    let outcome = threaded::call_frame(m, gc, &args, out, |vm, out, value| match value {
        Ok(value) => {
            if let Some((out, slot)) = out { vm.set_rooted(out, slot, value); }
            Ok(())
        }
        Err(error) => {
            escape(vm, error);
            Err(())
        }
    });
    m.leaf(args, |vm, args| {
        vm.drop_frame(args);
        vm.reads.callouts += 1;
    });
    outcome
}
/// The arguments of a call the loop makes by `Name`: at most two, rooted
/// with the function in one frame, with no list built for them.
pub(super) struct Args {
    values: [Value; 2],
    count: usize,
}

impl Args {
    pub(super) fn none() -> Self {
        Self { values: [Value::NIL; 2], count: 0 }
    }
    pub(super) fn one(a: Value) -> Self {
        Self { values: [a, Value::NIL], count: 1 }
    }
    pub(super) fn two(a: Value, b: Value) -> Self {
        Self { values: [a, b], count: 2 }
    }
}

/// The function NAME called on the arguments ARGS gives, its value dropped.
fn call_named<'b, A: crate::brand::Plain>(m: &mut M<'_, 'b>, gc: Gc<'_, 'b>, name: Name, a: A,
    args: impl FnOnce(&mut Vm, A) -> Args + Copy + 'static) -> Done<()> {
    let frame = m.leaf(a, move |vm, a| {
        let Args { values: [first, second], count } = args(vm, a);
        let call = [symbol(vm, name), first, second];
        vm.root_frame(&call[..=count])
    });
    call_to(m, gc, frame, None)
}
/// `call` with the variables NAMES bound to the values BIND gives, as `let`
/// binds them, around the call.
fn call_bound<'b, A: crate::brand::Plain + Copy>(m: &mut M<'_, 'b>, gc: Gc<'_, 'b>, at: usize, names: &'static [&'static str], a: A,
    bind: impl FnOnce(&mut Vm, A) -> Done<Vec<Value>> + Copy + 'static,
    args: impl FnOnce(&mut Vm, A) -> Done<Vec<Value>> + Copy + 'static) -> Done<()> {
    let values = m.leaf(a, move |vm, a| bind(vm, a).map(|values| vm.root_frame(&values)))?;
    bound(m, gc, names, values, |m, gc| call(m, gc, at, a, args))
}
/// BODY with the variables NAMES bound to VALUES, as `let` binds them:
/// unbound after it, or unwound when it escapes. VALUES is released.
fn bound<'b>(m: &mut M<'_, 'b>, mut gc: Gc<'_, 'b>, names: &[&'static str], values: RootFrame,
    body: impl FnOnce(&mut M<'_, 'b>, Gc<'_, 'b>) -> Done<()>) -> Done<()> {
    let mark = m.leaf((), |vm, ()| vm.mutator.dynamic.len());
    let mut bound = Ok(());
    for (i, name) in names.iter().enumerate() {
        let slot = m.leaf(*name, Vm::slot);
        bound = threaded::bind_from(m, gc.by_ref(), slot, &values, i);
        if bound.is_err() { break; }
    }
    let outcome = match bound {
        Ok(()) => body(m, gc.by_ref()),
        Err(error) => {
            m.leaf(error, escape);
            Err(())
        }
    };
    let restored = restore(m, gc, mark, outcome, false);
    m.leaf(values, Vm::drop_frame);
    restored
}
/// The bindings above MARK restored after a body that ended with OUTCOME,
/// by request, so their watchers may run Lisp and collect: unbound after a
/// normal end, unwound under an escape, which an escape a watcher makes
/// replaces when REPLACE, as an engine's unwinding of a `let` does.
fn restore<'b>(m: &mut M<'_, 'b>, gc: Gc<'_, 'b>, mark: usize, outcome: Done<()>, replace: bool) -> Done<()> {
    let unbound = if outcome.is_ok() {
        threaded::unbind_to(m, gc, mark)
    } else if replace {
        threaded::unwind_replacing_to(m, gc, mark);
        Ok(())
    } else {
        threaded::unwind_to(m, gc, mark);
        Ok(())
    };
    m.leaf((outcome, unbound), |vm, (outcome, unbound)| {
        outcome?;
        unbound.map_err(|error| escape(vm, error))
    })
}
/// The Lisp half of the command loop (`prims/keyboard.rs`), evaluated now
/// unless it is: the reader calls its host and batch waits, its echo and
/// its macro recording. The keymaps it reads (`special-event-map`, C
/// variables in GNU) are installed first, on the first read and not with
/// the prelude, which GNU's subr.el follows (keymap.rs `ensure_keymaps`).
fn ensure_lisp_half<'b>(m: &mut M<'_, 'b>, gc: Gc<'_, 'b>, at: usize) -> Done<()> {
    let installed = m.leaf((), |vm, ()| {
        vm.ensure_keymaps();
        crate::prim::prims::keyboard::is_installed(&mut crate::prim::Leaf::new(vm)).unwrap_or(false)
    });
    if installed { return Ok(()); }
    call(m, gc, at, (), |vm, ()| {
        let form = crate::prim::prims::keyboard::lisp_half_form(vm).map_err(|fault| signal(vm, fault))?;
        let eval = vm.intern("eval");
        Ok(vec![eval, form, Value::TRUE])
    })
}
/// A string's character as `aref` gives it: a raw byte (`CHAR_BYTE8_P`) is
/// the byte itself.
fn byte_char(c: i64) -> i64 {
    if (0x3f_ff80..=0x3f_ffff).contains(&c) { c - 0x3f_ff00 } else { c }
}
/// A reading activation around BODY: pushed, then popped on every exit;
/// BODY's outcome, its value wherever BODY put it.
fn activation_value<'b>(m: &mut M<'_, 'b>, gc: Gc<'_, 'b>,
    body: impl FnOnce(&mut M<'_, 'b>, Gc<'_, 'b>, usize) -> Done<()>) -> Done<()> {
    let at = m.leaf((), |vm, ()| vm.reads.push(Act::new(None)));
    let outcome = body(m, gc, at);
    m.leaf(at, |vm, at| vm.reads.pop(at));
    outcome
}
/// A reading primitive's activation around BODY: pushed, then popped on
/// every exit, BODY's value (or escape) landed in OUT.
fn activation<'b>(m: &mut M<'_, 'b>, gc: Gc<'_, 'b>, out: &RootFrame,
    body: impl FnOnce(&mut M<'_, 'b>, Gc<'_, 'b>, usize) -> Done<()>) -> bool {
    let outcome = activation_value(m, gc, body);
    m.leaf((out, outcome), |vm, (out, outcome)| {
        let value = vm.rooted(out, 0);
        landed(vm, out, outcome.map(|()| value))
    })
}

/// A reading primitive's end: its value, or the escape that waits, to OUT.
fn landed(vm: &mut Vm, out: &RootFrame, outcome: Done<Value>) -> bool {
    land(vm, out, outcome.map_err(|()| Fault::Escape))
}
/// The argument at I of a reading primitive's call, nil past its count.
fn arg(vm: &Vm, (start, argc): (usize, usize), i: usize) -> Value {
    if i < argc { vm.mutator.stack[start + i] } else { Value::NIL }
}
/// A reading primitive's arguments' place, plain.
fn place(call: &ReadCall<'_, '_, '_, '_>) -> (usize, usize) {
    (call.start, call.argc)
}
