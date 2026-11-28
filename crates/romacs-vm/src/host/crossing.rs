//! The lower half of L1b's escape and wait rules (`owner-log/l1b/SPEC.md`
//! §3.1, §3.2): what a host crossing tells the running mutator. The state
//! is the mutator's own (`Tally`, in `Boundaries`); host functions hold no
//! `Vm`, so they reach it through the scope the mutator installed on this
//! thread while it runs Lisp, issues or waits (`scoped`). `Vm::issue` arms
//! the span and `Vm::wait` opens a wait; a crossing only marks progress and
//! counts. A crossing with no mutator in scope (another thread, startup
//! before any VM) changes and counts nothing.
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// A host crossing's class (L1-0's census classes, `// HOST(CLASS)`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, romacs_snapshot::Snapshot)]
pub enum Class {
    /// May wait on an outside peer: inside `Vm::wait`.
    Block,
    /// Seen outside, or a host write with no logged inverse: inside `Vm::issue`.
    Escape,
    /// Makes a resource: inside `Vm::issue`.
    Acquisition,
    /// Consumes input without waiting.
    Take,
    /// A host write the VM can undo.
    LoggedInverse,
    /// A query.
    Pure,
    /// A write to a content-keyed derived store (DESIGN §2.3's `cache`: the
    /// compiled-Lisp store's writes during a `load`), inside `kept`: no
    /// boundary, never late.
    Cache,
    /// A fresh, uncontended lock file (DESIGN §2.3's `owned`), inside
    /// `kept`: no boundary, never late.
    Owned,
}

impl Class {
    /// Every class, in the order `effects` counts them.
    pub const ALL: [Class; 8] = [Class::Block, Class::Escape, Class::Acquisition, Class::Take, Class::LoggedInverse, Class::Pure, Class::Cache, Class::Owned];

    /// The class's name, as `// HOST(CLASS)` spells it.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Class::Block => "block",
            Class::Escape => "escape",
            Class::Acquisition => "acquisition",
            Class::Take => "take",
            Class::LoggedInverse => "logged-inverse",
            Class::Pure => "pure",
            Class::Cache => "cache",
            Class::Owned => "owned",
        }
    }

    /// Whether the effect leaves the machine, so that an issuance carries it.
    fn escapes(self) -> bool {
        matches!(self, Class::Escape | Class::Acquisition)
    }
}

/// An escaping operation's progress (`ESCAPE`, L1b §3.2): `Armed` once
/// `Vm::issue` passed its pre-issue point, `Out` once a crossing issued
/// something, which the next `take_step` commits.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, romacs_snapshot::Snapshot)]
pub enum Span {
    #[default]
    Idle,
    Armed,
    Out,
}

/// What the crossings of the open segment counted, and the late ones.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Crossings {
    /// This segment's crossings, by `Class::ALL`'s order.
    pub effects: [u64; 8],
    /// Escaping crossings that found no armed span, and, in checked builds,
    /// call exits that found an earlier escape undrained (`:late-escapes`).
    pub late_escapes: u64,
    /// Blocking crossings that found no open wait (`:unpaired-waits`).
    pub unpaired_waits: u64,
}

/// One mutator's escape span and crossing counts: the mutator's (`Vm`'s
/// `Boundaries`), shared with this thread's scope while it runs.
#[derive(Debug, Default, romacs_snapshot::Snapshot)]
pub struct Tally {
    // CELL(Plain): the span, a Copy enum
    span: Cell<Span>,
    // CELL(Plain): whether the mutator is inside `Vm::wait`
    waiting: Cell<bool>,
    // CELL(Plain): the disposition of the `kept` scope the mutator is in, a Copy enum
    kept: Cell<Option<Class>>,
    // CELL(Plain): `Crossings`' counts, a cell each
    effects: [Cell<u64>; 8],
    // CELL(Plain): a count
    late_escapes: Cell<u64>,
    // CELL(Plain): a count
    unpaired_waits: Cell<u64>,
    // CELL(Plain): how many entries of this mutator are running (`enter`)
    running: Cell<u32>,
    // CELL(Plain): whether this is the thread's installed tally (`INSTALLED`)
    installed: Cell<bool>,
}

