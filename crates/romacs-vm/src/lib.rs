//! A deliberately small Rust register compiler and strand-private VM.
//! There is no dependency on the old evaluator, reader, or byte compiler.
#![deny(private_interfaces, private_bounds)]
// A Fault has drop glue (`Error(String)`), so an eager `ok_or(Fault::..)` builds one and calls its destructor on
// every success. The lazy form builds it on failure only; tests/fault_lazy_lint.rs refuses the eager one.
#![expect(clippy::unnecessary_lazy_evaluations, reason = "Fault has drop glue: an eager Fault costs a destructor call on every success")]
#[cfg(test)]
mod callint_tests;
#[cfg(test)]
mod search_scaling_tests;
#[cfg(test)]
mod insdel_prepare_tests;
#[cfg(test)]
mod change_hold_tests;
#[cfg(test)]
mod undo_auto_quiet_tests;
#[cfg(test)]
mod file_name_handler_tests;
#[cfg(test)]
mod keymap_tests;
#[cfg(test)]
mod lazy_tests;
#[cfg(test)]
mod locals_ownership_tests;
#[cfg(test)]
mod plist_tests;
mod keymap;
mod char_table;
mod graphics;
mod width_rule;
mod map_keymap;
mod where_is;
#[cfg(test)]
mod map_keymap_tests;
mod charset;
mod obarray;
mod names;
mod command_set;
mod command;
mod command_loop;
mod interpreted_closure;
use interpreted_closure::{CaptureBinding, CaptureLayout, CaptureSlot};
mod cell_pairs;
mod oclosure;
mod host_input;
mod typing;
pub use typing::{KeyOutcome, Outcome, SubmittedFrame, TypingPicture, Unattributed};
pub use display::{DisplayAcceptance, Staleness};
mod quit;
mod gap_probe;
pub use gc_mark::{forbid_threads as forbid_gc_threads, set_workers as set_gc_workers};
pub use quit::QuitSignal;
#[cfg(feature = "test-hooks")]
pub use hash::declaration_stores;
#[cfg(feature = "test-hooks")]
pub use treesit::query_memo::SharedGraphsCheck;
mod bidi;
mod layout_host;
mod display_host;
mod session_host;
mod ui;
mod terminal_edits;
mod terminal_host;
mod terminal_keys;
mod process_jobs;
mod subprocess;
mod framing;
mod tls;
mod html;
mod html_entities;
mod xml_read;
pub mod host;
pub mod world;
pub mod flight;
pub mod host_calls;
mod twin;
pub mod compiled_lisp;
mod environment;
mod watchers;
mod user_db;
mod locale_info;
pub use command::{CommandEvent, CommandOutcome, CommandSignal, PointerAction, PointerEvent};
pub use command_loop::IdleRound;
pub use host_input::{HostEvent, HostFrame, HostInput, NativeWindow, QUIT_CHAR};
pub use subprocess::{ProcessWatch, ready_now};
pub use layout_host::LayoutHost;
pub use owner::display::{OwnerDisplay, cursor_colour, placed_animations};
pub use display_host::{DECODE_QUIT, DisplayHost, DocumentCreate, FaceFont, FontEntity, FontQuery, GlyphMetrics, ModelCreate, NO_MODELS, OpenedFont, OtfTable};
pub use graphics::{ImageFacts, ImageQuery, ImageSource};
pub use session_host::SessionHost;
pub use romacs_layout_input::WindowEnd;
pub use terminal_edits::{TerminalBatch, TerminalDelta, TerminalEdit, TerminalPublication};
pub use terminal_host::{DEFAULT_ANSI, TerminalColor, TerminalFallback, TerminalHost, TerminalInputState, TerminalPalette, TerminalSnapshot, TerminalStyle, TerminalStyleRun};
// Maps keyed by slots and ids the VM allocates use FxHash. Maps keyed by
// names, which Lisp, files and the network supply, use foldhash with a random
// seed per map, so a precomputed set of colliding names cannot make their
// lookups quadratic.
use rustc_hash::{FxHashMap as HashMap, FxHashSet as HashSet};
type NameMap<K, V> = std::collections::HashMap<K, V, NameState>;
type NameSet<K> = std::collections::HashSet<K, NameState>;

/// foldhash seeded by values the map itself holds: its own random seed and a
/// shared one this process leaked to the heap. A map in a world image
/// (`world::arena`) then hashes alike in every process that maps it, where
/// foldhash's own `RandomState` reads a seed each process draws anew.
/// Its own seed and the shared one are kept beside the state made of them,
/// so a copy (`Schema::copy`) hashes as its source does; the state, made
/// once, is what every hash starts from.
#[derive(Clone)]
pub(crate) struct NameState {
    state: foldhash::fast::SeedableRandomState,
    seed: u64,
    shared: &'static foldhash::SharedSeed,
}
// SAFETY: its own seed is a number, and its shared seed the one `default`
// leaked to the heap, never foldhash's global one in a writable static.
unsafe impl romacs_snapshot::SnapshotSafe for NameState {}
impl romacs_snapshot::Schema for NameState {
    const LEAF: bool = true;
    fn walk(&self, _: &mut romacs_snapshot::Walk<'_>) {}
    fn any(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }
    fn settle(&mut self, _: &mut romacs_snapshot::Settle) {}
    /// The shared seed leaked again, once for every state that shares it:
    /// a copy holds no reference into its source's heap.
    fn copy(&self, c: &mut romacs_snapshot::Copier) -> Self {
        let address = std::ptr::from_ref(self.shared) as usize;
        let shared = c.leaked(address, |_| Box::leak(Box::new(self.shared.clone())));
        Self { state: foldhash::fast::SeedableRandomState::with_seed(self.seed, shared), seed: self.seed, shared }
    }
}

impl Default for NameState {
    fn default() -> Self {
        use std::hash::BuildHasher;
        static SHARED: std::sync::OnceLock<&'static foldhash::SharedSeed> = std::sync::OnceLock::new();
        let random = || std::collections::hash_map::RandomState::new().hash_one(0u8);
        let shared = *SHARED.get_or_init(|| Box::leak(Box::new(foldhash::SharedSeed::from_u64(random()))));
        let seed = random();
        NameState { state: foldhash::fast::SeedableRandomState::with_seed(seed, shared), seed, shared }
    }
}

impl std::hash::BuildHasher for NameState {
    type Hasher = foldhash::fast::FoldHasher<'static>;
    fn build_hasher(&self) -> Self::Hasher {
        self.state.build_hasher()
    }
}
use std::sync::Arc;
mod code_image;
mod sqlite;
mod foreign;
mod document_host;
pub use document_host::{DocumentHost, set_document_host};
mod treesit;
pub use treesit::native::parses_on_this_thread as treesit_parses_on_this_thread;
pub use treesit::native::comparisons_on_this_thread as treesit_comparisons_on_this_thread;
pub use treesit::native::parses_in_process as treesit_parses_in_process;
pub use treesit::{BundledGrammar, register_bundled_grammars};
mod random;
mod digest;
mod pass;
mod posix_tz;
mod tzfile;
mod undo;
mod insdel;
mod type_names;
mod known_symbols;
mod fontify;
mod change_hold;
mod change_due;
mod indirect;
use romacs_brand as brand;
mod gc;
mod registers;
mod mutator;
mod gc_check;
mod gc_image;
mod functions;
mod epoch;
mod slots;
mod gc_mark;
mod table;
mod handle;
pub use handle::{Arg, Fixed, Local, Rooted};
mod image;
mod frozen;
mod function_codec;
mod isolate;
mod owner;
mod keeper;
pub use isolate::worker_socket as isolate_worker_socket;
pub use isolate::refuse as isolate_refuse;
pub use isolate::set_build_id as isolate_set_build_id;
mod request_code;
mod macro_record;
pub use gc::HeapStats;
pub use image::{ImageBuilder, ImageRegion};
pub mod anchors;
mod active_keymaps;
mod annotation_primitives;
mod annotations;
mod buffer;
mod buffer_order;
mod buffer_swap;
mod bytes;
mod modification;
mod conditions;
mod sealed;
pub mod coordinates;
mod data;
mod bool_vector;
mod lstring;
mod let_forms;
mod symkey;
mod display;
mod display_stats;
mod step_call;
pub use display_stats::TriggerBracket;
mod fringe;
mod tab_bar;
mod overlay_order;
mod window;
mod fontsets;
mod frame;
mod hash;
mod local_vars;
mod intervals;
mod properties;
pub mod text;
mod backtrace;
mod binding_exchange;
mod inspect;
mod profiler;
mod threaded;

mod expand;
mod match_save;
mod prim_call;
mod save_excursion;
mod closure_key;
mod numbers;
mod metadata;
mod variable_definitions;
mod variable_runtime;
mod char_widths;
mod forwarded;
mod eval_depth;
mod eval_data;
mod eval_buffer;
mod source_cache;
mod macroexpand;
pub use source_cache::{DIRECT_NODE_LIMIT, PreparedHandle, SourceCacheStats};
mod bootstrap;
mod capture;
mod loader;
pub use loader::{Step as LoadStep, StepStatus as LoadStepStatus};
mod autoload;
mod eval_form;
mod productivity;
mod protocol;
mod reader;
mod regexp;
mod line_events;
mod syntax_index;
mod markdown;
mod syntax_scan;
mod syntax_summary;
mod surface;
mod tails;
mod prim;

/// Where escapes deferred to a reach wait (`Vm::defer_escape`), and the
/// primitive a reach takes its own with.
const DEFERRED_ESCAPES: &str = "romacs--deferred-escapes";
const TAKE_DEFERRED_ESCAPE: &str = "romacs--take-deferred-escape";
fn take_deferred_escape_form(id: i64) -> Form {
    Form::List(vec![Form::Sym(TAKE_DEFERRED_ESCAPE.into()), Form::Int(id)])
}

pub type Result<T> = std::result::Result<T, String>;
/// Opaque compiler identity. Source APIs cannot construct one.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, romacs_snapshot::Snapshot)]
pub struct GeneratedName(u64);
impl std::fmt::Display for GeneratedName {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(f)
    }
}
#[derive(Clone, Debug, romacs_snapshot::Snapshot)]
pub enum Form {
    Int(i64),
    Float(f64),
    Sym(String),
    /// Compiler-only identity; neither the reader nor JSON transport produces it.
    #[doc(hidden)]
    Generated(GeneratedName),
    List(Vec<Form>),
    String(String),
    Bytes(Vec<u8>),
    Vector(Vec<Form>),
    Dotted(Vec<Form>, Box<Form>),
    /// Compiler-only: a heap object with no source spelling (a closure, a
    /// buffer, ...) carried by a macro expansion or an `eval` datum, exactly
    /// as GNU's evaluator carries it (src/eval.c eval_sub). Produced only by
    /// `Vm::expansion_form`; the object is rooted while the form lives
    /// (`FormObject`), and it must not outlive the compilation that
    /// consumes it, which moves it into a traced `Op::Const`.
    #[doc(hidden)]
    Object(handle::FormObject),
}
// SAFETY: a form's objects are rooted handles (`FormObject`), never raw Values.
unsafe impl crate::brand::Plain for Form {}
impl Form {
    pub fn from_json(v: serde_json::Value) -> Result<Self> {
        match v {
            serde_json::Value::Number(n) => n
                .as_i64()
                .map(Self::Int)
                .or_else(|| n.as_f64().map(Self::Float))
                .ok_or_else(|| "number required".into()),
            serde_json::Value::String(s) => Ok(Self::Sym(s)),
            serde_json::Value::Array(a) => Ok(Self::List(
                a.into_iter().map(Self::from_json).collect::<Result<_>>()?,
            )),
            serde_json::Value::Object(mut o) if o.len() == 1 && o.contains_key("string") => {
                Ok(Self::String(
                    o.remove("string")
                        .unwrap()
                        .as_str()
                        .ok_or("string literal required")?
                        .to_owned(),
                ))
            }
            serde_json::Value::Object(mut o) if o.len() == 1 && o.contains_key("vector") => {
                let a = o.remove("vector").unwrap();
                Ok(Self::Vector(
                    a.as_array()
                        .ok_or("vector literal required")?
                        .iter()
                        .cloned()
                        .map(Self::from_json)
                        .collect::<Result<_>>()?,
                ))
            }
            _ => Err("invalid already-read form transport".into()),
        }
    }
    fn name(&self) -> Result<Name> {
        match self {
            Self::Sym(s) => Ok(Name::Source(s.clone())),
            Self::Generated(id) => Ok(Name::Generated(*id)),
            _ => Err("symbol required".into()),
        }
    }
    fn sym(&self) -> Result<&str> {
        if let Self::Sym(s) = self {
            Ok(s)
        } else {
            Err("symbol required".into())
        }
    }
    fn list(&self) -> Result<&[Form]> {
        if let Self::List(a) = self {
            Ok(a)
        } else if matches!(self, Self::Sym(s) if s == "nil") {
            Ok(&[])
        } else {
            Err("list required".into())
        }
    }
}

/// Two-bit fixnums and three-bit reference tags; private indices move at collection.
#[derive(Clone, Copy, Debug, PartialEq, Eq, romacs_snapshot::Snapshot)]
pub(crate) struct Value(u64);
/// A Value no collection frees or moves: nil, t, unbound, a fixnum, a
/// primitive, or a symbol that is not an obarray's (`reclaim_obarray_symbols`
/// frees those and reuses their slots). Plain data, so orchestration may carry
/// one across a collection point (`brand`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Imm(Value);
// SAFETY: `Imm::new` admits only values no collection frees or moves.
unsafe impl brand::Plain for Imm {}
impl Imm {
    pub(crate) fn new(vm: &Vm, value: Value) -> Option<Self> {
        let fixed = match value.tag() {
            1 | 6 => true,
            7 => value.payload() == 0 || !vm.own_symbol_names.contains_key(&(value.payload() as usize - 1)),
            _ => value == Value::NIL || value == Value::TRUE,
        };
        fixed.then_some(Imm(value))
    }
    pub(crate) fn get(self) -> Value {
        self.0
    }
}
impl Value {
    pub const NIL: Self = Self(0);
    pub const TRUE: Self = Self(2);
    const UNBOUND: Self = Self(7);
    pub const MAX_FIXNUM: i64 = (1i64 << 61) - 1;
    pub const MIN_FIXNUM: i64 = -(1i64 << 61);
    // Logical tags retain their arena numbers. Physical 101 belongs to fixnums;
    // cells use 010 with a one-based payload, leaving bare 010 for t.
    #[inline(always)]
    fn tag(self) -> u64 {
        if self.0 & 3 == 1 {
            1
        } else if self.0 & 7 == 2 && self != Self::TRUE {
            5
        } else {
            self.0 & 7
        }
    }
    #[inline(always)]
    fn payload(self) -> u64 {
        (self.0 >> 3) - u64::from(self.0 & 7 == 2 && self != Self::TRUE)
    }
    pub fn integer(n: i64) -> Result<Self> {
        Self::fixnum(n).ok_or_else(|| "fixnum overflow (bignums not implemented)".into())
    }
    /// The fixnum N, allocation-free for threaded handlers: a Result's error
    /// String, or an out-of-line call returning through a stack slot, stops
    /// LLVM from tail-dispatching to the next handler, so loops would grow
    /// the native stack.
    #[inline(always)]
    pub fn fixnum(n: i64) -> Option<Self> {
        (Self::MIN_FIXNUM..=Self::MAX_FIXNUM).contains(&n).then_some(Self(((n as u64) << 2) | 1))
    }
    fn integer_value(self) -> Option<i64> {
        (self.tag() == 1).then_some((self.0 as i64) >> 2)
    }
    pub fn as_integer(self) -> Result<i64> {
        self.integer_value()
            .ok_or_else(|| "integer required".into())
    }
    const fn reference(index: usize, tag: u64) -> Self {
        if tag == 5 {
            Self((((index as u64) + 1) << 3) | 2)
        } else {
            Self(((index as u64) << 3) | tag)
        }
    }
    /// The payload of a reference of logical tag TAG. Every caller passes a
    /// constant: a tag that is its own three bits (0, 3, 4, 6, 7) is then one
    /// mask and compare, and only fixnums and cells take `tag`'s decode.
    #[inline(always)]
    fn index_if(self, tag: u64) -> Option<usize> {
        match tag {
            0 | 3 | 4 | 6 | 7 => (self.0 & 7 == tag).then_some((self.0 >> 3) as usize),
            _ => (self.tag() == tag).then_some(self.payload() as usize),
        }
    }
    #[inline(always)]
    fn index(self, tag: u64) -> Result<usize> {
        self.index_if(tag).ok_or_else(|| wrong_tag(tag))
    }
    /// Whether this value has logical tag TAG; every caller passes a
    /// constant. A tag that is its own three bits is one mask and compare,
    /// as in `index_if`. `tag() == TAG` also pays the fixnum test, which
    /// LLVM does not fold away: a cons test is 8 instructions against 3.
    #[inline(always)]
    fn tag_is(self, tag: u64) -> bool {
        match tag {
            0 | 3 | 4 | 6 | 7 => self.0 & 7 == tag,
            1 => self.0 & 3 == 1,
            5 => self.0 & 7 == 2 && self != Self::TRUE,
            _ => self.tag() == tag,
        }
    }
    /// The object table entry this object reference names: its index less
    /// one. Nil shares the tag with index 0 and names no object; taking its
    /// entry is the caller's bug, which a debug build stops at and a release
    /// build signals. Neither wraps to a wrong entry.
    fn object_index(self) -> Result<usize> {
        let index = self.index(0)?;
        debug_assert!(index != 0, "object_index: nil names no object table entry");
        index.checked_sub(1).ok_or_else(|| "nil names no object".into())
    }
    /// As `object_index`, None for nil and every other non-object, where
    /// the caller means "no object" by them.
    fn object_index_if(self) -> Option<usize> {
        self.index_if(0)?.checked_sub(1)
    }
}

/// `Value::index`'s refusal, built only when it is one. Callers that test
/// with `index` meet it on ordinary control flow, so its text is copied from
/// a constant rather than formatted.
#[cold]
#[inline(never)]
fn wrong_tag(tag: u64) -> String {
    const TEXT: [&str; 8] = [
        "wrong value type (expected tag 0)", "wrong value type (expected tag 1)",
        "wrong value type (expected tag 2)", "wrong value type (expected tag 3)",
        "wrong value type (expected tag 4)", "wrong value type (expected tag 5)",
        "wrong value type (expected tag 6)", "wrong value type (expected tag 7)",
    ];
    TEXT.get(tag as usize).map_or_else(|| format!("wrong value type (expected tag {tag})"), |&text| text.into())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(usize)]
enum Primitive {
    Add,
    Div,
    Abs,
    Sub,
    Mul,
    Less,
    Equal,
    Inc,
    Dec,
    Cons,
    Car,
    Cdr,
    Length,
    Nreverse,
    Apply,
    Throw,
    Signal,
    Vector,
    Aref,
    Aset,
    CopySequence,
    Assq,
    Setcar,
    Setcdr,
    CurrentBuffer,
    SetBuffer,
    Insert,
    Point,
    PointMin,
    PointMax,
    BufferSize,
    GotoChar,
    CharAfter,
    DeleteRegion,
    ForwardChar,
    BackwardChar,
    BeginningOfLine,
    EndOfLine,
    Substring,
    SearchForward,
    Narrow,
    Widen,
    CharToByte,
    ByteToChar,
    GetProperty,
    SetMultibyte,
    BufferString,
    ByteString,
    EncodeUtf8,
    DecodeUtf8,
    StringToBytes,
    IsMultibyte,
    InsertFileBytes,
    EncodeBufferUtf8,
    DecodeBufferUtf8,
    ProcessLines,
    Format,
    CacheStats,
    CacheClear,
    CacheEntries,
    Load,
    Require,
    Eval,
    Provide,
    Featurep,
    Message,
    List,
    Member,
    Nth,
    Stringp,
    Null,
    Nconc,
    ExpandFileName,
    FileDirectoryP,
    Max,
    Boundp,
    Defalias,
    Get,
    Put,
    BareSymbol,
    Eq,
    Memq,
    RawPropertiesAt,
    GetCharProperty,
    BufferSubstring,
    InsertInherit,
    KillNew,
    CurrentKill,
    YankPart,
    YankFinalize,
    YankPropertyRun,
    YankFontLockFace,
    YankCategory,
    MakeMarker,
    SetMarker,
    CopyMarker,
    MarkerPosition,
    MarkerBuffer,
    MarkerInsertionType,
    SetMarkerInsertionType,
    InsertBeforeMarkers,
    MakeOverlay,
    MoveOverlay,
    DeleteOverlay,
    OverlayStart,
    OverlayEnd,
    OverlayGet,
    OverlayPut,
    OverlaysAt,
    OverlaysIn,
    NextOverlayChange,
    RemoveOverlays,
    Consp,
    CarSafe,
    Symbolp,
    DefineError,
    ErrorMessage,
    // Hash tables: appended, so earlier executable-image indices are unchanged.
    MakeHashTable,
    Gethash,
    Puthash,
    Remhash,
    Clrhash,
    HashTableCount,
    HashTableP,
    HashTableTest,
    HashTableSize,
    HashTableWeakness,
    HashTableRehashSize,
    HashTableRehashThreshold,
    CopyHashTable,
    DefineHashTableTest,
    HashTableKeys,
    HashTableValues,
    HashTableContainsP,
    HashNext,
    HashKeyAt,
    HashValueAt,
    Integerp,
    Fixnump,
    Bignump,
    LookingAt,
    StringMatch,
    MatchString,
    MatchBeginning,
    MatchEnd,
    MatchData,
    ReSearchForward,
    ReSearchBackward,
    PosixLookingAt,
    PosixStringMatch,
    PosixSearchForward,
    PosixSearchBackward,
    SyntaxTable,
    StandardSyntaxTable,
    CopySyntaxTable,
    SetSyntaxTable,
    ModifySyntaxEntry,
    DisplayDefineFace,
    SelectedWindow,
    SelectedFrame,
    WindowBuffer,
    WindowStart,
    WindowPoint,
    FramePixelWidth,
    FramePixelHeight,
    Fset,
    WindowVscroll,
    SetWindowVscroll,
    DisplayError,
    DeleteWindowInternal,
    FrameSelectedWindow,
    MinibufferWindow,
    SetWindowMargins,
    SetWindowParameter,
    SetWindowPoint,
    SetWindowStart,
    WindowTotalHeight,
    SplitWindowInternal,
    WindowResizeApply,
    SetWindowNewPixel,
    WindowNewPixel,
    WindowParent,
    WindowNextSibling,
    WindowPrevSibling,
    WindowChild,
    FrameRootWindow,
    Windowp,
    WindowLiveP,
    WindowParameter,
    WindowParameters,
    WindowMargins,
    WindowPixelWidth,
    WindowPixelHeight,
    WindowTotalWidth,
    DefineKey,
    MakeSparseKeymap,
    Keymapp,
    LookupKey,
    GlobalSetKey,
    CurrentGlobalMap,
    UseLocalMap,
    Kbd,
    MakeObsolete,
    MakeObsoleteVariable,
    SetAdvertisedCallingConvention,
    SymbolValue,
    SpecialVariableP,
    MakeVariableBufferLocal,
    CustomVariableP,
    DefvarBoundp,
    DefvarSetDefault,
    DefvarFileLocal,
    DeepEqual,
    Min,
    Append,
    GetBuffer,
    ForwardLine,
    SwitchToBuffer,
    EmacsLispMode,
    MenuBarMode,
    ForceModeLineUpdate,
    LocateLibrary,
    Daemonp,
    DaemonInitialized,
    Fboundp,
    Set,
    Makunbound,
    MakeLocalVariable,
    TempBuffer,
    // Engine control like `load': it loads a file (autoload.rs).
    AutoloadDoLoad,
    // Engine control like `load': waits for a host key, redisplaying in a
    // nested engine first (host_input.rs).
    ReadHostEvent,
    FormatModeLine,
    Macroexpand,
    ClosureMetadata,
    ClosureDocument,
    MakeInterpretedClosure,
    SearchBackward,
}
/// The file declaring [`PRIMITIVES`], relative to the source tree.
pub(crate) const PRIMITIVES_FILE: &str = file!();
/// A lib.rs primitive's name, for the gap probe (`gap_probe`).
/// One past the largest legacy primitive's ordinal.
pub(crate) fn legacy_primitive_count() -> usize {
    PRIMITIVES.iter().map(|&(_, p)| p as usize + 1).max().unwrap_or(0)
}
/// Every legacy primitive.
pub(crate) fn legacy_primitives() -> impl Iterator<Item = Primitive> {
    PRIMITIVES.iter().map(|&(_, p)| p)
}
pub(crate) fn legacy_primitive_name(primitive: Primitive) -> &'static str {
    PRIMITIVES.iter().find(|(_, p)| *p == primitive).map_or("(legacy)", |(name, _)| name)
}

