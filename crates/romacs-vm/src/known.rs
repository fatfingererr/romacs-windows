//! The symbols the VM's own Rust names, GNU's DEFSYMs: one table, each
//! symbol interned in the initial obarray once, on first use, and found by
//! its handle, a `Known`, afterwards. A call through a handle looks no name
//! up.
use super::*;

#[cfg(test)]
#[path = "known_tests.rs"]
mod known_tests;

macro_rules! known {
    ($($id:ident = $name:literal,)*) => {
        /// A symbol the VM's Rust names.
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub(crate) enum Known { $($id,)* }
        pub(crate) const KNOWN_COUNT: usize = [$($name),*].len();
        const KNOWN_NAMES: [&str; KNOWN_COUNT] = [$($name),*];
    };
}

known! {
    // `type-of`'s and `cl-type-of`'s answers (prims/type_of.rs).
    Integer = "integer",
    Fixnum = "fixnum",
    Bignum = "bignum",
    Symbol = "symbol",
    Null = "null",
    Boolean = "boolean",
    Float = "float",
    Cons = "cons",
    String = "string",
    Vector = "vector",
    BoolVector = "bool-vector",
    Buffer = "buffer",
    Marker = "marker",
    Overlay = "overlay",
    HashTable = "hash-table",
    Obarray = "obarray",
    CharTable = "char-table",
    SubCharTable = "sub-char-table",
    Window = "window",
    Frame = "frame",
    Terminal = "terminal",
    WindowConfiguration = "window-configuration",
    Sqlite = "sqlite",
    Process = "process",
    Finalizer = "finalizer",
    Thread = "thread",
    Backing = "frozen-backing",
    TreesitParser = "treesit-parser",
    TreesitNode = "treesit-node",
    TreesitQuery = "treesit-compiled-query",
    Subr = "subr",
    SpecialForm = "special-form",
    PrimitiveFunction = "primitive-function",
    InterpretedFunction = "interpreted-function",
    // The list heads `functionp` and the hook walk test for.
    Lambda = "lambda",
    Autoload = "autoload",
    // What window queries and window-change read (window.rs, window_change.rs).
    ModeLineFormat = "mode-line-format",
    HeaderLineFormat = "header-line-format",
    None = "none",
    Tooltip = "tooltip",
    ChangeRecord = "romacs--window-change-record",
    OldSelectedWindow = "romacs--old-selected-window",
    OldSelectedFrame = "romacs--old-selected-frame",
    Local = "local",
    BufferChangeFunctions = "window-buffer-change-functions",
    SizeChangeFunctions = "window-size-change-functions",
    SelectionChangeFunctions = "window-selection-change-functions",
    StateChangeFunctions = "window-state-change-functions",
    ChangeSeen = "#:vm2-window-change-seen",
    // What the command step, its turn, its prologue and the idle round read, write or call (command_loop/).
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
    // What making and killing a buffer run (prims/buffer_lifecycle.rs).
    BufferListUpdateHook = "buffer-list-update-hook",
    KillBufferQueryFunctions = "kill-buffer-query-functions",
    KillBufferPossiblySave = "kill-buffer--possibly-save",
    KillBufferHook = "kill-buffer-hook",
    KillBuffer = "kill-buffer",
    ReplaceBufferInWindows = "replace-buffer-in-windows",
    OtherBuffer = "other-buffer",
    UnlockFile = "unlock-file",
    KillBufferProcesses = "romacs--kill-buffer-processes",
    BufferPredicate = "buffer-predicate",
    BufferFileTruename = "buffer-file-truename",
    // What typing and the change bracket read (insdel.rs, typing.rs).
    PostSelfInsertHook = "post-self-insert-hook",
    TranslationTableForInput = "translation-table-for-input",
    UndoAutoAmalgamate = "undo-auto-amalgamate",
    UndoAutoLastBoundaryAmalgamatingNumber = "undo-auto--last-boundary-amalgamating-number",
    UndoAutoLastBoundaryCause = "undo-auto--last-boundary-cause",
    AmalgamatingUndoLimit = "amalgamating-undo-limit",
    OverwriteMode = "overwrite-mode",
    AbbrevMode = "abbrev-mode",
    AutoFillFunction = "auto-fill-function",
    AutoFillChars = "auto-fill-chars",
    Closure = "closure",
    ElectricIndentPostSelfInsertFunction = "electric-indent-post-self-insert-function",
    ElectricAfterCharPos = "electric--after-char-pos",
    BlinkParenPostSelfInsertFunction = "blink-paren-post-self-insert-function",
    ElectricPairPostSelfInsertFunction = "electric-pair-post-self-insert-function",
    ElectricPairPsif1 = "electric--pair-psif-1",
    ElectricPairSyntaxInfo = "electric-pair-syntax-info",
    UseRegionP = "use-region-p",
    ElectricPairOpenNewlineBetweenPairsPsif = "electric-pair-open-newline-between-pairs-psif",
    ElectricIndentMode = "electric-indent-mode",
    ElectricIndentFunctions = "electric-indent-functions",
    ElectricIndentChars = "electric-indent-chars",
    ElectricPairTextSyntaxTable = "electric-pair-text-syntax-table",
    ElectricPairPairs = "electric-pair-pairs",
    ElectricPairTextPairs = "electric-pair-text-pairs",
    ElectricPairOpenNewlineBetweenPairs = "electric-pair-open-newline-between-pairs",
    InteractiveForm = "interactive-form",
    Eval = "eval",
    List = "list",
    PrefixNumericValue = "prefix-numeric-value",
    SyntaxTable = "syntax-table",
    SyntaxPpssFlushCache = "syntax-ppss-flush-cache",
    SyntaxPropertizeInProcessP = "syntax-propertize--in-process-p",
    SyntaxPpssToplevelPos = "syntax-ppss-toplevel-pos",
    SyntaxPropertizeDone = "syntax-propertize--done",
    SyntaxPpssWide = "syntax-ppss-wide",
    SyntaxPpssNarrow = "syntax-ppss-narrow",
    BeforeChangeFunctions = "before-change-functions",
    AfterChangeFunctions = "after-change-functions",
    FirstChangeHook = "first-change-hook",
    InhibitModificationHooks = "inhibit-modification-hooks",
    UndoAutoUndoableChange = "undo-auto--undoable-change",
    RegionExtractFunction = "region-extract-function",
    SavedRegionSelection = "saved-region-selection",
    DeferAfterChange = "romacs--defer-after-change",
    CombineAfterChangeExecute = "romacs--combine-after-change-execute",
    ChangeLock = "romacs--change-lock",
    SignalBeforeChange = "romacs--signal-before-change",
    SignalAfterChange = "romacs--signal-after-change",
    // What `call-interactively' reads (prims/callint.rs).
    HandleShiftSelection = "handle-shift-selection",
    ShiftSelectMode = "shift-select-mode",
    FuncallInteractively = "funcall-interactively",
    InhibitMouseEventCheck = "inhibit-mouse-event-check",
    BufferReadOnly = "buffer-read-only",
    // What the timer pass reads (prims/timer.rs).
    TimerList = "timer-list",
    TimerIdleList = "timer-idle-list",
    RomacsTimerPassBudget = "romacs-timer-pass-budget",
    // What a debug event and the echo area read (quit.rs, host_input.rs).
    DebugOnEvent = "debug-on-event",
    Sigusr2 = "sigusr2",
    Sigusr1 = "sigusr1",
    CurrentMessage = "current-message",
    MinibufferDepth = "minibuffer-depth",
}

impl Known {
    /// The symbol's name.
    pub(crate) fn name(self) -> &'static str { KNOWN_NAMES[self as usize] }
}

impl Vm {
    /// K's slot, resolved on first use.
    #[inline]
    pub(crate) fn known_slot(&mut self, k: Known) -> usize {
        let slot = self.known_slots[k as usize];
        if slot != usize::MAX { return slot; }
        let slot = self.slot(k.name());
        self.known_slots[k as usize] = slot;
        slot
    }
    /// K's slot, for a reader that cannot resolve it: one of the names
    /// `capture_symbol_slots` resolves as the VM starts.
    #[inline]
    pub(crate) fn known_captured(&self, k: Known) -> usize {
        let slot = self.known_slots[k as usize];
        debug_assert!(slot != usize::MAX, "{} is resolved at startup", k.name());
        slot
    }
    /// K's symbol, as `intern` makes it from its slot.
    #[inline]
    pub(crate) fn known_symbol(&mut self, k: Known) -> Value {
        Value::reference(self.known_slot(k) + 1, 7)
    }
}