impl Tally {
    /// The span.
    #[must_use]
    pub fn span(&self) -> Span {
        self.span.get()
    }

    /// After a world image's restore: the scope state is the builder
    /// process's, which kept it in the image. No tally is installed in this
    /// process, no entry runs, no wait or kept scope is open, and no span.
    pub fn restored(&self) {
        self.installed.set(false);
        self.running.set(0);
        self.waiting.set(false);
        self.kept.set(None);
        self.span.set(Span::Idle);
    }

    /// Whether the mutator is inside `Vm::wait`.
    #[must_use]
    pub fn waiting(&self) -> bool {
        self.waiting.get()
    }

    /// Mark the mutator inside `Vm::wait`, or out of it.
    pub fn set_waiting(&self, waiting: bool) {
        self.waiting.set(waiting);
    }

    /// Set the span: `Vm::issue`'s arming and return, and the boundary's.
    pub fn set_span(&self, span: Span) {
        self.span.set(span);
    }

    /// Whether the mutator is inside `kept`, where nothing is issued.
    pub fn kept(&self) -> bool {
        self.kept.get().is_some()
    }

    /// The counts so far.
    pub fn crossings(&self) -> Crossings {
        Crossings {
            effects: self.effects.each_ref().map(Cell::get),
            late_escapes: self.late_escapes.get(),
            unpaired_waits: self.unpaired_waits.get(),
        }
    }

    /// A boundary opened a segment: its crossings start from none.
    pub fn open_segment(&self) {
        self.effects.iter().for_each(|count| count.set(0));
    }

    /// Reset every count (`romacs-turn-log-summary`'s RESET).
    pub fn reset(&self) {
        self.open_segment();
        self.late_escapes.set(0);
        self.unpaired_waits.set(0);
    }

    /// Count a crossing of CLASS: an escaping one with no armed span is
    /// late, a blocking one outside a wait unpaired.
    fn count(&self, class: Class) {
        // A kept scope disposes of its escapes; its waits and takes stay theirs.
        let class = match self.kept.get() {
            Some(kept) if class.escapes() => kept,
            _ => class,
        };
        bump(&self.effects[class as usize]);
        if class.escapes() && self.span.get() == Span::Idle {
            bump(&self.late_escapes);
        }
        if class == Class::Block && !self.waiting.get() {
            bump(&self.unpaired_waits);
        }
    }

    /// A call began with an issued escape a drain before it missed: late.
    #[cfg(any(debug_assertions, feature = "test-hooks"))]
    pub fn undrained(&self) {
        bump(&self.late_escapes);
    }

    /// Progress of CLASS, counted: an armed span is `Out`. A crossing that
    /// found the span `Idle` was late and leaves it `Idle` (§3.2): only
    /// `Vm::issue` arms.
    fn progress(&self, class: Class) {
        self.count(class);
        if class.escapes() && self.kept.get().is_none() && self.span.get() == Span::Armed {
            self.span.set(Span::Out);
        }
    }
}

thread_local! {
    /// The tally of the last mutator that entered on this thread: kept
    /// installed after its entry exits, replaced only when another enters.
    /// A mutator is in scope while the installed tally runs an entry. It
    /// holds no Value.
    static INSTALLED: RefCell<Option<Rc<Tally>>> = const { RefCell::new(None) };
}

/// One more of COUNT.
fn bump(count: &Cell<u64>) {
    count.set(count.get() + 1);
}

/// Run F with TALLY's mutator in scope on this thread, the scope before it
/// restored after, on every exit.
pub fn scoped<R>(tally: &Rc<Tally>, f: impl FnOnce() -> R) -> R {
    let _entered = enter(tally);
    f()
}

/// What ending an entry puts back (`begin`, `end`): nothing when its
/// tally was installed already, or when the tally it replaced ran no entry;
/// else that tally, to install again.
#[must_use]
pub enum Entry {
    Installed,
    Swapped(Rc<Tally>),
}

/// Begin an entry of TALLY's mutator on this thread, which `end` ends;
/// `Vm::catching` puts the count back after a caught panic
/// (`restore_entries`). A `Vm` stays on its thread, so while its tally is
/// the installed one this is a test and a count, with no thread-local.
#[inline]
pub fn begin(tally: &Rc<Tally>) -> Entry {
    let entry = if tally.installed.get() { Entry::Installed } else { install(tally) };
    tally.running.set(tally.running.get() + 1);
    entry
}