const PRIMITIVES: &[(&str, Primitive)] = &[
    ("+", Primitive::Add),
    ("/", Primitive::Div),
    ("abs", Primitive::Abs),
    ("-", Primitive::Sub),
    ("*", Primitive::Mul),
    ("<", Primitive::Less),
    ("=", Primitive::Equal),
    ("1+", Primitive::Inc),
    ("1-", Primitive::Dec),
    ("cons", Primitive::Cons),
    ("car", Primitive::Car),
    ("cdr", Primitive::Cdr),
    ("length", Primitive::Length),
    ("nreverse", Primitive::Nreverse),
    ("apply", Primitive::Apply),
    ("throw", Primitive::Throw),
    ("signal", Primitive::Signal),
    ("vector", Primitive::Vector),
    ("aref", Primitive::Aref),
    ("aset", Primitive::Aset),
    ("copy-sequence", Primitive::CopySequence),
    ("assq", Primitive::Assq),
    ("setcar", Primitive::Setcar),
    ("setcdr", Primitive::Setcdr),
    ("current-buffer", Primitive::CurrentBuffer),
    ("set-buffer", Primitive::SetBuffer),
    // The storage kernel under `insert' (prims/insdel.rs), which runs no hooks.
    ("#:vm2-insert", Primitive::Insert),
    ("point", Primitive::Point),
    ("point-min", Primitive::PointMin),
    ("point-max", Primitive::PointMax),
    ("buffer-size", Primitive::BufferSize),
    ("goto-char", Primitive::GotoChar),
    ("char-after", Primitive::CharAfter),
    // The storage kernel under `delete-region' (prims/insdel.rs), which runs no hooks.
    ("#:vm2-delete-region", Primitive::DeleteRegion),
    ("forward-char", Primitive::ForwardChar),
    ("backward-char", Primitive::BackwardChar),
    ("beginning-of-line", Primitive::BeginningOfLine),
    ("end-of-line", Primitive::EndOfLine),
    ("buffer-substring-no-properties", Primitive::Substring),
    ("search-forward", Primitive::SearchForward),
    ("narrow-to-region", Primitive::Narrow),
    ("widen", Primitive::Widen),
    ("position-bytes", Primitive::CharToByte),
    ("byte-to-position", Primitive::ByteToChar),
    ("get-text-property", Primitive::GetProperty),
    ("set-buffer-multibyte", Primitive::SetMultibyte),
    ("buffer-string", Primitive::BufferString),
    ("unibyte-string", Primitive::ByteString),
    ("string-as-unibyte", Primitive::EncodeUtf8),
    ("string-as-multibyte", Primitive::DecodeUtf8),
    ("string-to-unibyte", Primitive::StringToBytes),
    ("multibyte-string-p", Primitive::IsMultibyte),
    ("insert-file-contents-literally", Primitive::InsertFileBytes),
    ("buffer-encode-utf8", Primitive::EncodeBufferUtf8),
    ("buffer-decode-utf8", Primitive::DecodeBufferUtf8),
    ("process-lines", Primitive::ProcessLines),
    ("format", Primitive::Format),
    ("eval-cache-stats", Primitive::CacheStats),
    ("eval-cache-clear", Primitive::CacheClear),
    ("eval-cache-entries", Primitive::CacheEntries),
    ("load", Primitive::Load),
    ("require", Primitive::Require),
    ("eval", Primitive::Eval),
    // `provide' is a T2 defsubr (prims/provide.rs) so it can run load hooks;
    // the row stays because legacy primitive references are table ordinals.
    ("#:vm2-provide", Primitive::Provide),
    ("featurep", Primitive::Featurep),
    ("#:vm2-message", Primitive::Message), // T2 defsubr now (prims/message.rs); the ordinal stays.
    ("list", Primitive::List),
    ("member", Primitive::Member),
    ("nth", Primitive::Nth),
    ("stringp", Primitive::Stringp),
    ("null", Primitive::Null),
    ("#:vm2-nconc", Primitive::Nconc), // T1 defsubr now (prims/fns_seq.rs); the ordinal stays.
    // T2 defsubrs (prims/expand_file_name.rs, prims/filesave.rs) so they can
    // call file name handlers; the rows stay because legacy primitive
    // references are table ordinals.
    ("#:vm2-expand-file-name", Primitive::ExpandFileName),
    ("#:vm2-file-directory-p", Primitive::FileDirectoryP),
    ("max", Primitive::Max),
    ("boundp", Primitive::Boundp),
    ("defalias", Primitive::Defalias),
    ("get", Primitive::Get),
    ("put", Primitive::Put),
    ("bare-symbol", Primitive::BareSymbol),
    ("eq", Primitive::Eq),
    ("memq", Primitive::Memq),
    ("text-properties-at", Primitive::RawPropertiesAt),
    ("get-char-property", Primitive::GetCharProperty),
    ("buffer-substring", Primitive::BufferSubstring),
    // The storage kernel under `insert-and-inherit' (prims/insdel.rs), which runs no hooks.
    ("#:vm2-insert-and-inherit", Primitive::InsertInherit),
    ("kill-new", Primitive::KillNew),
    ("current-kill", Primitive::CurrentKill),
    ("#:vm2-yank-part", Primitive::YankPart),
    ("#:vm2-yank-finalize", Primitive::YankFinalize),
    ("#:vm2-yank-property-run", Primitive::YankPropertyRun),
    (
        "yank-handle-font-lock-face-property",
        Primitive::YankFontLockFace,
    ),
    ("yank-handle-category-property", Primitive::YankCategory),
    ("make-marker", Primitive::MakeMarker),
    ("set-marker", Primitive::SetMarker),
    ("copy-marker", Primitive::CopyMarker),
    ("marker-position", Primitive::MarkerPosition),
    ("marker-buffer", Primitive::MarkerBuffer),
    ("marker-insertion-type", Primitive::MarkerInsertionType),
    (
        "set-marker-insertion-type",
        Primitive::SetMarkerInsertionType,
    ),
    // The storage kernel under `insert-before-markers' (prims/insdel.rs), which runs no hooks.
    ("#:vm2-insert-before-markers", Primitive::InsertBeforeMarkers),
    ("make-overlay", Primitive::MakeOverlay),
    ("move-overlay", Primitive::MoveOverlay),
    ("delete-overlay", Primitive::DeleteOverlay),
    ("overlay-start", Primitive::OverlayStart),
    ("overlay-end", Primitive::OverlayEnd),
    ("overlay-get", Primitive::OverlayGet),
    ("overlay-put", Primitive::OverlayPut),
    ("overlays-at", Primitive::OverlaysAt),
    ("overlays-in", Primitive::OverlaysIn),
    ("next-overlay-change", Primitive::NextOverlayChange),
    ("remove-overlays", Primitive::RemoveOverlays),
    ("consp", Primitive::Consp),
    ("car-safe", Primitive::CarSafe),
    ("symbolp", Primitive::Symbolp),
    ("define-error", Primitive::DefineError),
    ("error-message-string", Primitive::ErrorMessage),
    ("make-hash-table", Primitive::MakeHashTable),
    ("gethash", Primitive::Gethash),
    ("puthash", Primitive::Puthash),
    ("remhash", Primitive::Remhash),
    ("clrhash", Primitive::Clrhash),
    ("hash-table-count", Primitive::HashTableCount),
    ("hash-table-p", Primitive::HashTableP),
    ("hash-table-test", Primitive::HashTableTest),
    ("hash-table-size", Primitive::HashTableSize),
    ("hash-table-weakness", Primitive::HashTableWeakness),
    ("hash-table-rehash-size", Primitive::HashTableRehashSize),
    (
        "hash-table-rehash-threshold",
        Primitive::HashTableRehashThreshold,
    ),
    ("copy-hash-table", Primitive::CopyHashTable),
    ("define-hash-table-test", Primitive::DefineHashTableTest),
    ("hash-table-keys", Primitive::HashTableKeys),
    ("hash-table-values", Primitive::HashTableValues),
    ("hash-table-contains-p", Primitive::HashTableContainsP),
    ("#:vm2-hash-next", Primitive::HashNext),
    ("#:vm2-hash-key", Primitive::HashKeyAt),
    ("#:vm2-hash-value", Primitive::HashValueAt),
    ("integerp", Primitive::Integerp),
    ("fixnump", Primitive::Fixnump),
    ("bignump", Primitive::Bignump),
    ("looking-at", Primitive::LookingAt),
    ("string-match", Primitive::StringMatch),
    ("match-string", Primitive::MatchString),
    ("match-beginning", Primitive::MatchBeginning),
    ("match-end", Primitive::MatchEnd),
    ("match-data", Primitive::MatchData),
    ("re-search-forward", Primitive::ReSearchForward),
    ("re-search-backward", Primitive::ReSearchBackward),
    ("posix-looking-at", Primitive::PosixLookingAt),
    ("posix-string-match", Primitive::PosixStringMatch),
    ("posix-search-forward", Primitive::PosixSearchForward),
    ("posix-search-backward", Primitive::PosixSearchBackward),
    ("syntax-table", Primitive::SyntaxTable),
    ("standard-syntax-table", Primitive::StandardSyntaxTable),
    ("copy-syntax-table", Primitive::CopySyntaxTable),
    ("set-syntax-table", Primitive::SetSyntaxTable),
    ("modify-syntax-entry", Primitive::ModifySyntaxEntry),
    ("#:vm2-defface", Primitive::DisplayDefineFace),
    ("selected-window", Primitive::SelectedWindow),
    ("selected-frame", Primitive::SelectedFrame),
    ("window-buffer", Primitive::WindowBuffer),
    ("window-start", Primitive::WindowStart),
    ("window-point", Primitive::WindowPoint),
    ("frame-pixel-width", Primitive::FramePixelWidth),
    ("frame-pixel-height", Primitive::FramePixelHeight),
    ("fset", Primitive::Fset),
    ("window-vscroll", Primitive::WindowVscroll),
    ("set-window-vscroll", Primitive::SetWindowVscroll),
    ("error", Primitive::DisplayError),
    ("delete-window-internal", Primitive::DeleteWindowInternal),
    ("frame-selected-window", Primitive::FrameSelectedWindow),
    ("minibuffer-window", Primitive::MinibufferWindow),
    ("set-window-margins", Primitive::SetWindowMargins),
    ("set-window-parameter", Primitive::SetWindowParameter),
    ("set-window-point", Primitive::SetWindowPoint),
    ("set-window-start", Primitive::SetWindowStart),
    ("window-total-height", Primitive::WindowTotalHeight),
    ("split-window-internal", Primitive::SplitWindowInternal),
    ("window-resize-apply", Primitive::WindowResizeApply),
    ("set-window-new-pixel", Primitive::SetWindowNewPixel),
    ("window-new-pixel", Primitive::WindowNewPixel),
    ("window-parent", Primitive::WindowParent),
    ("window-next-sibling", Primitive::WindowNextSibling),
    ("window-prev-sibling", Primitive::WindowPrevSibling),
    ("window-child", Primitive::WindowChild),
    ("frame-root-window", Primitive::FrameRootWindow),
    ("windowp", Primitive::Windowp),
    ("window-live-p", Primitive::WindowLiveP),
    ("window-parameter", Primitive::WindowParameter),
    ("window-parameters", Primitive::WindowParameters),
    ("window-margins", Primitive::WindowMargins),
    ("window-pixel-width", Primitive::WindowPixelWidth),
    ("window-pixel-height", Primitive::WindowPixelHeight),
    ("window-total-width", Primitive::WindowTotalWidth),

    ("define-key", Primitive::DefineKey),
    ("make-sparse-keymap", Primitive::MakeSparseKeymap),
    ("keymapp", Primitive::Keymapp),
    // `lookup-key' is a T2 subr (prims/keymap.rs) so menu filters can run.
    ("#:vm2-lookup-key", Primitive::LookupKey),
    ("global-set-key", Primitive::GlobalSetKey),
    ("current-global-map", Primitive::CurrentGlobalMap),
    ("use-local-map", Primitive::UseLocalMap),
    ("kbd", Primitive::Kbd),
    ("make-obsolete", Primitive::MakeObsolete),
    ("make-obsolete-variable", Primitive::MakeObsoleteVariable),
    ("set-advertised-calling-convention", Primitive::SetAdvertisedCallingConvention),
    ("symbol-value", Primitive::SymbolValue),
    ("special-variable-p", Primitive::SpecialVariableP),
    ("make-variable-buffer-local", Primitive::MakeVariableBufferLocal),
    ("custom-variable-p", Primitive::CustomVariableP),
    ("#:vm2-defvar-boundp", Primitive::DefvarBoundp),
    ("#:vm2-defvar-set-default", Primitive::DefvarSetDefault),
    ("#:vm2-defvar-file-local", Primitive::DefvarFileLocal),
    ("equal", Primitive::DeepEqual),
    ("min", Primitive::Min),
    ("append", Primitive::Append),
    ("get-buffer", Primitive::GetBuffer),
    ("forward-line", Primitive::ForwardLine),
    ("switch-to-buffer", Primitive::SwitchToBuffer),
    ("emacs-lisp-mode", Primitive::EmacsLispMode),
    ("menu-bar-mode", Primitive::MenuBarMode),
    ("force-mode-line-update", Primitive::ForceModeLineUpdate),
    ("locate-library", Primitive::LocateLibrary),
    ("daemonp", Primitive::Daemonp),
    ("daemon-initialized", Primitive::DaemonInitialized),
    ("fboundp", Primitive::Fboundp),
    ("set", Primitive::Set),
    ("makunbound", Primitive::Makunbound),
    ("make-local-variable", Primitive::MakeLocalVariable),
    ("#:vm2-temp-buffer", Primitive::TempBuffer),
    // Table index must equal the enum discriminant: append only.
    ("autoload-do-load", Primitive::AutoloadDoLoad),
    ("romacs--read-host-event", Primitive::ReadHostEvent),
    ("format-mode-line", Primitive::FormatModeLine),
    ("macroexpand", Primitive::Macroexpand),
    ("#:vm2-closure-metadata", Primitive::ClosureMetadata),
    ("#:vm2-closure-document", Primitive::ClosureDocument),
    ("make-interpreted-closure", Primitive::MakeInterpretedClosure),
    ("search-backward", Primitive::SearchBackward),
];
#[cfg(test)]
mod rest_tests;

#[derive(Clone, Copy, Debug, romacs_snapshot::Snapshot)]
enum Op {
    Const(usize, Value),
    Move(usize, usize),
    Cell(usize),
    ReadCell(usize, usize),
    WriteCell(usize, usize),
    Global(usize, usize),
    SetGlobal(usize, usize),
    Bind(usize, usize),
    Unbind(usize),
    /// A `let' binding `eval' compiled before its symbol was special
    /// (VM2-LATE-SPECIAL1): (slot, cell).  Bound dynamically when the
    /// symbol is special as the binding is made, its cell then holding
    /// `Value::UNBOUND', which the late reads and writes forward to the
    /// symbol's dynamic value; else the cell keeps the lexical value.
    BindLate(usize, usize),
    /// Ends a late binding: unbinds it when it was made dynamically. (cell)
    UnbindLate(usize),
    /// (destination, cell, slot): a late binding's value.
    ReadLate(usize, usize, usize),
    /// (cell, source, slot): sets a late binding.
    WriteLate(usize, usize, usize),
    /// (destination, cell): t when the late binding was made dynamically.
    LateForwarded(usize, usize),
    Jump(usize),
    Unless(usize, usize),
    Closure(usize, usize, usize),
    Define(usize, usize),
    DefineMacro(usize, usize),
    Call(usize, usize, usize, usize),
    Direct(usize, usize, usize, usize, usize),
    /// A call GNU compiles to a byte code (sealed.rs): the primitive itself,
    /// never the function cell. (destination, symbol slot, first argument, count)
    Sealed(usize, usize, usize, usize),
    Return(usize),
    Catch(usize, usize, usize),
    Condition(usize, Value, usize),
    PopHandlers(usize),
    Protect(usize, usize, usize),
    LeaveProtect(usize),
    ResumeExit,
}
impl Op {
    // Register operands only: slots, function ids, branch targets, and arities
    // are different coordinate spaces. Argument windows stay contiguous because
    // capture pruning removes only unused registers from the frame prefix.
    /// Every register operand, read where `map_registers` would rewrite: a
    /// call's argument window aside, which `window` gives whole.
    fn each_register(&self, visit: &mut impl FnMut(usize)) {
        match *self {
            Self::Const(d, _) | Self::Global(d, _) | Self::Closure(d, _, _) | Self::Condition(d, _, _)
            | Self::Protect(d, _, _) | Self::Direct(d, ..) | Self::Sealed(d, ..) => visit(d),
            Self::Move(d, s) | Self::ReadCell(d, s) | Self::WriteCell(d, s) | Self::ReadLate(d, s, _)
            | Self::WriteLate(d, s, _) | Self::LateForwarded(d, s) | Self::Call(d, s, _, _) | Self::Catch(d, s, _) => {
                visit(d);
                visit(s);
            }
            Self::BindLate(_, r) | Self::UnbindLate(r) | Self::Cell(r) | Self::SetGlobal(_, r) | Self::Bind(_, r)
            | Self::Define(_, r) | Self::DefineMacro(_, r) | Self::Return(r) | Self::LeaveProtect(r)
            | Self::Unless(r, _) => visit(r),
            Self::Unbind(_) | Self::Jump(_) | Self::PopHandlers(_) | Self::ResumeExit => {}
        }
    }
    /// A call's argument window: its first register and its count.
    fn window(&self) -> Option<(usize, usize)> {
        match *self {
            Self::Call(_, _, start, count) | Self::Direct(_, _, _, start, count) | Self::Sealed(_, _, start, count) => {
                Some((start, count))
            }
            _ => None,
        }
    }
    fn map_registers(&mut self, map: &mut impl FnMut(usize) -> usize) {
        match self {
            Self::Const(d, _)
            | Self::Global(d, _)
            | Self::Closure(d, _, _)
            | Self::Condition(d, _, _)
            | Self::Protect(d, _, _) => *d = map(*d),
            Self::Move(d, s) | Self::ReadCell(d, s) | Self::WriteCell(d, s)
            | Self::ReadLate(d, s, _) | Self::WriteLate(d, s, _) | Self::LateForwarded(d, s) => {
                *d = map(*d);
                *s = map(*s);
            }
            Self::BindLate(_, r) | Self::UnbindLate(r) => *r = map(*r),
            Self::Cell(r)
            | Self::SetGlobal(_, r)
            | Self::Bind(_, r)
            | Self::Define(_, r)
            | Self::DefineMacro(_, r)
            | Self::Return(r)
            | Self::LeaveProtect(r)
            | Self::Unless(r, _) => *r = map(*r),
            Self::Call(d, target, start, _) => {
                *d = map(*d);
                *target = map(*target);
                *start = map(*start);
            }
            Self::Direct(d, _, _, start, _) | Self::Sealed(d, _, start, _) => {
                *d = map(*d);
                *start = map(*start);
            }
            Self::Catch(d, tag, _) => {
                *d = map(*d);
                *tag = map(*tag);
            }
            Self::Unbind(_)
            | Self::Jump(_)
            | Self::PopHandlers(_)
            | Self::ResumeExit => {}
        }
    }
    fn visit_values(&mut self, visit: &mut impl FnMut(&mut Value)) {
        match self {
            Self::Const(_, v) | Self::Condition(_, v, _) => visit(v),
            _ => {}
        }
    }
}
#[derive(Clone, Debug, romacs_snapshot::Snapshot)]
struct Function {
    // Compiler-only derived metadata for newly compiled closure trees. Imported
    // executable bodies are never children of a new lexical closure site.
    capture_mutations: Vec<bool>,
    mapped_code: Option<usize>,
    code: Vec<Op>,
    regs: usize,
    captures: usize,
    arity: usize,
    required: usize,
    rest: bool,
    sites: Vec<Vec<usize>>,
    /// R215: a body held UNEXPANDED until its first call, as GNU's evaluator
    /// holds an interpreted closure's body before macroexp.el is loaded.
    /// `code` is empty while this is present; every frame entry forces it.
    lazy: Option<Arc<LazyBody>>,
    /// The binding dialect for interpreting an empty capture environment.
    dynamic: Option<bool>,
    /// Slot 2 metadata in capture-register order, with the local special
    /// declarations. Code images do not record this layout.
    environment: Option<CaptureLayout>,
    /// A compiled-Lisp body not yet decoded (`compiled_lisp`), decoded at
    /// its first call as a `mapped_code` body is. `code` is empty while it
    /// is here.
    pending: Option<Box<PendingBody>>,
    /// The lambda list as written, GNU's interpreted-closure slot 0
    /// (`(aref CLOSURE 0)', which `help-function-arglist' reads). Code
    /// images and source-cache entries holding a generated symbol do not
    /// record it.
    params: Option<Vec<Form>>,
    /// Its structural key (`closure_key`): closures of two lambdas with the
    /// same key and `equal` captures are `equal`, as GNU's are. None where
    /// the source has no canonical spelling; such closures compare by
    /// identity.
    key: Option<u128>,
    /// The function cells its compile expanded through, sorted
    /// (`macro_record`): empty for code no compile here made (images,
    /// compiled Lisp) and for a lazy body until it is forced.
    macros: Box<[macro_record::MacroUse]>,
}
/// A function body a compiled load left in its artifact's bytes
/// (`Vm::decode_pending`), with what the body names: a collection keeps
/// its VALUES (moving them with the heap) and CHILDREN alive, and its
/// inline CACHES claimed, as it would through decoded code.
#[derive(Clone, Debug, romacs_snapshot::Snapshot)]
struct PendingBody {
    bytes: Arc<Vec<u8>>,
    body: std::ops::Range<usize>,
    values: Vec<Value>,
    children: Vec<usize>,
    caches: Vec<usize>,
    /// The artifact's names, as slots.
    names: Arc<Vec<usize>>,
}
/// The unexpanded body of a function defined in GNU's non-eager load regime
/// (src/lread.c:2183: `internal-macroexpand-for-load' not yet fbound).
///
/// `body` is ordinary heap Lisp data: the collector marks it through the
/// owning function's code mark and forwards it with every other code Value
/// (gc.rs). It is dropped, and so becomes garbage, when the body is compiled.
/// Everything else is compiler-owned Rust data and needs no tracing. The
/// captured lexical environment is NOT here: it is the closure's ordinary
/// capture vector, one register per visible lexical binding in `names` order.
#[derive(Clone, Debug, romacs_snapshot::Snapshot)]
struct LazyBody {
    body: Value,
    args: Vec<Form>,
    names: Vec<Name>,
    cells: Vec<bool>,
    /// Which of the captures are late bindings (`Binding::late'), and the
    /// binding each hides (`Binding::shadow').
    lates: Vec<bool>,
    shadows: Vec<Option<GeneratedName>>,
    local_specials: NameSet<String>,
    pending_specials: NameSet<String>,
    dynamic_scope: bool,
    /// A form whose expansion failed and was deferred to its reach (GNU
    /// expands each form when evaluation reaches it). Its own root is
    /// compiled strictly, so a failure signals instead of deferring again.
    deferred: bool,
    /// Compiled for `eval' (`evaluating'): its quoted objects are the very
    /// structure `eval' was handed, as GNU's interpreter evaluates it.
    evaluated: bool,
    /// A deferred form of a loading file's own (`Builder::file_level`).
    file_level: bool,
    /// Made while interpreting a source file (`Mutator::interpreting_source`).
    interpreting: bool,
}
impl LazyBody {
    /// The lexical environment the body compiles in: one binding per
    /// capture register, as the closure was made.
    fn outer(&self) -> NameMap<Name, Binding> {
        self.names
            .iter()
            .zip(&self.cells)
            .enumerate()
            .zip(self.lates.iter().zip(&self.shadows))
            .map(|((reg, (name, &cell)), (&late, &shadow))| (name.clone(), Binding { reg, cell, late, shadow }))
            .collect()
    }
}
#[derive(Clone, Copy)]
struct Binding {
    reg: usize,
    cell: bool,
    /// A late binding: its cell is read and written through the late ops
    /// (`Op::BindLate').
    late: bool,
    /// A late binding's view of the lexical binding of its name it hides,
    /// kept in the environment under this compiler name: while the late
    /// binding is dynamic, GNU's lexical lookups still find that one.
    shadow: Option<GeneratedName>,
}
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, romacs_snapshot::Snapshot)]
enum Name {
    Source(String),
    Generated(GeneratedName),
}
impl Name {
    fn source(&self) -> Option<&str> {
        match self {
            Self::Source(s) => Some(s),
            Self::Generated(_) => None,
        }
    }
}
struct Builder {
    code: Vec<Op>,
    next: usize,
    env: NameMap<Name, Binding>,
    sites: Vec<Vec<usize>>,
    local_specials: NameSet<String>,
    /// GNU's loader order for an unbound head (its loader is its
    /// interpreter): a top-level request (`compile`) or a form deferred to
    /// its reach, never a lambda body nested in one.
    loader_order: bool,
    /// A loading file's form itself (`compile` seeded with the file's
    /// specials), whose value-less defvars declare for the file's rest.
    file_level: bool,
}
impl Builder {
    fn reg(&mut self) -> usize {
        let r = self.next;
        self.next += 1;
        r
    }
    fn emit(&mut self, op: Op) -> usize {
        let i = self.code.len();
        self.code.push(op);
        i
    }
}
/// Validate a lambda list as `Vm::function` does and return
/// (positional parameters, required parameters, &rest present).
fn lambda_arity(args: &[Form]) -> Result<(usize, usize, bool)> {
    let mut positional = 0;
    let mut required = 0;
    let mut optional = false;
    let mut rest = false;
    for (i, arg) in args.iter().enumerate() {
        let name = arg.name()?;
        if name.source() == Some("&optional") && !optional && !rest {
            optional = true;
            continue;
        }
        if name.source() == Some("&rest") && !rest && i + 2 == args.len() {
            rest = true;
            continue;
        }
        // GNU binds a repeated name again; the last binding wins. Any other
        // `&' name is an ordinary parameter to it (funcall_lambda).
        if matches!(name.source(), Some("&optional" | "&rest")) {
            return Err("invalid lambda argument list".into());
        }
        if matches!(name.source(), Some("nil" | "t")) {
            return Err("cannot bind a constant".into());
        }
        if !optional && !rest {
            required += 1;
        }
        positional += 1;
    }
    if rest && positional == 0 {
        return Err("missing rest parameter".into());
    }
    Ok((positional - usize::from(rest), required, rest))
}
#[derive(Clone, Copy, romacs_snapshot::Snapshot)]
struct Cache {
    version: u64,
    target: Value,
}
use slots::Slot;
/// A variable's declaration as one with buffer-local values: written at
/// its first localization (GNU's `SYMBOL_LOCALIZED` and `local_if_set`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, romacs_snapshot::Snapshot)]
enum Localness {
    /// Never localized: no buffer has a local value of it.
    Never,
    /// `make-local-variable`: a buffer has a local once made there.
    Explicit,
    /// `make-variable-buffer-local`: setting it makes the buffer's local.
    Automatic,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, romacs_snapshot::Snapshot)]
enum VariableRedirect {
    /// A slot value whose assignment still needs the general checks.
    Plain,
    /// A plain variable that may be assigned directly to its slot.
    PlainWritable,
    /// GNU `SYMBOL_LOCALIZED`: buffers may hold local values of it, each in
    /// its own store. Set-only: never cleared once published.
    Localized,
    /// A built-in's native default, with per-buffer values as `Localized`'s,
    /// held as the native storage holds them (`Vm::localized_value`).
    LocalizedForwarded(forwarded::Fwd),
    /// GNU `SYMBOL_VARALIAS` (lisp.h): this variable IS another one. Holds a
    /// stable slot ID, never a moving heap Value, so it needs no tracing.
    Alias(usize),
    /// GNU `SYMBOL_FORWARDED` (lisp.h): a built-in variable whose value lives
    /// in runtime storage (`forwarded.rs`), never in the symbol's value cell.
    Forwarded(forwarded::Fwd),
}
/// What a `let` of a variable bound, GNU's `SPECPDL_LET` kinds (eval.c
/// `specbind`): its one value, the default of a variable that has no
/// local in the buffer where the `let` ran, or that buffer's local.
#[derive(Clone, Copy, Debug, PartialEq, Eq, romacs_snapshot::Snapshot)]
pub(crate) enum Let {
    /// `SPECPDL_LET`: a variable with no per-buffer values.
    Plain,
    /// `SPECPDL_LET_DEFAULT`: the default of a localized variable.
    Default,
    /// `SPECPDL_LET_LOCAL`: the owner buffer's local.
    Local,
}
#[derive(Clone, romacs_snapshot::Snapshot)]
struct Closure {
    function: usize,
    captures: Vec<Value>,
    metadata: Vec<Value>,
    document: Value,
}

/// Source interning is compiler-owned; cold faults intern diagnostics. Hot calls use slots and guards.
#[cfg(test)]
#[path = "window_tests.rs"]
mod window_tests;

/// A symbol's declaration as the compiler sees it (`Vm::special_kind`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, romacs_snapshot::Snapshot)]
pub(crate) enum SpecialKind {
    Lexical = 0,
    FileLocal = 1,
    Global = 2,
}
/// One recent_keys entry: an input character or event symbol, or the
/// command it ran, which `recent-keys' shows as (nil . COMMAND).
#[derive(Clone, romacs_snapshot::Snapshot)]
pub(crate) enum RecentKey { Char(i64), Event(String), Command(String) }
/// lossage_limit's default.
pub(crate) const RECENT_KEYS: usize = 300;

/// timefns.c's local time zone after set-time-zone-rule: the process's
/// TZ (the start), the system wall clock (nil or `wall'), GNU's utc_tz
/// (t or 0), or a rule string.
#[derive(Clone, romacs_snapshot::Snapshot)]
pub(crate) enum LocalZone { Process, Wall, Utc, Rule(String) }

/// `Vm::attention`'s bit: a region attached under id pressure asks for a
/// collection soon.
pub(crate) const ATTEND_REGION_COLLECT: u8 = 1;

// What a world image may hold of a VM (`world::safe`): every field, each
// SnapshotSafe or, at rest, checked by `world_quiescent`: the hosts, the
// children and jobs, the mapped code image, the tracking, the lowered code
// (function pointers), the suspended engines (pointers into it), the
// compiled patterns (their SIMD searchers hold function pointers) and the
// idle clock reading (process-relative). The restoring process remakes the
// at-rest fields (`Schema::renew`).
//
// The image's root (`#[snapshot(root)]`), not itself SnapshotSafe: a VM
// enters an image only as the primary, which `world::image::capture`
// validates, never inside a carry, where nothing would.
#[derive(romacs_snapshot::Snapshot)]
#[snapshot(root)]
pub struct Vm {
    // GC_CLASS(Root)
    charsets: charset::Registry,
    // GC_CLASS(Root)
    standard_case_tables: [Value; 4],
    // GC_CLASS(Root)
    json_empty_vector: Value,
    /// The original `:null` and `:false` symbols, even after `unintern`.
    // Their initial-obarray slots are never reclaimed.
    // GC_CLASS(Free)
    json_defaults: [Value; 2],
    /// undo.c's point_before_last_command_or_undo and its buffer.
    // GC_CLASS(Root)
    command_point: (i64, Value),
    /// The slots insdel's bracket reads on every change, once resolved.
    // GC_CLASS(Free)
    change_slots: Option<insdel::ChangeSlots>,
    /// The symbols the native typing path names on every key, each resolved
    /// on first use (usize::MAX until then).
    // GC_CLASS(Free)
    typing_slots: [usize; insdel::TYPING_COUNT],
    /// The symbols `type-of` names, each resolved on first use
    /// (usize::MAX until then).
    // GC_CLASS(Free)
    type_slots: [usize; type_names::TYPE_NAME_COUNT],
    /// The names window queries read (`window::WindowName`), each
    /// resolved on first use (usize::MAX until then).
    // GC_CLASS(Free)
    window_slots: [usize; window::WINDOW_NAME_COUNT],
    /// The symbols the VM's own primitives name (`known_symbols::Known`),
    /// each resolved on first use (usize::MAX until then).
    // GC_CLASS(Free)
    known_slots: [usize; known_symbols::KNOWN_COUNT],
    // GC_CLASS(Free)
    case_symbols_slot: usize,
    /// print.c's print_number_index: the last print-circle label assigned.
    // GC_CLASS(Free)
    print_number_index: usize,
    /// buffer-undo-list's per-buffer index, once looked up.
    // GC_CLASS(Free)
    undo_list_slot: u16,
    // `Shown`'s Values are compared only while `collections` still matches, and
    // `previous` and the bar's caches go the same way; faces are hidden slots.
    // GC_CLASS(Cache)
    display_state: display::DisplayState,
    // GC_CLASS(Free)
    window_state: window::WindowState,
    // GC_CLASS(Free)
    world_version: u64,
    // CELL(Plain)
    #[cfg(test)]
    // GC_CLASS(Free)
    variable_read_probes: std::cell::Cell<usize>,
    #[cfg(test)]
    // GC_CLASS(Free)
    speculative_hits: usize,
    #[cfg(test)]
    // GC_CLASS(Free)
    inline_hits: usize,
    /// Calls a direct site made of a general closure it remembered (`GENERAL_ENTRY`).
    #[cfg(test)]
    // GC_CLASS(Free)
    general_hits: usize,
    /// Applies a direct site made without the generic path.
    #[cfg(test)]
    // GC_CLASS(Free)
    apply_hits: usize,
    #[cfg(test)]
    // GC_CLASS(Free)
    disable_inline: bool,
    #[cfg(test)]
    // GC_CLASS(Free)
    speculative_misses: usize,
    /// Times `buffer_index` resolved the current buffer afresh.
    #[cfg(test)]
    // GC_CLASS(Free)
    buffer_resolutions: usize,
    /// The running mutator's context (`mutator.rs`).
    pub(crate) mutator: mutator::Mutator,
    /// The rest of that context, which no world image holds: the engines'
    /// parked activations and lowered code (`mutator.rs`).
    #[snapshot(at_rest)]
    pub(crate) mutator_rest: mutator::MutatorRest,
    /// Compiled tree-sitter queries by grammar and text (`treesit::query_memo`).
    #[snapshot(at_rest)]
    // Compiled tree-sitter queries by grammar and text: no Value (`treesit::query_memo`).
    // GC_CLASS(Free)
    treesit_queries: treesit::query_memo::Memo,
    /// The char tables read as flat rows (`char_table::flat`).
    #[snapshot(at_rest)]
    // Copies of char tables' entries, dropped at every collection
    // (`clear_collection_caches`) and every char-table write.
    // GC_CLASS(Cache)
    flat_tables: char_table::FlatTables,
    /// The call caches filled since the last collection, up to
    /// `gc::CACHES_FILLED` (`Vm::empty_dead_caches`): only these may name
    /// what a minor frees.
    #[snapshot(at_rest)]
    // GC_CLASS(Free)
    caches_filled: Vec<u32>,
    /// The objects holding char-table nodes (`gc::shares_nodes`), as the
    /// last collection left them all, or None where no collection since a
    /// compaction, a promotion or a restore knows them: the minor that needs
    /// them then asks every object its kind (`Vm::node_holders`).
    #[snapshot(at_rest)]
    // Object indices and call-cache ids, as a minor reads them (gc.rs).
    // GC_CLASS(Free)
    shared_holders: Option<Vec<u32>>,
    /// `char_table::writes` when the last collection or promotion ended:
    /// while it is unchanged, no char-table node was written since, and a
    /// minor reads no holder of one (`Vm::node_holders`). 0 after a restore,
    /// which the process's count is past once anything wrote a node.
    #[snapshot(at_rest)]
    // GC_CLASS(Free)
    node_writes: u64,
    /// Romacs's own mode-line segment values (`romacs-mode-line-*`) as
    /// the expander's forms, by variable slot, while the value is the same
    /// object: dropped when that value dies, rewritten when it moves.
    #[snapshot(at_rest)]
    // An entry goes when the value it was converted from dies (gc.rs), and
    // a moving collection rewrites that value.
    // GC_CLASS(Cache)
    mode_line_forms: std::collections::HashMap<usize, (Value, Form)>,
    /// GNU's image caches (graphics.rs): facts of the images frames have
    /// loaded, their pixels the display host's.
    #[snapshot(at_rest)]
    // GC_CLASS(Free)
    images: graphics::ImageCache,
    /// The closures `(lambda ...)' lists called as functions compiled to,
    /// by the list object (`Vm::lambda_list_closure`): an ephemeron, each
    /// entry traced while its list lives and moved with it (`Vm::weak_round`).
    #[snapshot(at_rest)]
    // An ephemeron table: unlike `mode_line_forms`, whose entries keep
    // nothing alive, an entry here is traced while its list, the key, lives
    // (gc.rs `weak_round`), so what it holds survives through it.
    // GC_CLASS(Root)
    lambda_lists: std::collections::HashMap<u64, source_cache::LambdaList>,
    /// The status bar's last fitted line, kept for a click to read
    /// (`Vm::status_bar_target'); its object constants are traced handles.
    #[snapshot(at_rest)]
    // A `Band`: its object constants are `Rooted` handles, and its `rule` keeps
    // a `CharTableView` no root list reads. Inert: those Values reach only
    // `== NIL` and `integer_value()` (width_rule.rs), so a stale one changes
    // nothing.
    // GC_CLASS(Cache)
    status_bar_line: Option<display::BarLine>,
    // GC_CLASS(Free)
    loader: loader::Loader,
    // GC_CLASS(Free)
    source_cache: source_cache::SourceCache,
    // GC_CLASS(Free)
    macros: HashSet<usize>,
    /// profiler.c's CPU and memory profilers (`profiler.rs`).
    #[snapshot(at_rest)]
    // GC_CLASS(Root)
    profiler: profiler::Profiler,
    /// A host event a `switch-frame' event went before, and the id of the
    /// top-level frame it came from: the next read's (host_input.rs).
    #[snapshot(at_rest)]
    // GC_CLASS(Free)
    deferred_event: Option<(host_input::HostEvent, Option<u64>)>,
    /// The native keys command steps read, and the frames that showed
    /// what the steps did (typing.rs).
    #[snapshot(at_rest)]
    // GC_CLASS(Free)
    typing: typing::Typing,
    /// This VM's key to the UI its host attached on the host's thread
    /// (ui.rs): the layout, session, display and terminal hosts live
    /// there, not in the VM.
    /// Detach every host before moving a VM to another thread.
    #[snapshot(at_rest)]
    // GC_CLASS(Free)
    ui_key: Option<ui::UiKey>,
    /// The visual configuration Lisp asked for (`romacs--effect-set'),
    /// which the open display shows.
    #[snapshot(at_rest)]
    // GC_CLASS(Free)
    visual: Box<romacs_display_protocol::VisualConfig>,
    /// keyboard.c timer_idleness_start_time: when the command loop began
    /// waiting idle for a key, while it does.
    #[snapshot(at_rest)]
    // GC_CLASS(Free)
    idle_since: Option<std::time::Instant>,
    /// `romacs--redisplay-since-mark': None unmarked; marked, the first
    /// redisplay's microseconds after the mark, None until it runs.
    // GC_CLASS(Free)
    redisplay_since_mark: Option<Option<u64>>,
    /// The windows redisplay left plain for a first parse (`land_treesit').
    // GC_CLASS(Free)
    treesit_plain: Vec<u64>,
    /// The frame being built shows a small edit before its parse
    /// (`defer_parse'): the windows it leaves as they are.
    // GC_CLASS(Free)
    treesit_deferred: Option<Vec<u64>>,
    /// A parse that frame defers runs on a thread, whose landing wakes the
    /// next (`land_treesit').
    // GC_CLASS(Free)
    treesit_running: bool,
    /// keyboard.c force_quit_count: `C-g's in a row that found `quit-flag' set.
    // GC_CLASS(Free)
    force_quit_count: u8,
    /// The escapes deferred to a reach so far (`defer_escape`): each one`s
    /// id, never used again, so code compiled for a spent one takes no other.
    // GC_CLASS(Free)
    deferred_escapes: i64,
    /// Blocking waits reached where no other turn could run (`Vm::block`).
    // GC_CLASS(Free)
    unswitchable_waits: u64,
    /// `quit-flag', `inhibit-quit' and `throw-on-input''s symbol slots, for
    /// the evaluator's quit polls (quit.rs).
    // GC_CLASS(Free)
    quit_slots: [usize; 3],
    /// The symbols face primitives compare against.
    // Interned symbols, which no collection frees, and indices.
    // GC_CLASS(Free)
    pub(crate) face_keys: crate::prim::FaceKeys,
    /// The slots of `debug-on-event' and of the user signal events, in
    /// host::USER_SIGNAL_NAMES's order (`Vm::debug_event_mask').
    // GC_CLASS(Free)
    debug_event_slots: [usize; 3],
    /// `current-message' and `minibuffer-depth''s symbol slots, the symbols
    /// Lisp read since startup calls (`Vm::echo_current').
    // GC_CLASS(Free)
    echo_function_slots: [usize; 2],
    /// The symbol slots the timer primitives read (prims/timer.rs
    /// `TIMER_SLOT_NAMES').
    // GC_CLASS(Free)
    pub(crate) timer_slots: [usize; 6],
    /// The symbol slots the process wait reads (prims/process_wait.rs
    /// `WAIT_SLOT_NAMES').
    // GC_CLASS(Free)
    pub(crate) wait_slots: [usize; crate::prim::prims::process_wait::WAIT_SLOTS],
    /// Counts keymap stores and parent changes, GNU's two flushes of the
    /// reverse-map cache `where-is-internal' keeps (keymap.c where_is_cache).
    // GC_CLASS(Free)
    keymap_generation: u64,
    #[snapshot(at_rest)]
    // GC_CLASS(Free)
    process_jobs: process_jobs::Jobs,
    /// GNU process.c chan_process and friends: subprocess descriptors.
    #[snapshot(at_rest)]
    // GC_CLASS(Free)
    subprocesses: subprocess::Table,
    // GC_CLASS(Free)
    environment_snapshot: Option<Vec<Vec<u8>>>,
    /// SYMBOL_TRAPPED_WRITE base slots: variables with watchers (watchers.rs).
    // GC_CLASS(Free)
    trapped: HashSet<usize>,
    /// etc/DOC as last read, keyed by path and modification time
    /// (prims/doc.rs). None in a copy, which reads it again if it needs it.
    #[snapshot(fresh)]
    // GC_CLASS(Free)
    doc_file: Option<(std::path::PathBuf, std::time::SystemTime, std::sync::Arc<prim::prims::doc::DocFile>)>,
    /// The terminals' hosts this process runs (`terminal_host.rs`): none in
    /// a copy, whose process has its own.
    #[snapshot(fresh)]
    // GC_CLASS(Root)
    terminal_bindings: Vec<terminal_host::TerminalBinding>,
    /// The buffer list's order (buffer_order.rs): roots for collection.
    // The buffer list's order: read at every mark and rewritten when objects
    // move. Its buffers' name slots are symbols Lisp can set, so the order
    // roots them itself (buffer_order.rs).
    // GC_CLASS(Root)
    buffer_order: buffer_order::BufferOrder,
    /// The numbers of the signature the last window change functions run
    /// saw (host_input.rs `window_change_signature'); its objects are in a
    /// slot, which the collector updates.
    // GC_CLASS(Free)
    window_change_seen: Vec<u64>,
    /// The macro cells the open compiles expanded through, by scope
    /// (`macro_record`).
    // GC_CLASS(Free)
    macro_record: macro_record::MacroRecord,
    #[snapshot(at_rest)]
    // GC_CLASS(Free)
    image: Option<std::sync::Arc<ImageRegion>>,
    /// Frozen regions by id (`frozen.rs`); index 0 is the image above.
    #[snapshot(at_rest)]
    // A frozen region's symbols, read once it is marked. Written when it is
    // placed and when its hash tables are put in, both before it is returned
    // and before any heap Value names it, with no collection between
    // (frozen.rs), so no store.
    // GC_CLASS(Rescanned)
    regions: frozen::Regions,
    #[snapshot(at_rest)]
    // GC_CLASS(Free)
    region_free: Vec<usize>,
    /// The regions attached since the last collection, which a minor frees
    /// when it does not reach them (`Vm::sweep_young_regions`).
    #[snapshot(at_rest)]
    // GC_CLASS(Free)
    region_young: Vec<usize>,
    /// Why the step path must stop, one bit a reason (`ATTEND_*`): the one
    /// test a generated call's return makes, whatever the reason, as GNU's
    /// pending-signals word. `ATTEND_REGION_COLLECT`: three quarters of the
    /// region ids are live, collect at the next entry (`frozen.rs`).
    #[snapshot(at_rest)]
    // GC_CLASS(Free)
    attention: u8,
    /// Worker isolates and, in a worker, the parent peer (`isolate.rs`).
    #[snapshot(at_rest)]
    // GC_CLASS(Free)
    isolates: isolate::Isolates,
    /// This session's keeper, once attached (`keeper.rs`).
    #[snapshot(at_rest)]
    // GC_CLASS(Free)
    keeper: Option<keeper::Link>,
    /// This process's live images (`world::save`): the pass under way and
    /// its writer, which an image never holds.
    #[snapshot(at_rest)]
    // GC_CLASS(Free)
    live_image: world::save::Saver,
    /// GNU inotify.c inotifyfd: the file notification instance, made by
    /// the first watch and closed with the last (`prim/leaf/inotify.rs`).
    #[snapshot(at_rest)]
    // GC_CLASS(Free)
    inotify: Option<std::os::fd::OwnedFd>,
    // GC_CLASS(Free)
    buffer_slot: usize,
    /// The internal variable whose bindings are an edit's holds (`change_hold.rs`).
    // GC_CLASS(Free)
    pub(crate) hold_slot: usize,
    // GC_CLASS(Free)
    pub(crate) multibyte_slot: usize,
    // GC_CLASS(Free)
    truncate_lines_slot: usize,
    /// The slots of `permanent-local' and `permanent-local-hook', the
    /// properties `kill-all-local-variables' asks each Lisp local about, and
    /// of the hook it runs first.
    // GC_CLASS(Free)
    pub(crate) permanent_local_slot: usize,
    // GC_CLASS(Free)
    pub(crate) permanent_local_hook_slot: usize,
    // GC_CLASS(Free)
    pub(crate) change_major_mode_hook_slot: usize,
    /// The slot of `obarray`, the variable, kept from its making
    /// (`Vm::slot`); `usize::MAX` until then (`Vm::initial_obarray`).
    // GC_CLASS(Free)
    obarray_slot: usize,
    /// Owner of syntax.c's defun-start cache (`BufferState::defun_start`).
    // GC_CLASS(Free)
    defun_start_epoch: u64,
    /// The last id given a forward list scan's leaf read carried across a
    /// stop for Lisp (`syntax_index::forward`): one counter for every
    /// buffer's index, so a rerun in another buffer never joins a read.
    // GC_CLASS(Free)
    pub(crate) suspension_ids: u64,
    // An alias names a symbol slot, a Value in all but type.
    // GC_CLASS(Owed)
    variable_redirects: Vec<Option<VariableRedirect>>,
    /// Storage of GNU's built-in (C) variables; collector roots (`gc.rs`).
    // GC_CLASS(Root)
    forwarded: forwarded::Forwarded,
    /// The input streams (GNU's KBOARDs, `command_loop/stream.rs`), reached
    /// through `streams` and `streams_mut`; collector roots.
    // The input streams and the reads in progress (command_loop/stream.rs).
    // GC_CLASS(Root)
    streams: command_loop::Streams,
    /// The key reads in progress and the reader's scratch
    /// (`command_loop::Reads`): no image holds a read; collector roots.
    #[snapshot(at_rest)]
    // GC_CLASS(Root)
    reads: command_loop::Reads,
    // GC_CLASS(Free)
    fixnum_slots: [usize; 2],
    /// `char-property-alias-alist' and `default-text-properties', which
    /// textget reads for every property a character does not have.
    // GC_CLASS(Free)
    textget_slots: [usize; 2],
    // GC_CLASS(Free)
    gc_stats: HeapStats,
    /// The flight recorder's text digests for this VM's steps (flight.rs).
    // GC_CLASS(Free)
    flight_texts: flight::TextDigests,
    /// Where the last collection's time went (`romacs--gc-phases').
    // GC_CLASS(Free)
    gc_times: gc::GcTimes,
    /// What the last mark counted (`garbage-collect's statistics).
    // GC_CLASS(Free)
    gc_census: gc::Census,
    /// The restored world image, as `make_image_permanent` found it.
    // The restored image's symbols of obarrays of their own, by slot: roots of
    // every full (a minor reclaims no symbol); the rest of it holds no Value.
    // GC_CLASS(Root)
    world_image: gc_image::WorldImage,
    /// The collections since the usage log last read them.
    // GC_CLASS(Free)
    collection_log: gc::CollectionLog,
    // GC_CLASS(Free)
    gc_retained: usize,
    /// Payload bytes (string text, vector slots) allocated since the last
    /// collection, which GNU charges to `consing_until_gc' with the objects
    /// themselves (alloc.c make_uninit_multibyte_string, allocate_vectorlike).
    // GC_CLASS(Free)
    gc_payload_bytes: usize,
    /// `gc_payload_bytes` as the last collection left it: what the minors
    /// since the last full promoted (`Vm::minor`).
    #[snapshot(at_rest)]
    // GC_CLASS(Free)
    payload_settled: usize,
    /// Vector and record slots the last collection kept, which it traced:
    /// with `gc_retained', the live heap the proportional rule paces by, so
    /// a big kept vector spaces out the collections that trace it.
    // GC_CLASS(Free)
    gc_retained_slots: usize,
    /// Compiled code units (IR ops, lowered instructions) the last
    /// collection traced: with `gc_retained', what a collection traverses.
    // GC_CLASS(Free)
    gc_code: usize,
    /// An embedder's pacing floor (`set_collection_floor'), which replaces
    /// the Lisp pacing variables while set.
    // GC_CLASS(Free)
    gc_floor: Option<usize>,
    /// In a child forked for one job: the heap it was forked with and the
    /// growth over it allowed, in objects (`Vm::set_job_budget`).
    // GC_CLASS(Free)
    job_budget: Option<(usize, usize)>,
    /// The payload the last collection kept, as allocation charges it
    /// (`data::payload_bytes`), measured only for a job's budget
    /// (`Vm::job_live`).
    // GC_CLASS(Free)
    gc_retained_payload: usize,
    /// Test mode: a moving collection at every Nth Lisp entry (`gc.rs`).
    // GC_CLASS(Free)
    gc_stress: gc::Stress,
    /// What the funnels have handed out (gc.rs).
    // GC_CLASS(Free)
    allocation: gc::Allocation,
    /// The initial obarray's names, by their bytes (names.rs).
    // GC_CLASS(Free)
    names: names::Names,
    /// By slot, whether `names' maps the slot's name to it: membership of
    /// the initial obarray, answered without hashing the name.
    // GC_CLASS(Free)
    initial_obarray: Vec<bool>,
    // GC_CLASS(Free)
    symbol_names: Vec<String>,
    // The symbols the collector reclaims once unreached, by slot, with the
    // names they were made with: those of obarrays of their own and the
    // uninterned. Read for the symbols marked, which these are only if reached.
    // GC_CLASS(Rescanned)
    own_symbol_names: HashMap<usize, Value>,
    // Which of those are uninterned (`make-symbol'), in no obarray.
    // GC_CLASS(Free)
    uninterned_slots: HashSet<usize>,
    // The names interned symbols were made with: kept as long as they are.
    // GC_CLASS(Root)
    permanent_symbol_names: HashMap<u64, Value>,
    /// The symbol names made since the last collection, the only ones a
    /// minor can find young: those `keep_symbol_name` took, and those
    /// of symbols of obarrays of their own (`own_symbol_names`).
    #[snapshot(at_rest)]
    // What that map took since the last collection: a minor's roots for it,
    // a full reading the map; emptied at every collection.
    // GC_CLASS(Root)
    names_added: Vec<Value>,
    // GC_CLASS(Free)
    obarray_free_slots: Vec<usize>,
    // GC_CLASS(Free)
    generated_symbols: HashMap<GeneratedName, usize>,
    // GC_CLASS(Free)
    generated_slots: HashMap<usize, GeneratedName>,
    // GC_CLASS(Root)
    slots: slots::Slots,
    // GC_CLASS(Free)
    specials: NameSet<String>,
    /// Bumped whenever a symbol stops being special or an uninterned one's
    /// declaration changes: with the size of `specials', which an insertion
    /// that matters grows, it keys `special_cache'.
    // GC_CLASS(Free)
    special_changes: u64,
    /// Per slot, `slot_is_special''s last answer and the key it held under
    /// (`Vm::special_key'), for the late bindings' check at each `let'.
    // GC_CLASS(Free)
    special_cache: Vec<u64>,
    // Each function's ops hold constants, traced from the code that is live.
    // GC_CLASS(Root)
    functions: functions::Functions,
    // GC_CLASS(Root)
    request_code: request_code::RequestCode,
    /// By argument count, the permanent function through which native code
    /// calls Lisp (`threaded::Vm::reader_call`), compiled at first use.
    // GC_CLASS(Free)
    reader_trampolines: Vec<Option<usize>>,
    // GC_CLASS(Barrier)
    closures: table::Table<Closure>,
    // GC_CLASS(Barrier)
    cells: table::Table<Value>,
    // A paired cell's trace pushes the pair's Value, and its writes will shade.
    // GC_CLASS(Owed)
    cell_pairs: cell_pairs::CellPairs,
    /// fns.c `random's generator, seeded from entropy as at GNU startup.
    // GC_CLASS(Free)
    random: random::Random,
    /// A world build's P tracking (`world`); None outside build mode.
    #[snapshot(at_rest)]
    // GC_CLASS(Free)
    tracking: Option<Box<world::Tracking>>,
    /// glibc's localtime_offset: the last mktime result's difference from
    /// its local time, where the next encode-time starts its search.
    // GC_CLASS(Free)
    mktime_offset: i64,
    /// glibc's rule_dstoff, which __tzfile_default lends a rule-less TZ.
    // GC_CLASS(Free)
    tz_rule_dstoff: i64,
    /// The local time zone set-time-zone-rule installed.
    // GC_CLASS(Free)
    local_zone: LocalZone,
    /// keyboard.c recent_keys: the last input events and the commands they
    /// ran, as names (the heap may compact under the command loop).
    // GC_CLASS(Free)
    recent_keys: std::collections::VecDeque<RecentKey>,
    /// keyboard.c lossage_limit: how many RECENT_KEYS entries are kept.
    // GC_CLASS(Free)
    lossage_limit: usize,
    // GC_CLASS(Barrier)
    conses: table::Table<(Value, Value)>,
    // GC_CLASS(Barrier)
    objects: table::Table<data::Object>,
    // CELL(Held)
    // Weak references to nodes the case tables own. After the objects
    // that own those nodes: a copy meets them there first, in steps, and
    // these only point at its copies (`Copier::rc_weak`).
    // GC_CLASS(Cache)
    native_case_roots: [std::sync::Weak<std::sync::Mutex<char_table::CharTableNode>>; 4],
    /// The objects that name a buffer: each buffer's markers and overlays
    /// (GNU's BUF_MARKERS and overlay trees) and the windows, so a buffer's
    /// or a window are found without walking the heap. None until
    /// `referrers` first lists them; a collection keeps it, without what
    /// died and with what moved where it went (`Referrers::forget`,
    /// `Referrers::forward`). A chain may name a member that left it.
    // GC_CLASS(Cache)
    referrers: Option<buffer::Referrers>,
    /// The `all-completions' walks begun, and the case ranges the latest
    /// one folds with: (walk, canon table root, ranges)
    /// (prim/leaf/completion.rs `walk_case_ranges').
    // GC_CLASS(Free)
    completion_walks: u64,
    /// The symbols M-x lists (`command_set.rs`).
    // GC_CLASS(Free)
    command_set: command_set::CommandSet,
    // GC_CLASS(Free)
    completion_case_memo: Option<(u64, usize, std::sync::Arc<Vec<(u32, u32, i64)>>)>,
    // GC_CLASS(Cache)
    caches: Vec<Cache>,
    /// alloc.c's `finalizers': every finalizer not yet found unreachable.
    /// Not roots; the collector dooms those it does not reach.
    // Not roots: the collector dooms those it does not reach.
    // GC_CLASS(Cache)
    finalizers: Vec<Value>,
    /// alloc.c's `doomed_finalizers': unreachable finalizers kept alive
    /// until `romacs--run-finalizers' calls their functions.
    // GC_CLASS(Root)
    doomed_finalizers: std::collections::VecDeque<Value>,
    /// A collection ended since `post-gc-hook' last ran or was found nil (`Vm::post_gc_hook_due').
    // GC_CLASS(Free)
    post_gc_due: bool,
    /// A collection found a list for `undo-outer-limit-function`, and the
    /// aftermath has not looked (`Vm::take_undo_offer`).
    // GC_CLASS(Free)
    undo_offers_due: bool,
    // Custom symbols' entries are read with their symbol, and will shade at their store.
    // GC_CLASS(Owed)
    conditions: conditions::Registry,
    /// Embedder `Rooted` handles; see handle.rs. None in a copy, which no
    /// embedder holds.
    #[snapshot(fresh)]
    // GC_CLASS(Root)
    rooted: handle::RootSet,
}
impl Default for Vm {
    fn default() -> Self {
        Self::new()
    }
}
impl Vm {
    /// Embedder pacing in place of `gc-cons-threshold' and
    /// `gc-cons-percentage': collect once the heap holds at least OBJECTS and
    /// twice what the last collection retained. Hosts and tests use it to
    /// force or defer collection. Checked only at strand wait points; not a
    /// hard memory limit.
    pub fn set_collection_floor(&mut self, objects: usize) {
        self.gc_floor = Some(objects.max(1));
    }
    /// The collector's measure of the heap: private objects plus the
    /// weight of the frozen regions attached (`frozen.rs`).
    pub fn heap_objects(&self) -> usize {
        self.private_objects() + self.region_weight()
    }
    pub(crate) fn private_objects(&self) -> usize {
        self.conses.live() + self.cells.live() + self.closures.live() + self.objects.live()
    }
    /// The specials that say how text properties are read and yanked
    /// (textprop.c, subr.el), and the slots `get-text-property' reads.
    fn declare_text_property_specials(&mut self) {
        self.declare_special_raw("default-text-properties", Value::NIL);
        self.declare_special_raw("char-property-alias-alist", Value::NIL);
        self.textget_slots = [self.slot("char-property-alias-alist"), self.slot("default-text-properties")];
        for name in ["text-property-default-nonsticky", "yank-excluded-properties", "yank-handled-properties"] {
            self.specials.insert(name.into());
        }
    }