/// End an entry of TALLY that `begin` began, with what it returned.
#[inline]
pub fn end(tally: &Tally, entry: Entry) {
    tally.running.set(tally.running.get() - 1);
    if let Entry::Swapped(previous) = entry { reinstall(tally, previous); }
}

/// `begin` of TALLY where another mutator's tally is installed: install
/// it, with the other one to put back when that one runs an entry. An
/// outermost entry leaves TALLY installed when it ends.
#[cold]
#[inline(never)]
fn install(tally: &Rc<Tally>) -> Entry {
    let previous = INSTALLED.with(|installed| installed.replace(Some(Rc::clone(tally))));
    tally.installed.set(true);
    let Some(previous) = previous else { return Entry::Installed };
    previous.installed.set(false);
    if previous.running.get() > 0 { Entry::Swapped(previous) } else { Entry::Installed }
}

/// Install PREVIOUS again in place of TALLY.
#[cold]
#[inline(never)]
fn reinstall(tally: &Tally, previous: Rc<Tally>) {
    tally.installed.set(false);
    previous.installed.set(true);
    INSTALLED.with(|installed| *installed.borrow_mut() = Some(previous));
}

/// How many entries TALLY's mutator runs, for `Vm::catching`'s mark.
#[must_use]
pub fn entries(tally: &Tally) -> u32 {
    tally.running.get()
}

/// After a caught panic (`Vm::catching`), TALLY runs RUNNING entries
/// again, and its mutator, the one that caught it, is the installed one.
pub fn restore_entries(tally: &Rc<Tally>, running: u32) {
    // No wait holds a catch inside it, so a caught panic ended any wait.
    tally.waiting.set(false);
    if !tally.installed.get() {
        let previous = INSTALLED.with(|installed| installed.replace(Some(Rc::clone(tally))));
        if let Some(previous) = previous { previous.installed.set(false); }
        tally.installed.set(true);
    }
    tally.running.set(running);
}

/// An entry's scope as a guard (`boundary::in_scope_of`): `begin`, and `end` when
/// dropped, a caught panic's included.
pub struct Entered {
    tally: Rc<Tally>,
    entry: Entry,
}

/// TALLY's mutator in this thread's scope until the guard drops.
#[must_use]
pub fn enter(tally: &Rc<Tally>) -> Entered {
    Entered { entry: begin(tally), tally: Rc::clone(tally) }
}

impl Drop for Entered {
    fn drop(&mut self) {
        end(&self.tally, std::mem::replace(&mut self.entry, Entry::Installed));
    }
}

/// Whether a mutator is in scope on this thread.
#[must_use]
pub fn in_scope() -> bool {
    INSTALLED.with(|installed| installed.borrow().as_ref().is_some_and(|tally| tally.running.get() > 0))
}

/// The tally in scope, if a mutator is.
fn active() -> Option<Rc<Tally>> {
    INSTALLED.with(|installed| installed.borrow().as_ref().filter(|tally| tally.running.get() > 0).cloned())
}

/// An issuance's armed span, put back on every exit but its close, a
/// caught panic's included: a VM used again after one finds its span as it
/// was (`Vm::catching`).
pub struct Flagged {
    tally: Rc<Tally>,
    /// The span to put back, until the issuance closes.
    outer: Option<Span>,
}

impl Flagged {
    /// TALLY's span, armed by an issuance, put back to OUTER if the
    /// issuance unwinds before it closes (`closed`).
    #[must_use]
    pub fn armed(tally: &Rc<Tally>, outer: Span) -> Self {
        Self { tally: Rc::clone(tally), outer: Some(outer) }
    }

    /// The issuance closed normally: nothing to put back.
    pub fn closed(mut self) {
        self.outer = None;
    }
}

impl Drop for Flagged {
    fn drop(&mut self) {
        if let Some(span) = self.outer.take() { self.tally.span.set(span); }
    }
}