    // SMELL(long-function): the VM's one constructor, a field a line
    pub fn new() -> Self {
        // emacs_wd is taken when Emacs starts, not when first used.
        let _ = environment::startup_directory();
        let mut vm = Self {
            charsets: charset::Registry::default(),
            standard_case_tables: [Value::NIL; 4],
            json_empty_vector: Value::NIL,
            json_defaults: [Value::NIL; 2],
            command_point: (0, Value::NIL),
            change_slots: None,
            typing_slots: [usize::MAX; insdel::TYPING_COUNT],
            type_slots: [usize::MAX; type_names::TYPE_NAME_COUNT],
            window_slots: [usize::MAX; window::WINDOW_NAME_COUNT],
            known_slots: [usize::MAX; known_symbols::KNOWN_COUNT],
            case_symbols_slot: usize::MAX,
            print_number_index: 0,
            undo_list_slot: u16::MAX,
            display_state: display::DisplayState::new(),
            window_state: window::WindowState::default(),
            world_version: 1,
            #[cfg(test)]
            variable_read_probes: std::cell::Cell::new(0),
            #[cfg(test)]
            speculative_hits: 0,
            #[cfg(test)]
            inline_hits: 0,
            #[cfg(test)]
            general_hits: 0,
            #[cfg(test)]
            apply_hits: 0,
            #[cfg(test)]
            disable_inline: false,
            #[cfg(test)]
            speculative_misses: 0,
            #[cfg(test)]
            buffer_resolutions: 0,
            mutator: mutator::Mutator::new(),
            mutator_rest: mutator::MutatorRest::default(),
            treesit_queries: treesit::query_memo::Memo::default(),
            flat_tables: char_table::FlatTables::default(),
            shared_holders: None,
            node_writes: 0,
            caches_filled: Vec::new(),
            names_added: Vec::new(),
            payload_settled: 0,
            mode_line_forms: Default::default(),
            images: Default::default(),
            lambda_lists: Default::default(),
            status_bar_line: None,
            loader: loader::Loader::default(),
            source_cache: source_cache::SourceCache::default(),
            macros: HashSet::default(),
            profiler: profiler::Profiler::default(),
            deferred_event: None,
            typing: typing::Typing::default(),
            ui_key: None,
            visual: Box::default(),
            idle_since: None,
            redisplay_since_mark: None,
            treesit_plain: Vec::new(),
            treesit_deferred: None,
            treesit_running: false,
            force_quit_count: 0,
            deferred_escapes: 0,
            unswitchable_waits: 0,
            quit_slots: [0; 3],
            face_keys: crate::prim::FaceKeys::EMPTY,
            debug_event_slots: [0; 3],
            echo_function_slots: [0; 2],
            timer_slots: [0; 6],
            wait_slots: [0; crate::prim::prims::process_wait::WAIT_SLOTS],
            keymap_generation: 0,
            process_jobs: process_jobs::Jobs::default(),
            subprocesses: subprocess::Table::default(),
            environment_snapshot: Some(environment::snapshot()),
            trapped: HashSet::default(),
            doc_file: None,
            terminal_bindings: Vec::new(),
            buffer_order: buffer_order::BufferOrder::default(),
            window_change_seen: Vec::new(),
            macro_record: macro_record::MacroRecord::default(),
            image: None,
            regions: frozen::Regions::default(),
            region_free: Vec::new(),
            region_young: Vec::new(),
            attention: 0,
            isolates: isolate::Isolates::default(),
            keeper: None,
            live_image: world::save::Saver::default(),
            inotify: None,
            buffer_slot: 0,
            hold_slot: 0,
            multibyte_slot: 0,
            truncate_lines_slot: usize::MAX,
            permanent_local_slot: usize::MAX,
            permanent_local_hook_slot: usize::MAX,
            change_major_mode_hook_slot: usize::MAX,
            obarray_slot: usize::MAX,
            defun_start_epoch: 0, suspension_ids: 0,
            variable_redirects: Vec::new(),
            forwarded: forwarded::Forwarded::default(),
            streams: command_loop::Streams::default(),
            reads: command_loop::Reads::default(),
            fixnum_slots: [usize::MAX; 2],
            textget_slots: [usize::MAX; 2],
            gc_stats: HeapStats::default(),
            flight_texts: Default::default(),
            gc_times: Default::default(),
            gc_census: Default::default(),
            world_image: gc_image::WorldImage::default(),
            collection_log: gc::CollectionLog::default(),
            gc_retained: 0,
            gc_payload_bytes: 0,
            gc_retained_slots: 0,
            gc_code: 0,
            gc_floor: None,
            job_budget: None,
            gc_retained_payload: 0,
            gc_stress: gc::Stress::from_env(),
            allocation: Default::default(),
            names: names::Names::default(),
            initial_obarray: Vec::new(),
            symbol_names: vec![],
            own_symbol_names: HashMap::default(),
            permanent_symbol_names: HashMap::default(),
            uninterned_slots: HashSet::default(),
            native_case_roots: std::array::from_fn(|_| std::sync::Weak::new()),
            obarray_free_slots: Vec::new(),
            generated_symbols: HashMap::default(),
            generated_slots: HashMap::default(),
            slots: slots::Slots::default(),
            specials: NameSet::default(),
            special_changes: 0,
            special_cache: Vec::new(),
            functions: functions::Functions::default(),
            request_code: request_code::RequestCode::default(),
            reader_trampolines: Vec::new(),
            closures: Default::default(),
            cells: Default::default(),
            cell_pairs: cell_pairs::CellPairs::default(),
            random: random::Random::from_entropy(),
            tracking: None,
            mktime_offset: 0,
            tz_rule_dstoff: 0,
            local_zone: LocalZone::Process,
            recent_keys: std::collections::VecDeque::new(),
            lossage_limit: RECENT_KEYS,
            conses: Default::default(),
            objects: Default::default(),
            referrers: None,
            completion_walks: 0,
            command_set: command_set::CommandSet::default(),
            completion_case_memo: None,
            caches: vec![],
            finalizers: vec![],
            doomed_finalizers: Default::default(),
            post_gc_due: false,
            undo_offers_due: false,
            conditions: conditions::Registry::default(),
            rooted: handle::RootSet::default(),
        };
        // The built-in property keys are the first symbols, each at its
        // place among them: Rust names them as constants.
        for (index, name) in properties::Key::BUILTIN.iter().enumerate() {
            assert_eq!(vm.slot(name), index, "the built-in property key `{name}' is not symbol {index}");
        }
        for index in 0..PRIMITIVES.len() {
            let d = prim::descriptor(index).unwrap();
            let i = vm.slot(d.name());
            vm.slots[i].function = Value::reference(index, 6);
        }
        vm.register_generated();
        let not = vm.slot("not");
        vm.slots[not].function = Value::reference(Primitive::Null as usize, 6);
        vm.declare_special_raw("#:vm2-current-buffer", Value::NIL);
        vm.buffer_slot = vm.slot("#:vm2-current-buffer");
        vm.declare_special_raw(change_hold::HOLD, Value::NIL);
        vm.hold_slot = vm.slot(change_hold::HOLD);
        vm.declare_special_raw("enable-multibyte-characters", Value::TRUE);
        vm.multibyte_slot = vm.slot("enable-multibyte-characters");
        vm.declare_special_raw(
            "most-positive-fixnum",
            Value::integer(Value::MAX_FIXNUM).unwrap(),
        );
        vm.declare_special_raw(
            "most-negative-fixnum",
            Value::integer(Value::MIN_FIXNUM).unwrap(),
        );
        vm.fixnum_slots = [
            vm.slot("most-positive-fixnum"),
            vm.slot("most-negative-fixnum"),
        ];
        vm.initialize_loader();
        vm.initialize_autoload();
        vm.declare_fileio_specials();
        // HOST(slot:exec-path, slot:initial-environment, slot:process-environment): declares the
        // environment specials by name; reads no slot
        vm.specials.extend(["process-environment".into(), "initial-environment".into(), "exec-path".into()]);
        // C specials are special before their symbols are first interned, so
        // already-read forms compile their bindings dynamically.
        vm.specials.extend(forwarded::C_SPECIALS.iter().map(|v| v.name)
            .filter(|name| !forwarded::NOT_SPECIAL.contains(name)).map(str::to_owned));
        vm.capture_symbol_slots();
        vm.declare_special_raw("inhibit-eol-conversion", Value::NIL);
        vm.declare_special_raw("text-quoting-style", Value::NIL);
        vm.declare_special_raw("internal--text-quoting-flag", Value::TRUE);
        vm.declare_text_property_specials();
        vm.declare_special_raw("font-lock-defaults", Value::NIL);
        // keyboard.c:13843: the command that entered the innermost
        // minibuffer, which read_minibuf binds (lisp/vm/minibuf.el).
        vm.declare_special_raw("current-minibuffer-command", Value::NIL);
        for name in [
            "kill-ring",
            "kill-buffer-hook",
            "kill-buffer-query-functions",
            "kill-ring-yank-pointer",
            "yank-undo-function",
            // minibuf.c's DEFVAR that call-interactively adds to
            // (callint.c:792-795). The command variables it saves and
            // restores are input-stream cells (forwarded.rs, Fwd::Stream).
            "command-history",
            // minibuf.c / buffer.c DEFVARs read by call-interactively's
            // add-to-history fallback and `*' code. GNU's buffer-read-only
            // is per-buffer; VM2's is one global (DIVERGENCES VM2-CALLINT1).
            "history-delete-duplicates",
            "buffer-read-only",
            "inhibit-read-only",
            "inhibit-mouse-event-check",
        ] {
            vm.declare_special_raw(name, Value::NIL);
        }
        vm.declare_special_raw("kill-ring-max", Value::integer(120).unwrap());
        // minibuf.c: DEFVAR_LISP ("history-length", ...) = make_fixnum (100).
        vm.declare_special_raw("history-length", Value::integer(100).unwrap());
        vm.declare_special_raw("case-fold-search", Value::TRUE);
        vm.declare_special_raw("completion-ignore-case", Value::NIL);
        vm.declare_special_raw("completion-regexp-list", Value::NIL);
        vm.declare_special_raw("case-symbols-as-words", Value::NIL);
        vm.case_symbols_slot = vm.slot("case-symbols-as-words");
        // Declared automatically local at its first lookup (`Vm::binding`).
        vm.declare_special_raw("inhibit-changing-match-data", Value::NIL);
        vm.declare_special_raw("#:vm2-match-buffer", Value::NIL);
        vm.declare_special_raw("#:vm2-standard-syntax", Value::NIL);
        vm.declare_special_raw("parse-sexp-lookup-properties", Value::NIL);
        vm.initialize_conditions();
        for name in ["float-output-format", "print-gensym", "print-continuous-numbering", "print-number-table", "print-integers-as-characters", "print-unreadable-function", "print-charset-text-property", "print-symbols-bare"] {
            vm.declare_special_raw(name, Value::NIL);
        }
        vm.declare_special_raw("print-quoted", Value::TRUE);
        vm.declare_special_raw("standard-output", Value::TRUE);
        // xdisp.c: GNU ERT uses the native log limit when collecting results.
        vm.declare_special_raw("message-log-max", Value::integer(1000).unwrap());
        vm.declare_special_raw("meta-prefix-char", Value::integer(27).unwrap());
        let command_error_default = vm.intern("command-error-default-function");
        vm.declare_special_raw("command-error-function", command_error_default);
        let ignore = vm.intern("ignore");
        vm.declare_special_raw("pre-redisplay-function", ignore);
        vm.declare_special_raw("this-command-keys-shift-translated", Value::NIL);
        // HOST(delayed-variable): declares the variable; reads no slot
        vm.declare_special_raw("transient-mark-mode", Value::NIL);
        vm.declare_special_raw("standard-input", Value::TRUE);
        for name in ["print-length", "print-level", "print-escape-nonascii", "print-escape-multibyte", "print-escape-control-characters", "print-circle", "print-escape-newlines", "menu-bar-mode", "truncate-lines"] {
            vm.declare_special_raw(name, Value::NIL);
        }
        vm.declare_special_raw("buffer-list-update-hook", Value::NIL);
        vm.declare_special_raw("macroexp--dynvars", Value::NIL);
        vm.truncate_lines_slot = vm.slot("truncate-lines");
        vm.permanent_local_slot = vm.slot("permanent-local");
        vm.permanent_local_hook_slot = vm.slot("permanent-local-hook");
        vm.change_major_mode_hook_slot = vm.slot("change-major-mode-hook");
        vm.declare_special_raw("menu-bar-lines", Value::integer(0).unwrap());
        vm.specials.insert("major-mode".into());
        // GNU's DEFVAR macros mark every built-in variable special.
        for name in forwarded::Forwarded::names() {
            vm.specials.insert(name.into());
        }
        vm.json_defaults = [":null", ":false"].map(|name| {
            let slot = vm.slot(name);
            let symbol = Value::reference(slot + 1, 7);
            vm.set_var(slot, symbol);
            symbol
        });
        vm.finish_initialization()
    }

    fn finish_initialization(mut self) -> Self {
        // Code-image loading reuses this constructor before replacing the
        // symbol catalog. Intrinsic redirects must therefore start cold too;
        // retaining Plain here would mask an image's already-interned plist.
        self.variable_redirects.clear();
        self.slots.clear_written_since_restore();
        self
    }
    /// The symbols the VM reads by slot from its first form on, interned in
    /// this order: the quit polls', the face primitives', `debug-on-event''s
    /// and the user signals', and the echo guard's public functions.
    fn capture_symbol_slots(&mut self) {
        self.quit_slots = ["quit-flag", "inhibit-quit", "throw-on-input"].map(|name| self.slot(name));
        self.face_keys = crate::prim::FaceKeys::new(self);
        let [usr2, usr1] = crate::host::USER_SIGNAL_NAMES;
        self.debug_event_slots = ["debug-on-event", usr2, usr1].map(|name| self.slot(name));
        self.echo_function_slots = ["current-message", "minibuffer-depth"].map(|name| self.slot(name));
        self.timer_slots = crate::prim::prims::timer::TIMER_SLOT_NAMES.map(|name| self.slot(name));
        self.wait_slots = crate::prim::prims::process_wait::WAIT_SLOT_NAMES.map(|name| self.slot(name));
    }
    /// Publish a semantic function-cell write atomically with both invalidators.
    /// Slot stamps retain precise source-macro dependencies; the world epoch
    /// guards speculative dispatch, including intervening writes to other slots.
    fn define_function(&mut self, slot: usize, value: Value, is_macro: bool) -> Result<()> {
        if self.tracking.is_some() {
            self.tracked_function(slot);
        }
        let world = self
            .world_version
            .checked_add(1)
            .ok_or("world version overflow")?;
        let version = self.slots[slot]
            .version
            .checked_add(1)
            .ok_or("function version overflow")?;
        let old = std::mem::replace(&mut self.slots[slot].function, value);
        self.charge_definition(old, value);
        let previous = std::mem::replace(&mut self.slots[slot].version, version);
        if is_macro {
            self.macros.insert(slot);
        } else {
            self.macros.remove(&slot);
        }
        self.world_version = world;
        self.command_set.changed(slot);
        if self.macro_record.named(slot) {
            self.log_macro_write(slot, previous);
        }
        Ok(())
    }
    /// Record whether `names' maps SLOT's name to SLOT.
    fn set_initial_obarray(&mut self, slot: usize, interned: bool) {
        if self.initial_obarray.len() <= slot { self.initial_obarray.resize(slot + 1, false); }
        self.initial_obarray[slot] = interned;
        // A void symbol's interning changes no command.
        if self.slots.get(slot).is_some_and(|s| !matches!(s.function, Value::NIL | Value::UNBOUND)) {
            self.command_set.changed(slot);
        }
    }
    /// Whether SLOT's symbol is interned in the initial obarray: whether
    /// SLOT's own name names it (`names`), found without hashing the name.
    fn in_initial_obarray(&self, slot: usize) -> bool {
        self.initial_obarray.get(slot).copied().unwrap_or(false)
    }
    fn slot(&mut self, name: &str) -> usize {
        match self.names.get(name) {
            Some(&i) => i,
            None => self.new_slot(name, names::text_key(name)),
        }
    }
    /// The slot of a new symbol interned in the initial obarray, named NAME
    /// (key text) whose key (names.rs) is KEY: no name names it yet.
    fn new_slot(&mut self, name: &str, key: Box<[u8]>) -> usize {
        let i = self.slots.len();
        self.names.insert_key(key, i);
        // A reused slot names another symbol now (Vm::special_cache).
        self.special_changes += 1;
        self.set_initial_obarray(i, true);
        self.symbol_names.push(name.to_owned());
        self.slots.push(Slot::new());
        self.initialize_variable_redirect(name, i);
        self.initialize_annotation_slot(name, i);
        self.initialize_case_table_slot(name, i);
        self.initialize_face_slot(name, i);
        self.initialize_environment_slot(name);
        self.initialize_c_special(name, i);
        if name == "charset-list" { self.ensure_charsets(); }
        prim::initialize_coding_slot(self, name);
        // The first `obarray' is the variable, its slot kept as GNU's
        // `Vobarray' is its symbol's; one interned after it was uninterned
        // is a plain symbol, as in GNU.
        if name == "obarray" && self.obarray_slot == usize::MAX {
            self.obarray_slot = i;
            let cell_value = self.allocate_object(data::Object::Obarray(Box::new(obarray::Obarray::new(3, true))));
            self.set_var(i, cell_value);
            self.specials.insert(name.to_owned());
        }
        i
    }
    fn generated_symbol(&mut self, id: GeneratedName) -> Value {
        let slot = if let Some(&slot) = self.generated_symbols.get(&id) {
            slot
        } else {
            let slot = self.slots.len();
            self.symbol_names.push(format!("#:vm2-temp-{id}"));
            self.slots.push(Slot::new());
            self.generated_symbols.insert(id, slot);
            self.generated_slots.insert(slot, id);
            slot
        };
        Value::reference(slot + 1, 7)
    }
    /// How the compiler treats NAME, for cache validity: the two kinds of
    /// special compile differently (a global special binds lambda parameters
    /// dynamically, a file-local one only `let`, VM2-VD1), so a cache key must
    /// tell them apart.
    pub(crate) fn special_kind(&self, name: &str) -> SpecialKind {
        if self.specials.contains(name) {
            SpecialKind::Global
        } else if self.mutator.file_specials.contains(name) {
            SpecialKind::FileLocal
        } else {
            SpecialKind::Lexical
        }
    }
    /// Declare before compilation; only these names get dynamic let bindings.
    pub(crate) fn declare_special_raw(&mut self, name: &str, value: Value) {
        self.specials.insert(name.to_owned());
        let i = self.slot(name);
        self.set_var(i, value);
    }
    pub fn compile(&mut self, form: &Form) -> Result<usize> {
        self.compile_entry(form, &NameMap::default(), NameSet::default()).map(|(id, _)| id)
    }
    fn compile_entry(
        &mut self, form: &Form, outer: &NameMap<Name, Binding>, mut specials: NameSet<String>,
    ) -> Result<(usize, Vec<Name>)> {
        if self.mutator.compile_depth == 0 {
            self.mutator.pending_specials.clear();
            self.macro_record.expansions = 0;
            self.mutator.expanded_symbols.clear();
        }
        self.mutator.compile_depth += 1;
        if std::mem::take(&mut self.mutator.seed_file_specials) {
            specials.extend(self.mutator.file_specials.iter().cloned());
        }
        self.mutator.loader_order_request = true;
        let scope = self.open_request_scope();
        let result = self.function(&[], std::slice::from_ref(form), outer, &specials);
        self.close_scope(scope);
        self.mutator.compile_depth -= 1;
        if self.mutator.compile_depth == 0 {
            self.mutator.pending_specials.clear();
        }
        result
    }
    fn install_function(&mut self, function: Function) -> usize {
        self.install_code(function)
    }
    /// Compile one function. Its builder keeps constants in untraced Rust
    /// storage while macro expansion runs Lisp, so it holds collection.
    fn function(
        &mut self,
        args: &[Form],
        body: &[Form],
        outer: &NameMap<Name, Binding>,
        local_specials: &NameSet<String>,
    ) -> Result<(usize, Vec<Name>)> {
        self.mutator.gc_holds += 1;
        let scope = self.open_function_scope();
        let result = self.build_function(args, body, outer, local_specials);
        self.close_scope(scope);
        self.mutator.gc_holds -= 1;
        result
    }
    fn build_function(
        &mut self,
        args: &[Form],
        body: &[Form],
        outer: &NameMap<Name, Binding>,
        local_specials: &NameSet<String>,
    ) -> Result<(usize, Vec<Name>)> {
        let keep_captures = std::mem::take(&mut self.mutator.keep_captures);
        let key_extra = std::mem::take(&mut self.mutator.closure_key_extra);
        let mut b = Builder {
            code: vec![],
            next: 0,
            env: NameMap::default(),
            sites: vec![],
            local_specials: local_specials.clone(),
            loader_order: std::mem::take(&mut self.mutator.loader_order_request),
            file_level: std::mem::take(&mut self.mutator.file_level_request),
        };
        // Stable order is essential: HashMap iteration order is not a closure ABI.
        let mut names: Vec<_> = outer.keys().cloned().collect();
        names.sort();
        for name in &names {
            let reg = b.reg();
            b.env.insert(
                name.clone(),
                Binding {
                    reg,
                    cell: outer[name].cell,
                    late: outer[name].late,
                    shadow: outer[name].shadow,
                },
            );
        }
        let mut dynamic = 0;
        let mut parameters = Vec::new();
        let mut required = 0;
        let mut optional = false;
        let mut rest = false;
        for (i, arg) in args.iter().enumerate() {
            let name = arg.name()?;
            if name.source() == Some("&optional") && !optional && !rest {
                optional = true;
                continue;
            }
            if name.source() == Some("&rest") && !rest && i + 2 == args.len() {
                rest = true;
                continue;
            }
            if matches!(name.source(), Some("&optional" | "&rest")) {
                return Err("invalid lambda argument list".into());
            }
            if !optional && !rest {
                required += 1;
            }
            parameters.push(arg);
        }
        if rest && parameters.is_empty() {
            return Err("missing rest parameter".into());
        }
        for arg in &parameters {
            let name = arg.name()?;
            if matches!(name.source(), Some("nil" | "t")) {
                return Err("cannot bind a constant".into());
            }
            let reg = b.reg();
            // Deliberately does NOT consult `b.local_specials`, unlike `let`.
            // GNU's `funcall_lambda` (`src/eval.c:3433`) binds arguments by
            // consing onto `lexenv` whenever `lexenv` is non-nil and never
            // checks a local-special marker, while `Flet`/`FletX` do check
            // `declared_special` and the interpreter environment. So a
            // one-argument `(defvar x)` reaches a later `let` but never a
            // lambda parameter. Verified on live GNU 32.0.50 interpreted with
            // `lexical-binding: t`: the parameter form signals `void-variable`
            // while the `let` form answers 18.
            if self.binds_dynamically(&b, &name, false) {
                let slot = self.name_slot(&name);
                b.emit(Op::Bind(slot, reg));
                dynamic += 1;
            } else {
                let cell = true;
                b.env.insert(name, Binding { reg, cell, late: false, shadow: None });
                if cell {
                    b.emit(Op::Cell(reg));
                }
            }
        }
        // BODY holds the executable forms, its metadata already parsed
        // (`closure'). Leading `declare' forms run nothing: do not invoke a
        // user-defined `declare' macro for them.
        let mut code = body;
        while matches!(code.first(), Some(Form::List(items)) if matches!(items.first(), Some(Form::Sym(name)) if name == "declare"))
        {
            code = &code[1..];
        }
        let deferred = self.deferred_escapes;
        let r = self.progn(&mut b, code)?;
        // An escape deferred while this body compiled belongs to the
        // evaluation that compiled it. A reach it passed over has not taken
        // it, so the body's end does, inside that same evaluation; every
        // later run finds it gone (`expansion_failed`).
        for id in deferred + 1..=self.deferred_escapes {
            self.expr_now(&mut b, &take_deferred_escape_form(id))?;
        }
        if dynamic != 0 {
            b.emit(Op::Unbind(dynamic));
        }
        b.emit(Op::Return(r));
        let mutations = self.classify_bindings(&mut b);
        // Discover actual free variables from compiled operands, after macro
        // expansion and lexical shadowing. Nested lambdas have already pruned
        // their sites, so transitive free variables are included precisely.
        let used = used_captures(&mut b, names.len(), keep_captures);
        let capture_mutations = mutations[..names.len()]
            .iter()
            .zip(&used)
            .filter_map(|(&mutated, &keep)| keep.then_some(mutated || keep_captures))
            .collect();
        let retained = used.iter().filter(|&&keep| keep).count();
        let removed = names.len() - retained;
        if removed != 0 {
            let mut remap = vec![0; names.len()];
            let mut next = 0;
            for (i, &keep) in used.iter().enumerate() {
                remap[i] = next;
                next += usize::from(keep);
            }
            let mut map = |r: usize| {
                if r < remap.len() {
                    remap[r]
                } else {
                    r - removed
                }
            };
            for op in &mut b.code {
                op.map_registers(&mut map);
            }
            for r in b.sites.iter_mut().flatten() {
                *r = map(*r);
            }
            b.next -= removed;
            names = names
                .into_iter()
                .zip(used)
                .filter_map(|(name, keep)| keep.then_some(name))
                .collect();
        }
        let macros = self.function_record();
        let id = self.install_function(Function {
            capture_mutations,
            mapped_code: None,
            environment: Some(self.capture_layout(&names, outer, local_specials, Some(&b.code))),
            code: optimize(b.code, &b.sites, b.next),
            regs: b.next,
            captures: names.len(),
            arity: parameters.len() - usize::from(rest),
            required,
            rest,
            sites: b.sites,
            lazy: None,
            pending: None,
            dynamic: Some(self.mutator.dynamic_scope),
            params: Some(args.to_vec()),
            key: closure_key::of_forms(self, &closure_key::Context { dynamic: self.mutator.dynamic_scope, names: &names, specials: local_specials }, args, body, &key_extra),
            macros,
        });
        Ok((id, names))
    }
    fn progn(&mut self, b: &mut Builder, forms: &[Form]) -> Result<usize> {
        let mut out = b.reg();
        b.emit(Op::Const(out, Value::NIL));
        for f in forms {
            out = self.expr(b, f)?;
        }
        Ok(out)
    }
    fn lookup(&mut self, b: &mut Builder, name: &str) -> usize {
        let r = b.reg();
        if let Some(&v) = b.env.get(&Name::Source(name.to_owned())) {
            self.read_binding(b, &Name::Source(name.to_owned()), v, r);
        } else {
            let s = self.slot(name);
            b.emit(Op::Global(r, s));
        }
        r
    }
    fn lambda(&mut self, b: &mut Builder, args: &[Form], body: &[Form]) -> Result<usize> {
        // A lambda inside another's body that sees no lexical binding, as
        // `with-eval-after-load' wraps a `defun', compiles at its first
        // call: GNU's interpreter decides whether each `let' binds
        // dynamically when it runs, after the files loaded since have
        // declared their variables special (VM2-LATE-SPECIAL1).
        if self.mutator.lazy_regime || ((self.mutator.lambda_depth > 0 || self.mutator.evaluating) && b.env.is_empty()) {
            return self.lazy_lambda(b, args, body, false);
        }
        // Eager compilation keeps the lambda list and capture names, but
        // only a lazily held body keeps its source forms.
        self.mutator.lambda_depth += 1;
        let compiled = self.function(args, body, &b.env, &b.local_specials);
        self.mutator.lambda_depth -= 1;
        let (id, names) = match compiled {
            Ok(function) => function,
            // Loading a function must not execute its body. Keep the owner's
            // constant-binding rejection at call time, without aborting all
            // later declarations in an otherwise valid GNU source file.
            Err(error) if self.source_load_active() && error.contains("constant") => {
                return self.lazy_lambda(b, args, body, true);
            }
            Err(error) => return Err(error),
        };
        let regs = names.iter().map(|n| b.env[n].reg).collect();
        let site = b.sites.len();
        b.sites.push(regs);
        let r = b.reg();
        b.emit(Op::Closure(r, id, site));
        Ok(r)
    }
    /// A `defmacro' BODY's executable forms: byte-run.el's `defmacro' keeps
    /// its docstring out of the body, as `function' would.
    fn macro_body<'a>(&self, body: &'a [Form]) -> &'a [Form] {
        if body.len() > 1 && self.form_is_string(&body[0]) { &body[1..] } else { body }
    }
    /// R215: a closure over an UNEXPANDED body, compiled at its first call.
    /// It captures every visible lexical binding, since free variables are unknown
    /// until expansion. Each capture is reported as mutated, so no binding
    /// it can see is ever unboxed out from under the later compilation.
    fn lazy_lambda(&mut self, b: &mut Builder, args: &[Form], body: &[Form], deferred: bool) -> Result<usize> {
        let key_extra = std::mem::take(&mut self.mutator.closure_key_extra);
        let (arity, required, rest) = lambda_arity(args)?;
        let mut names: Vec<Name> = b.env.keys().cloned().collect();
        names.sort();
        let cells = names.iter().map(|n| b.env[n].cell).collect();
        let lates = names.iter().map(|n| b.env[n].late).collect();
        let shadows = names.iter().map(|n| b.env[n].shadow).collect();
        let body_value = self.literal(&Form::List(body.to_vec()))?;
        let lazy = LazyBody {
            body: body_value,
            args: args.to_vec(),
            names: names.clone(),
            cells,
            lates,
            shadows,
            local_specials: b.local_specials.clone(),
            pending_specials: self.mutator.pending_specials.clone(),
            dynamic_scope: self.mutator.dynamic_scope,
            deferred,
            evaluated: self.mutator.evaluating,
            file_level: deferred && b.file_level,
            interpreting: self.mutator.interpreting_source,
        };
        let macros = self.lazy_record();
        let id = self.install_function(Function {
            capture_mutations: vec![true; names.len()],
            mapped_code: None,
            code: vec![],
            regs: names.len() + arity + usize::from(rest),
            captures: names.len(),
            arity,
            required,
            rest,
            sites: vec![],
            dynamic: Some(self.mutator.dynamic_scope),
            environment: Some(self.capture_layout(&names, &b.env, &b.local_specials, None)),
            lazy: Some(Arc::new(lazy)),
            pending: None,
            params: Some(args.to_vec()),
            key: closure_key::of_forms(self, &closure_key::Context { dynamic: self.mutator.dynamic_scope, names: &names, specials: &b.local_specials }, args, body, &key_extra),
            macros,
        });
        let regs = names.iter().map(|n| b.env[n].reg).collect();
        let site = b.sites.len();
        b.sites.push(regs);
        let r = b.reg();
        b.emit(Op::Closure(r, id, site));
        Ok(r)
    }
    /// Expand and compile a lazily held body in place, keeping its function
    /// ID and capture layout so every closure already made from it, and every
    /// cache naming it, now runs the compiled code. Its Lisp (macro
    /// expansion) runs inside the builder, which holds collection. On failure the
    /// body stays lazy, so the next call expands again, as GNU does.
    pub(crate) fn force_lazy(&mut self, id: usize) -> Result<()> {
        let Some(lazy) = self.functions.get(id).and_then(|f| f.lazy.clone()) else {
            return Ok(());
        };
        // A body `eval' compiles keeps each quoted object itself, as GNU's
        // interpreter evaluates the very structure it was handed.
        let body = if lazy.evaluated { self.eval_datum_form(lazy.body)? } else { self.expansion_form(lazy.body, 0)? };
        let body = match body {
            Form::List(forms) => forms,
            Form::Sym(nil) if nil == "nil" => vec![],
            _ => return Err("invalid lazy body".into()),
        };
        let outer = lazy.outer();
        let saved_regime = std::mem::replace(&mut self.mutator.lazy_regime, true);
        let saved_defer = std::mem::replace(&mut self.mutator.defer_expansion_errors, true);
        let saved_strict = std::mem::replace(&mut self.mutator.strict_root, lazy.deferred);
        let saved_scope = std::mem::replace(&mut self.mutator.dynamic_scope, lazy.dynamic_scope);
        let saved_pending = std::mem::replace(&mut self.mutator.pending_specials, lazy.pending_specials.clone());
        let saved_evaluating = std::mem::replace(&mut self.mutator.evaluating, lazy.evaluated);
        let saved_interpreting = std::mem::replace(&mut self.mutator.interpreting_source, lazy.interpreting);
        if self.mutator.compile_depth == 0 {
            self.macro_record.expansions = 0;
            self.mutator.expanded_symbols.clear();
        }
        self.mutator.compile_depth += 1;
        self.mutator.keep_captures = true;
        let scope = self.open_detached_scope();
        // A deferred form is evaluated at its reach, as GNU's interpreter
        // evaluates it: an unbound head is named before the arguments run.
        self.mutator.loader_order_request = lazy.deferred;
        self.mutator.file_level_request = lazy.file_level;
        // REENTRY(compile_lazy_request, held): an open compiler builder holds collection
        let result = self.compile_lazy_request(&lazy.args, &body, &outer, &lazy.local_specials);
        self.close_scope(scope);
        self.mutator.keep_captures = false;
        self.mutator.compile_depth -= 1;
        self.mutator.lazy_regime = saved_regime;
        self.mutator.defer_expansion_errors = saved_defer;
        self.mutator.strict_root = saved_strict;
        self.mutator.dynamic_scope = saved_scope;
        self.mutator.pending_specials = saved_pending;
        self.mutator.interpreting_source = saved_interpreting;
        self.mutator.evaluating = saved_evaluating;
        let (compiled, names) = result?;
        if names != lazy.names {
            return Err("lazy body changed its capture layout".into());
        }
        let mut function = self.take_compiled_function(compiled);
        function.capture_mutations = vec![true; names.len()];
        // The closure stays the one its key named before its first call.
        function.key = self.functions[id].key;
        function.macros = macro_record::union(&self.functions[id].macros, &function.macros);
        self.functions.set(id, Arc::new(function));
        Ok(())
    }
    fn expr(&mut self, b: &mut Builder, f: &Form) -> Result<usize> {
        // GNU macro output can be much deeper than the reader's source
        // nesting. Protect recursive Rust compilation independently of the
        // Lisp evaluation budget (syntax traversal is not a Lisp call).
        if !eval_depth::native_stack_room() {
            return Err("native stack exhausted while compiling Lisp".into());
        }
        self.expr_inner(b, f)
    }
    fn expr_inner(&mut self, b: &mut Builder, f: &Form) -> Result<usize> {
        // A deferred call reached: its expansion signals here, at its reach.
        // With no function yet, it compiles as a call that signals
        // void-function before any argument runs (`reached_head'); the calls
        // in its arguments defer as ever.
        if std::mem::take(&mut self.mutator.strict_root) {
            if let Form::List(items) = f {
                match items.first() {
                    Some(Form::Sym(head)) => self.mutator.reached_head = Some(head.clone()),
                    Some(Form::Generated(id)) => self.mutator.reached_generated = Some(*id),
                    _ => {}
                }
            }
            let result = self.expr_now(b, f);
            self.mutator.reached_head = None;
            self.mutator.reached_generated = None;
            return result;
        }
        if self.mutator.evaluating && self.mutator.defer_expansion_errors {
            return self.expr_evaluated(b, f);
        }
        if !self.mutator.defer_expansion_errors || !matches!(f, Form::List(a) if !a.is_empty()) {
            return self.expr_now(b, f);
        }
        let (code, next, sites) = (b.code.len(), b.next, b.sites.len());
        let (env, local_specials) = (b.env.clone(), b.local_specials.clone());
        let (result, quit) = self.quit_watched(|vm| vm.expr_now(b, f));
        match result {
            Ok(r) => Ok(r),
            // A throw to a catch around the compilation is no failure of
            // this form: it leaves now, as GNU's eager expansion's would.
            Err(error) if matches!(self.mutator.propagated_escape, Some(threaded::Escape::Throw(..))) => Err(error),
            Err(_) => {
                // GNU expands this form only when evaluation reaches it, and
                // signals then (eval.c eval_sub). Discard the partial code and
                // compile the escape, or a reach-time expansion, instead.
                b.code.truncate(code);
                b.next = next;
                b.sites.truncate(sites);
                b.env = env;
                b.local_specials = local_specials;
                self.expansion_failed(b, f, quit)
            }
        }
    }
    /// F compiled for `eval', which GNU interprets. A macro call expands
    /// now, before anything is emitted for it, and compiles its expansion;
    /// an expansion that escapes defers the call to its reach, which runs
    /// the macro again there. The expansion runs alone (`expanding_alone'),
    /// as nothing of the form around it has run yet. A call whose function
    /// is not yet defined defers too: a form evaluated before it may define
    /// it, even as a macro. Every other form compiles as it is, its own
    /// forms in turn.
    fn expr_evaluated(&mut self, b: &mut Builder, f: &Form) -> Result<usize> {
        let Form::List(items) = f else { return self.expr_now(b, f) };
        let Some(head) = items.first() else { return self.expr_now(b, f) };
        if !matches!(head, Form::Sym(name) if !name.starts_with("#:")) && !matches!(head, Form::Generated(_)) {
            return self.expr_now(b, f);
        }
        if let Some(body) = self.native_save_match_data(f) {
            return self.save_match_data(b, body);
        }
        if self.head_slot(head).is_none_or(|slot| self.function_void(slot)) {
            return self.reach_thunk(b, f);
        }
        // REENTRY(expand_macro, held): an open compiler builder holds collection
        let (expanded, quit) = self.quit_watched(|vm| vm.expanding_alone(|vm| vm.expand_macro(f)));
        match expanded {
            Ok(Some(expansion)) => self.expr(b, &expansion),
            Ok(None) => self.expr_unexpanded(b, f),
            Err(_) => self.expansion_failed(b, f, quit),
        }
    }
    /// RUN with a `Boundary' innermost on the handler stack: no handler or
    /// catch around the compilation sees what it signals or throws.
    fn expanding_alone<T>(&mut self, run: impl FnOnce(&mut Self) -> T) -> T {
        let mark = self.mutator.signal_handlers.len();
        self.mutator.signal_handlers.push(threaded::SignalHandler::Boundary);
        let result = run(self);
        self.mutator.signal_handlers.truncate(mark);
        result
    }
    /// RUN's result, and whether it failed with a quit from C-g still
    /// unwinding out of it (`quit_unwinding'), which then still unwinds.
    fn quit_watched<T>(&mut self, run: impl FnOnce(&mut Self) -> Result<T>) -> (Result<T>, bool) {
        let saved = std::mem::replace(&mut self.mutator.quit_unwinding, false);
        let result = run(self);
        let quit = result.is_err() && self.mutator.quit_unwinding;
        self.mutator.quit_unwinding = saved || quit;
        (result, quit)
    }
    /// F, whose expansion just escaped: F expands again at its reach. When
    /// a quit from C-g left the expansion (QUIT), what left it belongs to
    /// the evaluation it interrupted, not to the code compiled for it. So it
    /// is held, deferred (`defer_escape`), and F's reach first takes it:
    /// raised there, as it left and without running the macro again, the
    /// form's own handlers see it, as GNU's see a quit in an expansion at
    /// the reach. Should that evaluation pass the reach over, the end of the
    /// body being compiled takes it (`function`). One neither took, because
    /// the evaluation left some other way, ends with the request or the
    /// worker's job (`drop_deferred_escapes`): nothing later raises it.
    fn expansion_failed(&mut self, b: &mut Builder, f: &Form, quit: bool) -> Result<usize> {
        let escape = self.mutator.propagated_escape.take();
        let ended = match &escape {
            Some(threaded::Escape::Error { object, .. }) => Some(*object),
            _ => None,
        };
        let deferred = escape.filter(|_| quit).and_then(|escape| self.defer_escape(escape));
        // The escape ends here, so its throw's mark retires.
        if let Some(object) = ended {
            self.retire_thrown_no_catch(object);
        }
        if let Some(id) = deferred {
            self.expr_now(b, &take_deferred_escape_form(id))?;
        }
        self.reach_thunk(b, f)
    }
    /// Hold ESCAPE for the reach that takes it by the id returned: a signal's
    /// condition and data, or a throw's tag and value (one the expansion's
    /// `Boundary` made a `no-catch` is that throw again). They wait in
    /// `romacs--deferred-escapes`, a variable, so they are traced like any
    /// value and can be seen from Lisp.
    fn defer_escape(&mut self, escape: threaded::Escape) -> Option<i64> {
        let (throw, a, b) = match escape {
            threaded::Escape::Signal(condition, data) => (false, condition, data),
            threaded::Escape::Error { object, .. } => {
                let (condition, data) = self.cons_pair(object).ok()?;
                match (self.mutator.thrown_no_catch.contains(&object), self.cons_pair(data)) {
                    (true, Ok((tag, rest))) => match self.cons_pair(rest) {
                        Ok((value, Value::NIL)) => (true, tag, value),
                        _ => (false, condition, data),
                    },
                    _ => (false, condition, data),
                }
            }
            threaded::Escape::Throw(tag, value) => (true, tag, value),
            threaded::Escape::Normal(_) => return None,
        };
        self.deferred_escapes += 1;
        let id = self.deferred_escapes;
        let kind = if throw { Value::TRUE } else { Value::NIL };
        let entry = self.list_value(&[Value::integer(id).ok()?, kind, a, b]);
        let mut pending = self.deferred_escape_list();
        pending.push(entry);
        self.set_deferred_escape_list(&pending);
        Some(id)
    }
    /// The entries of `romacs--deferred-escapes`: each (ID THROW A B).
    fn deferred_escape_list(&mut self) -> Vec<Value> {
        // Only `defer_escape` makes the symbol: a VM no C-g interrupted in
        // an expansion never has it.
        let Some(&slot) = self.names.get(DEFERRED_ESCAPES) else { return vec![] };
        match self.var(slot) {
            Value::UNBOUND => vec![],
            list => self.list_values(list).unwrap_or_default(),
        }
    }
    /// The slot itself, not an assignment: this is no user variable, and no
    /// watcher, alias or buffer-local value may hide or reorder an entry.
    fn set_deferred_escape_list(&mut self, entries: &[Value]) {
        let slot = self.slot(DEFERRED_ESCAPES);
        let cell_value = self.list_value(entries);
        self.set_var(slot, cell_value);
    }
    /// Take the escape deferred under ID, if it still waits: whether it is
    /// a throw, and its condition and data or tag and value.
    pub(crate) fn take_deferred_escape(&mut self, id: i64) -> Option<(bool, Value, Value)> {
        let mut pending = self.deferred_escape_list();
        let at = pending.iter().position(|&entry| self.list_values(entry).is_ok_and(|e| e.first().and_then(|v| v.integer_value()) == Some(id)))?;
        let entry = self.list_values(pending.remove(at)).ok()?;
        self.set_deferred_escape_list(&pending);
        // What is raised is the quit C-g began, still unwinding, as when
        // `maybe_quit` raised it: an expansion it leaves defers it again.
        self.mutator.quit_unwinding = true;
        Some((entry[1] != Value::NIL, entry[2], entry[3]))
    }
    /// A request or a worker's job ends: an escape still deferred was left
    /// by an evaluation that ended some other way, and ends with it.
    pub(crate) fn drop_deferred_escapes(&mut self) {
        let Some(&slot) = self.names.get(DEFERRED_ESCAPES) else { return };
        if !matches!(self.var(slot), Value::UNBOUND | Value::NIL) {
            self.set_var(slot, Value::NIL);
        }
    }
    /// OBJECT's error has ended: no throw's mark is kept for it.
    pub(crate) fn retire_thrown_no_catch(&mut self, object: Value) {
        self.mutator.thrown_no_catch.retain(|&marked| marked != object);
    }
    /// A call of a closure, made here, whose body is F, compiled when the
    /// call is reached (GNU expands F then, eval.c eval_sub).
    fn reach_thunk(&mut self, b: &mut Builder, f: &Form) -> Result<usize> {
        let thunk = self.lazy_lambda(b, &[], std::slice::from_ref(f), true)?;
        let r = b.reg();
        b.emit(Op::Call(r, thunk, b.next, 0));
        Ok(r)
    }
    /// The special form HEAD's function names through a chain of symbol
    /// aliases (GNU indirect_function), if it ends at one.
    fn special_form_alias(&self, head: &str) -> Option<String> {
        self.special_form_alias_at(*self.names.get(head)?)
    }
    fn special_form_alias_at(&self, mut slot: usize) -> Option<String> {
        for _ in 0..self.slots.len() {
            let function = self.slots[slot].function;
            if let Some(name) = prim::name(function) {
                return prim::prims::special_forms::special_form_min(name).map(|_| name.to_owned());
            }
            slot = function.index_if(7)?.checked_sub(1)?;
            // By identity: a symbol of another obarray may share the spelling.
            let name = &self.symbol_names[slot];
            if self.names.get(name) == Some(&slot) && prim::prims::special_forms::special_form_min(name).is_some() {
                return Some(name.clone());
            }
        }
        None
    }
    /// Whether SLOT has no function: its cell was never set, or
    /// `fmakunbound' or `(fset F nil)' emptied it (GNU's void cell is nil).
    fn function_void(&self, slot: usize) -> bool {
        matches!(self.slots[slot].function, Value::UNBOUND | Value::NIL)
    }
    /// SLOT's cell read when reached: a void one takes the call at once, with
    /// no arguments, so its (void-function HEAD) comes before any argument
    /// runs. The caller compiles the call and points the jump returned past it.
    fn void_cell_guard(&mut self, b: &mut Builder, slot: usize) -> usize {
        let symbol = b.reg();
        b.emit(Op::Const(symbol, Value::reference(slot + 1, 7)));
        let cell = b.reg();
        let reader = self.slot("symbol-function");
        b.emit(Op::Sealed(cell, reader, symbol, 1));
        let void = b.emit(Op::Unless(cell, 0));
        let bound = b.emit(Op::Jump(0));
        b.code[void] = Op::Unless(cell, b.code.len());
        let r = b.reg();
        let cache = self.install_cache();
        b.emit(Op::Direct(r, slot, cache, b.next, 0));
        let after = b.emit(Op::Jump(0));
        b.code[bound] = Op::Jump(b.code.len());
        after
    }
    /// The slot of a call's head: by name, or for a symbol no name reaches
    /// (uninterned, or of another obarray) by its identity.
    pub(crate) fn head_slot(&self, head: &Form) -> Option<usize> {
        match head {
            Form::Sym(name) => self.names.get(name).copied(),
            Form::Generated(id) => self.generated_symbols.get(id).copied(),
            _ => None,
        }
    }
    fn expr_now(&mut self, b: &mut Builder, f: &Form) -> Result<usize> {
        if let Some(body) = self.native_save_match_data(f) {
            return self.save_match_data(b, body);
        }
        // REENTRY(expand_macro, held): an open compiler builder holds collection
        if let Some(expanded) = self.expand_macro(f)? {
            return self.expr(b, &expanded);
        }
        self.expr_unexpanded(b, f)
    }
    /// F, no call of a Lisp macro, compiled.
    fn expr_unexpanded(&mut self, b: &mut Builder, f: &Form) -> Result<usize> {
        if let Some(expanded) = expand::expand(f)? {
            return self.expr(b, &expanded);
        }
        match f {
            // GNU eval_sub checks the argument list before the head, so a
            // one-element dotted form is (wrong-type-argument listp TAIL); with
            // more elements a non-symbol head is invalid, and a function call
            // signals on the final atom when it walks its arguments.
            Form::Dotted(items, tail) => {
                let quote = |f: Form| Form::List(vec![Form::Sym("quote".into()), f]);
                // A function object (closure, subr) is a function head too.
                let lambda = matches!(&items[0], Form::List(l) if matches!(l.first(), Some(Form::Sym(s)) if s == "lambda"))
                    || matches!(&items[0], Form::Object(object) if object.value(self).is_ok_and(|v| matches!(v.tag(), 4 | 6)));
                let (condition, data) = if items.len() == 1 || matches!(items[0], Form::Sym(_) | Form::Generated(_)) || lambda {
                    ("wrong-type-argument", vec![Form::Sym("listp".into()), (**tail).clone()])
                } else {
                    ("invalid-function", vec![items[0].clone()])
                };
                let signal = Form::List(vec![
                    Form::Sym("signal".into()),
                    quote(Form::Sym(condition.into())),
                    quote(Form::List(data)),
                ]);
                self.expr(b, &signal)
            }
            Form::Float(_) | Form::String(_) | Form::Bytes(_) | Form::Vector(_) => {
                let value = self.literal(f)?;
                let r = b.reg();
                b.emit(Op::Const(r, value));
                Ok(r)
            }
            Form::Int(n) => {
                let r = b.reg();
                b.emit(Op::Const(r, Value::integer(*n)?));
                Ok(r)
            }
            // GNU eval_sub: an object that is neither a symbol nor a cons
            // evaluates to itself.
            Form::Object(object) => {
                let r = b.reg();
                b.emit(Op::Const(r, object.value(self)?));
                Ok(r)
            }
            Form::Sym(s) if s == "nil" || s == "t" => {
                let r = b.reg();
                b.emit(Op::Const(
                    r,
                    if s == "nil" { Value::NIL } else { Value::TRUE },
                ));
                Ok(r)
            }
            Form::Sym(s) if s.starts_with(':') => {
                let r = b.reg();
                b.emit(Op::Const(r, self.intern(s)));
                Ok(r)
            }
            Form::Sym(s) => Ok(self.lookup(b, s)),
            Form::Generated(id) => {
                let r = b.reg();
                if let Some(binding) = b.env.get(&Name::Generated(*id)) {
                    b.emit(if binding.cell {
                        Op::ReadCell(r, binding.reg)
                    } else {
                        Op::Move(r, binding.reg)
                    });
                } else {
                    let symbol = self.generated_symbol(*id);
                    b.emit(Op::Global(r, symbol.index(7)? - 1));
                }
                Ok(r)
            }
            Form::List(a) if a.is_empty() => {
                let r = b.reg();
                b.emit(Op::Const(r, Value::NIL));
                Ok(r)
            }
            Form::List(a) => {
                let head = match &a[0] {
                    Form::Sym(head) => head.as_str(),
                    // A symbol no name reaches, uninterned or of another
                    // obarray, is the same call as a named head's, by its slot:
                    // GNU eval_sub reads its function cell like any symbol's.
                    Form::Generated(id) => {
                        let slot = self.generated_symbol(*id).index(7)? - 1;
                        if let Some(form) = self.special_form_alias_at(slot) {
                            let mut aliased = a.clone();
                            aliased[0] = Form::Sym(form);
                            return self.expr(b, &Form::List(aliased));
                        }
                        let void = self.function_void(slot);
                        if self.mutator.defer_expansion_errors && void
                            && self.mutator.reached_generated.take_if(|reached| reached == id).is_none()
                        {
                            return Err("defer unresolved function".into());
                        }
                        let guard = if b.loader_order && void { Some(self.void_cell_guard(b, slot)) } else { None };
                        let start = b.next;
                        b.next += a.len() - 1;
                        for (i, f) in a[1..].iter().enumerate() {
                            let r = self.expr(b, f)?;
                            b.emit(Op::Move(start + i, r));
                        }
                        let r = b.reg();
                        let cache = self.install_cache();
                        b.emit(Op::Direct(r, slot, cache, start, a.len() - 1));
                        if let Some(after) = guard {
                            b.code[after] = Op::Jump(b.code.len());
                        }
                        return Ok(r);
                    }
                    // GNU eval_sub (src/eval.c) passes a non-symbol head through
                    // `function`: a lambda becomes a closure applied to the
                    // evaluated arguments; any other head signals
                    // (invalid-function HEAD) before an argument is evaluated.
                    Form::List(l) if matches!(l.first(), Some(Form::Sym(s)) if s == "lambda") => {
                        let function = Form::List(vec![Form::Sym("function".into()), a[0].clone()]);
                        let mut call = vec![Form::Sym("funcall".into()), function];
                        call.extend(a[1..].iter().cloned());
                        return self.expr(b, &Form::List(call));
                    }
                    // GNU eval_sub applies a function object in head
                    // position (a closure, a subr) to the evaluated arguments.
                    Form::Object(object) if object.value(self).is_ok_and(|v| matches!(v.tag(), 4 | 6)) => {
                        let mut call = vec![Form::Sym("funcall".into()), a[0].clone()];
                        call.extend(a[1..].iter().cloned());
                        return self.expr(b, &Form::List(call));
                    }
                    head => {
                        let quote = |f: Form| Form::List(vec![Form::Sym("quote".into()), f]);
                        let signal = Form::List(vec![
                            Form::Sym("signal".into()),
                            quote(Form::Sym("invalid-function".into())),
                            quote(Form::List(vec![head.clone()])),
                        ]);
                        return self.expr(b, &signal);
                    }
                };
                let rest = &a[1..];
                // GNU eval_sub dispatches on the head's function: a symbol
                // whose function is, through aliases, a special form is
                // that form, as byte-run.el's `inline' is `progn'.
                if prim::prims::special_forms::special_form_min(head).is_none()
                    && let Some(form) = self.special_form_alias(head)
                {
                    let mut aliased = a.clone();
                    aliased[0] = Form::Sym(form);
                    return self.expr(b, &Form::List(aliased));
                }
                match head {
                    "save-excursion" => self.save_excursion(b, rest),
                    "save-restriction" => self.save_restriction(b, rest),
                    "progn" => self.progn(b, rest),
                    "catch" if !rest.is_empty() => {
                        let tag = self.expr(b, &rest[0])?;
                        let dest = b.reg();
                        let handler = b.emit(Op::Catch(dest, tag, 0));
                        let value = self.progn(b, &rest[1..])?;
                        b.emit(Op::Move(dest, value));
                        b.emit(Op::PopHandlers(1));
                        b.code[handler] = Op::Catch(dest, tag, b.code.len());
                        Ok(dest)
                    }
                    "unwind-protect" if !rest.is_empty() => {
                        let dest = b.reg();
                        let protect = b.emit(Op::Protect(dest, 0, 0));
                        let value = self.expr(b, &rest[0])?;
                        b.emit(Op::LeaveProtect(value));
                        let cleanup = b.code.len();
                        self.progn(b, &rest[1..])?;
                        b.emit(Op::ResumeExit);
                        b.code[protect] = Op::Protect(dest, cleanup, b.code.len());
                        Ok(dest)
                    }
                    "condition-case" if rest.len() >= 2 => match let_forms::malformed_condition_case(&rest[0], &rest[2..]) {
                        Some(form) => self.expr(b, &form),
                        None => self.condition_case(b, rest),
                    },
                    "quote" if rest.len() == 1 => {
                        let value = self.literal(&rest[0])?;
                        let r = b.reg();
                        b.emit(Op::Const(r, value));
                        Ok(r)
                    }
                    "lambda" if rest.len() >= 2 => self.closure(b, &rest[0], &rest[1..], false, false),
                    "function" if rest.len() == 1 => match &rest[0] {
                        Form::List(l) if l.first().and_then(|v| v.sym().ok()) == Some("lambda") => {
                            if l.len() < 2 {
                                return Err("lambda needs an argument list".into());
                            }
                            self.closure(b, &l[1], &l[2..], false, false)
                        }
                        Form::Sym(_) => self.expr(
                            b,
                            &Form::List(vec![Form::Sym("quote".into()), rest[0].clone()]),
                        ),
                        _ => self.expr(
                            b,
                            &Form::List(vec![Form::Sym("quote".into()), rest[0].clone()]),
                        ),
                    },
                    "defvar-local" | "defcustom" | "defgroup" | "defvar-keymap" => self.variable_definition(b, head, rest),
                    "defvar" | "defconst" if !rest.is_empty() && rest.len() <= 3 => {
                        // eval_sub's minimum arity, then Fdefconst's CHECK_SYMBOL.
                        if head == "defconst" && rest.len() < 2 {
                            return self.expr(b, &let_forms::signal("wrong-number-of-arguments", vec![Form::Sym("defconst".into()), Form::Int(1)]));
                        }
                        if let Some(form) = let_forms::malformed_definition(&rest[0]) {
                            return self.expr(b, &form);
                        }
                        let name = rest[0].sym()?;
                        if matches!(name, "nil" | "t") {
                            return Err("cannot declare a constant".into());
                        }
                        let slot = self.slot(name);
                        if rest.len() > 1 {
                            self.mutator.pending_specials.insert(name.into());
                            let quote = |form: &Form| Form::List(vec![Form::Sym("quote".into()), form.clone()]);
                            let doc = quote(rest.get(2).unwrap_or(&Form::Sym("nil".into())));
                            if head == "defconst" {
                                // eval.c Fdefconst: the value first, then Fdefconst_1.
                                let define = Form::List(vec![Form::Sym("defconst-1".into()), quote(&rest[0]), rest[1].clone(), doc]);
                                self.expr(b, &define)?;
                            } else {
                                // eval.c defvar: declared before the value, for self-references.
                                let declare = Form::List(vec![Form::Sym("internal--define-uninitialized-variable".into()), quote(&rest[0]), doc]);
                                self.expr(b, &declare)?;
                                let lowered = Form::List(vec![
                                    Form::Sym("if".into()),
                                    Form::List(vec![
                                        Form::Sym("#:vm2-defvar-boundp".into()),
                                        Form::List(vec![
                                            Form::Sym("quote".into()),
                                            rest[0].clone(),
                                        ]),
                                    ]),
                                    Form::Sym("nil".into()),
                                    Form::List(vec![
                                        Form::Sym("#:vm2-defvar-set-default".into()),
                                        Form::List(vec![Form::Sym("quote".into()), rest[0].clone()]),
                                        rest[1].clone(),
                                    ]),
                                ]);
                                self.expr(b, &lowered)?;
                            }
                        } else {
                            b.local_specials.insert(name.into());
                            // GNU Fdefvar (eval.c:944) adds the name to the
                            // interpreter environment it is evaluated in; a
                            // loading file's own one is kept for its rest
                            // (readevalloop binds it once): declared where
                            // evaluation reaches it in a load form, outside
                            // any lexical binding or function body.
                            if b.file_level && b.env.is_empty() {
                                let call = Form::List(vec![Form::Sym("#:vm2-defvar-file-local".into()),
                                                           Form::List(vec![Form::Sym("quote".into()), rest[0].clone()])]);
                                self.expr(b, &call)?;
                            }
                        }
                        let r = b.reg();
                        b.emit(Op::Const(r, Value::reference(slot + 1, 7)));
                        Ok(r)
                    }
                    "define-obsolete-function-alias" if (3..=4).contains(&rest.len()) => {
                        let alias = Form::List(vec![Form::Sym("defalias".into()), rest[0].clone(), rest[1].clone(), rest.get(3).cloned().unwrap_or(Form::Sym("nil".into()))]);
                        let obsolete = Form::List(vec![Form::Sym("make-obsolete".into()), rest[0].clone(), rest[1].clone(), rest[2].clone()]);
                        self.progn(b, &[alias, obsolete])
                    }
                    "defun" | "defmacro" if rest.len() >= 3 => {
                        let name = rest[0].sym()?;
                        let slot = self.slot(name);
                        let closure = if head == "defmacro" {
                            self.lambda(b, rest[1].list()?, self.macro_body(&rest[2..]))?
                        } else {
                            self.closure(b, &rest[1], &rest[2..], true, false)?
                        };
                        b.emit(if head == "defmacro" {
                            Op::DefineMacro(slot, closure)
                        } else {
                            Op::Define(slot, closure)
                        });
                        let r = b.reg();
                        b.emit(Op::Const(r, Value::reference(slot + 1, 7)));
                        Ok(r)
                    }
                    "interactive" => self.expr(b, &Form::Sym("nil".into())),
                    "setq" => {
                        if let Some(form) = let_forms::malformed_setq(rest) {
                            return self.expr(b, &form);
                        }
                        let mut r = b.reg();
                        b.emit(Op::Const(r, Value::NIL));
                        for pair in rest.chunks_exact(2) {
                            let name = pair[0].name()?;
                            if matches!(name.source(), Some("nil" | "t")) {
                                return Err("cannot set a constant".into());
                            }
                            r = self.expr(b, &pair[1])?;
                            if let Some(&v) = b.env.get(&name) {
                                self.write_binding(b, &name, v, r);
                            } else {
                                let slot = match name {
                                    Name::Source(ref source) => self.slot(source),
                                    Name::Generated(id) => self.generated_symbol(id).index(7)? - 1,
                                };
                                b.emit(Op::SetGlobal(slot, r));
                            }
                        }
                        Ok(r)
                    }
                    "if" if rest.len() >= 2 => {
                        let cond = self.expr(b, &rest[0])?;
                        let no = b.emit(Op::Unless(cond, 0));
                        let r = b.reg();
                        let yes = self.expr(b, &rest[1])?;
                        b.emit(Op::Move(r, yes));
                        let end = b.emit(Op::Jump(0));
                        b.code[no] = Op::Unless(cond, b.code.len());
                        let other = self.progn(b, &rest[2..])?;
                        b.emit(Op::Move(r, other));
                        b.code[end] = Op::Jump(b.code.len());
                        Ok(r)
                    }
                    "while" if !rest.is_empty() => {
                        let start = b.code.len();
                        let cond = self.expr(b, &rest[0])?;
                        let end = b.emit(Op::Unless(cond, 0));
                        self.progn(b, &rest[1..])?;
                        b.emit(Op::Jump(start));
                        b.code[end] = Op::Unless(cond, b.code.len());
                        let r = b.reg();
                        b.emit(Op::Const(r, Value::NIL));
                        Ok(r)
                    }
                    "let" | "let*" if !rest.is_empty() => {
                        if let Some(form) = let_forms::malformed_let(head == "let*", &rest[0]) {
                            return self.expr(b, &form);
                        }
                        let saved = b.env.clone();
                        let saved_specials = b.local_specials.clone();
                        let mut pending = vec![];
                        let mut order: Vec<(Binding, bool)> = vec![];
                        let mut dyn_count = 0;
                        for spec in rest[0].list()? {
                            let (name, init) = match spec {
                                Form::Sym(_) | Form::Generated(_) => (spec.name()?, None),
                                Form::List(l) if !l.is_empty() && l.len() <= 2 => {
                                    (l[0].name()?, l.get(1))
                                }
                                _ => return Err("bad let binding".into()),
                            };
                            if matches!(name.source(), Some("nil" | "t")) {
                                return Err("cannot bind a constant".into());
                            }
                            let value = if let Some(f) = init {
                                self.expr(b, f)?
                            } else {
                                let r = b.reg();
                                b.emit(Op::Const(r, Value::NIL));
                                r
                            };
                            let reg = b.reg();
                            b.emit(Op::Move(reg, value));
                            let cell = !self.binds_dynamically(b, &name, true);
                            if cell {
                                b.emit(Op::Cell(reg));
                            }
                            // Code `eval' compiles binds as GNU's interpreter
                            // does: dynamically when the symbol is special as
                            // the binding is made (VM2-LATE-SPECIAL1).
                            let late = cell && (self.mutator.evaluating || self.mutator.interpreting_source) && matches!(name, Name::Source(_));
                            let bind = (name, Binding { reg, cell, late, shadow: None });
                            if head == "let*" {
                                let dynamic = self.bind(b, &bind);
                                dyn_count += dynamic;
                                order.push((bind.1, dynamic == 1));
                            } else {
                                pending.push(bind);
                            }
                        }
                        for bind in pending {
                            let dynamic = self.bind(b, &bind);
                            dyn_count += dynamic;
                            order.push((bind.1, dynamic == 1));
                        }
                        let r = self.progn(b, &rest[1..])?;
                        if order.iter().any(|(binding, _)| binding.late) {
                            // Last bound first, as the dynamic stack unwinds,
                            // each as `bind' made it.
                            for &(binding, dynamic) in order.iter().rev() {
                                if binding.late { b.emit(Op::UnbindLate(binding.reg)); }
                                else if dynamic { b.emit(Op::Unbind(1)); }
                            }
                        } else if dyn_count != 0 {
                            b.emit(Op::Unbind(dyn_count));
                        }
                        b.env = saved;
                        b.local_specials = saved_specials;
                        Ok(r)
                    }
                    _ => {
                        // eval_sub: a special form given too few arguments
                        // (or, for quote and function, too many).
                        if prim::prims::special_forms::special_form_min(head).is_some() {
                            // Fdefvar and Fdefconst refuse a fourth argument themselves.
                            if matches!(head, "defvar" | "defconst") && rest.len() > 3 {
                                let signal = let_forms::malformed_definition(&rest[0])
                                    .unwrap_or_else(|| let_forms::signal("error", vec![Form::String("Too many arguments".into())]));
                                return self.expr(b, &signal);
                            }
                            let data = vec![Form::Sym(head.into()), Form::Int(rest.len() as i64)];
                            return self.expr(b, &let_forms::signal("wrong-number-of-arguments", data));
                        }
                        if matches!(head, "lambda" | "defun") {
                            return Err(format!("invalid or unsupported {head}"));
                        }
                        let (target, args) = if head == "funcall" {
                            if rest.is_empty() {
                                return Err("funcall needs a function".into());
                            }
                            (Some(self.expr(b, &rest[0])?), &rest[1..])
                        } else {
                            (None, rest)
                        };
                        // GNU compiles these calls to a byte code that never reads
                        // the function cell; so does Romacs (sealed.rs, VM2-SEALED1).
                        // byte-opt.el's `byte-optimize-plus' and its siblings:
                        // (OP x y z) of arguments it cannot fold is (OP (OP x y) z),
                        // two byte codes.
                        if target.is_none() && args.len() == 3 && matches!(head, "+" | "-" | "*" | "min" | "max")
                            && sealed::target(head, 2).is_some()
                            && !args.iter().any(|a| matches!(a, Form::Int(_) | Form::Float(_)))
                        {
                            let inner = Form::List(vec![Form::Sym(head.into()), args[0].clone(), args[1].clone()]);
                            return self.expr(b, &Form::List(vec![Form::Sym(head.into()), inner, args[2].clone()]));
                        }
                        let sealed = target.is_none() && sealed::target(head, args.len()).is_some();
                        if target.is_none() && !sealed {
                            let slot = self.slot(head);
                            // Non-eager Lisp bodies may name a macro before its
                            // defining file is loaded. Keep that entire form
                            // unevaluated until reached, not just its arguments.
                            if self.mutator.defer_expansion_errors && self.function_void(slot)
                                && self.mutator.reached_head.take_if(|reached| reached == head).is_none()
                            {
                                return Err(format!("defer unresolved function {head}"));
                            }
                        }
                        // GNU's loader is its interpreter: a top-level or deferred
                        // form whose head has no function when compiled (a macro
                        // from a file not yet loaded) names that head, not an
                        // argument, when it fails. A call compiled inside a
                        // function keeps the byte code's order (VM2-BCALL1).
                        // Emitted as ops, never as a form: the cell is read by the
                        // sealed `symbol-function' primitive, and a void cell takes
                        // the call itself at once, with no arguments, so that
                        // `direct_generic' raises its (void-function HEAD) before
                        // any argument runs. No name is read and no constant but
                        // the head's symbol is needed (the source cache spells it).
                        let loader_guard = if target.is_none() && !sealed && b.loader_order
                            && self.names.get(head).is_none_or(|&slot| self.function_void(slot))
                        {
                            let slot = self.slot(head);
                            Some(self.void_cell_guard(b, slot))
                        } else {
                            None
                        };
                        // Reserve consecutive argument registers before compiling nested calls.
                        let start = b.next;
                        b.next += args.len();
                        let oclosure = head == "oclosure--fix-type" && args.len() == 2
                            && matches!(&args[0], Form::List(parts) if matches!(parts.first(), Some(Form::Sym(s)) if s == "ignore"));
                        for (i, f) in args.iter().enumerate() {
                            let r = if oclosure && i == 1 { self.oclosure_argument(b, f)? } else { self.expr(b, f)? };
                            b.emit(Op::Move(start + i, r));
                        }
                        let r = b.reg();
                        if let Some(f) = target {
                            b.emit(Op::Call(r, f, start, args.len()));
                        } else if sealed {
                            b.emit(Op::Sealed(r, self.slot(head), start, args.len()));
                        } else {
                            // GNU's Bcall (bytecode.c): the arguments first, then the
                            // function cell, read through this site's cache.
                            let slot = self.slot(head);
                            let cache = self.install_cache();
                            b.emit(Op::Direct(r, slot, cache, start, args.len()));
                        }
                        if let Some(after) = loader_guard {
                            b.code[after] = Op::Jump(b.code.len());
                        }
                        Ok(r)
                    }
                }
            }
        }
    }
    fn condition_case(&mut self, b: &mut Builder, rest: &[Form]) -> Result<usize> {
        // Macro-generated handler variables carry identity, not an interned name.
        let variable = rest[0].name()?;
        if variable.source() == Some("t") {
            return Err("cannot bind a constant".into());
        }
        let mut clauses = Vec::new();
        let mut success = None;
        for clause in &rest[2..] {
            let clause = clause.list()?;
            // internal_lisp_condition_case ignores a nil handler.
            if clause.is_empty() {
                continue;
            }
            if matches!(&clause[0], Form::Sym(name) if name == ":success") {
                success.get_or_insert(clause);
            } else {
                let conditions = self.literal(&clause[0])?;
                clauses.push((clause, conditions));
            }
        }
        let dest = b.reg();
        let payload = b.reg();
        let mut handlers = Vec::new();
        for (_, conditions) in clauses.iter().rev() {
            handlers.push(b.emit(Op::Condition(payload, *conditions, 0)));
        }
        let value = self.expr(b, &rest[1])?;
        b.emit(Op::Move(dest, value));
        b.emit(Op::PopHandlers(clauses.len()));
        if let Some(clause) = success {
            b.emit(Op::Move(payload, value));
            self.condition_arm(b, &variable, payload, &clause[1..], dest)?;
        }
        let mut ends = vec![b.emit(Op::Jump(0))];
        for ((clause, conditions), handler) in clauses.into_iter().zip(handlers.into_iter().rev()) {
            b.code[handler] = Op::Condition(payload, conditions, b.code.len());
            // All clauses belong to one dynamic scope; the unwinder removes its
            // siblings before entering this arm, not just the matching clause.
            self.condition_arm(b, &variable, payload, &clause[1..], dest)?;
            ends.push(b.emit(Op::Jump(0)));
        }
        let end = b.code.len();
        for jump in ends {
            b.code[jump] = Op::Jump(end);
        }
        Ok(dest)
    }
    fn condition_arm(
        &mut self,
        b: &mut Builder,
        variable: &Name,
        payload: usize,
        body: &[Form],
        dest: usize,
    ) -> Result<()> {
        let saved = b.env.clone();
        let dynamic = if variable.source() == Some("nil") {
            0
        } else {
            let reg = b.reg();
            b.emit(Op::Move(reg, payload));
            let cell = !self.binds_dynamically(b, variable, false);
            if cell {
                b.emit(Op::Cell(reg));
            }
            self.bind(
                b,
                &(variable.clone(), Binding { reg, cell, late: false, shadow: None }),
            )
        };
        let result = self.progn(b, body)?;
        b.emit(Op::Move(dest, result));
        if dynamic != 0 {
            b.emit(Op::Unbind(dynamic));
        }
        b.env = saved;
        Ok(())
    }
    /// Whether a binding of NAME is dynamic: every binding of a symbol
    /// under dynamic scope, an uninterned one's too, as GNU's specbind binds
    /// the symbol object; otherwise a special variable's, B's local specials
    /// counting when LOCAL. A compiler temporary is no Lisp symbol, so it
    /// stays a local and never takes a symbol slot.
    fn binds_dynamically(&self, b: &Builder, name: &Name, local: bool) -> bool {
        match name {
            Name::Generated(id) => self.mutator.dynamic_scope && self.generated_symbols.contains_key(id),
            Name::Source(n) => self.mutator.dynamic_scope || self.specials.contains(n.as_str()) || self.mutator.pending_specials.contains(n.as_str())
                || (local && b.local_specials.contains(n.as_str())),
        }
    }
    /// The symbol slot of NAME.
    fn name_slot(&mut self, name: &Name) -> usize {
        match name {
            Name::Source(source) => self.slot(source),
            Name::Generated(id) => self.generated_symbol(*id).index(7).expect("a generated symbol") - 1,
        }
    }
    /// Bind NAME as BINDING says, in B's environment: 1 when the binding
    /// is a static dynamic one (`Op::Bind'), else 0.  A late binding stays
    /// late whatever the forms compiled since declared (its cleanup is
    /// `Op::UnbindLate'), and keeps the lexical binding of NAME it hides.
    fn bind(&mut self, b: &mut Builder, (name, binding): &(Name, Binding)) -> usize {
        if binding.late {
            let slot = self.name_slot(name);
            b.emit(Op::BindLate(slot, binding.reg));
            let shadow = b.env.get(name).copied().map(|outer| {
                let id = expand::generated_id();
                b.env.insert(Name::Generated(id), outer);
                id
            });
            b.env.insert(name.clone(), Binding { shadow, ..*binding });
            0
        } else if self.binds_dynamically(b, name, true) {
            let slot = self.name_slot(name);
            b.emit(Op::Bind(slot, binding.reg));
            1
        } else {
            b.env.insert(name.clone(), *binding);
            0
        }
    }
    /// Read binding V of the variable NAME into R.  A late one that hides
    /// another (`Binding::shadow') reads that while it is dynamic.
    fn read_binding(&mut self, b: &mut Builder, name: &Name, v: Binding, r: usize) {
        if !v.late {
            b.emit(if v.cell { Op::ReadCell(r, v.reg) } else { Op::Move(r, v.reg) });
            return;
        }
        let slot = self.name_slot(name);
        if let Some(outer) = v.shadow.and_then(|id| b.env.get(&Name::Generated(id)).copied()) {
            let flag = b.reg();
            b.emit(Op::LateForwarded(flag, v.reg));
            let lexical = b.emit(Op::Unless(flag, 0));
            self.read_binding(b, name, outer, r);
            let end = b.emit(Op::Jump(0));
            b.code[lexical] = Op::Unless(flag, b.code.len());
            b.emit(Op::ReadLate(r, v.reg, slot));
            b.code[end] = Op::Jump(b.code.len());
        } else {
            b.emit(Op::ReadLate(r, v.reg, slot));
        }
    }
    /// Set binding V of the variable NAME to register VALUE, as
    /// `read_binding' reads it.
    fn write_binding(&mut self, b: &mut Builder, name: &Name, v: Binding, value: usize) {
        if !v.late {
            b.emit(if v.cell { Op::WriteCell(v.reg, value) } else { Op::Move(v.reg, value) });
            return;
        }
        let slot = self.name_slot(name);
        if let Some(outer) = v.shadow.and_then(|id| b.env.get(&Name::Generated(id)).copied()) {
            let flag = b.reg();
            b.emit(Op::LateForwarded(flag, v.reg));
            let lexical = b.emit(Op::Unless(flag, 0));
            self.write_binding(b, name, outer, value);
            let end = b.emit(Op::Jump(0));
            b.code[lexical] = Op::Unless(flag, b.code.len());
            b.emit(Op::WriteLate(v.reg, value, slot));
            b.code[end] = Op::Jump(b.code.len());
        } else {
            b.emit(Op::WriteLate(v.reg, value, slot));
        }
    }
    /// Read compiled data only: never enters Lisp, executes code, or warms caches.
    pub fn dump_ir(&self, entry: usize) -> Result<String> {
        use std::fmt::Write;
        self.require_live_function(entry)?;
        let mut out = format!("entry f{entry}\n");
        let mut symbols: Vec<usize> = self.names.slots().collect();
        symbols.sort_unstable();
        for slot in symbols {
            writeln!(&mut out, "symbol s{slot} = {}", self.symbol_names[slot]).unwrap();
        }
        for (id, f) in self.functions.iter().enumerate() {
            let decoded;
            let f = if f.mapped_code.is_some() {
                decoded = self.decode_image_function(id)?;
                &decoded
            } else if f.pending.is_some() {
                decoded = self.decode_pending(id)?;
                &decoded
            } else {
                f
            };
            writeln!(
                &mut out,
                "fn f{id} args={} required={} rest={} captures={} registers={}",
                f.arity, f.required, f.rest, f.captures, f.regs
            )
            .unwrap();
            for (pc, op) in f.code.iter().enumerate() {
                let line = match *op {
                    Op::Const(d, v) => format!("r{d} = const {}", self.display(v)?),
                    Op::Move(d, s) => format!("r{d} = r{s}"),
                    Op::Cell(r) => format!("r{r} = new-cell r{r}"),
                    Op::ReadCell(d, s) => format!("r{d} = cell-value r{s}"),
                    Op::WriteCell(d, s) => format!("cell-value r{d} = r{s}"),
                    Op::Global(d, s) => format!("r{d} = value s{s}"),
                    Op::Sealed(d, s, a, n) => format!("r{d} = sealed s{s} r{a}..+{n}"),
                    Op::SetGlobal(s, r) => format!("value s{s} = r{r}"),
                    Op::Bind(s, r) => format!("bind-special s{s} r{r}"),
                    Op::Unbind(n) => format!("unbind {n}"),
                    Op::BindLate(s, r) => format!("bind-late s{s} cell r{r}"),
                    Op::UnbindLate(r) => format!("unbind-late cell r{r}"),
                    Op::ReadLate(d, c, s) => format!("r{d} = late-value cell r{c} s{s}"),
                    Op::WriteLate(c, v, s) => format!("late-value cell r{c} s{s} = r{v}"),
                    Op::LateForwarded(d, c) => format!("r{d} = late-dynamic cell r{c}"),
                    Op::Jump(to) => format!("jump {to:04}"),
                    Op::Unless(r, to) => format!("unless r{r} jump {to:04}"),
                    Op::Closure(d, function, site) => {
                        format!("r{d} = closure f{function} captures {:?}", f.sites[site])
                    }
                    Op::Define(s, r) => format!("function s{s} = r{r}"),
                    Op::DefineMacro(s, r) => format!("macro s{s} = r{r}"),
                    Op::Call(d, t, start, n) => {
                        format!("r{d} = funcall r{t} args r{start} count {n}")
                    }
                    Op::Direct(d, s, cache, start, n) => {
                        format!("r{d} = call s{s} cache c{cache} args r{start} count {n}")
                    }
                    Op::Return(r) => format!("return r{r}"),
                    Op::Catch(d, tag, to) => format!("catch r{tag} -> r{d} resume {to:04}"),
                    Op::Condition(d, conditions, to) => format!(
                        "condition {} -> r{d} resume {to:04}",
                        self.display(conditions)?
                    ),
                    Op::PopHandlers(n) => format!("pop-handlers {n}"),
                    Op::Protect(d, cleanup, end) => {
                        format!("protect r{d} cleanup {cleanup:04} resume {end:04}")
                    }
                    Op::LeaveProtect(r) => format!("leave-protect r{r}"),
                    Op::ResumeExit => "resume-exit".into(),
                };
                writeln!(&mut out, "  {pc:04} {line}").unwrap();
            }
        }
        Ok(out)
    }
    /// Execute a live zero-argument function. Invalid or retired IDs return an
    /// `"invalid function"` error; IDs returned by `compile` remain live.
    pub(crate) fn execute_raw(&mut self, function: usize) -> Result<Value> {
        // REENTRY(execute_rooted, clean): no roots
        self.execute_rooted(function, &mut [])
    }
    /// Keep embedder-held Values alive and rewrite them across automatic GC.
    /// Values omitted here must not be used after a collecting execution.
    pub(crate) fn execute_rooted(&mut self, function: usize, roots: &mut [Value]) -> Result<Value> {
        self.require_live_function(function)?;
        let f = &self.functions[function];
        if f.arity != 0 || f.captures != 0 {
            return Err("entry function needs arguments or captures".into());
        }
        let frame = self.root_frame(roots);
        // REENTRY(execute, rooted): ROOTS are a frame, written back after
        let outcome = threaded::execute(self, function);
        for (i, root) in roots.iter_mut().enumerate() {
            *root = self.rooted(&frame, i);
        }
        self.drop_frame(frame);
        outcome
    }
    /// Declare that this embedder renders the echo area: printing to `t`
    /// in an interactive session then goes there, as GNU's does on a
    /// terminal (print.c PRINTPREPARE), not to standard output.
    pub fn set_echo_area_host(&mut self, rendered: bool) {
        let slot = self.slot(prim::ECHO_AREA_HOST);
        self.set_var(slot, if rendered { Value::TRUE } else { Value::NIL });
    }
    /// The echo area's message for `current-message`, as an embedder that
    /// renders the echo area itself shows or clears it.
    pub fn set_echo_area_message(&mut self, text: Option<&str>) {
        let value = text.map_or(Value::NIL, |t| self.make_lisp_string(t.as_bytes().to_vec(), !t.is_ascii()));
        let slot = self.slot(prim::ECHO_AREA_MESSAGE);
        self.set_var(slot, value);
    }
    /// Whether the echo area shows a message for `current-message'.
    pub fn echo_area_message_shown(&mut self) -> bool {
        let slot = self.slot(prim::ECHO_AREA_MESSAGE);
        self.var(slot) != Value::NIL
    }
    /// Unwinding pops every binding; one whose restore signals keeps its
    /// value, as GNU's popped entry does. That signal is dropped and the
    /// escape already in flight kept (see `unbind_one`), rooted across the
    /// watchers, which may collect.
    fn unwind(&mut self, n: usize) {
        self.unwind_with(n, false);
    }
    /// `unwind`, except that with REPLACE an escape a restore makes (an
    /// unlet watcher's signal or throw) replaces the one in flight, as the
    /// engine's own unwinding routes it (`threaded::unbind_from`).
    fn unwind_with(&mut self, n: usize, replace: bool) {
        for _ in 0..n {
            let mut escape = self.mutator.propagated_escape.take();
            let pending = (std::mem::take(&mut self.mutator.propagated_escape_hooked), self.mutator.propagated_eval_depth.take());
            let mut values = vec![];
            if let Some(escape) = &mut escape { escape.visit_values(&mut |value| values.push(*value)); }
            let frame = self.root_frame(&values);
            // REENTRY(unbind_one, rooted): with REPLACE, an escape the restore makes replaces the pending one instead; the escape in flight is a frame across the restore; `rooted_write` says whether the watchers may collect, as the caller's Values allow
            let replaced = self.unbind_one().is_err() && replace && self.mutator.propagated_escape.is_some();
            if replaced {
                self.drop_frame(frame);
                continue;
            }
            let mut rooted = self.rooted_values(&frame).iter();
            if let Some(escape) = &mut escape { escape.visit_values(&mut |value| *value = *rooted.next().expect("each value was rooted")); }
            self.drop_frame(frame);
            self.mutator.propagated_escape = escape;
            (self.mutator.propagated_escape_hooked, self.mutator.propagated_eval_depth) = pending;
        }
    }
    /// GNU `unbind_to` on normal completion: a restore that signals
    /// propagates, and the bindings under it unwind with that escape.
    fn unbind(&mut self, n: usize) -> Result<()> {
        for left in (0..n).rev() {
            // REENTRY(unbind_one, clean): no Value in this frame, and the binding stack is traced; `rooted_write` says whether the watchers may collect, as the caller's Values allow
            if let Err(error) = self.unbind_one() {
                // REENTRY(unwind, clean): no Value in this frame; `unwind` roots the signal it carries
                self.unwind(left);
                return Err(error);
            }
        }
        Ok(())
    }
    /// GNU `unbind_to` for the innermost binding: pop it, then notify its
    /// watchers and restore (`do_one_unbind`). A watcher's signal, left in
    /// propagated_escape, aborts the restore. A plain variable reports
    /// `unlet'; a localized default (SPECPDL_LET_DEFAULT, or a SPECPDL_LET
    /// whose variable became local) restores through set_default_internal,
    /// which reports `set'.
    pub(crate) fn unbind_one(&mut self) -> Result<()> {
        // HOST(dynamic:saved): unbind: restores the saved value as the binding ends
        let (slot, value, owner, kind) = self.mutator.dynamic.pop().expect("compiler balances bindings");
        if slot == self.hold_slot { return self.release_hold(value, owner); }
        let symbol = self.mutator.backtrace.bindings.last().filter(|(at, _)| *at == self.mutator.dynamic.len()).map(|(_, symbol)| *symbol);
        // REENTRY(unbind, clean): backtrace bookkeeping, runs no Lisp
        self.mutator.backtrace.unbind(self.mutator.dynamic.len());
        let base = symbol.and_then(|symbol| symbol.index_if(7)).map(|index| index - 1);
        // A `let' moves a tracked value back unread; a watcher would see it.
        if let Some(forwarded::Fwd::Tracked(cell)) = self.native_forwarding(slot) {
            self.tracked_unbound(cell as usize);
            self.tracked_watched(cell as usize);
            return self.untracked(cell as usize, |vm| vm.restore_binding(slot, base, value, owner, kind));
        }
        self.restore_binding(slot, base, value, owner, kind)
    }
    /// `unbind_one`'s restore of the popped binding of SLOT (BASE its
    /// variable, when the backtrace names one) to VALUE.
    fn restore_binding(&mut self, slot: usize, base: Option<usize>, value: Value, owner: Value, kind: Let) -> Result<()> {
        // A local let restores the owner's current local binding, if it
        // still has one (GNU do_one_unbind, SPECPDL_LET_LOCAL): the local
        // may have been killed and made again inside the let.
        // The popped value and owner are no longer traced as a binding: a
        // watcher sees them from a root frame, and the restore reads them back.
        // GNU do_one_unbind (SPECPDL_LET_LOCAL, eval.c:3871-3882) restores
        // only if OWNER still has its local binding.
        if let Some(base) = base && kind == Let::Local && !matches!(self.forwarding(slot), Some(forwarded::Fwd::Buffer(_))) {
            if self.owner_local(base, owner).is_none() {
                return Ok(());
            }
            let (mut value, mut owner) = (value, owner);
            if self.variable_trapped(base) {
                let frame = self.root_frame(&[value, owner]);
                // REENTRY(notify_watchers_at, rooted): the popped VALUE and OWNER are a frame, read back for the restore
                let notified = self.notify_watchers_at(base, value, "unlet", Some(owner));
                [value, owner] = self.release_frame(frame);
                notified?;
            }
            // set_internal finds OWNER's binding after the watchers (data.c:
            // 1730-1760): one may have killed it or made another. With none
            // left the default takes it.
            let target = self.owner_local(base, owner);
            // set-buffer-local-toplevel-value may have saved any object; an
            // integer binding refuses a non-integer and keeps its value.
            let value = match self.localized_forwarded(base) {
                Some(forwarded::Fwd::Int(_)) if value.integer_value().is_none() => {
                    let (predicate, condition) = (self.intern("integerp"), self.intern("wrong-type-argument"));
                    let data = self.list_value(&[predicate, value]);
                    self.mutator.propagated_escape = Some(crate::threaded::Escape::Signal(condition, data));
                    return Err(forwarded::fault_text(crate::prim::Fault::Wrong("integerp", value)));
                }
                Some(forwarded::Fwd::Bool(_)) => if value == Value::NIL { Value::NIL } else { Value::TRUE },
                _ => value,
            };
            match target {
                Some(local) => self.store_local(local.buffer, base, Ok(local.at), crate::variable_runtime::LocalStore::Set(value)),
                None => self.set_var(base, value),
            }
            return Ok(());
        }
        if let Some(fwd) = self.native_forwarding(slot) {
            // REENTRY(unbind_forwarded, rooted): it roots OLD and OWNER itself
            return self.unbind_forwarded(slot, fwd, value, owner, kind);
        }
        let value = self.unlet_watchers(base, value)?;
        if slot != self.buffer_slot || value == Value::NIL || self.live_buffer_value(value) {
            self.set_var(slot, value);
        }
        Ok(())
    }
    /// The watchers of the variable at BASE told of an unbinding that puts
    /// VALUE back: the value read back, unless one signalled.
    fn unlet_watchers(&mut self, base: Option<usize>, value: Value) -> Result<Value> {
        let Some(base) = base.filter(|&base| self.variable_trapped(base)) else { return Ok(value) };
        let frame = self.root_frame(&[value]);
        // REENTRY(notify_watchers_at, rooted): the popped VALUE and OWNER are a frame, read back for the restore
        let notified = if self.localized(base) { self.notify_watchers_at(base, value, "set", Some(Value::NIL)) }
            // REENTRY(notify_watchers, rooted): the popped VALUE is a frame, read back for the restore
            else { self.notify_watchers(base, value, "unlet") };
        let [value] = self.release_frame(frame);
        notified.map(|()| value)
    }
    /// OWNER's local of the variable at BASE, if OWNER is live and still has
    /// one.
    fn owner_local(&self, base: usize, owner: Value) -> Option<crate::variable_runtime::LocalEntry> {
        if !self.live_buffer_value(owner) {
            return None;
        }
        let buffer = owner.index_if(0)? - 1;
        Some(crate::variable_runtime::LocalEntry { buffer, at: self.local_at(buffer, base)?.ok()? })
    }
    // SMELL(long-function): an arm for each Object variant, each kind one decision a reader checks in place.
    #[inline(never)]
    fn primitive(&mut self, p: Primitive, start: usize, n: usize) -> Result<Value> {
        use Primitive::*;
        if matches!(p, ClosureMetadata | ClosureDocument | MakeInterpretedClosure) { return self.interpreted_closure_primitive(p, start, n); }
        if p == TempBuffer { return self.eval_buffer_primitive(p, start, n); }
        if matches!(p, DeepEqual | Min | Append) { return self.eval_data_primitive(p, start, n); }
        if matches!(p, GetBuffer | ForwardLine | SwitchToBuffer | EmacsLispMode | MenuBarMode | ForceModeLineUpdate | LocateLibrary | Daemonp | DaemonInitialized) { return self.eval_buffer_primitive(p, start, n); }
        if (p as usize) >= SymbolValue as usize {
            return self.variable_primitive(p, start, n);
        }
        if matches!(p, MakeObsolete | MakeObsoleteVariable | SetAdvertisedCallingConvention) {
            return self.metadata_primitive(p, start, n);
        }
        if (p as usize) >= DefineKey as usize {
            return self.keymap_primitive(p, start, n);
        }
        if matches!(p, Consp | CarSafe | Symbolp | Integerp | Fixnump | Bignump) {
            return self.surface_primitive(p, start, n);
        }
        if regexp::is_regexp_primitive(p) {
            return self.regexp_primitive_result(p, start, n);
        }
        if hash::is_hash_primitive(p) {
            return self.hash_primitive_result(p, start, n);
        }
        if matches!(
            p,
            KillNew
                | CurrentKill
                | YankPart
                | YankFinalize
                | YankPropertyRun
                | YankFontLockFace
                | YankCategory
                | InsertInherit
                | Get
                | Put
                | RawPropertiesAt
                | GetProperty
                | GetCharProperty
                | BufferSubstring
        ) {
            return self.annotation_primitive(p, start, n);
        }
        if matches!(
            p,
            Car | Cdr | Null | Eq | Memq | Assq | Nth | Setcar | Setcdr
        ) {
            return self.traversal_primitive(p, start, n);
        }
        if matches!(p, Add | Sub | Mul | Div | Abs | Less | Equal | Inc | Dec) {
            return self.numeric_primitive(p, start, n);
        }
        if matches!(p, CacheStats | CacheClear | CacheEntries) {
            return self.cache_primitive(p, n);
        }
        // The other loader primitives are lent from the engine (`loader_body`).
        if matches!(p, Provide | Featurep) {
            let args = self.mutator.stack[start..start + n].to_vec();
            return self.feature_primitive(p, &args);
        }
        if matches!(p, Load | Require | Eval | Macroexpand | AutoloadDoLoad | ReadHostEvent | FormatModeLine) {
            return Err("a loader primitive is lent from its engine (`loader_body`), never called here".into());
        }
        if p == Message {
            // The echo area holds the last message; (message nil) clears it.
            let echo = self.slot(prim::ECHO_AREA_MESSAGE);
            if n >= 1 && self.mutator.stack[start] == Value::NIL {
                self.set_var(echo, Value::NIL);
                return Ok(Value::NIL);
            }
            let value = self.format_string(start, n)?;
            self.set_var(echo, value);
            // GNU writes the bytes it formatted: a unibyte string's as they
            // are, a raw-byte character as its byte.
            let view = self.str_view(value).ok_or("message: format made no string")?;
            let mut line = Vec::with_capacity(view.bytes().len() + 1);
            if view.is_multibyte() {
                for code in view.chars() {
                    match char::from_u32(code) {
                        Some(c) => line.extend_from_slice(c.encode_utf8(&mut [0; 4]).as_bytes()),
                        None => line.push(code as u8),
                    }
                }
            } else {
                line.extend_from_slice(view.bytes());
            }
            line.push(b'\n');
            // HOST(escape): stdout and stderr are sends another process reads
            let _ = std::io::Write::write_all(&mut std::io::stderr().lock(), &line);
            return Ok(value);
        }
        if p == Fset || (List as usize..=Memq as usize).contains(&(p as usize)) {
            return self.bootstrap_primitive(p, start, n);
        }
        if p == ProcessLines {
            return self.process_lines(start, n);
        }
        if p == Format {
            return self.format_polled(start, n);
        }
        if matches!(
            p,
            Vector | Aref | Aset | CopySequence | Assq | Setcar | Setcdr
        ) {
            return self.data_primitive(p, start, n);
        }
        if (p as usize) >= Primitive::DisplayDefineFace as usize {
            return self.display_primitive(p, start, n);
        }
        if (p as usize) >= Primitive::CurrentBuffer as usize {
            return self.buffer_primitive(p, start, n);
        }
        let a = &self.mutator.stack[start..start + n];
        let arity = match p {
            Inc | Dec | Car | Cdr | Length | Nreverse => Some(1),
            Cons => Some(2),
            _ => None,
        };
        if arity.is_some_and(|arity| n != arity) || matches!(p, Sub | Less | Equal) && n == 0 {
            return Err("wrong primitive arity".into());
        }
        match p {
            Cons => {
                Ok(self.alloc_cons(a[0], a[1]))
            }
            Length if a[0].tag() == 4 => Value::integer(self.closure_length(a[0])? as i64),
            Length => {
                if a[0] != Value::NIL && a[0].tag() == 0 {
                    // Three sources: mapped UTF-8 strings, heap strings/vectors,
                    // and byte strings. Text counts scalars; byte strings count
                    // octets. Buffers are not sequences.
                    return Value::integer(if Self::image_string(a[0]) {
                        self.string_value(a[0])?.chars().count()
                    } else {
                        match self.object(a[0])? {
                            data::Object::String(s) | data::Object::RawString(s) => s.len(),
                            data::Object::Vector(v) | data::Object::Record(v) => v.len(),
                            data::Object::BoolVector(v) => v.len,
                            data::Object::CharTable(_) => char_table::CharTable::LEN,
                            data::Object::Bytes(v) => v.len(),
                            data::Object::SubCharTable(_)
                            | data::Object::MapKeymapCursor(_)
                            | data::Object::Float(_)
                            | data::Object::Bignum(_)
                            | data::Object::Buffer(_)
                            | data::Object::ByteBuffer(_)
                            | data::Object::Marker(_)
                            | data::Object::Overlay(_)
                            | data::Object::SyntaxTable(_)
                            | data::Object::Window(_)
                            | data::Object::Obarray(_)
                            | data::Object::Free
                            | data::Object::Frame(_)
                            | data::Object::Terminal(_)
                            | data::Object::WindowConfiguration(_)
                            | data::Object::Sqlite(_)
                            | data::Object::Treesit(_)
                            | data::Object::Finalizer(_)
                            | data::Object::Thread
                            | data::Object::Backing(_)
                            | data::Object::Process(_)
                            | data::Object::HashTable(_) => {
                                return Err("sequence required".into());
                            }
                        }
                    } as i64);
                }
                // fns.c list_length: GNU's FOR_EACH_TAIL; data.rs maps the
                // failure to GNU's condition (tails.rs core_condition).
                match self.gnu_tails(a[0]) {
                    tails::TailEnd::Proper(len) => Value::integer(len as i64),
                    tails::TailEnd::Dotted(_) => Err("list required".into()),
                    tails::TailEnd::Circular(_) => Err("circular list".into()),
                }
            }
            Nreverse => self.core_nreverse::<false>(a[0]),
            _ => Err("primitive requires executor adapter".into()),
        }
    }
    pub(crate) fn display(&self, v: Value) -> Result<String> {
        self.display_depth(v, 0)
    }
    // SMELL(long-function): an arm for each Object variant, each kind one decision a reader checks in place.
    fn display_depth(&self, v: Value, depth: usize) -> Result<String> {
        if depth > 100 {
            return Err("display depth exceeded".into());
        }
        if v != Value::NIL && v.tag() == 0 && !Self::image_string(v) {
            return match self.object(v)? {
                data::Object::Float(n) => Ok(numbers::print_float(*n)),
                data::Object::Bignum(n) => Ok(n.to_string()),
                data::Object::BoolVector(v) => Ok(v.printed()),
                data::Object::String(s) => Ok(serde_json::to_string(s.as_str()).unwrap()),
                data::Object::RawString(s) if !s.is_multibyte() => Ok(format!(
                    "#u8({})",
                    s.bytes().iter().map(u8::to_string).collect::<Vec<_>>().join(" ")
                )),
                data::Object::RawString(_) => Err("not-unicode-string: JSON display".into()),
                data::Object::Buffer(_) => Ok("#<buffer>".into()),
                data::Object::Window(w) => Ok(format!("#<window {}>", w.id)),
                data::Object::Frame(_) => Ok("#<frame initial>".into()),
                data::Object::Terminal(_) => Ok("#<terminal initial>".into()),
                data::Object::WindowConfiguration(_) => Ok("#<window-configuration>".into()),
                data::Object::Sqlite(h) => Ok(h.describe()),
                data::Object::Treesit(t) => Ok(crate::treesit::describe(self, t)),
                // print.c PVEC_FINALIZER.
                data::Object::Finalizer(function) => Ok(if *function == Value::NIL { "#<finalizer used>" } else { "#<finalizer>" }.into()),
                data::Object::Thread => Ok("#<thread>".into()),
                data::Object::Backing(b) => Ok(format!("#<frozen-backing {} bytes>", b.len())),
                data::Object::Process(p) => Ok(format!("#<process {}>", self.process_name_text(p))),
                data::Object::Marker(_) => Ok(self.marker_text(v, false).unwrap_or_else(|| "#<marker>".into())),
                data::Object::Overlay(_) => Ok("#<overlay>".into()),
                data::Object::ByteBuffer(_) => Ok("#<byte-buffer>".into()),
                data::Object::SyntaxTable(_) => Ok("#<syntax-table>".into()),
                data::Object::CharTable(_) => Ok("#<char-table>".into()),
                data::Object::SubCharTable(_) => Ok("#<sub-char-table>".into()),
                data::Object::MapKeymapCursor(_) => Err("private traversal cursor".into()),
                data::Object::HashTable(t) => self.display_table(t, depth),
                data::Object::Obarray(t) => Ok(format!("#<obarray n={}>", self.obarray_count(t))),
                data::Object::Free => Err("invalid object reference".into()),
                data::Object::Bytes(v) => Ok(format!(
                    "#u8({})",
                    v.iter().map(u8::to_string).collect::<Vec<_>>().join(" ")
                )),
                object @ (data::Object::Vector(values) | data::Object::Record(values)) => Ok(format!(
                    "{}{}{}",
                    if matches!(object, data::Object::Record(_)) { "#s(" } else { "[" },
                    values
                        .iter()
                        .map(|&v| self.display_depth(v, depth + 1))
                        .collect::<Result<Vec<_>>>()?
                        .join(" "),
                    if matches!(object, data::Object::Record(_)) { ")" } else { "]" }
                )),
            };
        }
        if v.tag() == 3 {
            let mut tail = v;
            let mut parts = Vec::new();
            while tail.tag() == 3 {
                // Mapped conses are not in self.conses, and the limit must count
                // the image too or a purely mapped list looks circular.
                let pair = if Self::image_value(tail) {
                    self.cons_pair(tail)?
                } else {
                    *self
                        .conses
                        .get(tail.index(3)?)
                        .ok_or("invalid cons reference")?
                };
                parts.push(self.display_depth(pair.0, depth + 1)?);
                tail = pair.1;
                if parts.len() > self.list_limit() {
                    return Err("circular list".into());
                }
            }
            if tail != Value::NIL {
                parts.push(format!(". {}", self.display_depth(tail, depth + 1)?));
            }
            return Ok(format!("({})", parts.join(" ")));
        }
        if v == Value::NIL {
            Ok("nil".into())
        } else if v == Value::TRUE {
            Ok("t".into())
        } else if Self::image_string(v) {
            Ok(serde_json::to_string(self.string_value(v)?).unwrap())
        } else if v.tag() == 1 {
            Ok(v.as_integer()?.to_string())
        } else if v.tag() == 4 {
            self.closures.get(v.index(4)?).ok_or("invalid closure reference")?;
            Ok("#<interpreted-function>".into())
        } else if v.tag() == 6 {
            let name = prim::name(v).ok_or("invalid primitive")?;
            Ok(format!("#<subr {name}>"))
        } else if v.tag() == 7 && v != Value::UNBOUND {
            let slot = v.index(7)? - 1;
            self.symbol_names
                .get(slot)
                .cloned()
                .ok_or_else(|| "invalid symbol".into())
        } else {
            Err("S0 CLI prints only integer/boolean/symbol results".into())
        }
    }
}