/// Run F, an effect of DESIGN §2.3's disposition CLASS (`Cache`: a
/// content-keyed derived store's maintenance, recomputed, never replayed;
/// `Owned`: a fresh, uncontended lock file, which replay removes), with its
/// crossings counted as CLASS: no boundary, and nothing in it issued
/// (`Vm::issue` runs its operation unarmed). The census lists who calls it.
pub fn kept<R>(class: Class, f: impl FnOnce() -> R) -> R {
    /// The disposition put back on every exit, a caught panic's included.
    struct Restore(Option<(Rc<Tally>, Option<Class>)>);
    impl Drop for Restore {
        fn drop(&mut self) {
            if let Some((tally, outer)) = self.0.take() { tally.kept.set(outer); }
        }
    }
    let active = active();
    let _restore = Restore(active.map(|tally| { let outer = tally.kept.replace(Some(class)); (tally, outer) }));
    f()
}

/// Check that no mutator runs on this thread inside a segment, outside a
/// declared gap (`gap`): the claim of every `// HOST(API, thread)` site,
/// which calls this beside its tag. The
/// census checks such a site at source level by path and bare calls only;
/// this catches a method call that reaches it from a mutator in any debug
/// or test build. A release build pays nothing.
///
/// # Panics
/// In such a build, when a mutator's tally is in this thread's scope.
pub fn assert_off_mutator() {
    #[cfg(any(debug_assertions, feature = "test-hooks"))]
    assert!(!in_scope() || GAP.get() > 0, "a HOST(thread) site ran on a mutator inside a segment");
}

/// Check that an effect of CLASS runs where its class needs, when a
/// mutator is in scope: a blocking one inside `Vm::wait`, an escaping one
/// inside an issuance or a kept disposition (`kept`), or inside a declared
/// gap (`gap`). The claim of every
/// `// HOST(API, via CALLER)` site, which calls this beside its tag: the
/// census checks CALLER's route at source level, this every route a test
/// or debug build takes, a method call's too. A release build pays nothing.
///
/// # Panics
/// In such a build, when the effect runs unwrapped on a mutator.
pub fn assert_wrapped(class: Class) {
    #[cfg(any(debug_assertions, feature = "test-hooks"))]
    if let Some(tally) = active() {
        let wrapped = match class {
            Class::Block => tally.waiting.get(),
            Class::Escape | Class::Acquisition => tally.span.get() != Span::Idle || tally.kept.get().is_some(),
            _ => true,
        };
        assert!(wrapped || GAP.get() > 0, "a HOST(via) {} site ran unwrapped on a mutator", class.name());
    }
    #[cfg(not(any(debug_assertions, feature = "test-hooks")))]
    let _ = class;
}

#[cfg(any(debug_assertions, feature = "test-hooks"))]
thread_local! {
    /// How many `gap`s this thread is inside.
    static GAP: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

/// Run F, a known gap of the write log tagged `TODO(#436)` at its call:
/// the `via` sites it reaches may run unwrapped (`assert_wrapped`) and its
/// `thread` sites on a mutator (`assert_off_mutator`). It
/// counts, arms and issues nothing; a release build runs F alone.
#[inline]
pub fn gap<R>(f: impl FnOnce() -> R) -> R {
    #[cfg(any(debug_assertions, feature = "test-hooks"))]
    {
        struct Out;
        impl Drop for Out {
            fn drop(&mut self) { GAP.set(GAP.get() - 1); }
        }
        GAP.set(GAP.get() + 1);
        let _out = Out;
        f()
    }
    #[cfg(not(any(debug_assertions, feature = "test-hooks")))]
    f()
}

/// Run F on the tally in scope, if a mutator is.
fn with_active(f: impl FnOnce(&Tally)) {
    INSTALLED.with(|installed| {
        if let Some(tally) = installed.borrow().as_deref() && tally.running.get() > 0 { f(tally) }
    });
}

/// Progress of CLASS: an escaping operation issued something, so an armed
/// span is `Out`; counted as `gated` does. Exception sites and descriptor
/// operations call it, after each step that left something out.
pub fn crossing(class: Class) {
    with_active(|tally| tally.progress(class));
}

/// The world build's gate passed an effect of CLASS (`host::effect`): count
/// it. The span moves only when the operation succeeds (`Vm::issue`) or
/// marks its progress (`crossing`): a failed operation proves nothing
/// escaped.
pub(super) fn gated(class: Class) {
    with_active(|tally| tally.count(class));
}