/// Local destination forwarding, with whole-function use counts and branch barriers.
/// Only dead pure stores disappear; calls/loads retain their errors and effects.
fn optimize(mut code: Vec<Op>, sites: &[Vec<usize>], regs: usize) -> Vec<Op> {
    loop {
        let mut reads = vec![0usize; regs];
        let mut writes = vec![0usize; regs];
        let mut targets = HashSet::default();
        for &op in &code {
            let mut read = |r: usize| reads[r] += 1;
            match op {
                Op::Const(d, _) | Op::Global(d, _) => writes[d] += 1,
                Op::Move(d, s) | Op::ReadCell(d, s) => {
                    read(s);
                    writes[d] += 1;
                }
                Op::Cell(r) => {
                    read(r);
                    writes[r] += 1;
                }
                Op::WriteCell(d, s) | Op::WriteLate(d, s, _) => {
                    read(d);
                    read(s);
                }
                Op::ReadLate(d, c, _) | Op::LateForwarded(d, c) => {
                    read(c);
                    writes[d] += 1;
                }
                Op::BindLate(_, r) | Op::UnbindLate(r) => read(r),
                Op::SetGlobal(_, r)
                | Op::Bind(_, r)
                | Op::Define(_, r)
                | Op::DefineMacro(_, r)
                | Op::Return(r) => read(r),
                Op::Unless(r, target) => {
                    read(r);
                    targets.insert(target);
                }
                Op::Jump(target) => {
                    targets.insert(target);
                }
                Op::Closure(d, _, site) => {
                    for &r in &sites[site] {
                        read(r);
                    }
                    writes[d] += 1;
                }
                Op::Call(d, t, start, n) => {
                    read(t);
                    for r in start..start + n {
                        read(r);
                    }
                    writes[d] += 1;
                }
                Op::Direct(d, _, _, start, n) | Op::Sealed(d, _, start, n) => {
                    for r in start..start + n {
                        read(r);
                    }
                    writes[d] += 1;
                }
                Op::Catch(d, tag, target) => {
                    writes[d] += 1;
                    read(tag);
                    targets.insert(target);
                }
                Op::Condition(d, _, target) => {
                    writes[d] += 1;
                    targets.insert(target);
                }
                Op::Protect(d, cleanup, end) => {
                    writes[d] += 1;
                    targets.insert(cleanup);
                    targets.insert(end);
                }
                Op::LeaveProtect(r) => read(r),
                Op::Unbind(_) | Op::PopHandlers(_) | Op::ResumeExit => {}
            }
        }
        let mut live: Vec<Option<Op>> = code.iter().copied().map(Some).collect();
        let mut changed = false;
        for (i, &op) in code.iter().enumerate() {
            if matches!(op, Op::Const(d, _) | Op::Move(d, _) if reads[d] == 0)
                || matches!(op, Op::Move(d, s) if d == s)
            {
                live[i] = None;
                changed = true;
                continue;
            }
            if i == 0 || targets.contains(&i) {
                continue;
            }
            if let Op::Move(d, s) = op {
                if reads[s] != 1 || writes[s] != 1 || d == s {
                    continue;
                }
                let replacement = match live[i - 1] {
                    Some(Op::Const(out, v)) if out == s => Some(Op::Const(d, v)),
                    Some(Op::Move(out, r)) if out == s => Some(Op::Move(d, r)),
                    Some(Op::ReadCell(out, r)) if out == s => Some(Op::ReadCell(d, r)),
                    Some(Op::Global(out, slot)) if out == s => Some(Op::Global(d, slot)),
                    Some(Op::Closure(out, f, site)) if out == s => Some(Op::Closure(d, f, site)),
                    Some(Op::Call(out, t, a, n)) if out == s => Some(Op::Call(d, t, a, n)),
                    Some(Op::Direct(out, slot, cache, a, n)) if out == s => {
                        Some(Op::Direct(d, slot, cache, a, n))
                    }
                    Some(Op::Sealed(out, slot, a, n)) if out == s => Some(Op::Sealed(d, slot, a, n)),
                    _ => None,
                };
                if let Some(replacement) = replacement {
                    live[i - 1] = Some(replacement);
                    live[i] = None;
                    changed = true;
                }
            }
        }
        if !changed {
            return code;
        }
        let mut remap = vec![0; code.len() + 1];
        let mut next = 0;
        for (i, op) in live.iter().enumerate() {
            remap[i] = next;
            next += usize::from(op.is_some());
        }
        remap[code.len()] = next;
        code = live
            .into_iter()
            .flatten()
            .map(|op| match op {
                Op::Jump(t) => Op::Jump(remap[t]),
                Op::Unless(r, t) => Op::Unless(r, remap[t]),
                Op::Catch(d, tag, t) => Op::Catch(d, tag, remap[t]),
                Op::Condition(d, conditions, t) => Op::Condition(d, conditions, remap[t]),
                Op::Protect(d, cleanup, end) => Op::Protect(d, remap[cleanup], remap[end]),
                other => other,
            })
            .collect();
    }
}

#[cfg(test)]
mod capture_tests {
    use super::*;
    #[test]
    fn sibling_closures_share_one_mutable_cell_through_compaction() {
        let mut vm = Vm::new();
        let pair = vm
            .eval_source_raw("(let ((x 7)) (cons (lambda () (setq x (1+ x))) (lambda () x)))")
            .unwrap();
        let mut roots = [pair];
        vm.collect(&mut roots);
        let (writer, reader) = vm.cons_pair(roots[0]).unwrap();
        let w = &vm.closures[writer.index(4).unwrap()].captures;
        let r = &vm.closures[reader.index(4).unwrap()].captures;
        assert_eq!(w, r);
        assert_eq!(w.len(), 1);
        assert_eq!(w[0].tag(), 5);
        assert_eq!(vm.cells.len(), 1);
        vm.declare_special_raw("survivor", reader);
        vm.collect(&mut []);
        assert_eq!(
            vm.cells.len(),
            1,
            "reader keeps the shared binding alive after writer dies"
        );
        let value = vm.eval_source_raw("(funcall survivor)").unwrap();
        assert_eq!(value.as_integer().unwrap(), 7);
    }

    #[test]
    fn immutable_captures_are_inline_values_not_shared_cells() {
        let mut vm = Vm::new();
        let value = vm.eval_source_raw("(let ((a 7)) (lambda () a))").unwrap();
        let captures = &vm.closures[value.index(4).unwrap()].captures;
        assert_eq!(
            captures,
            &[Value::integer(7).unwrap()],
            "immutable binding should not be boxed"
        );
        assert!(vm.cells.is_empty());
    }

    #[test]
    fn macro_expanded_mutation_shares_the_binder_not_a_snapshot() {
        let mut vm = Vm::new();
        let value = vm.eval_source_raw("(defmacro bump () '(setq a (1+ a))) (let ((a 0)) (let ((writer (lambda () (bump))) (reader (lambda () (bump)))) (funcall writer) (funcall reader)))").unwrap();
        assert_eq!(
            value.as_integer().unwrap(),
            2,
            "macro-introduced writes need a shared lexical cell"
        );
    }

    #[test]
    fn unused_lexicals_are_not_retained_by_a_closure() {
        let mut vm = Vm::new();
        let value = vm
            .eval_source_raw("(let ((a (cons 1 nil)) (unused (cons 2 nil))) (lambda () a))")
            .unwrap();
        let mut roots = [value];
        vm.collect(&mut roots);
        assert_eq!(
            vm.conses.live(),
            1,
            "closure must not retain the unused cons"
        );
        assert_eq!(vm.closures[roots[0].index(4).unwrap()].captures.len(), 1);
    }

    #[test]
    fn captures_only_compiled_free_variables() {
        let mut vm = Vm::new();
        for (source, count) in [
            ("(let ((a 1) (b 2) (c 3) (d 4)) (lambda (x) (+ a x)))", 1),
            ("(let ((a 1) (b 2)) (lambda (a) a))", 0),
            ("(let ((a 1) (b 2)) (lambda () 'a))", 0),
            ("(let ((a 1) (b 2)) (lambda () (lambda () b)))", 1),
            (
                "(defmacro read-a () 'a) (let ((a 1) (b 2)) (lambda () (read-a)))",
                1,
            ),
        ] {
            let value = vm.eval_source_raw(source).unwrap();
            let closure = &vm.closures[value.index(4).unwrap()];
            assert_eq!(closure.captures.len(), count, "{source}");
            assert_eq!(vm.functions[closure.function].captures, count);
        }
    }
}
mod orderless;
mod fzf;
pub use fzf::advance_completion_generation;

#[cfg(test)]
mod object_index_tests {
    use super::*;
    /// An object reference's entry is its index less one; nil names none.
    #[test]
    fn an_object_reference_names_its_entry_and_nil_none() {
        assert_eq!(Value::reference(5, 0).object_index(), Ok(4));
        assert_eq!(Value::reference(5, 0).object_index_if(), Some(4));
        assert_eq!(Value::NIL.object_index_if(), None);
    }
    /// Taking nil's entry is the caller's bug: a debug build stops there.
    #[cfg(debug_assertions)]
    #[test]
    #[should_panic(expected = "nil names no object table entry")]
    fn a_debug_build_stops_at_nils_entry() {
        let _ = Value::NIL.object_index();
    }
    /// A release build signals it, and never wraps to an entry.
    #[cfg(not(debug_assertions))]
    #[test]
    fn a_release_build_signals_for_nils_entry() {
        assert!(Value::NIL.object_index().is_err());
    }
}

/// Which of the first CAPTURES registers B's code and closure sites read:
/// a body's free variables after expansion and shadowing; all when KEEP.
fn used_captures(b: &mut Builder, captures: usize, keep: bool) -> Vec<bool> {
    let mut used = vec![keep; captures];
    for op in &mut b.code {
        op.map_registers(&mut |r| {
            if r < captures {
                used[r] = true;
            }
            r
        });
    }
    for &r in b.sites.iter().flatten() {
        if r < captures {
            used[r] = true;
        }
    }
    used
}
