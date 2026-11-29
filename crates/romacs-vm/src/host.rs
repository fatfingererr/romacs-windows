//! The host boundary: the VM's and its embedders' host queries and effects
//! (files, processes, sockets) go through this module, so a world builder can
//! record and classify each one. `tests/host_boundary_lint.rs` keeps other
//! sources from calling the host APIs it names directly.
//!
//! No read descriptor leaves this module (`Input`). Output files, pipes,
//! ptys, sockets and children are made only here, so a note at these entry
//! points also covers the descriptor calls made on them elsewhere.
//!
//! In `Mode::Off`, the default, each function is a direct passthrough: it
//! returns exactly what the host call returns. In `Mode::Build` each query is
//! also recorded with its site and classified (`class`): a keyed (K) fact is
//! recorded in full, a per-process (P) fact read outside startup is not
//! captured, and an effect (F) is not performed in a build: it fails there with
//! `EPERM`. What a build cannot capture is noted, not raised: the trace names
//! every one, and a builder declines to
//! publish a world that has any.
use serde_json::{Value as Json, json};
use std::cell::{Cell, RefCell};
use std::ffi::{CStr, OsStr, OsString};
use std::fs::{File, FileType, Metadata};
use std::io;
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::os::fd::{AsFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::rc::Rc;
use std::time::{Instant, SystemTime};

pub use crossing::{Class, Crossings, Entered, Entry, Flagged, Span, Tally, assert_off_mutator, assert_wrapped, begin, crossing, end, enter, entries, gap, in_scope, kept, restore_entries, scoped};
pub use std::fs::OpenOptions;
pub use sys::Passwd;

mod crossing;
mod runtime_epoch;
mod sys;

/// rustix's error, as std's.
fn os(error: rustix::io::Errno) -> io::Error {
    error.into()
}

/// How the boundary treats host access. Per thread: tests run VMs on
/// parallel threads, and some callers have no `Vm`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mode {
    #[default]
    Off,
    /// A world build: record, classify, note what it cannot capture.
    Build,
    /// A compiled-Lisp compile process (`crate::compiled_lisp`): record the
    /// K facts its compile-time code reads, as a build does, but note
    /// nothing and pin nothing. Its effects happen, as GNU's compile's do.
    Record,
}

thread_local! {
    static MODE: Cell<Mode> = const { Cell::new(Mode::Off) };
    static BUILD: RefCell<Option<Build>> = const { RefCell::new(None) };
}

// HOST(pure, internal): the world build's recorder: thread-local state, no host access
pub fn mode() -> Mode {
    MODE.with(Cell::get)
}

fn building() -> bool {
    mode() != Mode::Off
}

/// Whether effects go unperformed, what cannot be captured is noted and P
/// facts are pinned: a world build only.
fn capturing() -> bool {
    mode() == Mode::Build
}

/// Start recording a compile process's K facts on this thread
/// (`Mode::Record`).
// HOST(pure, internal): the world build's recorder: thread-local state, no host access
pub fn enter_record() {
    BUILD.with(|b| *b.borrow_mut() = Some(Build {
        pinned: Pinned { clock: SystemTime::UNIX_EPOCH, pid: 0, seed: [0; 4] }, phase: Phase::Recipe, startups: 0, dump: false,
        site: None, records: Vec::new(), uncaptured: Vec::new(), seen: Default::default(), written: Default::default(),
    }));
    MODE.with(|m| m.set(Mode::Record));
}

/// Stop recording: the keyed records and the recorder's own (`record`
/// of a kind of its caller's, such as compiled Lisp's "loaded"), in
/// first-occurrence order, without their sites.
// HOST(pure, internal): the world build's recorder: thread-local state, no host access
pub fn leave_record() -> Vec<Json> {
    MODE.with(|m| m.set(Mode::Off));
    let Some(build) = BUILD.with(|b| b.borrow_mut().take()) else { return vec![] };
    let written: std::collections::HashSet<Vec<u8>> = build.written.iter().map(|p| p.as_os_str().as_bytes().to_vec()).collect();
    build.records.into_iter()
        .filter(|r| keyed(r) || r["kind"] == "loaded" || r["kind"] == "resolved")
        .filter(|r| !decoded(&r["path"]).is_some_and(|path| written.contains(&path)))
        .map(|mut r| { r.as_object_mut().map(|o| o.remove("site")); r })
        .collect()
}

// Build mode.

/// Where a build is. P facts may be read while the VM is made (`Init`, which
/// restore repeats) and inside the startup function (`Startup`, which restore
/// reruns), not while the recipe runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    Init,
    Recipe,
    Startup,
}

/// The pinned answers to the P facts that the launch environment and working
/// directory cannot carry.
#[derive(Clone, Copy, Debug)]
pub struct Pinned {
    /// The build time, `t_b`.
    pub clock: SystemTime,
    pub pid: u32,
    pub seed: [u8; 4],
}

/// The top-level form being loaded when a fact is read.
#[derive(Debug)]
pub struct Site {
    pub file: String,
    pub line: usize,
    /// The form's first line, shortened.
    pub head: String,
}

impl Site {
    fn json(&self) -> Json {
        json!({"file": self.file, "line": self.line, "form": self.head})
    }

    fn at(&self, (file, head): (&str, &str)) -> bool {
        self.file.ends_with(file) && self.head.starts_with(head)
    }
}

/// A host fact, as `class` sees it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fact<'a> {
    /// One environment name, through the host or a Lisp environment list.
    Env(&'a [u8]),
    /// The whole environment.
    Environment,
    CurrentDir,
    Pid,
    Clock,
    Monotonic,
    Seed,
    /// The processor counts: affinity, cgroups and hotplug change them
    /// between processes, so each process asks again, as GNU's
    /// `num-processors' does.
    Processors,
    /// The machine's live load: memory and load averages change at every
    /// read, so no world is keyed on them.
    Machine,
    /// The machine's name: keyed, except where GNU bakes it as the build
    /// host (`BAKED_HOST`).
    SystemName,
    /// Files, the user database, the machine and every other query.
    Other,
    /// A write, child, socket, lock or terminal.
    Effect,
}

/// §6.2's classes: keyed, baked, per-process, forbidden.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FactClass {
    K,
    B,
    P,
    F,
}

/// The per-process environment names. Every other name is keyed: a wrong K
/// costs a world that is not captured, a wrong P a wrong one.
pub const P_ENV: [&str; 17] = [
    "PWD", "OLDPWD", "TMPDIR", "TMP", "TEMP", "PATH", "TERM", "COLORTERM", "DISPLAY",
    "WAYLAND_DISPLAY", "INSIDE_EMACS", "SHLVL", "COLUMNS", "LINES", "_",
    // `num-processors' reads these, a per-process fact (`Fact::Processors`).
    "OMP_NUM_THREADS", "OMP_THREAD_LIMIT",
];

/// The baked site, (file suffix, form head): `emacs-build-time` is the time
/// the world was built, as a dumped GNU's is its dump time.
const BAKED: (&str, &str) = ("/version.el", "(defconst emacs-build-time");
/// The baked site of the machine's name: `emacs-build-system` is the host
/// the world was built on, as a dumped GNU's is its dump's.
const BAKED_HOST: (&str, &str) = ("/version.el", "(defconst emacs-build-system");
/// jit-lock.el's default for `jit-lock-stealth-load' only asks whether
/// `load-average' works, and a dumped GNU keeps the dump's answer.
const BAKED_LOAD: (&str, &str) = ("/jit-lock.el", "(defcustom jit-lock-stealth-load");

/// Load-time forms outside startup that GNU evaluates in each process and
/// restore re-seeds (`romacs--world-reseed`): (file suffix, form head, the P
/// fact or tracked variable the form may read, the variable it sets, which is
/// tracked once the form ends).
const RESEED: [(&str, &str, &str, Option<&str>); 6] = [
    ("/emacs-lisp/cl-extra.el", "(defvar cl--random-state", "clock", Some("cl--random-state")),
    ("/emacs-lisp/find-func.el", "(defvar find-function-C-source-directory", "default-directory",
     Some("find-function-C-source-directory")),
    // It asks only whether exec-path is bound: its standard value is the
    // expression cus-start gives, so nothing it sets needs re-seeding.
    ("/cus-start.el", "(let* ((quoter", "exec-path", None),
    // The user's persistent connection history, this process's state: the
    // read is no keyed fact, and restore reads the file again.
    ("/net/tramp-cache.el", "(when (and (stringp tramp-persistency-file-name)", "user-file", None),
    // The lock-refresh timer org-persist starts when it loads: restore
    // starts this process's own.
    ("/org/org-persist.el", "(unless (and org-persist--disable-when-emacs-Q", "clock", Some("org-persist--refresh-gc-lock-timer")),
    // tramp-set-completion-function keeps a completion entry whose file is
    // the empty string when `(file-exists-p "")' is true: the working
    // directory exists in every process, so nothing it sets needs re-seeding.
    ("/net/tramp.el", "(run-hooks 'tramp--startup-hook)", "default-directory", None),
];

/// The re-seed entry of the form being loaded, if it is one.
fn reseed_entry() -> Option<(&'static str, Option<&'static str>)> {
    with_build(|b| b.site.as_deref().and_then(|site| RESEED.iter().find(|r| site.at((r.0, r.1)))).map(|r| (r.2, r.3)))
        .flatten()
}

/// Whether the form being loaded re-seeds and may read WHAT: a P fact's
/// name or a tracked variable's.
// HOST(pure, internal): the world build's recorder: thread-local state, no host access
pub(crate) fn reseed_reads(what: &str) -> bool {
    let allowed = reseed_entry().is_some_and(|(reads, _)| reads == what);
    if allowed {
        record("reseed", json!({"reads": what}));
    }
    allowed
}

/// Whether the form being loaded is the baked build host's (`BAKED_HOST`).
// HOST(pure, internal): the world build's recorder: thread-local state, no host access
pub(crate) fn at_baked_host() -> bool {
    with_build(|b| b.site.as_deref().is_some_and(|s| s.at(BAKED_HOST))).unwrap_or(false)
}

/// The variable the form being loaded re-seeds, if it is a re-seed entry.
// HOST(pure, internal): the world build's recorder: thread-local state, no host access
pub(crate) fn reseed_output() -> Option<&'static str> {
    reseed_entry().and_then(|(_, output)| output)
}

/// The sites that may switch the startup phase, in order: the chain's batch
/// steps, then an interactive session's, which supersede them.
const STARTUP: [&str; 2] = ["/lisp/session/romacs-loadup-bootstrap.el", "/lisp/session/romacs-gui-loadup.el"];

// HOST(pure, internal): the world build's recorder: thread-local state, no host access
pub fn class(fact: Fact<'_>, site: Option<&Site>) -> FactClass {
    match fact {
        Fact::Env(name) => if P_ENV.iter().any(|p| p.as_bytes() == name) { FactClass::P } else { FactClass::K },
        Fact::Clock if site.is_some_and(|s| s.at(BAKED)) => FactClass::B,
        Fact::Machine if site.is_some_and(|s| s.at(BAKED_LOAD)) => FactClass::B,
        Fact::SystemName if site.is_some_and(|s| s.at(BAKED_HOST)) => FactClass::B,
        Fact::Environment | Fact::CurrentDir | Fact::Pid | Fact::Clock | Fact::Monotonic | Fact::Seed | Fact::Processors | Fact::Machine => FactClass::P,
        Fact::SystemName | Fact::Other => FactClass::K,
        Fact::Effect => FactClass::F,
    }
}

struct Build {
    pinned: Pinned,
    phase: Phase,
    startups: usize,
    /// The build ends at GNU's dump point (`end_at_dump_point`).
    dump: bool,
    site: Option<Rc<Site>>,
    records: Vec<Json>,
    uncaptured: Vec<Json>,
    seen: std::collections::HashSet<String>,
    /// In `Mode::Record`, the paths this process's own effects wrote: a
    /// later read of one is of the compile's making, not an input.
    written: std::collections::HashSet<PathBuf>,
}

impl Build {
    fn site(&self) -> Json {
        self.site.as_ref().map_or(Json::Null, |s| s.json())
    }

    /// Push ITEM onto the records or what the build cannot capture, once.
    fn push(&mut self, uncaptured: bool, item: Json) {
        let key = format!("{uncaptured}{item}");
        if self.seen.insert(key) {
            if uncaptured { self.uncaptured.push(item) } else { self.records.push(item) }
        }
    }
}

fn with_build<T>(f: impl FnOnce(&mut Build) -> T) -> Option<T> {
    BUILD.with(|b| b.borrow_mut().as_mut().map(f))
}

/// Start recording a build on this thread, in `Phase::Init`.
// HOST(pure, internal): the world build's recorder: thread-local state, no host access
pub fn enter_build(pinned: Pinned) {
    BUILD.with(|b| *b.borrow_mut() = Some(Build {
        pinned, phase: Phase::Init, startups: 0, dump: false, site: None,
        records: Vec::new(), uncaptured: Vec::new(), seen: Default::default(), written: Default::default(),
    }));
    MODE.with(|m| m.set(Mode::Build));
}

/// Stop recording: `{"records": [...], "uncaptured": [...]}`, in first-occurrence
/// order. `None` when no build was recording.
// HOST(pure, internal): the world build's recorder: thread-local state, no host access
pub fn leave_build() -> Option<Json> {
    MODE.with(|m| m.set(Mode::Off));
    BUILD.with(|b| b.borrow_mut().take()).map(|b| json!({"records": b.records, "uncaptured": b.uncaptured}))
}

/// The VM is made: the recipe starts.
// HOST(pure, internal): the world build's recorder: thread-local state, no host access
pub fn begin_recipe() {
    with_build(|b| b.phase = Phase::Recipe);
}

/// This build ends at GNU's dump point, as loadup.el does under
/// `dump-mode`: the chain leaves its startup steps to each restored
/// process (`romacs--dumping`). A no-op outside a build.
// HOST(pure, internal): the world build's recorder: thread-local state, no host access
pub fn end_at_dump_point() {
    with_build(|b| b.dump = true);
}

/// Whether this process builds a world that ends at GNU's dump point.
// HOST(pure, internal): the world build's recorder: thread-local state, no host access
pub(crate) fn dumping() -> bool {
    capturing() && with_build(|b| b.dump).unwrap_or(false)
}

/// How many startup runs a build has begun.
// HOST(pure, internal): the world build's recorder: thread-local state, no host access
pub(crate) fn startups() -> usize {
    with_build(|b| b.startups).unwrap_or(0)
}

/// Whether the startup function is running in a build.
// HOST(pure, internal): the world build's recorder: thread-local state, no host access
pub(crate) fn in_startup() -> bool {
    with_build(|b| b.phase == Phase::Startup).unwrap_or(false)
}

/// `romacs--startup-phase`: enter or leave startup. The bootstrap's single
/// run may switch, then once an interactive session's file; any other
/// switch is noted and changes nothing. True when the phase changed.
// HOST(pure, internal): the world build's recorder: thread-local state, no host access
pub(crate) fn switch_startup(on: bool) -> bool {
    with_build(|b| {
        let from = match on { true => Phase::Recipe, false => Phase::Startup };
        let run = if on { b.startups } else { b.startups.saturating_sub(1) };
        let allowed = b.phase == from
            && b.site.as_ref().is_some_and(|s| STARTUP.get(run).is_some_and(|file| s.file.ends_with(file)));
        if allowed {
            b.phase = if on { Phase::Startup } else { Phase::Recipe };
            b.startups += usize::from(on);
        }
        let item = json!({"kind": "startup", "site": b.site(), "on": on});
        b.push(!allowed, item);
        allowed
    }).unwrap_or(false)
}

/// Restores the enclosing site when a top-level form ends.
pub struct SiteGuard(Option<Option<Rc<Site>>>);

impl Drop for SiteGuard {
    // HOST(pure, internal): the world build's recorder: thread-local state, no host access
    fn drop(&mut self) {
        if let Some(previous) = self.0.take() {
            with_build(|b| b.site = previous);
        }
    }
}

/// The top-level form at LINE of FILE, whose first line is HEAD, is the site
/// of what follows until the guard drops: for an embedder that evaluates a
/// file's forms itself.
// HOST(pure, internal): the world build's recorder: thread-local state, no host access
pub fn form_site(file: &Path, line: usize, head: &str) -> SiteGuard {
    enter_site(|| Site { file: file.to_string_lossy().into_owned(), line, head: head.chars().take(80).collect() })
}

/// Make the form SITE describes the site of what follows, until the guard
/// drops. SITE is built only in build mode.
// HOST(pure, internal): the world build's recorder: thread-local state, no host access
pub(crate) fn enter_site(site: impl FnOnce() -> Site) -> SiteGuard {
    if !building() {
        return SiteGuard(None);
    }
    let site = Rc::new(site());
    SiteGuard(with_build(|b| std::mem::replace(&mut b.site, Some(site))))
}

/// Whether a query of PATH is keyed. A relative PATH resolves against the
/// working directory, so its query is a P read instead.
fn keyed_path(path: &Path, kind: &str) -> bool {
    if path.is_relative() {
        p_read(Fact::CurrentDir, format!("working directory, for {kind} {}", bytes(path)));
        return false;
    }
    true
}

/// Record a K fact: KIND with FIELDS and the current site.
// HOST(pure, internal): the world build's recorder: thread-local state, no host access
pub(crate) fn record(kind: &str, fields: Json) {
    with_build(|b| {
        let mut item = json!({"kind": kind, "site": b.site()});
        item.as_object_mut().unwrap().extend(fields.as_object().cloned().unwrap_or_default());
        b.push(false, item);
    });
}

/// Note what the build cannot capture: KIND with FIELDS and the current site.
/// The world is not published, and the launch boots without it.
// HOST(pure, internal): the world build's recorder: thread-local state, no host access
pub(crate) fn note_uncaptured(kind: &str, fields: Json) {
    if !capturing() {
        return;
    }
    with_build(|b| {
        let mut item = json!({"kind": kind, "site": b.site()});
        item.as_object_mut().unwrap().extend(fields.as_object().cloned().unwrap_or_default());
        b.push(true, item);
    });
}

/// A P fact WHAT is read: recorded where a world may hold it, else noted
/// as not captured.
fn p_read(fact: Fact<'_>, what: String) {
    if !capturing() {
        return;
    }
    // Asked before the build is borrowed: it records, and notes a timer's allowance.
    let reseed = reseed_reads(&what);
    with_build(|b| {
        let site = b.site.as_deref();
        let allowed = match (b.phase, class(fact, site)) {
            (Phase::Init, _) => Some("init"),
            (Phase::Startup, _) => Some("startup"),
            (Phase::Recipe, FactClass::B) => Some("baked"),
            (Phase::Recipe, _) if reseed => Some("reseed"),
            _ => None,
        };
        let item = json!({"kind": "p-read", "site": b.site(), "what": what, "allowed": allowed});
        b.push(allowed.is_none(), item);
    });
}

/// F's host queries, unrecorded in `Mode::Record`: for a recorder that
/// records their outcome as one fact of its own.
// HOST(pure, internal): the world build's recorder: thread-local state, no host access
pub fn unrecorded<T>(f: impl FnOnce() -> T) -> T {
    if mode() != Mode::Record {
        return f();
    }
    MODE.with(|m| m.set(Mode::Off));
    let result = f();
    MODE.with(|m| m.set(Mode::Record));
    result
}

/// PATH is written by this process's own effect: noted in `Mode::Record`.
fn wrote(path: &Path) {
    if mode() == Mode::Record {
        let path = if path.is_relative() { std::env::current_dir().map(|d| d.join(path)).unwrap_or_else(|_| path.to_owned()) } else { path.to_owned() };
        with_build(|b| b.written.insert(path));
    }
}

/// An effect on PATH succeeded: while a flight runs, PATH's times are the
/// kernel's clock's, and so are its directory's when ENTRIES says the
/// effect added, removed or renamed an entry there (`crate::flight::stat`).
/// A failed effect changes nothing and marks nothing.
fn changed<T>(result: &io::Result<T>, path: &Path, entries: bool) {
    if result.is_err() {
        return;
    }
    if let Some(path) = flight_path(path) {
        if entries && let Some(parent) = path.parent() { crate::flight::wrote(parent.to_owned()); }
        crate::flight::wrote(path);
    }
}

/// Whether PATH names nothing yet, asked only while a flight runs: an
/// effect that creates it changes its directory's entries.
fn absent(path: &Path) -> bool {
    crate::flight::active() && std::fs::symlink_metadata(path).is_err()
}

/// PATH made absolute against the working directory, while a flight runs:
/// the form `wrote` keeps, for `crate::flight::stat`.
fn flight_path(path: &Path) -> Option<PathBuf> {
    crate::flight::active().then(|| if path.is_relative() { std::env::current_dir().map(|d| d.join(path)).unwrap_or_else(|_| path.to_owned()) } else { path.to_owned() })
}

/// PATH's modification and access times set to SECONDS and NANOS, a
/// symlink's own when not FOLLOW: a flight replay's retime of a file it
/// wrote (`crate::flight::stat`).
fn retime(path: &Path, seconds: i64, nanos: i64, follow: bool) -> io::Result<()> {
    let name = path_c_string(path)?;
    utimensat(&name, rustix::fs::Timespec { tv_sec: seconds, tv_nsec: nanos }, !follow)
}

/// utimensat: both of PATH's times set to STAMP, a symlink's own under
/// NOFOLLOW.
fn utimensat(path: &CStr, stamp: rustix::fs::Timespec, nofollow: bool) -> io::Result<()> {
    let flags = if nofollow { rustix::fs::AtFlags::SYMLINK_NOFOLLOW } else { rustix::fs::AtFlags::empty() };
    let times = rustix::fs::Timestamps { last_access: stamp, last_modification: stamp };
    rustix::fs::utimensat(rustix::fs::CWD, path, &times, flags).map_err(os)
}

/// FILE's modification time set to SECONDS and NANOS, as `retime` does.
fn retime_file(file: &File, seconds: i64, nanos: i64) -> io::Result<()> {
    let at = SystemTime::UNIX_EPOCH.checked_add(std::time::Duration::new(seconds.max(0) as u64, nanos.clamp(0, 999_999_999) as u32))
        .ok_or_else(|| io::Error::from_raw_os_error(libc::EINVAL))?;
    file.set_modified(at)
}

/// A thread owner's refusal of the host access NAME, before it is made
/// (owner-heaps P1, rule 1): the first statement of every host function a
/// guarded class heads, and of every function holding a guarded exception
/// site (`host_boundary_lint`'s `thread_owner_guards_hold`). A refusal ends
/// the process. Nothing without the feature.
// HOST(pure, internal): reads this thread's owner flag, no host access; the refusal it may make is the refusal path's
#[inline(always)]
#[track_caller]
pub(crate) fn owner_guard(name: &'static str) {
    #[cfg(feature = "owner-heaps")]
    crate::owner_thread::refuse_host(name);
    #[cfg(not(feature = "owner-heaps"))]
    let _ = name;
}

/// Whether a probe between this process's threads skips itself here: on a
/// thread owner (owner-heaps P1, rule 1), whose only interrupt is its own
/// per-mutator quit, so it answers that nothing is pending, raises nothing
/// and records nothing (`host_boundary_lint`: first in every
/// `internal-skipped` function). Never without the feature.
// HOST(pure, internal): reads this thread's owner flag, no host access
#[inline(always)]
pub(crate) fn owner_skips() -> bool {
    #[cfg(feature = "owner-heaps")]
    return crate::owner_thread::thread_owner();
    #[cfg(not(feature = "owner-heaps"))]
    false
}

/// An effect WHAT of CLASS: not performed in a build, where it fails with
/// EPERM and is noted; Ok outside build mode, its crossing counted for the
/// mutator in scope (`crossing::gated`, L1b §3.2).
fn effect(class: Class, what: impl FnOnce() -> String) -> io::Result<()> {
    gate(what)?;
    crossing::gated(class);
    Ok(())
}

/// `effect`'s world-build gate alone, counting nothing: a runtime-internal
/// effect's (L1b §3.2). A thread owner is refused here first, before the
/// build test, so nothing it is refused is counted or noted.
fn gate(what: impl FnOnce() -> String) -> io::Result<()> {
    #[cfg(feature = "owner-heaps")]
    if crate::owner_thread::thread_owner() {
        crate::owner_thread::refuse_with(crate::owner_thread::Kind::Host, || format!("effect {}", what()));
        // Recorded, not refused (`refuse`): the effect is not made.
        return Err(io::Error::from_raw_os_error(libc::EPERM));
    }
    if !capturing() {
        return Ok(());
    }
    note_uncaptured("effect", json!({"what": what()}));
    Err(io::Error::from_raw_os_error(libc::EPERM))
}

/// A crossing of CLASS counted for the mutator in scope, with no world
/// build gate: a host function that never asked one (`effect` is the
/// gated form), counted as it is (L1b §3.2).
fn counted(class: Class) {
    crossing::gated(class);
}

/// PATH as display text, for messages.
fn bytes(path: &Path) -> String {
    String::from_utf8_lossy(path.as_os_str().as_bytes()).into_owned()
}

/// DATA as a record holds it: a string when it is UTF-8, else
/// `{"hex": ...}`, so that distinct host byte strings stay distinct.
// HOST(pure, internal): the world build's recorder: thread-local state, no host access
pub fn encoded(data: &[u8]) -> Json {
    match std::str::from_utf8(data) {
        Ok(text) => json!(text),
        Err(_) => json!({"hex": data.iter().map(|b| format!("{b:02x}")).collect::<String>()}),
    }
}

fn path_json(path: &Path) -> Json {
    encoded(path.as_os_str().as_bytes())
}

fn errno(error: &io::Error) -> Json {
    json!({"errno": error.raw_os_error()})
}

fn sha256(data: &[u8]) -> String {
    use sha2::Digest;
    sha2::Sha256::digest(data).iter().map(|b| format!("{b:02x}")).collect()
}

/// A file's content as a record: its length and digest, or the error.
fn file_read(path: &Path, result: &io::Result<impl AsRef<[u8]>>) {
    if reseed_reads("user-file") {
        return;
    }
    // This process's own entries (its umask, its maps): a per-process fact.
    if path.starts_with("/proc/self") {
        p_read(Fact::Pid, format!("{} read", bytes(path)));
        return;
    }
    let result = match result {
        Ok(data) => json!({"len": data.as_ref().len(), "sha256": sha256(data.as_ref())}),
        Err(e) => errno(e),
    };
    if keyed_path(path, "read") {
        record("file-read", json!({"path": path_json(path), "result": result}));
    }
}

fn probed(kind: &str, path: &Path, result: Json) {
    if reseed_reads("user-file") {
        return;
    }
    if keyed_path(path, kind) {
        record("probe", json!({"probe": kind, "path": path_json(path), "result": result}));
    }
}

/// The facts of a stat that Lisp can observe.
fn stat_json(meta: &io::Result<Metadata>) -> Json {
    use std::os::unix::fs::MetadataExt;
    match meta {
        Ok(m) => json!({"mode": m.mode(), "len": m.len(), "mtime": [m.mtime(), m.mtime_nsec()],
                        "dev": m.dev(), "ino": m.ino(), "nlink": m.nlink(), "uid": m.uid(), "gid": m.gid()}),
        Err(e) => errno(e),
    }
}

// Environment.

// HOST(pure, live): reads the environment, the arguments or a path: a query
pub fn getenv(name: &str) -> Option<OsString> {
    owner_guard("getenv");
    let value = crate::flight::checked("getenv", || name.to_owned(), || env_var(OsStr::new(name)), |v| v.as_ref().map_or(u64::MAX, |v| crate::flight::digest(v.as_bytes())));
    if building() {
        env_read("host", name.as_bytes(), value.as_ref());
    }
    value
}

/// Write TAG and VALUE to stderr as one line in one write: `TAG: {...}`,
/// the event lines launchers and harnesses parse (`romacs-world`,
/// `romacs-error`). `eprintln!("{}", value)` hands serde's pieces to
/// unbuffered stderr a write apiece, so another thread's output (a graphics
/// driver's warning) could land inside the line.
// HOST(escape): a line on stderr, which launchers parse: a send
pub fn event_line(tag: &str, value: &Json) {
    owner_guard("event_line");
    counted(Class::Escape);
    let mut line = format!("{tag}: ").into_bytes();
    let _ = serde_json::to_writer(&mut line, value);
    line.push(b'\n');
    let _ = io::Write::write_all(&mut io::stderr().lock(), &line);
}

/// Environment NAME for a variable each process sets from its own
/// environment, which restore sets again (`Vm::world_reinit`): none in a
/// world build, so a world holds no process's value and binds none; this
/// process's otherwise.
// HOST(pure, live): reads the environment, the arguments or a path: a query
pub fn per_process_env(name: &str) -> Option<OsString> {
    owner_guard("per_process_env");
    if capturing() { None } else { getenv(name) }
}

/// Whether this process runs one test alone, as nextest's process per test
/// runs each (every check runs them so): a test's world may be mapped only
/// then (`World::for_test`).
// HOST(pure, live): reads the environment, the arguments or a path: a query
#[must_use]
pub fn one_test_process() -> bool {
    owner_guard("one_test_process");
    std::env::var_os("NEXTEST_EXECUTION_MODE").is_some_and(|mode| mode == "process-per-test")
}

/// This process's arguments after its executable's name: what a builder of
/// a test's world runs this executable with, to run the same test again.
// HOST(pure, live): reads the environment, the arguments or a path: a query
#[must_use]
pub fn own_arguments() -> Vec<OsString> {
    owner_guard("own_arguments");
    std::env::args_os().skip(1).collect()
}

/// SHA-256 of the sorted, NUL-terminated epoch fragment names at build time.
pub(crate) const RUNTIME_EPOCH: &str = env!("ROMACS_RUNTIME_EPOCH");

/// The file beside an executable that names its runtime tree, for one that
/// was copied out of its build: one line, a directory, relative to the file's
/// own directory or absolute.
pub const RUNTIME_RECORD: &str = "romacs-runtime-root";

/// The runtime tree (lisp/, etc/), found from where the
/// executable is, never from where it was once built:
///   1. `ROMACS_RUNTIME_ROOT`, said outright (the Nix wrapper sets it);
///   2. `share/romacs` beside the executable's `bin/` (an installation, or an
///      unpacked release, wherever it lives), or the executable's own
///      directory when the tree was laid out around it (a test install);
///   3. the tree [`RUNTIME_RECORD`] beside the executable names (a copy of a
///      development build);
///   4. the tree it was built in, while it still sits in that build's Cargo
///      target directory.
///
/// The tree found must be one of this executable's generation. With none
/// found, or a wrong one, the process says which and why and ends: loading
/// another tree's Lisp and data into this executable fails later, and
/// far from the cause.
///
/// It is found once, the first time it is asked for, and is the session's
/// from then on: a target directory cleaned or a variable changed under a
/// running session moves nothing and ends nothing. A build that records what
/// it reads has the session's tree in its record, read again as it is now:
/// the tree a session finds by its true name, however it was found or
/// spelled (`ROMACS_RUNTIME_ROOT` naming the tree through a symlink or a
/// directory linking its lisp/ and etc/, or the tree the executable's place
/// gives, is the same tree), and its generation. A tree that has stopped being this executable's is noted,
/// and that build is not published; the session goes on.
// HOST(pure, refused): finds the runtime tree by path, once per process, as its first VM starts; a process
// with none says why and exits, which ends every segment rather than escaping one
pub fn runtime_root() -> PathBuf {
    owner_guard("runtime_root");
    found_runtime().unwrap_or_else(|why| {
        eprintln!("romacs: no usable runtime tree: {why}\n  \
                   Set ROMACS_RUNTIME_ROOT to a Romacs tree (the directory holding lisp/ and etc/), \
                   or name one in a file `{RUNTIME_RECORD}' beside the executable.");
        std::process::exit(2)
    })
}

/// The runtime tree's lisp/PATH, or why this process has none: the VM's
/// own Lisp (lisp/vm/) is read from its tree, never from a copy compiled
/// into the executable.
///
/// # Errors
///
/// Why no runtime tree was found ([`runtime_root`]).
// HOST(block): finds the runtime tree, reading its record by path once per process: a FIFO blocks
pub fn runtime_lisp(path: &str) -> Result<PathBuf, String> {
    owner_guard("runtime_lisp");
    counted(Class::Block);
    found_runtime().map(|root| root.join("lisp").join(path))
}

/// [`runtime_root`], or why there is none, for a lookup that has a
/// fallback: a process with no runtime tree goes on.  Found once, by its
/// true name ([`true_tree`]): every file of the tree is then named one way
/// in every session, as what is keyed by the names of the files a build
/// read (a compile identity, `world::store::lisp_digest`) needs.
fn found_runtime() -> Result<PathBuf, String> {
    static FOUND: std::sync::OnceLock<Result<PathBuf, String>> = std::sync::OnceLock::new();
    let root = FOUND.get_or_init(|| located_runtime().map(|root| true_tree(&root))).as_ref().map_err(String::clone)?;
    if building() {
        match runtime_tree(root) {
            Ok(()) => host_fact("runtime-root", path_json(root)),
            Err(why) => note_uncaptured("runtime-tree", json!({"path": path_json(root), "why": why})),
        }
    }
    Ok(root.clone())
}

/// The tree ROOT names, by its true name: the directory its lisp/ and etc/
/// truly lie in, when that is one directory, else ROOT resolved. A
/// directory linking both into another tree is that tree, as a link to it
/// is: an installation's top directory whose lisp/ and etc/ link its
/// share/romacs/ names the tree its executable finds beside its bin/.
fn true_tree(root: &Path) -> PathBuf {
    // The directory holding NAME as its own NAME, not under another name.
    let holder = |name: &str| canonicalize(root.join(name)).ok()
        .filter(|path| path.file_name().is_some_and(|n| n == name))
        .and_then(|path| path.parent().map(Path::to_path_buf));
    match (holder("lisp"), holder("etc")) {
        (Some(lisp), Some(etc)) if lisp == etc => lisp,
        _ => canonicalize(root).unwrap_or_else(|_| root.to_path_buf()),
    }
}

/// [`runtime_root`], or why there is none.
fn located_runtime() -> Result<PathBuf, String> {
    let exe = current_exe().ok();
    let (root, from) = if let Some(dir) = getenv("ROMACS_RUNTIME_ROOT") {
        (PathBuf::from(dir), "ROMACS_RUNTIME_ROOT")
    } else if let Some(root) = exe.as_deref().and_then(installed_root) {
        (root, "share/romacs beside the executable")
    } else if let Some(root) = exe.as_deref().and_then(Path::parent).filter(|dir| probe(Probe::IsDir, dir.join("lisp"))) {
        (root.to_path_buf(), "the executable's own directory")
    } else if let Some(root) = exe.as_deref().and_then(recorded_root) {
        (root, "named beside the executable")
    } else if exe.as_deref().is_some_and(|exe| in_build_target(exe, &build_root())) {
        (build_root(), "the tree this executable was built in")
    } else {
        let exe = exe.map_or_else(|| "this executable".to_owned(), |exe| exe.display().to_string());
        return Err(format!("{exe} is neither installed (no share/romacs beside its bin/, no tree around it), nor in its build's target directory, and names no tree"));
    };
    runtime_tree(&root).map_err(|why| format!("{} ({from}) {why}", root.display()))?;
    Ok(root)
}

/// `PREFIX/share/romacs` for an executable `PREFIX/bin/NAME`, when it holds a
/// `lisp/` directory.
// HOST(pure, live): reads the environment, the arguments or a path: a query
pub(crate) fn installed_root(exe: &Path) -> Option<PathBuf> {
    owner_guard("installed_root");
    let root = exe.parent()?.parent()?.join("share/romacs");
    probe(Probe::IsDir, root.join("lisp")).then_some(root)
}

/// The tree [`RUNTIME_RECORD`] beside EXE names, when there is such a file.
fn recorded_root(exe: &Path) -> Option<PathBuf> {
    let dir = exe.parent()?;
    let text = read_to_string(dir.join(RUNTIME_RECORD)).ok()?;
    let named = text.lines().next().map(str::trim).filter(|line| !line.is_empty())?;
    let tree = dir.join(named);          // an absolute name replaces DIR
    // The directory's own name, as file names under it are compared with it.
    Some(canonicalize(&tree).unwrap_or(tree))
}

/// The file in a Cargo profile directory (`target/PROFILE`) that lists the
/// trees built into it, one a line: this crate's build script adds its own.
pub const BUILD_TREES: &str = "romacs-build-trees";

/// Whether EXE is in a Cargo profile directory (or its `deps` or `examples`)
/// that TREE was built into, by that directory's own list. An executable
/// carried into another build's target directory finds a list without its
/// tree, and one carried anywhere else finds none: it has left its build,
/// and the tree compiled into it is no longer its own to assume.
///
/// Decided, not missed: the list says which checkouts built into a
/// directory, not which directory built this executable. One carried into
/// a pooled target that also built the same checkout path is taken for that
/// directory's own, and assumes that same path. Naming the build's directory
/// in the executable would close that, and would make one tree build a
/// different executable in every target directory; checks key their results
/// on the executable, so that was the dearer loss. What a checkout holds
/// after a build is not this rule's to judge either: Lisp edited under a
/// build is meant to be picked up.
fn in_build_target(exe: &Path, tree: &Path) -> bool {
    let Some(dir) = exe.parent() else { return false };
    let profile = match dir.file_name().and_then(OsStr::to_str) {
        Some("deps" | "examples") => dir.parent().unwrap_or(dir),
        _ => dir,
    };
    read_to_string(profile.join(BUILD_TREES)).is_ok_and(|built| built.lines().any(|line| Path::new(line) == tree))
}

/// Whether ROOT is a runtime tree of this executable's generation, or why not.
/// The runtime-root fact is published only after this check passes. Recording
/// the listing here would key that same fact to the directory's enumeration order.
fn runtime_tree(root: &Path) -> Result<(), String> {
    if !probe(Probe::IsDir, root.join("lisp")) || !probe(Probe::IsDir, root.join("etc")) {
        return Err("is not a Romacs runtime tree (it has no lisp or no etc)".into());
    }
    let wanted = RUNTIME_EPOCH;
    let directory = root.join(runtime_epoch::DIRECTORY);
    let generation = crate::flight::checked("runtime-epoch", || bytes(&directory), || {
        std::fs::read_dir(&directory)
            .and_then(|entries| runtime_epoch::digest(entries.map(|entry| entry.map(|entry| entry.file_name()))))
    }, |result| crate::flight::outcome(result, |digest| crate::flight::digest(digest.as_bytes())));
    match generation {
        Ok(found) if found == wanted => Ok(()),
        Ok(found) => Err(format!("is a runtime tree of generation {found}, and this executable was built for generation {wanted}")),
        Err(error) => Err(format!("has no runtime generation ({}: {error}), and this executable was built for generation {wanted}", runtime_epoch::DIRECTORY)),
    }
}

/// The link in a runtime tree naming the Romacs source tree it was
/// installed from: an installed runtime holds Lisp, not Rust.
pub const SOURCE_LINK: &str = "source";

/// The Romacs source tree this build came from, `source-directory':
/// `ROMACS_SOURCE_DIRECTORY` when set, read as each process's own as SHELL
/// is (`per_process_env`: a world build reads and records none, and a
/// restored VM asks again, `Vm::world_reinit`), none if it names no tree;
/// else the tree the runtime tree's [`SOURCE_LINK`] names, else the build's
/// own root while it is a git checkout of one and the runtime tree is that
/// checkout's (a development binary's), else none.  An installation's
/// processes never name the checkout it was built from, which its installer
/// deletes: the worlds and compiled Lisp they make would record it, and
/// their every later process would find them stale.  A gate's build
/// slot mirrors a checkout without `.git`, so a build made there names no
/// tree it would not find again.  Every way of starting a session finds the
/// same one, as the link belongs to the runtime tree.  The checks are kinds
/// of entry, not stats: a world built while the tree is edited stays valid
/// when a file under it is added or renamed, or a commit touches `.git`.
// HOST(block): finds the runtime tree, reading its record by path once per process: a FIFO blocks
pub fn source_directory() -> Option<PathBuf> {
    owner_guard("source_directory");
    counted(Class::Block);
    source_directory_from(per_process_env("ROMACS_SOURCE_DIRECTORY"), || found_runtime().ok(), &build_root())
}

/// [`source_directory`] from the variable's VALUE, the runtime tree RUNTIME
/// gives if there is one, and the build's ROOT.
fn source_directory_from(value: Option<OsString>, runtime: impl FnOnce() -> Option<PathBuf>, root: &Path) -> Option<PathBuf> {
    let tree = |dir: &Path| probe(Probe::IsDir, dir.join("crates/romacs-vm/src/prims"));
    if let Some(dir) = value.filter(|d| !d.is_empty()).map(PathBuf::from) {
        // Absolute, so a buffer's own directory never resolves it.
        return std::path::absolute(&dir).ok().filter(|dir| tree(dir));
    }
    let runtime = runtime();
    // The tree itself, so its files are visited under their own names.
    if let Some(linked) = runtime.as_ref().map(|dir| dir.join(SOURCE_LINK)).filter(|linked| tree(linked)) {
        return canonicalize(&linked).ok();
    }
    // Asked of the file system directly, unrecorded: for an installation
    // the answer is the same whether its checkout exists or not.
    let installed = runtime.is_some_and(|dir| std::fs::canonicalize(&dir).ok() != std::fs::canonicalize(root).ok());
    (!installed && tree(root) && entry_type(&root.join(".git")).is_ok()).then(|| root.to_path_buf())
}

/// The checkout this crate was built from: a compile-time path that no
/// installed system has, kept for development binaries under `target/`.
/// It is the manifest directory's grandparent itself, not `DIR/../..`:
/// `data-directory' and the other runtime directories are directory names
/// as GNU's are, so file names built from them compare equal to their
/// expansions (find-func's library completion, bug#43393's test).
// HOST(pure, live): reads the environment, the arguments or a path: a query
pub(crate) fn build_root() -> PathBuf {
    owner_guard("build_root");
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    manifest.parent().and_then(Path::parent).map_or_else(|| manifest.join("../.."), Path::to_path_buf)
}

/// A read of environment NAME through FORM: a K name is recorded with its
/// launch VALUE, a P name is a P read.
fn env_read(form: &str, name: &[u8], value: Option<&OsString>) {
    let shown = String::from_utf8_lossy(name);
    match class(Fact::Env(name), None) {
        // A compile process (`Mode::Record`) pins nothing: a per-process
        // name it reads is an input like any other.
        FactClass::P if capturing() => p_read(Fact::Env(name), format!("env {shown} ({form})")),
        _ => record("env", json!({"form": form, "name": encoded(name), "value": value.map(|v| encoded(v.as_bytes()))})),
    }
}

/// The launch protocol's variables: each tells this process what to be (a
/// world builder, and the lock it is handed; a compile's parent, and where it
/// records; a flight to record or replay). They are this process's alone:
/// it acts on each once (`take_marker`), its Lisp's environment lists leave
/// them out (`env_snapshot`), and no child inherits them (`command`,
/// `inherited_env`); a child that is to have one is given it. The
/// environment itself is never changed to hide them: a change while another
/// thread reads it is undefined behaviour in the C library.
pub const LAUNCH_MARKERS: [&str; 5] =
    ["ROMACS_FLIGHT", "ROMACS_WORLD_BUILD", "ROMACS_WORLD_LOCK_FD", "ROMACS_COMPILE_RECORD", "ROMACS_COMPILE_PARENT"];

fn is_marker(name: &OsStr) -> bool {
    LAUNCH_MARKERS.iter().any(|marker| name == *marker)
}

/// Variable NAME of the environment as this process's own lookups and its
/// world's facts see it: a launch marker is not there (`take_marker` reads
/// one), so a world a builder made records none and matches a launch's.
fn env_var(name: &OsStr) -> Option<OsString> {
    if is_marker(name) { None } else { std::env::var_os(name) }
}

/// The launch markers this process has not acted on yet, read from the
/// environment on first use.
static MARKERS: std::sync::Mutex<Option<Vec<(&str, OsString)>>> = std::sync::Mutex::new(None);

fn with_markers<R>(f: impl FnOnce(&mut Vec<(&'static str, OsString)>) -> R) -> R {
    let mut markers = MARKERS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    f(markers.get_or_insert_with(|| LAUNCH_MARKERS.iter().filter_map(|m| Some((*m, std::env::var_os(m)?))).collect()))
}

/// Launch marker NAME's value, the first time it is asked for: a process
/// acts on its marker once (a lock descriptor has one owner, a parent one
/// watch), so a second take finds none, as a removed variable did.
// HOST(take): takes a launch marker once: host input (the environment) a second take no longer sees
pub fn take_marker(name: &str) -> Option<OsString> {
    owner_guard("take_marker");
    counted(Class::Take);
    debug_assert!(LAUNCH_MARKERS.contains(&name), "{name} is not a launch marker");
    with_markers(|markers| markers.iter().position(|(m, _)| *m == name).map(|at| markers.remove(at).1))
}

/// Whether launch marker NAME is there to take.
// HOST(pure, live): reads the environment, the arguments or a path: a query
pub fn has_marker(name: &str) -> bool {
    owner_guard("has_marker");
    debug_assert!(LAUNCH_MARKERS.contains(&name), "{name} is not a launch marker");
    with_markers(|markers| markers.iter().any(|(m, _)| *m == name))
}

/// This process's environment as a child it starts inherits it: without
/// the launch markers. For a child another process starts for this one
/// (the terminal's shell, by the keeper); `command`'s children have it
/// already.
// HOST(pure, live): reads the environment, the arguments or a path: a query
pub fn inherited_env() -> Vec<(OsString, OsString)> {
    owner_guard("inherited_env");
    std::env::vars_os().filter(|(name, _)| !is_marker(name)).collect()
}

/// The process environment, in the host's order, without the launch
/// markers: what `process-environment` starts as.
// HOST(pure, live): reads the environment, the arguments or a path: a query
pub fn env_snapshot() -> Vec<(OsString, OsString)> {
    owner_guard("env_snapshot");
    if building() {
        p_read(Fact::Environment, "environment".into());
    }
    crate::flight::checked("environment", String::new, inherited_env, |vars: &Vec<(OsString, OsString)>| {
        vars.iter().fold(0, |h, (k, v)| h.rotate_left(7) ^ crate::flight::digest(k.as_bytes()) ^ crate::flight::digest(v.as_bytes()).rotate_left(1))
    })
}

/// Which Lisp list a Rust environment lookup walks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EnvList {
    /// `process-environment`.
    Process,
    /// `initial-environment`.
    Initial,
    /// A list the caller passed.
    Explicit,
}

/// A Rust lookup of NAME in a Lisp environment list. The lookup itself reads
/// Lisp data; this marks it as a host fact, recorded with the launch value
/// whatever list was walked. A no-op in `Mode::Off`.
// HOST(pure, live): reads the environment, the arguments or a path: a query
pub fn lisp_env(list: EnvList, name: &[u8]) {
    owner_guard("lisp_env");
    if building() {
        let form = match list { EnvList::Process => "process", EnvList::Initial => "initial", EnvList::Explicit => "explicit" };
        env_read(form, name, env_var(OsStr::from_bytes(name)).as_ref());
    }
}

// Files.

// HOST(block): reads by path: a FIFO, socket or device can block; L1b refines a regular file to pure
pub fn read_file(path: impl AsRef<Path>) -> io::Result<Vec<u8>> {
    owner_guard("read_file");
    counted(Class::Block);
    read_path(path.as_ref())
}

/// `read_file` past its count: for a host function that counts its own.
fn read_path(path: &Path) -> io::Result<Vec<u8>> {
    credential_in_build(path)?;
    let result = crate::flight::checked("read-file", || bytes(path), || std::fs::read(path), |r| crate::flight::outcome(r, |b| crate::flight::digest(b)));
    if building() {
        file_read(path, &result);
    }
    result
}

// HOST(block): reads by path: a FIFO, socket or device can block; L1b refines a regular file to pure
pub fn read_to_string(path: impl AsRef<Path>) -> io::Result<String> {
    owner_guard("read_to_string");
    counted(Class::Block);
    credential_in_build(path.as_ref())?;
    let result = crate::flight::checked("read-file", || bytes(path.as_ref()), || std::fs::read_to_string(&path), |r| crate::flight::outcome(r, |b| crate::flight::digest(b.as_bytes())));
    if building() {
        file_read(path.as_ref(), &result);
    }
    result
}

/// The boolean path probes of `std::path::Path`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Probe {
    Exists,
    IsFile,
    IsDir,
}

// HOST(pure, live): a stat, a listing or a path query
pub fn probe(kind: Probe, path: impl AsRef<Path>) -> bool {
    owner_guard("probe");
    let path = path.as_ref();
    let observed = crate::flight::checked("probe", || bytes(path), || match kind {
        Probe::Exists => path.exists(),
        Probe::IsFile => path.is_file(),
        Probe::IsDir => path.is_dir(),
    }, |&b| u64::from(b));
    if building() {
        probed(&format!("{kind:?}"), path, json!(observed));
    }
    observed
}

// HOST(pure, live): a stat; the flight recorder's own retime and log are no boundary
pub fn metadata(path: impl AsRef<Path>) -> io::Result<Metadata> {
    owner_guard("metadata");
    let absolute = flight_path(path.as_ref());
    let result = crate::flight::stat("stat", || bytes(path.as_ref()), absolute.as_deref(), false, || std::fs::metadata(&path),
                                     |s, ns| retime(path.as_ref(), s, ns, true));
    if building() {
        probed("stat", path.as_ref(), stat_json(&result));
    }
    result
}

/// Whether DIR names the directory this process runs in (`.`), by device
/// and inode, as GNU's emacs_wd asks it of PWD. The working directory is a
/// per-process fact, pinned in a world build ([`current_dir`]), and so is
/// this answer: every process asks it again (`startup_directory`), and
/// nothing of either stat is recorded, as a copy or restore of the store
/// gives the builder's pinned directory another device and inode.
// HOST(pure, live): stats DIR and the working directory; the flight recorder's own retime and log are no boundary
pub fn names_working_directory(dir: &Path) -> bool {
    owner_guard("names_working_directory");
    use std::os::unix::fs::MetadataExt;
    let stat = |path: &Path| {
        let absolute = flight_path(path);
        crate::flight::stat("stat", || bytes(path), absolute.as_deref(), false, || std::fs::metadata(path),
                            |s, ns| retime(path, s, ns, true))
    };
    matches!((stat(dir), stat(Path::new("."))), (Ok(a), Ok(b)) if a.dev() == b.dev() && a.ino() == b.ino())
}

// HOST(pure, live): a stat; the flight recorder's own retime and log are no boundary
pub fn symlink_metadata(path: impl AsRef<Path>) -> io::Result<Metadata> {
    owner_guard("symlink_metadata");
    let absolute = flight_path(path.as_ref());
    let result = crate::flight::stat("lstat", || bytes(path.as_ref()), absolute.as_deref(), false, || std::fs::symlink_metadata(&path),
                                     |s, ns| retime(path.as_ref(), s, ns, false));
    if building() {
        probed("lstat", path.as_ref(), stat_json(&result));
    }
    result
}

/// fstat on an output file this module opened.
// HOST(pure, live): an fstat; the flight recorder's own retime and log are no boundary
pub fn file_metadata(file: &File) -> io::Result<Metadata> {
    owner_guard("file_metadata");
    crate::flight::stat("fstat", String::new, None, true, || file.metadata(), |s, ns| retime_file(file, s, ns))
}

/// A file opened for reading. Its reads and queries go through this module,
/// so a recorder sees the bytes a caller consumes and each error; the
/// descriptor never leaves it. In build mode it keeps its path, and opening
/// a regular file reads its whole content from the descriptor once: that is
/// what the trace records and what every later read is served from.
pub struct Input(File, Option<PathBuf>, Option<Captured>, Source);

/// Where an input's bytes come from: a file, which a replay reads again,
/// or entropy, which a replay takes from its log (`crate::flight`). A
/// file's path is kept while a flight runs, to name it in a divergence.
#[derive(PartialEq, Eq)]
enum Source {
    File(Option<PathBuf>),
    Entropy,
}

impl Source {
    fn file(path: &Path) -> Source {
        Source::File(flight_path(path))
    }

    /// What a flight's divergence names this input by.
    fn what(&self) -> String {
        match self {
            Source::File(path) => path.as_deref().map(bytes).unwrap_or_default(),
            Source::Entropy => "entropy".into(),
        }
    }
}

/// A regular file's content as opening read it, or the errno that read
/// failed with, and the read position.
struct Captured {
    content: Result<Vec<u8>, i32>,
    at: usize,
}

impl Captured {
    /// At most LIMIT bytes from AT, moving AT past them.
    fn take(&mut self, limit: usize) -> io::Result<&[u8]> {
        let content = self.content.as_deref().map_err(|&errno| io::Error::from_raw_os_error(errno))?;
        let from = self.at.min(content.len());
        self.at = from + limit.min(content.len() - from);
        Ok(&content[from..self.at])
    }
}

/// open(2) of PATH for reading, with FLAGS (`O_NONBLOCK`, `O_NOFOLLOW` …).
// HOST(block): opens by path, nonblocking only when FLAGS asks: a FIFO's open can block; a regular
// file is pure
pub fn open_input(path: impl AsRef<Path>, flags: i32) -> io::Result<Input> {
    owner_guard("open_input");
    use std::os::unix::fs::OpenOptionsExt;
    counted(Class::Block);
    credential_in_build(path.as_ref())?;
    let result = crate::flight::checked("open", || bytes(path.as_ref()), || OpenOptions::new().read(true).custom_flags(flags).open(&path), |r| crate::flight::outcome(r, |_| 0));
    if !building() {
        return result.map(|file| Input(file, None, None, Source::file(path.as_ref())));
    }
    let path = path.as_ref();
    match result {
        // Only a regular file's content is a fact; a FIFO's read would block.
        Ok(file) if file.metadata().is_ok_and(|m| !m.is_file()) => {
            probed("open", path, json!("special"));
            Ok(Input(file, Some(path.to_owned()), None, Source::file(path)))
        }
        Ok(file) => {
            let mut content = Vec::new();
            let read = io::Read::read_to_end(&mut &file, &mut content).map(|_| content);
            file_read(path, &read);
            let content = read.map_err(|e| e.raw_os_error().unwrap_or(libc::EIO));
            Ok(Input(file, Some(path.to_owned()), Some(Captured { content, at: 0 }), Source::file(path)))
        }
        Err(e) => {
            if reseed_reads("user-file") {
                return Err(e);
            }
            if keyed_path(path, "read") {
                record("file-read", json!({"path": path_json(path), "result": errno(&e)}));
            }
            Err(e)
        }
    }
}

/// Whether PATH names a credential store, read only for its secrets: an
/// authinfo or netrc file (auth-source's defaults and their variants, a
/// `.gpg' one too), a file in a password-store tree, or in a GnuPG home.
fn credential_path(path: &Path) -> bool {
    let name = path.file_name().map_or(&b""[..], OsStr::as_bytes);
    let bare = name.strip_prefix(b".").or_else(|| name.strip_prefix(b"_")).unwrap_or(name);
    let file = [&b"authinfo"[..], b"netrc"].iter()
        .any(|stem| bare.strip_prefix(*stem).is_some_and(|rest| rest.is_empty() || rest[0] == b'.'));
    let tree = path.components().any(|c| matches!(c.as_os_str().as_bytes(), b".password-store" | b"password-store" | b".gnupg"));
    // The GnuPG home a credential read is under: no Lisp value depends on it.
    let gnupg = std::env::var_os("GNUPGHOME").is_some_and(|home| !home.is_empty() && path.starts_with(home));
    file || tree || gnupg
}

/// A build reads no credential file: it fails with EPERM, as an effect
/// does, so no secret reaches a builder's heap, log or manifest. Ok outside
/// a build or for any other file.
fn credential_in_build(path: &Path) -> io::Result<()> {
    if !capturing() || !credential_path(path) {
        return Ok(());
    }
    record("secret-read", json!({"path": path_json(path)}));
    Err(io::Error::from_raw_os_error(libc::EPERM))
}

/// The kernel's random source, `/dev/urandom`.
// HOST(pure, live): opens /dev/urandom, which never blocks
pub fn random_source() -> io::Result<Input> {
    owner_guard("random_source");
    if building() {
        p_read(Fact::Seed, "random source".into());
    }
    File::open("/dev/urandom").map(|file| Input(file, None, None, Source::Entropy))
}

impl Input {
    /// fstat.
    // HOST(pure, live): an fstat; the flight recorder's own retime and log are no boundary
    pub fn stat(&self) -> io::Result<Metadata> {
        owner_guard("stat");
        let path = match &self.3 { Source::File(path) => path.as_deref(), Source::Entropy => None };
        let result = crate::flight::stat("fstat", || self.3.what(), path, false, || self.0.metadata(),
                                         |s, ns| path.map_or(Err(io::Error::from_raw_os_error(libc::EBADF)), |path| retime(path, s, ns, true)));
        if let Some(path) = &self.1 {
            probed("fstat", path, stat_json(&result));
        }
        result
    }

    /// At most LIMIT bytes from OFFSET: a seek, then reads until LIMIT or the
    /// end. An error from either discards what was read.
    // HOST(block): reads what open_input opened: blocks on a FIFO, socket or device, pure on a regular file
    pub fn read_range(&mut self, offset: u64, limit: u64) -> io::Result<Vec<u8>> {
        owner_guard("read_range");
        counted(Class::Block);
        let read = self.live_read_range(offset, limit);
        crate::flight::checked("read-range", || self.3.what(), || (), |()| crate::flight::outcome(&read, |b| crate::flight::digest(b)));
        read
    }

    fn live_read_range(&mut self, offset: u64, limit: u64) -> io::Result<Vec<u8>> {
        use std::io::{Read, Seek, SeekFrom};
        if let Some(captured) = &mut self.2 {
            captured.at = usize::try_from(offset).unwrap_or(usize::MAX);
            return captured.take(usize::try_from(limit).unwrap_or(usize::MAX)).map(<[u8]>::to_vec);
        }
        self.0.seek(SeekFrom::Start(offset))?;
        // Sized for the file: growing by doubling copies it and faults its
        // pages in again.
        let size = self.0.metadata().map_or(0, |m| m.len()).saturating_sub(offset).min(limit);
        let mut bytes = Vec::with_capacity(usize::try_from(size).unwrap_or(0));
        (&mut self.0).take(limit).read_to_end(&mut bytes)?;
        Ok(bytes)
    }

    /// One read into BUFFER: the count, 0 at the end.
    // HOST(block): reads what open_input opened: blocks on a FIFO, socket or device, pure on a regular file
    pub fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        owner_guard("read");
        counted(Class::Block);
        if self.3 == Source::Entropy && crate::flight::active() {
            let bytes = crate::flight::value("entropy", || {
                let mut bytes = vec![0u8; buffer.len()];
                io::Read::read(&mut self.0, &mut bytes).map(|n| { bytes.truncate(n); crate::flight::Bytes(bytes) })
            })?;
            let n = bytes.0.len().min(buffer.len());
            buffer[..n].copy_from_slice(&bytes.0[..n]);
            return Ok(n);
        }
        let read = self.live_read(buffer);
        crate::flight::checked("read", || self.3.what(), || (), |()| crate::flight::outcome(&read, |&n| crate::flight::digest(&buffer[..n])));
        read
    }

    fn live_read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let Some(captured) = &mut self.2 else { return io::Read::read(&mut self.0, buffer) };
        let bytes = captured.take(buffer.len())?;
        buffer[..bytes.len()].copy_from_slice(bytes);
        Ok(bytes.len())
    }

    // HOST(block): reads what open_input opened: blocks on a FIFO, socket or device, pure on a regular file
    pub fn read_exact(&mut self, buffer: &mut [u8]) -> io::Result<()> {
        owner_guard("read_exact");
        counted(Class::Block);
        if self.3 == Source::Entropy && crate::flight::active() {
            let bytes = crate::flight::value("entropy", || {
                let mut bytes = vec![0u8; buffer.len()];
                io::Read::read_exact(&mut self.0, &mut bytes).map(|()| crate::flight::Bytes(bytes))
            })?;
            if bytes.0.len() != buffer.len() { return Err(io::ErrorKind::UnexpectedEof.into()); }
            buffer.copy_from_slice(&bytes.0);
            return Ok(());
        }
        let read = self.live_read_exact(buffer);
        crate::flight::checked("read-exact", || self.3.what(), || (), |()| crate::flight::outcome(&read, |()| crate::flight::digest(buffer)));
        read
    }

    fn live_read_exact(&mut self, buffer: &mut [u8]) -> io::Result<()> {
        let Some(captured) = &mut self.2 else { return io::Read::read_exact(&mut self.0, buffer) };
        let bytes = captured.take(buffer.len())?;
        if bytes.len() < buffer.len() {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        buffer.copy_from_slice(bytes);
        Ok(())
    }

    /// Whether the file carries an extended (POSIX or NFSv4) ACL.
    // HOST(pure, live): a stat, a listing or a path query
    pub fn has_acl(&self) -> bool {
        owner_guard("has_acl");
        crate::flight::checked("has-acl", || self.3.what(), || [c"system.posix_acl_access", c"system.nfs4_acl"].iter().any(|attribute| {
            rustix::fs::fgetxattr(&self.0, *attribute, &mut [0u8; 0][..]).is_ok()
        }), |&b| u64::from(b))
    }

    /// close(2), with its error.
    // HOST(escape): closes a descriptor, with no inverse (the closing rule); a regular file's read
    // end refines to pure
    pub fn close(self) -> io::Result<()> {
        owner_guard("close");
        counted(Class::Escape);
        sys::close_owned(self.0.into())
    }
}

/// A file a child process reads as its standard input: this process reads
/// none of it.
// HOST(acquisition): opens a file a child reads as its standard input: a descriptor made
pub fn open_child_input(path: impl AsRef<Path>) -> io::Result<OwnedFd> {
    owner_guard("open_child_input");
    effect(Class::Acquisition, || format!("child input {}", bytes(path.as_ref())))?;
    File::open(path).map(OwnedFd::from)
}

// HOST(pure, live): a stat, a listing or a path query
pub fn read_link(path: impl AsRef<Path>) -> io::Result<PathBuf> {
    owner_guard("read_link");
    let result = crate::flight::checked("readlink", || bytes(path.as_ref()), || std::fs::read_link(&path), |r| crate::flight::outcome(r, |p| crate::flight::digest(p.as_os_str().as_bytes())));
    if building() {
        let observed = match &result { Ok(target) => path_json(target), Err(e) => errno(e) };
        probed("readlink", path.as_ref(), observed);
    }
    result
}

/// The entries of PATH, as the host yields them. In build mode the listing
/// records the names in enumeration order and how it ended (§6.3 DirList).
// HOST(pure, live): a stat, a listing or a path query
pub fn read_dir(path: impl AsRef<Path>) -> io::Result<ReadDir> {
    owner_guard("read_dir");
    let result = crate::flight::checked("opendir", || bytes(path.as_ref()), || std::fs::read_dir(&path), |r| crate::flight::outcome(r, |_| 0));
    let named = flight_path(path.as_ref());
    if !building() {
        return result.map(|entries| ReadDir(entries, None, named));
    }
    let path = path.as_ref();
    match result {
        Ok(entries) if keyed_path(path, "listing") => Ok(ReadDir(entries, Some(Listing { path: path_json(path), names: Vec::new(), end: None }), named)),
        Ok(entries) => Ok(ReadDir(entries, None, named)),
        Err(e) => {
            if keyed_path(path, "listing") {
                record("dir-list", json!({"path": path_json(path), "open": errno(&e)}));
            }
            Err(e)
        }
    }
}

/// A directory listing whose entries answer their queries here.
pub struct ReadDir(std::fs::ReadDir, Option<Listing>, Option<PathBuf>);

/// A listing as far as it was read: `end` is None while it may continue.
struct Listing {
    path: Json,
    names: Vec<Json>,
    end: Option<Json>,
}

impl Iterator for ReadDir {
    type Item = io::Result<DirEntry>;
    // HOST(pure, live): a stat, a listing or a path query
    fn next(&mut self) -> Option<Self::Item> {
        owner_guard("next");
        let listing = &self.2;
        let next = crate::flight::checked("readdir", || listing.as_deref().map(bytes).unwrap_or_default(), || self.0.next(), |next| match next {
            Some(Ok(entry)) => crate::flight::digest(entry.file_name().as_bytes()),
            Some(Err(e)) => 0xe000_0000_0000_0000 | e.raw_os_error().unwrap_or(-1) as u32 as u64,
            None => u64::MAX,
        });
        if let Some(listing) = self.1.as_mut().filter(|l| l.end.is_none()) {
            match &next {
                Some(Ok(entry)) => listing.names.push(encoded(entry.file_name().as_bytes())),
                Some(Err(e)) => listing.end = Some(errno(e)),
                None => listing.end = Some(json!("end")),
            }
        }
        next.map(|entry| entry.map(|entry| DirEntry(entry, self.1.is_some())))
    }
}

impl Drop for ReadDir {
    // HOST(escape): ends a directory stream, which std's own drop closes: no inverse (the closing rule)
    fn drop(&mut self) {
        owner_guard("drop");
        counted(Class::Escape);
        if let Some(listing) = self.1.take() {
            let terminal = listing.end.unwrap_or_else(|| json!("stopped"));
            record("dir-list", json!({"path": listing.path, "open": "ok", "names": listing.names, "terminal": terminal}));
        }
    }
}

/// An entry of a listing; it records its type query when its listing does.
pub struct DirEntry(std::fs::DirEntry, bool);

impl DirEntry {
    // HOST(pure, live): a stat, a listing or a path query
    pub fn file_name(&self) -> OsString {
        owner_guard("file_name");
        self.0.file_name()
    }

    // HOST(pure, live): a stat, a listing or a path query
    pub fn path(&self) -> PathBuf {
        owner_guard("path");
        self.0.path()
    }

    /// The type the listing gave, else an lstat's.
    // HOST(pure, live): a stat, a listing or a path query
    pub fn file_type(&self) -> io::Result<FileType> {
        owner_guard("file_type");
        let result = crate::flight::checked("entry-type", || bytes(&self.0.path()), || self.0.file_type(), |r| crate::flight::outcome(r, file_type_witness));
        if self.1 {
            probed("entry-type", &self.0.path(), entry_type_json(&result));
        }
        result
    }
}

/// The type of the entry PATH names, not following a symlink: an lstat
/// whose record is only the type, so the entry's times and size are not
/// keyed facts.
// HOST(pure, live): a stat, a listing or a path query
pub fn entry_type(path: &Path) -> io::Result<FileType> {
    owner_guard("entry_type");
    let result = crate::flight::checked("entry-type", || bytes(path), || std::fs::symlink_metadata(path).map(|m| m.file_type()), |r| crate::flight::outcome(r, file_type_witness));
    if building() {
        probed("entry-type", path, entry_type_json(&result));
    }
    result
}

/// A file type, for a flight log.
fn file_type_witness(t: &FileType) -> u64 {
    if t.is_dir() { 1 } else if t.is_file() { 2 } else if t.is_symlink() { 3 } else { 4 }
}

fn entry_type_json(result: &io::Result<FileType>) -> Json {
    match result {
        Ok(t) => json!(if t.is_dir() { "dir" } else if t.is_file() { "file" } else if t.is_symlink() { "symlink" } else { "other" }),
        Err(e) => errno(e),
    }
}

// HOST(pure, live): a stat, a listing or a path query
pub fn canonicalize(path: impl AsRef<Path>) -> io::Result<PathBuf> {
    owner_guard("canonicalize");
    let result = crate::flight::checked("canonicalize", || bytes(path.as_ref()), || std::fs::canonicalize(&path), |r| crate::flight::outcome(r, |p| crate::flight::digest(p.as_os_str().as_bytes())));
    if building() {
        let observed = match &result { Ok(p) => path_json(p), Err(e) => errno(e) };
        if keyed_path(path.as_ref(), "canonicalize") {
            record("canon", json!({"path": path_json(path.as_ref()), "result": observed}));
        }
    }
    result
}

/// PATH made absolute against the working directory, lexically. A relative
/// PATH reads the working directory, a P fact.
// HOST(pure, live): a stat, a listing or a path query
pub fn absolute(path: impl AsRef<Path>) -> io::Result<PathBuf> {
    owner_guard("absolute");
    if building() && path.as_ref().is_relative() {
        p_read(Fact::CurrentDir, format!("working directory, for {}", bytes(path.as_ref())));
    }
    crate::flight::checked("absolute", || bytes(path.as_ref()), || std::path::absolute(&path), |r| crate::flight::outcome(r, |p| crate::flight::digest(p.as_os_str().as_bytes())))
}

/// Whose ids an access check uses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ids {
    Effective,
    Real,
}

/// faccessat: whether IDS may access PATH in MODE.
// HOST(pure, live): a stat, a listing or a path query
pub fn access(path: &CStr, mode: i32, ids: Ids) -> io::Result<()> {
    owner_guard("access");
    let flags = match ids { Ids::Effective => rustix::fs::AtFlags::EACCESS, Ids::Real => rustix::fs::AtFlags::empty() };
    let access = || rustix::fs::accessat(rustix::fs::CWD, path, rustix::fs::Access::from_bits_retain(mode as u32), flags).map_err(os);
    let result = crate::flight::checked("access", || String::from_utf8_lossy(path.to_bytes()).into_owned(), access, |r| crate::flight::outcome(r, |()| 0));
    if building() {
        let observed = match &result { Ok(()) => json!("ok"), Err(e) => errno(e) };
        probed(&format!("access {mode} {ids:?}"), Path::new(OsStr::from_bytes(path.to_bytes())), observed);
    }
    result
}

/// A filesystem's size and free space (statvfs(3)), in fragments of
/// `fragment` bytes. `available` is the kernel's word as is: GNU reads it
/// signed, so a filesystem reporting a negative count reports one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FsUsage {
    pub block: u64,
    pub fragment: u64,
    pub blocks: u64,
    pub free: u64,
    pub available: u64,
}

// HOST(pure, live): a stat, a listing or a path query
pub fn statvfs(path: &CStr) -> io::Result<FsUsage> {
    owner_guard("statvfs");
    let result = crate::flight::value("statvfs", || {
        rustix::fs::statvfs(path).map_err(os)
            .map(|u| FsUsage { block: u.f_bsize, fragment: u.f_frsize, blocks: u.f_blocks, free: u.f_bfree, available: u.f_bavail })
    });
    if building() {
        let observed = match &result {
            Ok(u) => json!([u.block, u.blocks, u.free, u.available]),
            Err(e) => errno(e),
        };
        probed("statvfs", Path::new(OsStr::from_bytes(path.to_bytes())), observed);
    }
    result
}

/// The type of the filesystem holding PATH: statfs's `f_type`, a magic
/// number of linux/magic.h. A keyed probe.
// HOST(pure, live): a stat, a listing or a path query
pub fn filesystem_type(path: &Path) -> io::Result<u32> {
    owner_guard("filesystem_type");
    // f_type is a signed word; the magic numbers are 32 bits.
    let result = crate::flight::checked("fs-type", || bytes(path), || path_c_string(path).and_then(|name| rustix::fs::statfs(&*name).map_err(os).map(|s| s.f_type as u32)),
                                        |r| crate::flight::outcome(r, |&t| u64::from(t)));
    if building() {
        probed("fs-type", path, result.as_ref().map_or_else(errno, |t| json!(t)));
    }
    result
}

/// The inode flags of DIRECTORY, opened without following a symlink
/// (FS_IOC_GETFLAGS, linux/fs.h). A keyed probe.
// HOST(pure, live): a stat, a listing or a path query
pub fn directory_flags(directory: &Path) -> io::Result<u32> {
    owner_guard("directory_flags");
    let result = crate::flight::checked("dir-flags", || bytes(directory), || read_directory_flags(directory), |r| crate::flight::outcome(r, |&f| u64::from(f)));
    if building() {
        probed("dir-flags", directory, result.as_ref().map_or_else(errno, |f| json!(f)));
    }
    result
}

/// The POSIX access ACL of the file PATH names, following a symlink: its
/// `system.posix_acl_access' attribute, or None when it has none (its
/// mode bits are then its ACL). A keyed probe.
// HOST(pure, live): a stat, a listing or a path query
pub fn posix_acl(path: &Path) -> io::Result<Option<Vec<u8>>> {
    owner_guard("posix_acl");
    const NAME: &CStr = c"system.posix_acl_access";
    let result = (|| {
        let name = path_c_string(path)?;
        loop {
            let size = match rustix::fs::getxattr(&*name, NAME, &mut [0u8; 0][..]) {
                Ok(size) => size,
                Err(rustix::io::Errno::NODATA) => return Ok(None),
                Err(error) => return Err(os(error)),
            };
            let mut value = vec![0u8; size];
            match rustix::fs::getxattr(&*name, NAME, &mut value[..]) {
                Ok(read) => { value.truncate(read); return Ok(Some(value)); }
                // The attribute grew between the two calls: ask its size again.
                Err(rustix::io::Errno::RANGE) => {}
                Err(error) => return Err(os(error)),
            }
        }
    })();
    if building() {
        let observed = match &result { Ok(Some(value)) => encoded(value), Ok(None) => json!(null), Err(e) => errno(e) };
        probed("acl", path, observed);
    }
    crate::flight::checked("acl", || bytes(path), || result, |r| crate::flight::outcome(r, |acl| acl.as_deref().map_or(u64::MAX, crate::flight::digest)))
}

fn read_directory_flags(directory: &Path) -> io::Result<u32> {
    use rustix::fs::OFlags;
    let name = path_c_string(directory)?;
    let fd = rustix::fs::open(&*name, OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC, rustix::fs::Mode::empty()).map_err(os)?;
    rustix::fs::ioctl_getflags(&fd).map(|flags| flags.bits()).map_err(os)
}

fn path_c_string(path: &Path) -> io::Result<std::ffi::CString> {
    std::ffi::CString::new(path.as_os_str().as_bytes()).map_err(|_| io::Error::from_raw_os_error(libc::EINVAL))
}

/// Set the POSIX access ACL of the file PATH names to VALUE, in its
/// `system.posix_acl_access' form.
// HOST(escape): changes a file's metadata others see
pub fn set_posix_acl(path: &Path, value: &[u8]) -> io::Result<()> {
    owner_guard("set_posix_acl");
    effect(Class::Escape, || format!("set ACL of {}", bytes(path)))?;
    let name = path_c_string(path)?;
    let result = crate::flight::checked("set-acl", || bytes(path),
                                     || rustix::fs::setxattr(&*name, c"system.posix_acl_access", value, rustix::fs::XattrFlags::empty()).map_err(os),
                                     |r| crate::flight::outcome(r, |()| 0));
    changed(&result, path, false);
    result
}

/// sync(2): every pending disk update, the whole system's.
// HOST(escape): forces disk writes (sync, fsync): a host write with no inverse
pub fn sync_all() -> io::Result<()> {
    owner_guard("sync_all");
    effect(Class::Escape, || "sync".into())?;
    rustix::fs::sync();
    Ok(())
}

/// Close this process's standard stream FD (0, 1 or 2).
// HOST(escape): closes stdin, stdout or stderr: the reader sees its end
pub fn close_standard_stream(fd: i32) -> io::Result<()> {
    owner_guard("close_standard_stream");
    effect(Class::Escape, || format!("close standard stream {fd}"))?;
    sys::close(fd)
}

// Replay.

/// The bytes a record's `encoded` field holds.
fn decoded(field: &Json) -> Option<Vec<u8>> {
    if let Some(text) = field.as_str() {
        return Some(text.as_bytes().to_vec());
    }
    let hex = field["hex"].as_str()?;
    (0..hex.len()).step_by(2).map(|i| u8::from_str_radix(hex.get(i..i + 2)?, 16).ok()).collect()
}

/// Whether RECORDED, a keyed fact as its site aside recorded it, still
/// holds as NOW, the same question's answer now ([`replay`]'s). A file's
/// stat is compared without its device, inode and link count: where the
/// file lies and how many names it has, which a copy, a restore or a
/// reflink of the tree changes (a hard-linked installation's file has two
/// names, its copy one), while what was kept of it (its content, bound by
/// its file-read records, and its length, mode, owner and mtime) stays. A
/// copy that drops mtimes changes it.
// HOST(pure, internal): the world build's recorder: thread-local state, no host access
pub fn same_fact(recorded: &Json, now: &Json) -> bool {
    let placeless = |record: &Json| {
        let mut record = record.clone();
        if record["kind"] == "probe" && matches!(record["probe"].as_str(), Some("stat" | "lstat" | "fstat"))
            && let Some(result) = record["result"].as_object_mut() {
            result.remove("dev");
            result.remove("ino");
            result.remove("nlink");
        }
        record
    };
    recorded == now || placeless(recorded) == placeless(now)
}

/// The record a keyed RECORD's query makes now, its site aside: the host's
/// present answer to the same question, asked the same way (§6.4). None for
/// a record that asks the host nothing.
// HOST(escape): asks a keyed query again: reads by path, and reaches runtime_root, which may exit
pub fn replay(record: &Json) -> Option<Json> {
    owner_guard("replay");
    use std::os::unix::ffi::OsStringExt;
    counted(Class::Escape);
    let kind = record["kind"].as_str()?;
    let path = || decoded(&record["path"]).map(|bytes| PathBuf::from(OsString::from_vec(bytes)));
    let saved = (mode(), BUILD.with(|b| b.borrow_mut().take()));
    enter_build(Pinned { clock: SystemTime::UNIX_EPOCH, pid: 0, seed: [0; 4] });
    begin_recipe();
    let asked = (|| -> Option<()> {
        match kind {
            // TODO(#436): a replayed file read by path, which can block (a FIFO, a slow NSS), inside kept(Cache), unpaired
            "file-read" => { let _ = read_file(path()?); }
            "probe" => match record["probe"].as_str()? {
                "Exists" => { probe(Probe::Exists, path()?); }
                "IsFile" => { probe(Probe::IsFile, path()?); }
                "IsDir" => { probe(Probe::IsDir, path()?); }
                "stat" => { let _ = metadata(path()?); }
                "lstat" => { let _ = symlink_metadata(path()?); }
                // TODO(#436): a replayed open by path, which can block (a FIFO, a slow NSS), inside kept(Cache), unpaired
                "fstat" | "open" => { if let Ok(input) = open_input(path()?, 0) { let _ = input.stat(); } }
                "readlink" => { let _ = read_link(path()?); }
                "entry-type" => { let _ = entry_type(&path()?); }
                "statvfs" => { let _ = statvfs(&std::ffi::CString::new(path()?.into_os_string().into_vec()).ok()?); }
                "fs-type" => { let _ = filesystem_type(&path()?); }
                "dir-flags" => { let _ = directory_flags(&path()?); }
                "acl" => { let _ = posix_acl(&path()?); }
                access => {
                    let mut words = access.strip_prefix("access ")?.split(' ');
                    let mode = words.next()?.parse().ok()?;
                    let ids = match words.next()? { "Effective" => Ids::Effective, "Real" => Ids::Real, _ => return None };
                    let _ = self::access(&std::ffi::CString::new(path()?.into_os_string().into_vec()).ok()?, mode, ids);
                }
            },
            "dir-list" => {
                if let Ok(entries) = read_dir(path()?) {
                    let read = if record["terminal"] == "stopped" { record["names"].as_array()?.len() } else { usize::MAX };
                    entries.take(read).for_each(drop);
                }
            }
            "canon" => { let _ = canonicalize(path()?); }
            "env" => {
                let name = decoded(&record["name"])?;
                // Asked as a compile process's recorder asks it, which
                // records a per-process name too (`env_read`); a build
                // records none of those as `env`.
                MODE.with(|m| m.set(Mode::Record));
                match record["form"].as_str()? {
                    "host" => { getenv(std::str::from_utf8(&name).ok()?); }
                    "process" => lisp_env(EnvList::Process, &name),
                    "initial" => lisp_env(EnvList::Initial, &name),
                    "explicit" => lisp_env(EnvList::Explicit, &name),
                    _ => return None,
                }
            }
            "host" => match record["fact"].as_str()? {
                "exe" => { let _ = current_exe(); }
                "runtime-root" => { let _ = runtime_root(); }
                "uid" => { uid(); }
                "euid" => { euid(); }
                "gid" => { gid(); }
                "egid" => { egid(); }
                "system-name" => { let _ = system_name(); }
                _ => return None,
            },
            "user-db" => ask_user_db(&record["key"])?,
            _ => return None,
        }
        Some(())
    })();
    let trace = leave_build();
    MODE.with(|m| m.set(saved.0));
    BUILD.with(|b| *b.borrow_mut() = saved.1);
    asked?;
    let mut answer = trace?["records"].as_array()?.iter()
        .find(|r| r["kind"] == record["kind"] && r["probe"] == record["probe"] && r["fact"] == record["fact"])?.clone();
    answer.as_object_mut()?.remove("site");
    Some(answer)
}

/// `replay`'s user database question, by KEY: a list, an id or a name.
// TODO(#436): a replayed user or group lookup, which can block (a slow NSS), inside kept(Cache), unpaired
fn ask_user_db(key: &Json) -> Option<()> {
    if let Some(list) = key.as_str() {
        match list { "users" => { account_names(false); } "groups" => { account_names(true); } _ => return None }
    } else if let Some(uid) = key["uid"].as_u64() {
        let _ = user_by_uid(uid as u32, 1 << 16);
    } else if let Some(gid) = key["gid"].as_u64() {
        let _ = group_by_gid(gid as u32, 1 << 16);
    } else if key.get("group").is_some() {
        let _ = group_by_name(&std::ffi::CString::new(decoded(&key["group"])?).ok()?, 1 << 16);
    } else {
        let _ = user_by_name(&std::ffi::CString::new(decoded(&key["name"])?).ok()?, 1 << 16);
    }
    Some(())
}

/// Whether RECORD is a keyed query restore must ask again: the other kinds
/// say what the build did, not what the host answered.
// HOST(pure, internal): the world build's recorder: thread-local state, no host access
pub fn keyed(record: &Json) -> bool {
    matches!(record["kind"].as_str(), Some("file-read" | "probe" | "dir-list" | "canon" | "env" | "host" | "user-db"))
}

// Process facts.

// HOST(pure, live): a process, user or system query
pub fn current_dir() -> io::Result<PathBuf> {
    owner_guard("current_dir");
    if building() {
        p_read(Fact::CurrentDir, "working directory".into());
    }
    crate::flight::checked("cwd", String::new, std::env::current_dir, |r| crate::flight::outcome(r, |p| crate::flight::digest(p.as_os_str().as_bytes())))
}

/// A machine or user fact, recorded with its value.
fn host_fact(fact: &str, value: Json) {
    record("host", json!({"fact": fact, "value": value}));
}

// HOST(pure, live): a process, user or system query
pub fn current_exe() -> io::Result<PathBuf> {
    owner_guard("current_exe");
    let result = crate::flight::checked("exe", String::new, std::env::current_exe, |r| crate::flight::outcome(r, |p| crate::flight::digest(p.as_os_str().as_bytes())));
    if building() {
        host_fact("exe", match &result { Ok(p) => path_json(p), Err(e) => errno(e) });
    }
    result
}

// HOST(pure, live): a process, user or system query
pub fn pid() -> u32 {
    owner_guard("pid");
    if capturing() {
        p_read(Fact::Pid, "pid".into());
        return with_build(|b| b.pinned.pid).unwrap_or_default();
    }
    crate::flight::value("pid", std::process::id)
}

// HOST(pure, live): a process, user or system query
pub fn uid() -> u32 {
    owner_guard("uid");
    let uid = rustix::process::getuid().as_raw();
    if building() {
        host_fact("uid", json!(uid));
    }
    uid
}

/// Die with PARENT: SIGTERM when the thread that started this process
/// ends, and exit now if PARENT is gone already. A child of a session
/// thread then never outlives the session.
// HOST(escape): sets the kernel's death signal and may exit: a process attribute the host keeps
pub fn die_with_parent(parent: u32) {
    owner_guard("die_with_parent");
    counted(Class::Escape);
    let _ = rustix::process::set_parent_process_death_signal(Some(rustix::process::Signal::TERM));
    if std::os::unix::process::parent_id() != parent {
        std::process::exit(1);
    }
}

/// How far a background process steps back from the session.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Priority {
    /// Work nobody waits for, such as a background compile: the weakest
    /// CPU niceness and the idle I/O class.
    Idle,
    /// A worker isolate: work the session waits for, never ahead of it:
    /// niceness 10 and the lowest best-effort I/O level, so the session's
    /// evaluator and render threads always run first.
    Worker,
}

/// Lower the calling thread to PRIORITY; the threads and processes it
/// starts afterwards inherit it, so a process calls it at the start of
/// main. Best effort.
// HOST(escape): lowers this thread's niceness and I/O class, which its children inherit: no inverse
pub fn lower_priority(priority: Priority) {
    owner_guard("lower_priority");
    const IOPRIO_CLASS_BE: libc::c_long = 2;
    const IOPRIO_CLASS_IDLE: libc::c_long = 3;
    counted(Class::Escape);
    let (nice, io) = match priority {
        Priority::Idle => (19, IOPRIO_CLASS_IDLE << 13),
        Priority::Worker => (10, (IOPRIO_CLASS_BE << 13) | 7),
    };
    let _ = rustix::process::setpriority_process(None, nice);
    sys::set_io_priority(io);
}

/// Name the calling thread NAME (the kernel keeps 15 bytes). On a
/// process's main thread that is the process's own name, the one `ps` and
/// `pgrep` show.
// HOST(escape): a name `ps` shows: others observe it
pub fn set_thread_name(name: &str) -> io::Result<()> {
    owner_guard("set_thread_name");
    effect(Class::Escape, || "thread-name".into())?;
    let name = std::ffi::CString::new(name).map_err(|e| io::Error::new(io::ErrorKind::InvalidInput, e))?;
    rustix::thread::set_name(&name).map_err(os)
}

// HOST(pure, live): a process, user or system query
pub fn euid() -> u32 {
    owner_guard("euid");
    let euid = rustix::process::geteuid().as_raw();
    if building() {
        host_fact("euid", json!(euid));
    }
    euid
}

// HOST(pure, live): a process, user or system query
pub fn gid() -> u32 {
    owner_guard("gid");
    let gid = rustix::process::getgid().as_raw();
    if building() {
        host_fact("gid", json!(gid));
    }
    gid
}

// HOST(pure, live): a process, user or system query
pub fn egid() -> u32 {
    owner_guard("egid");
    let egid = rustix::process::getegid().as_raw();
    if building() {
        host_fact("egid", json!(egid));
    }
    egid
}

// User database.

// HOST(block): an NSS lookup, which can wait on sssd or LDAP
pub fn user_by_uid(uid: u32, buffer: usize) -> Result<Passwd, i32> {
    owner_guard("user_by_uid");
    counted(Class::Block);
    let result = sys::passwd(Ok(uid), buffer);
    user_db(json!({"uid": uid}), &result);
    result
}

// HOST(block): an NSS lookup, which can wait on sssd or LDAP
pub fn user_by_name(name: &CStr, buffer: usize) -> Result<Passwd, i32> {
    owner_guard("user_by_name");
    counted(Class::Block);
    let result = sys::passwd(Err(name), buffer);
    user_db(json!({"name": encoded(name.to_bytes())}), &result);
    result
}

/// A user-database answer, recorded as a digest of the fields read.
fn user_db(key: Json, result: &Result<Passwd, i32>) {
    if building() {
        let result = match result {
            Ok(p) => json!(sha256(&[Some(p.uid.to_string().as_bytes()), p.name.as_deref(), Some(&p.gecos), p.dir.as_deref()].map(|f| f.map(<[u8]>::to_vec)).iter()
                .flat_map(|f| f.as_ref().map_or(vec![0xff], |f| [f.as_slice(), &[0]].concat())).collect::<Vec<u8>>())),
            Err(status) => json!({"status": status}),
        };
        record("user-db", json!({"key": key, "result": result}));
    }
}

/// getgrgid_r into a BUFFER-byte buffer: the group's name, or the status, 0
/// when there is none.
// HOST(block): an NSS lookup, which can wait on sssd or LDAP
pub fn group_by_gid(gid: u32, buffer: usize) -> Result<Vec<u8>, i32> {
    owner_guard("group_by_gid");
    counted(Class::Block);
    let result = sys::group(Ok(gid), buffer).and_then(|(name, _)| name.ok_or(0));
    if building() {
        let observed = match &result { Ok(name) => encoded(name), Err(status) => json!({"status": status}) };
        record("user-db", json!({"key": {"gid": gid}, "result": observed}));
    }
    result
}

/// The group NAME names: its gid.
// HOST(block): an NSS lookup, which can wait on sssd or LDAP
pub fn group_by_name(name: &CStr, buffer: usize) -> Result<u32, i32> {
    owner_guard("group_by_name");
    counted(Class::Block);
    let result = sys::group(Err(name), buffer).map(|(_, gid)| gid);
    if building() {
        let observed = match &result { Ok(gid) => json!(gid), Err(status) => json!({"status": status}) };
        record("user-db", json!({"key": {"group": encoded(name.to_bytes())}, "result": observed}));
    }
    result
}

/// The names getpwent (users) or getgrent (groups) walks the whole database
/// for, in its order, then endpwent or endgrent, as dired.c Fsystem_users and
/// Fsystem_groups do (so NSS sources count). The walk's cursor is the C
/// library's, shared by the process, so one walk runs at a time.
// HOST(block): walks the account database through NSS, which can wait on sssd or LDAP
pub fn account_names(groups: bool) -> Vec<Vec<u8>> {
    owner_guard("account_names");
    static WALK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    counted(Class::Block);
    let _walk = WALK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let names = sys::account_names(groups);
    if building() {
        record("user-db", json!({"key": if groups { "groups" } else { "users" }, "result": sha256(&names.join(&0))}));
    }
    names
}

// Machine.

/// The kernel nodename, which GNU's gethostname returns, read without an
/// unsafe syscall. HOSTNAME and DNS are not consulted.
// HOST(pure, live): a process, user or system query
pub fn system_name() -> io::Result<String> {
    owner_guard("system_name");
    let result = std::fs::read_to_string("/proc/sys/kernel/hostname");
    if building() {
        let baked = with_build(|b| class(Fact::SystemName, b.site.as_deref()) == FactClass::B).unwrap_or(false);
        if baked && capturing() {
            p_read(Fact::SystemName, "system-name".into());
        } else {
            host_fact("system-name", match &result { Ok(name) => json!(name), Err(e) => errno(e) });
        }
    }
    result
}

/// gnulib nproc's processor sets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Processors {
    /// NPROC_CURRENT: those this process may run on.
    Current,
    /// The online processors.
    Online,
    /// NPROC_ALL: the configured processors.
    All,
}

/// A per-process fact (`Fact::Processors`): no world is keyed on it.
// HOST(pure, live): a process, user or system query
pub fn processors(set: Processors) -> u64 {
    owner_guard("processors");
    p_read(Fact::Processors, "processors".into());
    crate::flight::value("processors", || count_processors(set))
}

fn count_processors(set: Processors) -> u64 {
    let name = match set {
        Processors::Current => {
            let count = rustix::thread::sched_getaffinity(None).map_or(0, |cpus| cpus.count());
            if count > 0 { return u64::from(count); }
            libc::_SC_NPROCESSORS_ONLN
        }
        Processors::Online => libc::_SC_NPROCESSORS_ONLN,
        Processors::All => libc::_SC_NPROCESSORS_CONF,
    };
    u64::try_from(sys::sysconf(name)).ok().filter(|&n| n > 0).unwrap_or(1)
}

// Performance counters.

/// User-space instructions the calling thread has retired since its first
/// call: a pinned Linux hardware counter (perf_event_open), opened once per
/// thread. Unlike time it is load-insensitive and repeatable, so scaling
/// probes compare work at two sizes by it. None where the kernel refuses
/// counters (perf_event_paranoid above 2, no PMU) or cannot keep this one
/// counting all the time: a number is always a whole count.
// HOST(pure, refused): reads through instruction_count, whose first call gates the counter's open
pub(crate) fn thread_instructions() -> Option<u64> {
    owner_guard("thread_instructions");
    crate::flight::value("instructions", instruction_count)
}

/// `thread_instructions` as a meter reads it (redisplay's bracket, twice
/// a cycle): neither logged for a replay nor counted among the host
/// calls. What a meter hands on to Lisp is a host result, and logged
/// there. A session installs it as the render thread's meter too
/// (`romacs_display_protocol::meter`).
// HOST(pure, refused): this thread's own perf counter, opened on its first call and read: in-process, since
// no other process sees the counter (L1b-0's ruling (b))
#[must_use]
pub fn instruction_count() -> Option<u64> {
    owner_guard("instruction_count");
    INSTRUCTION_COUNTER.with(|counter| {
        let mut counter = counter.borrow_mut();
        counter.get_or_insert_with(open_instruction_counter).as_ref().and_then(read_counter)
    })
}

thread_local! {
    /// The calling thread's counter, once opened (None inside: refused).
    static INSTRUCTION_COUNTER: std::cell::RefCell<Option<Option<std::os::fd::OwnedFd>>> = const { std::cell::RefCell::new(None) };
}

fn open_instruction_counter() -> Option<std::os::fd::OwnedFd> {
    sys::open_instruction_counter()
}

/// The counter's value; none once a pinned counter lost its PMU slot,
/// which the kernel reports as end of file.
fn read_counter(fd: &std::os::fd::OwnedFd) -> Option<u64> {
    let mut count = [0u8; 8];
    (rustix::io::read(fd, &mut count) == Ok(8)).then(|| u64::from_ne_bytes(count))
}

// Time.

/// The kernel's clock ticks per second (`_SC_CLK_TCK`), the unit of
/// /proc's process times.
// HOST(pure, live): a clock, a meter or entropy: a query
pub fn clock_ticks_per_second() -> u64 {
    owner_guard("clock_ticks_per_second");
    Some(rustix::param::clock_ticks_per_second()).filter(|&n| n > 0).unwrap_or(100)
}

/// The calling thread's CPU time (`CLOCK_THREAD_CPUTIME_ID`).  A meter, as
/// [`instruction_count`] is: the stall watchdog reads it on the evaluator's
/// thread to split a span of work into running and waiting, so it is
/// neither logged for a replay nor counted among the host calls.
// HOST(pure, live): a clock, a meter or entropy: a query
#[must_use]
pub fn thread_cpu_time() -> std::time::Duration {
    owner_guard("thread_cpu_time");
    let t = rustix::time::clock_gettime(rustix::time::ClockId::ThreadCPUTime);
    std::time::Duration::new(u64::try_from(t.tv_sec).unwrap_or(0), u32::try_from(t.tv_nsec).unwrap_or(0))
}

/// How long the calling thread has been ready to run and was not, ever: the
/// kernel's run delay (the second figure of `/proc/thread-self/schedstat`),
/// which grows while other work has the processors.  A meter, as
/// [`instruction_count`] is.  None where the kernel keeps no scheduler
/// statistics, or the file cannot be read.
// HOST(pure, live): a clock, a meter or entropy: a query
#[must_use]
pub fn thread_run_delay() -> Option<std::time::Duration> {
    owner_guard("thread_run_delay");
    RUN_DELAY_FILE.with(|file| {
        let mut file = file.borrow_mut();
        let opened = file.get_or_insert_with(|| std::fs::File::open("/proc/thread-self/schedstat").ok()).as_ref()?;
        let mut text = [0u8; 96];
        let length = std::os::unix::fs::FileExt::read_at(opened, &mut text, 0).ok()?;
        run_delay(std::str::from_utf8(&text[..length]).ok()?)
    })
}

/// The run delay in a `schedstat` file's TEXT: its second figure, in
/// nanoseconds.  None when its first, the thread's time on a processor, is
/// zero: a thread that reads its own has run, so the kernel keeps none.
fn run_delay(text: &str) -> Option<std::time::Duration> {
    let mut figures = text.split_whitespace().map(|figure| figure.parse::<u64>().ok());
    figures.next()?.filter(|&ran| ran > 0)?;
    figures.next()?.map(std::time::Duration::from_nanos)
}

thread_local! {
    /// The calling thread's own `schedstat`, once opened (None inside:
    /// none).  Its name is resolved at its opening.
    static RUN_DELAY_FILE: std::cell::RefCell<Option<Option<std::fs::File>>> = const { std::cell::RefCell::new(None) };
}

thread_local! {
    /// The time this thread's collections took, ever, in nanoseconds
    /// ([`collection_time`]).
    static COLLECTION_NS: Cell<u64> = const { Cell::new(0) };
}

/// A collection on this thread took NS nanoseconds (`Vm::collect_until_key`).
// HOST(pure, live): a clock, a meter or entropy: a query
pub(crate) fn note_collection_time(ns: u64) {
    owner_guard("note_collection_time");
    COLLECTION_NS.with(|total| total.set(total.get().saturating_add(ns)));
}

/// The time the calling thread's collections took, ever: the stall
/// watchdog's share of a span spent collecting.  A meter, like
/// [`thread_cpu_time`]; collections in build mode are not timed
/// ([`collection_clock`]), so they add nothing.
// HOST(pure, live): a clock, a meter or entropy: a query
#[must_use]
pub fn collection_time() -> std::time::Duration {
    owner_guard("collection_time");
    std::time::Duration::from_nanos(COLLECTION_NS.with(Cell::get))
}

/// The time since boot, suspended time included (`CLOCK_BOOTTIME`), as
/// GNU's get_host_uptime reads it; None where the clock is missing.
// HOST(pure, live): a clock, a meter or entropy: a query
pub fn boot_clock() -> Option<std::time::Duration> {
    owner_guard("boot_clock");
    crate::flight::value("boot-clock", || {
        let t = rustix::time::clock_gettime_dynamic(rustix::time::DynamicClockId::Boottime).ok()?;
        Some(std::time::Duration::new(t.tv_sec as u64, t.tv_nsec as u32))
    })
}

/// sysinfo(2)'s RAM and swap totals and free amounts, in bytes:
/// (total RAM, free RAM, total swap, free swap).
// HOST(pure, live): a clock, a meter or entropy: a query
pub fn memory_info() -> Option<[u64; 4]> {
    owner_guard("memory_info");
    p_read(Fact::Machine, "memory-info".into());
    crate::flight::value("memory-info", || {
        let si = rustix::system::sysinfo();
        let unit = u64::from(si.mem_unit);
        Some([si.totalram as u64 * unit, si.freeram as u64 * unit, si.totalswap as u64 * unit, si.freeswap as u64 * unit])
    })
}

/// getloadavg(3): the 1, 5 and 15 minute averages, as glibc derives them
/// from sysinfo(2)'s fixed-point loads (SI_LOAD_SHIFT, 16 bits).
// HOST(pure, live): a clock, a meter or entropy: a query
pub fn load_average() -> Option<Vec<f64>> {
    owner_guard("load_average");
    p_read(Fact::Machine, "load-average".into());
    crate::flight::value("load-average", || {
        Some(rustix::system::sysinfo().loads.iter().map(|&load| load as f64 / 65536.0).collect())
    })
}

/// The memory page size in bytes (`getpagesize`).
// HOST(pure, live): a clock, a meter or entropy: a query
pub fn page_size() -> u64 {
    owner_guard("page_size");
    Some(rustix::param::page_size() as u64).filter(|&n| n > 0).unwrap_or(4096)
}

/// A time-zone file's bytes: `/etc/localtime`, a TZ file or a zoneinfo entry.
// HOST(block): reads a time-zone file by path, which TZ may name: a FIFO there blocks
pub fn zone_file(path: impl AsRef<Path>) -> io::Result<Vec<u8>> {
    owner_guard("zone_file");
    counted(Class::Block);
    read_path(path.as_ref())
}

/// The wall clock; in build mode the build time.
// HOST(pure, live): a clock, a meter or entropy: a query
pub fn clock() -> SystemTime {
    owner_guard("clock");
    if capturing() {
        p_read(Fact::Clock, "clock".into());
        return with_build(|b| b.pinned.clock).unwrap_or(SystemTime::UNIX_EPOCH);
    }
    crate::flight::value("clock", SystemTime::now)
}

/// The processor time this process has used, user and system, as
/// `getrusage (RUSAGE_SELF)` sums them (GNU sysdep.c
/// `get-internal-run-time'); in build mode none, a per-process fact.
// HOST(pure, live): a clock, a meter or entropy: a query
pub fn run_time() -> io::Result<std::time::Duration> {
    owner_guard("run_time");
    if capturing() {
        p_read(Fact::Monotonic, "run time".into());
        return Ok(std::time::Duration::ZERO);
    }
    crate::flight::value("run-time", live_run_time)
}

/// The processor time this process has used, read live and never logged:
/// for a process outside the session's own results (a mark twin's child,
/// `twin.rs`, whose usage starts at its fork).
// HOST(pure, live): a clock, a meter or entropy: a query
pub(crate) fn live_run_time() -> io::Result<std::time::Duration> {
    owner_guard("live_run_time");
    sys::self_usage().map(|(user, system)| user + system)
}

/// The monotonic clock, for deadlines and measurement.
// HOST(pure, live): a clock, a meter or entropy: a query
pub fn monotonic() -> Instant {
    owner_guard("monotonic");
    if building() {
        p_read(Fact::Monotonic, "monotonic clock".into());
    }
    crate::flight::value("monotonic", Instant::now)
}

/// The instant a flight recording or replay counts its times from: never
/// logged itself.
// HOST(pure, live): a clock, a meter or entropy: a query
pub(crate) fn flight_base() -> Instant {
    owner_guard("flight_base");
    Instant::now()
}

/// F with every signal blocked on this thread, so threads it starts leave
/// signals to the threads that handle them.
// HOST(pure, internal): this thread's own signal mask, which no other party observes (rule 5), restored
// before it returns
pub fn with_signals_blocked<T>(f: impl FnOnce() -> T) -> T {
    sys::with_signals_blocked(f)
}

/// When a collection started, for `gc-elapsed'; none in build mode, nor in
/// a builder whose recording has ended (its capture collects), so a world's
/// heap never depends on how long its collections took.
// HOST(pure, live): a clock, a meter or entropy: a query
pub fn collection_clock() -> Option<Instant> {
    owner_guard("collection_clock");
    (!building() && !crate::world::arena::heap_is_image()).then(Instant::now)
}

/// Now, for a timing statistic of the VM's own (`romacs-macro-invalidation-stats`):
/// none where `collection_clock` gives none, so a world's heap never
/// depends on how long anything took.
// HOST(pure, live): a clock, a meter or entropy: a query
#[must_use]
pub fn stat_clock() -> Option<Instant> {
    owner_guard("stat_clock");
    collection_clock()
}

// Effects.

/// Four bytes of kernel entropy; in build mode the pinned seed.
// HOST(pure, live): a clock, a meter or entropy: a query
pub fn random_seed() -> io::Result<[u8; 4]> {
    owner_guard("random_seed");
    if capturing() {
        p_read(Fact::Seed, "random seed".into());
        return Ok(with_build(|b| b.pinned.seed).unwrap_or_default());
    }
    let mut bytes = [0u8; 4];
    random_source()?.read_exact(&mut bytes)?;
    Ok(bytes)
}

/// PATH opened with OPTIONS for writing only: reads go through `Input`.
// HOST(acquisition): opens PATH for writing, which may create it
pub fn open_output(path: impl AsRef<Path>, options: &OpenOptions) -> io::Result<File> {
    owner_guard("open_output");
    wrote(path.as_ref());
    effect(Class::Acquisition, || format!("write {}", bytes(path.as_ref())))?;
    let created = absent(path.as_ref());
    let result = crate::flight::checked("open-output", || bytes(path.as_ref()), || options.clone().read(false).write(true).open(&path), |r| crate::flight::outcome(r, |_| 0));
    changed(&result, path.as_ref(), created);
    result
}

/// GNU copy-file's fast paths: share SOURCE's extents with DEST, else
/// copy_file_range until it stops. False leaves the rest to read+write.
/// A shared extent and each range copied mark their progress (`crossing`),
/// so an issuance that changed nothing commits nothing.
// HOST(escape): changes an output file's content
pub fn clone_file(dest: &File, source: &Input) -> bool {
    owner_guard("clone_file");
    counted(Class::Escape);
    if rustix::fs::ioctl_ficlone(dest, &source.0).is_ok() {
        crossing(Class::Escape);
        return true;
    }
    const COPY_MAX: usize = (isize::MAX as usize) >> 30 << 30;
    while rustix::fs::copy_file_range(&source.0, None, dest, None, COPY_MAX).is_ok_and(|n| n > 0) {
        crossing(Class::Escape);
    }
    false
}

// HOST(acquisition): writes a whole file, creating it when absent (`write-region` to a new file)
pub fn write(path: impl AsRef<Path>, bytes: impl AsRef<[u8]>) -> io::Result<()> {
    owner_guard("write");
    wrote(path.as_ref());
    effect(Class::Acquisition, || format!("write {}", self::bytes(path.as_ref())))?;
    let created = absent(path.as_ref());
    let result = crate::flight::checked("write", || self::bytes(path.as_ref()), || std::fs::write(&path, &bytes), |r| crate::flight::outcome(r, |()| 0));
    changed(&result, path.as_ref(), created);
    result
}

// HOST(escape): a rename or delete others see
pub fn rename(from: impl AsRef<Path>, to: impl AsRef<Path>) -> io::Result<()> {
    owner_guard("rename");
    wrote(from.as_ref());
    wrote(to.as_ref());
    effect(Class::Escape, || format!("rename {} {}", bytes(from.as_ref()), bytes(to.as_ref())))?;
    let result = crate::flight::checked("rename", || bytes(to.as_ref()), || std::fs::rename(&from, &to), |r| crate::flight::outcome(r, |()| 0));
    changed(&result, from.as_ref(), true);
    changed(&result, to.as_ref(), true);
    result
}

/// fsync the directory DIR, so a rename into it survives a host crash.
// HOST(escape): forces disk writes (sync, fsync): a host write with no inverse
pub fn sync_dir(dir: impl AsRef<Path>) -> io::Result<()> {
    owner_guard("sync_dir");
    effect(Class::Escape, || format!("sync directory {}", bytes(dir.as_ref())))?;
    File::open(dir)?.sync_all()
}

// HOST(escape): a rename or delete others see
pub fn remove_file(path: impl AsRef<Path>) -> io::Result<()> {
    owner_guard("remove_file");
    wrote(path.as_ref());
    effect(Class::Escape, || format!("delete {}", bytes(path.as_ref())))?;
    let result = crate::flight::checked("remove-file", || bytes(path.as_ref()), || std::fs::remove_file(&path), |r| crate::flight::outcome(r, |()| 0));
    changed(&result, path.as_ref(), true);
    result
}

// HOST(escape): a rename or delete others see
pub fn remove_dir(path: impl AsRef<Path>) -> io::Result<()> {
    owner_guard("remove_dir");
    wrote(path.as_ref());
    effect(Class::Escape, || format!("delete directory {}", bytes(path.as_ref())))?;
    let result = crate::flight::checked("remove-dir", || bytes(path.as_ref()), || std::fs::remove_dir(&path), |r| crate::flight::outcome(r, |()| 0));
    changed(&result, path.as_ref(), true);
    result
}

/// mkdir with MODE before the umask.
// HOST(acquisition): makes a file or directory name
pub fn create_dir(path: impl AsRef<Path>, mode: u32) -> io::Result<()> {
    owner_guard("create_dir");
    wrote(path.as_ref());
    effect(Class::Acquisition, || format!("make directory {}", bytes(path.as_ref())))?;
    use std::os::unix::fs::DirBuilderExt;
    let result = crate::flight::checked("mkdir", || bytes(path.as_ref()), || std::fs::DirBuilder::new().mode(mode).create(&path), |r| crate::flight::outcome(r, |()| 0));
    changed(&result, path.as_ref(), true);
    result
}

// HOST(acquisition): makes a file or directory name
pub fn create_dir_all(path: impl AsRef<Path>) -> io::Result<()> {
    owner_guard("create_dir_all");
    wrote(path.as_ref());
    effect(Class::Acquisition, || format!("make directory {}", bytes(path.as_ref())))?;
    let created = absent(path.as_ref());
    let result = crate::flight::checked("mkdir-all", || bytes(path.as_ref()), || std::fs::create_dir_all(&path), |r| crate::flight::outcome(r, |()| 0));
    changed(&result, path.as_ref(), created);
    result
}

// HOST(acquisition): makes a file or directory name
pub fn hard_link(original: impl AsRef<Path>, link: impl AsRef<Path>) -> io::Result<()> {
    owner_guard("hard_link");
    wrote(link.as_ref());
    effect(Class::Acquisition, || format!("link {}", bytes(link.as_ref())))?;
    let result = crate::flight::checked("link", || bytes(link.as_ref()), || std::fs::hard_link(&original, &link), |r| crate::flight::outcome(r, |()| 0));
    changed(&result, link.as_ref(), true);
    changed(&result, original.as_ref(), false);
    result
}

// HOST(acquisition): makes a file or directory name
pub fn symlink(target: impl AsRef<Path>, link: impl AsRef<Path>) -> io::Result<()> {
    owner_guard("symlink");
    wrote(link.as_ref());
    effect(Class::Acquisition, || format!("symlink {}", bytes(link.as_ref())))?;
    let result = crate::flight::checked("symlink", || bytes(link.as_ref()), || std::os::unix::fs::symlink(&target, &link), |r| crate::flight::outcome(r, |()| 0));
    changed(&result, link.as_ref(), true);
    result
}

/// ftruncate FILE to empty: `copy-file`'s replacement of an existing
/// output, through the descriptor its caller checked (not the path).
// HOST(escape): changes an output file's content
pub fn truncate(file: &File) -> io::Result<()> {
    owner_guard("truncate");
    counted(Class::Escape);
    crate::flight::checked("ftruncate", String::new, || file.set_len(0), |r| crate::flight::outcome(r, |()| 0))
}

// HOST(escape): changes a file's metadata others see
pub fn fchown(file: &File, uid: Option<u32>, gid: Option<u32>) -> io::Result<()> {
    owner_guard("fchown");
    counted(Class::Escape);
    crate::flight::checked("fchown", String::new, || std::os::unix::fs::fchown(file, uid, gid), |r| crate::flight::outcome(r, |()| 0))
}

/// fchmodat: PATH's mode bits, a symlink's own under NOFOLLOW.
// HOST(escape): changes a file's metadata others see
pub fn chmod(path: &CStr, mode: u32, nofollow: bool) -> io::Result<()> {
    owner_guard("chmod");
    wrote(Path::new(OsStr::from_bytes(path.to_bytes())));
    effect(Class::Escape, || format!("chmod {}", String::from_utf8_lossy(path.to_bytes())))?;
    let name = Path::new(OsStr::from_bytes(path.to_bytes()));
    let result = crate::flight::checked("chmod", || bytes(name), || sys::chmod(path, mode, nofollow),
                                     |r| crate::flight::outcome(r, |()| 0));
    changed(&result, name, false);
    result
}

/// renameat2 with RENAME_NOREPLACE: EEXIST rather than replace TO.
// HOST(escape): a rename or delete others see
pub fn rename_noreplace(from: &CStr, to: &CStr) -> io::Result<()> {
    owner_guard("rename_noreplace");
    wrote(Path::new(OsStr::from_bytes(to.to_bytes())));
    effect(Class::Escape, || format!("rename {}", String::from_utf8_lossy(to.to_bytes())))?;
    let (from_name, to_name) = (Path::new(OsStr::from_bytes(from.to_bytes())), Path::new(OsStr::from_bytes(to.to_bytes())));
    let result = crate::flight::checked("rename", || bytes(to_name),
                                     || rustix::fs::renameat_with(rustix::fs::CWD, from, rustix::fs::CWD, to, rustix::fs::RenameFlags::NOREPLACE).map_err(os),
                                     |r| crate::flight::outcome(r, |()| 0));
    changed(&result, from_name, true);
    changed(&result, to_name, true);
    result
}

/// utimensat: both of PATH's times set to TIME (seconds, nanoseconds), or
/// now; a symlink's own under NOFOLLOW.
// HOST(escape): changes a file's metadata others see
pub fn set_times(path: &CStr, time: Option<(i64, i64)>, nofollow: bool) -> io::Result<()> {
    owner_guard("set_times");
    wrote(Path::new(OsStr::from_bytes(path.to_bytes())));
    effect(Class::Escape, || format!("set times {}", String::from_utf8_lossy(path.to_bytes())))?;
    let stamp = match time {
        Some((seconds, nanos)) => rustix::fs::Timespec { tv_sec: seconds, tv_nsec: nanos },
        None => rustix::fs::Timespec { tv_sec: 0, tv_nsec: rustix::fs::UTIME_NOW },
    };
    let name = Path::new(OsStr::from_bytes(path.to_bytes()));
    let result = crate::flight::checked("set-times", || bytes(name), || utimensat(path, stamp, nofollow),
                                     |r| crate::flight::outcome(r, |()| 0));
    changed(&result, name, false);
    result
}

/// mkostemp: a new close-on-exec file named TEMPLATE with its trailing
/// XXXXXX replaced, and that name.
// HOST(acquisition): makes a file or directory name
pub fn temp_file(template: &Path) -> io::Result<(PathBuf, File)> {
    owner_guard("temp_file");
    effect(Class::Acquisition, || format!("temporary file {}", bytes(template)))?;
    use std::os::unix::ffi::{OsStrExt, OsStringExt};
    let (name, file) = sys::temp_file(template.as_os_str().as_bytes())?;
    Ok((PathBuf::from(OsString::from_vec(name)), file))
}

// Processes. A child, and every descriptor this process holds besides its
// standard streams, comes from a function here: the descriptor and child
// calls elsewhere (read, write, poll, fcntl, ioctl, the termios calls, fsync,
// close, waitpid, shutdown, accept) act only on what these returned.

/// Every child process the VM starts comes from a Command made here: a
/// world build refuses it, as an effect it cannot capture (`child`).
// HOST(acquisition): the world build's guard on a child: the caller's `.spawn(`, `.output(` or
// `.status(` is classed too
pub fn command(program: impl AsRef<OsStr>) -> io::Result<Command> {
    owner_guard("command");
    effect(Class::Acquisition, || format!("run {}", String::from_utf8_lossy(program.as_ref().as_bytes())))?;
    Ok(child(program))
}

/// A Command for PROGRAM that inherits none of this process's launch
/// markers (`LAUNCH_MARKERS`): every child of this program starts from one,
/// through `command` when the VM starts it. A child that is to have a marker
/// sets it.
// HOST(pure, internal): builds a Command in memory; the `.spawn(`, `.output(` or `.status(` at the caller
// starts the child
pub fn child(program: impl AsRef<OsStr>) -> Command {
    let mut command = Command::new(program);
    for marker in LAUNCH_MARKERS {
        command.env_remove(marker);
    }
    command
}

/// A child process, as GNU's emacs_spawn starts one (callproc.c): ARGV[0],
/// a file name with a slash, run with ARGV and ENV (each `NAME=VALUE') in
/// DIR, FDS as its standard input, output and error, in a session of its
/// own, with SIGINT, SIGQUIT, SIGPROF and SIGPIPE at their defaults and no
/// signal blocked. posix_spawn: the child shares this process's memory
/// until it execs, where a fork would copy page tables whose size grows
/// with the heap. Each of FDS must be above 2, so no descriptor is
/// replaced before it is copied.
// HOST(acquisition): starts a child process (a spawn)
pub fn spawn_child(argv: &[Vec<u8>], env: &[Vec<u8>], dir: &[u8], fds: [std::os::fd::RawFd; 3]) -> io::Result<i32> {
    owner_guard("spawn_child");
    use std::ffi::CString;
    effect(Class::Acquisition, || format!("run {}", String::from_utf8_lossy(argv.first().map_or(&[][..], Vec::as_slice))))?;
    let invalid = || io::Error::from_raw_os_error(libc::EINVAL);
    let strings = |list: &[Vec<u8>]| list.iter().map(|b| CString::new(b.as_slice())).collect::<Result<Vec<_>, _>>().map_err(|_| invalid());
    let (argv, env, dir) = (strings(argv)?, strings(env)?, CString::new(dir).map_err(|_| invalid())?);
    sys::spawn(&argv, &env, &dir, fds)
}

/// A file of a world store, opened for reading: the store's own, never a
/// fact of a build.
// HOST(block): a bare open by path, with no O_NONBLOCK: a FIFO there blocks; a regular file is pure
pub fn open_world_file(path: impl AsRef<Path>) -> io::Result<File> {
    owner_guard("open_world_file");
    counted(Class::Block);
    File::open(path)
}

/// How `open_store_file` opens a world store's file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StoreOpen {
    /// To read it.
    Read,
    /// To write it: made if missing (CREATE, readable and writable by its
    /// owner only), emptied with TRUNCATE.
    Write { create: bool, truncate: bool },
    /// To make it where none is (O_CREAT|O_EXCL), and write it.
    New,
    /// To append to it (O_APPEND), made if missing: concurrent writers'
    /// lines never overwrite each other.
    Append,
}

/// How a lock is taken on a file or directory: flock(2). A `Try` lock does
/// not wait for a holder.
// CELL(Plain)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Flock {
    Shared,
    Exclusive,
    TryShared,
    TryExclusive,
}

/// Take HOW on FD, held until its open file closes: false when a `Try`
/// lock is held elsewhere.
///
/// # Errors
/// What flock(2) reports, but a `Try` lock's `EWOULDBLOCK`.
// HOST(acquisition): a flock others see, held until its file closes; a blocking HOW also waits
// (acquisition first)
pub fn lock(fd: impl std::os::fd::AsFd, how: Flock) -> io::Result<bool> {
    owner_guard("lock");
    use rustix::fs::FlockOperation as Op;
    counted(Class::Acquisition);
    let operation = match how {
        Flock::Shared => Op::LockShared,
        Flock::Exclusive => Op::LockExclusive,
        Flock::TryShared => Op::NonBlockingLockShared,
        Flock::TryExclusive => Op::NonBlockingLockExclusive,
    };
    match rustix::fs::flock(fd, operation) {
        Ok(()) => Ok(true),
        Err(rustix::io::Errno::WOULDBLOCK) if matches!(how, Flock::TryShared | Flock::TryExclusive) => Ok(false),
        Err(error) => Err(error.into()),
    }
}

/// Mark FD close-on-exec, so no child inherits it.
///
/// # Errors
/// What fcntl(2) reports.
// HOST(escape): changes a descriptor's flags: no inverse (the closing rule)
pub fn close_on_exec(fd: impl std::os::fd::AsFd) -> io::Result<()> {
    owner_guard("close_on_exec");
    counted(Class::Escape);
    rustix::io::fcntl_setfd(fd, rustix::io::FdFlags::CLOEXEC).map_err(io::Error::from)
}

/// A world store's file at PATH, opened as HOW: never through a symlink,
/// never blocking on what is no file (a FIFO opens at once, and is then
/// refused), and only when it is a regular file; truncated only then. The
/// store's own, never a fact of a build.
// HOST(acquisition): opens a world store file as HOW, which may create it
pub fn open_store_file(path: impl AsRef<Path>, how: StoreOpen) -> io::Result<File> {
    owner_guard("open_store_file");
    use std::os::unix::fs::OpenOptionsExt;
    counted(Class::Acquisition);
    let mut options = OpenOptions::new();
    options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK).mode(0o600);
    match how {
        StoreOpen::Read => { options.read(true); }
        StoreOpen::Write { create, .. } => { options.write(true).create(create); }
        StoreOpen::New => { options.write(true).create_new(true); }
        StoreOpen::Append => { options.append(true).create(true); }
    }
    let file = options.open(path.as_ref())?;
    regular_and_blocking(file, path.as_ref().display(), how)
}

/// Make the world store directory DIR private to its user again (0700),
/// when it is the user's and others may read it: store maintenance, as
/// opening it is, no effect of a build's recipe.
// HOST(escape): changes a file's metadata others see
pub fn make_store_private(dir: &OwnedFd) -> io::Result<()> {
    owner_guard("make_store_private");
    counted(Class::Escape);
    rustix::fs::fchmod(dir, rustix::fs::Mode::from_raw_mode(0o700)).map_err(os)
}

/// A world store's directory at PATH, opened, and with CREATE made with
/// every missing directory on the way, each 0700 whatever the umask. The
/// walk starts at `/` and opens one component at a time relative to the
/// last (openat, O_DIRECTORY|O_NOFOLLOW), making a missing one there
/// (mkdirat, then fchmod): nothing is resolved again by path, and no
/// symlink is followed, not even as HOME. Each directory from `/` down
/// must be owned by this user or root, and writable by no one else unless
/// sticky, or another user could swap what lies below it.
// HOST(acquisition): makes a file or directory name
pub fn open_store_dir(path: &Path, create: bool) -> io::Result<std::os::fd::OwnedFd> {
    owner_guard("open_store_dir");
    use rustix::fs::{Mode, OFlags};
    use std::os::unix::ffi::OsStrExt;
    let fail = |why: String| io::Error::new(io::ErrorKind::PermissionDenied, why);
    if !path.is_absolute() {
        return Err(fail(format!("{} is not absolute", path.display())));
    }
    let root = PathBuf::from("/");
    let flags = OFlags::DIRECTORY | OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NOFOLLOW;
    let mut dir = rustix::fs::open("/", flags, Mode::empty()).map_err(os)?;
    let unshared = |dir: &OwnedFd, walked: &Path| -> io::Result<()> {
        let stat = rustix::fs::fstat(dir).map_err(os)?;
        if stat.st_uid != euid() && stat.st_uid != 0 {
            return Err(fail(format!("{} is owned by another user", walked.display())));
        }
        if stat.st_mode & (libc::S_IWGRP | libc::S_IWOTH) != 0 && stat.st_mode & libc::S_ISVTX == 0 {
            return Err(fail(format!("{} is writable by others and not sticky", walked.display())));
        }
        Ok(())
    };
    unshared(&dir, &root)?;
    let mut walked = root.clone();
    for component in path.strip_prefix(&root).map_err(io::Error::other)?.components() {
        let std::path::Component::Normal(name) = component else {
            return Err(fail(format!("{} has a component that is no name", path.display())));
        };
        walked.push(name);
        let name = std::ffi::CString::new(name.as_bytes()).map_err(io::Error::other)?;
        let mut made = false;
        let mut next = rustix::fs::openat(&dir, &*name, flags, Mode::empty());
        if create && matches!(next, Err(rustix::io::Errno::NOENT)) {
            effect(Class::Acquisition, || format!("make directory {}", walked.display()))?;
            made = rustix::fs::mkdirat(&dir, &*name, Mode::from_raw_mode(0o700)).is_ok();
            next = rustix::fs::openat(&dir, &*name, flags, Mode::empty());
        }
        let next = next.map_err(|error| if matches!(error, rustix::io::Errno::LOOP | rustix::io::Errno::NOTDIR) {
            fail(format!("{} is no directory of its own (a symlink?)", walked.display()))
        } else { os(error) })?;
        if made {
            rustix::fs::fchmod(&next, Mode::from_raw_mode(0o700)).map_err(os)?;
        }
        unshared(&next, &walked)?;
        dir = next;
    }
    Ok(dir)
}

/// Whether the directory DIR holds nothing.
// HOST(pure, live): reads a world store's regular file or directory, never blocking on what is no file
pub fn store_dir_is_empty(dir: std::os::fd::BorrowedFd<'_>) -> io::Result<bool> {
    owner_guard("store_dir_is_empty");
    // A copy shares DIR's offset, as the stream fdopendir made of one did.
    let copy = rustix::io::fcntl_dupfd_cloexec(dir, 0).map_err(os)?;
    let mut buffer = Vec::with_capacity(8192);
    let mut entries = rustix::fs::RawDir::new(&copy, buffer.spare_capacity_mut());
    while let Some(Ok(entry)) = entries.next() {
        let name = entry.file_name().to_bytes();
        if name != b"." && name != b".." {
            return Ok(false);
        }
    }
    Ok(true)
}

/// `open_store_file` for NAME in the directory DIR: opened relative to it
/// (openat), so nothing above is resolved again.
// HOST(acquisition): opens a world store file as HOW, which may create it
pub fn open_store_file_at(dir: std::os::fd::BorrowedFd<'_>, name: &str, how: StoreOpen) -> io::Result<File> {
    owner_guard("open_store_file_at");
    use rustix::fs::OFlags;
    counted(Class::Acquisition);
    let flags = OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC | match how {
        StoreOpen::Read => OFlags::RDONLY,
        StoreOpen::Write { create: true, .. } => OFlags::WRONLY | OFlags::CREATE,
        StoreOpen::Write { create: false, .. } => OFlags::WRONLY,
        StoreOpen::New => OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL,
        StoreOpen::Append => OFlags::WRONLY | OFlags::CREATE | OFlags::APPEND,
    };
    let cname = std::ffi::CString::new(name).map_err(io::Error::other)?;
    let file = File::from(rustix::fs::openat(dir, &*cname, flags, rustix::fs::Mode::from_raw_mode(0o600)).map_err(os)?);
    regular_and_blocking(file, name, how)
}

/// FILE, once it is a regular file, with O_NONBLOCK cleared and, for a
/// truncating write, emptied.
fn regular_and_blocking(file: File, name: impl std::fmt::Display, how: StoreOpen) -> io::Result<File> {
    if !file.metadata()?.file_type().is_file() {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, format!("{name} is not a regular file")));
    }
    set_blocking(file.as_fd(), true)?;
    if let StoreOpen::Write { truncate: true, .. } = how {
        file.set_len(0)?;
    }
    Ok(file)
}

/// A world store's regular file at PATH, read whole (`open_store_file`).
// HOST(pure, live): reads a world store's regular file or directory, never blocking on what is no file
pub fn read_store_file(path: impl AsRef<Path>) -> io::Result<String> {
    owner_guard("read_store_file");
    use std::io::Read;
    let mut text = String::new();
    open_store_file(path, StoreOpen::Read)?.read_to_string(&mut text)?;
    Ok(text)
}

/// Write BYTES as the world store's regular file at PATH, made or
/// emptied first (`open_store_file`).
// HOST(acquisition): writes a whole file, creating it when absent (`write-region` to a new file)
pub fn write_store_file(path: impl AsRef<Path>, bytes: impl AsRef<[u8]>) -> io::Result<()> {
    owner_guard("write_store_file");
    use std::io::Write;
    counted(Class::Acquisition);
    open_store_file(path, StoreOpen::Write { create: true, truncate: true })?.write_all(bytes.as_ref())
}

/// kill(2): SIGNAL to PID, a process group when negative. Signal 0 asks
/// only whether PID exists and may be signalled.
// HOST(escape): a signal to a process
pub fn kill(pid: i32, signal: i32) -> io::Result<()> {
    owner_guard("kill");
    effect(Class::Escape, || format!("signal {signal} to {pid}"))?;
    sys::kill(pid, signal)
}

/// A pidfd for PID, readable once it exits.
// HOST(acquisition): a pidfd: a descriptor made
pub fn pidfd_open(pid: i32) -> Option<OwnedFd> {
    owner_guard("pidfd_open");
    effect(Class::Acquisition, || format!("pidfd {pid}")).ok()?;
    rustix::process::pidfd_open(rustix::process::Pid::from_raw(pid)?, rustix::process::PidfdFlags::empty()).ok()
}

/// A memfd holding BYTES, sealed against writing, shrinking and growing
/// once written: the backing of a large frozen region (`frozen.rs`), which
/// another process may map or read knowing the bytes cannot change.
/// Private until sent: runtime-internal (L1b §3.2), gated as a build
/// refuses it but no crossing; a send that publishes it is the escape.
// HOST(acquisition, internal): a private memfd, which leaves the process only through a frame's send
pub fn sealed_memfd(bytes: &[u8]) -> io::Result<File> {
    owner_guard("sealed_memfd");
    use rustix::fs::MemfdFlags;
    use std::io::Write;
    gate(|| "memfd".into())?;
    let mut file = File::from(rustix::fs::memfd_create(c"romacs-frozen", MemfdFlags::CLOEXEC | MemfdFlags::ALLOW_SEALING).map_err(os)?);
    file.write_all(bytes)?;
    rustix::fs::fcntl_add_seals(&file, SEALS).map_err(os)?;
    Ok(file)
}

const SEALS: rustix::fs::SealFlags = rustix::fs::SealFlags::WRITE.union(rustix::fs::SealFlags::SHRINK).union(rustix::fs::SealFlags::GROW);

/// FILE's bytes, when `sealed_memfd`'s seals are on it; a descriptor another
/// process sent is refused otherwise, since its bytes could change under
/// the reader.
// HOST(pure, live): reads a world store's regular file or directory, never blocking on what is no file
pub fn read_sealed(file: &File) -> io::Result<Vec<u8>> {
    owner_guard("read_sealed");
    use std::os::unix::fs::FileExt;
    if !rustix::fs::fcntl_get_seals(file).is_ok_and(|seals| seals.contains(SEALS)) {
        return Err(io::Error::new(io::ErrorKind::PermissionDenied, "frozen region descriptor is not sealed"));
    }
    let len = usize::try_from(file.metadata()?.len()).map_err(|_| io::Error::other("frozen region too large"))?;
    let mut bytes = vec![0; len];
    file.read_exact_at(&mut bytes, 0)?;
    Ok(bytes)
}

// File notification (`prim/leaf/inotify.rs`): GNU inotify.c's one
// instance per Emacs, whose descriptor the keyboard waits poll.

/// inotify_init1(2), close-on-exec and nonblocking.
// HOST(acquisition): a file-notify descriptor or watch
pub fn inotify_init() -> io::Result<OwnedFd> {
    owner_guard("inotify_init");
    use rustix::fs::inotify::CreateFlags;
    effect(Class::Acquisition, || "inotify".into())?;
    rustix::fs::inotify::init(CreateFlags::NONBLOCK | CreateFlags::CLOEXEC).map_err(os)
}

/// inotify_add_watch(2): PATH's watch descriptor on FD with MASK.
// HOST(acquisition): a file-notify descriptor or watch
pub fn inotify_add_watch(fd: std::os::fd::BorrowedFd<'_>, path: &CStr, mask: u32) -> io::Result<i32> {
    owner_guard("inotify_add_watch");
    effect(Class::Acquisition, || format!("inotify watch {}", path.to_string_lossy()))?;
    rustix::fs::inotify::add_watch(fd, path, rustix::fs::inotify::WatchFlags::from_bits_retain(mask)).map_err(os)
}

/// inotify_rm_watch(2).
// HOST(escape): drops a watch: no inverse
pub fn inotify_rm_watch(fd: std::os::fd::BorrowedFd<'_>, wd: i32) -> io::Result<()> {
    owner_guard("inotify_rm_watch");
    counted(Class::Escape);
    rustix::fs::inotify::remove_watch(fd, wd).map_err(os)
}

/// The `struct inotify_event' records queued on FD, as their bytes; none
/// when nothing is queued (FD is nonblocking).
// HOST(take): the queued file-notify events, nonblocking, consumed
pub fn inotify_read(fd: std::os::fd::BorrowedFd<'_>) -> io::Result<Vec<u8>> {
    owner_guard("inotify_read");
    counted(Class::Take);
    let queued = rustix::io::ioctl_fionread(fd).map_err(os)?;
    // One record at least, whatever FIONREAD said, so a read never fails
    // with EINVAL for a buffer too small for the next record.
    let mut buffer = vec![0u8; (queued as usize).max(std::mem::size_of::<libc::inotify_event>() + 256)];
    match rustix::io::read(fd, &mut buffer[..]) {
        Ok(n) => { buffer.truncate(n); Ok(buffer) }
        Err(rustix::io::Errno::AGAIN) => Ok(Vec::new()),
        Err(e) => Err(os(e)),
    }
}

// Isolates (`isolate.rs`): worker processes, their control sockets, the
// descriptors they pass, and the signals between them.

/// FD nonblocking: a worker's inherited control socket.
// HOST(escape): changes a descriptor's flags: no inverse (the closing rule)
pub fn set_nonblocking(fd: std::os::fd::BorrowedFd<'_>) -> io::Result<()> {
    owner_guard("set_nonblocking");
    counted(Class::Escape);
    set_blocking(fd, false)
}

/// FD's O_NONBLOCK cleared (BLOCKING) or set, its other status flags kept.
fn set_blocking(fd: std::os::fd::BorrowedFd<'_>, blocking: bool) -> io::Result<()> {
    use rustix::fs::OFlags;
    let flags = rustix::fs::fcntl_getfl(fd).map_err(os)?;
    let flags = if blocking { flags.difference(OFlags::NONBLOCK) } else { flags.union(OFlags::NONBLOCK) };
    rustix::fs::fcntl_setfl(fd, flags).map_err(os)
}

/// A connected pair of close-on-exec, nonblocking `SOCK_SEQPACKET` sockets:
/// one packet per `send_packet`, received whole or not at all; a full
/// buffer makes a send fail with `WouldBlock` rather than wait.
// HOST(acquisition): a pipe, socket pair, eventfd or pty: a descriptor made
pub fn socketpair() -> io::Result<(OwnedFd, OwnedFd)> {
    owner_guard("socketpair");
    use rustix::net::{AddressFamily, SocketFlags, SocketType};
    effect(Class::Acquisition, || "socketpair".into())?;
    rustix::net::socketpair(AddressFamily::UNIX, SocketType::SEQPACKET, SocketFlags::CLOEXEC | SocketFlags::NONBLOCK, None).map_err(os)
}

/// BYTES as one packet on SOCKET, with FD passed beside it (`SCM_RIGHTS`);
/// `WouldBlock` when the peer's buffer is full (a bounded queue).
// HOST(escape): a packet to an isolate worker: a send
pub fn send_packet(socket: std::os::fd::BorrowedFd<'_>, bytes: &[u8], fd: Option<std::os::fd::BorrowedFd<'_>>) -> io::Result<()> {
    owner_guard("send_packet");
    effect(Class::Escape, || "sendmsg".into())?;
    sendmsg_packet(socket, bytes, fd)
}

/// BYTES as one packet on SOCKET, the owner's channel to its master: a
/// ping or a pong. Runtime-internal (L1b §3.2): gated as `send_packet`
/// is, but no crossing and no segment.
///
/// # Errors
/// As `send_packet`'s.
// HOST(escape, internal): the owner's channel to its master, which L1b §3.2 lists as runtime-internal
pub fn send_control(socket: std::os::fd::BorrowedFd<'_>, bytes: &[u8]) -> io::Result<()> {
    owner_guard("send_control");
    gate(|| "sendmsg".into())?;
    sendmsg_packet(socket, bytes, None)
}

/// `send_packet`'s and `send_control`'s sendmsg, which each gates as its class needs.
fn sendmsg_packet(socket: std::os::fd::BorrowedFd<'_>, bytes: &[u8], fd: Option<std::os::fd::BorrowedFd<'_>>) -> io::Result<()> {
    use rustix::net::{SendAncillaryBuffer, SendAncillaryMessage, SendFlags};
    let fds = fd.as_slice();
    let mut space = [std::mem::MaybeUninit::uninit(); rustix::cmsg_space!(ScmRights(1))];
    let mut control = SendAncillaryBuffer::new(&mut space);
    if !fds.is_empty() {
        control.push(SendAncillaryMessage::ScmRights(fds));
    }
    loop {
        match rustix::net::sendmsg(socket, &[io::IoSlice::new(bytes)], &mut control, SendFlags::NOSIGNAL) {
            Ok(_) => return Ok(()),
            Err(rustix::io::Errno::INTR) => {}
            Err(error) => return Err(os(error)),
        }
    }
}

/// One packet from SOCKET, up to CAPACITY bytes, with the descriptors passed
/// beside it (close-on-exec); None once the peer has closed. A packet the
/// buffer cannot hold whole is an error, never a prefix.
// HOST(block): one packet, consumed; an inherited socket whose O_NONBLOCK could not be set can wait
// (rule 2); on socketpair's nonblocking sockets it never does: a take. SCM_RIGHTS fds are part of it
pub fn recv_packet(socket: std::os::fd::BorrowedFd<'_>, capacity: usize) -> io::Result<Option<(Vec<u8>, Vec<OwnedFd>)>> {
    owner_guard("recv_packet");
    use rustix::net::{RecvAncillaryBuffer, RecvAncillaryMessage, RecvFlags, ReturnFlags};
    counted(Class::Block);
    let mut bytes = vec![0u8; capacity];
    let mut space = [std::mem::MaybeUninit::uninit(); rustix::cmsg_space!(ScmRights(8))];
    let mut control = RecvAncillaryBuffer::new(&mut space);
    let received = loop {
        match rustix::net::recvmsg(socket, &mut [io::IoSliceMut::new(&mut bytes)], &mut control, RecvFlags::CMSG_CLOEXEC) {
            Ok(received) => break received,
            Err(rustix::io::Errno::INTR) => {}
            Err(error) => return Err(os(error)),
        }
    };
    let fds: Vec<OwnedFd> = control.drain().flat_map(|message| match message {
        RecvAncillaryMessage::ScmRights(fds) => fds.collect(),
        _ => Vec::new(),
    }).collect();
    if received.bytes == 0 && fds.is_empty() { return Ok(None); }
    if received.flags.contains(ReturnFlags::TRUNC) {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "isolate packet larger than its buffer"));
    }
    bytes.truncate(received.bytes);
    Ok(Some((bytes, fds)))
}

/// `PIDFD_SIGNAL_PROCESS_GROUP` (linux/pidfd.h, Linux 6.9): SIGNAL goes to
/// the process group of the process PIDFD names.
const PIDFD_SIGNAL_PROCESS_GROUP: libc::c_uint = 1 << 2;

/// SIGNAL through PIDFD, to the process or, with GROUP, to its whole
/// process group (Linux 6.9 and later; `EINVAL` before). A pidfd names one
/// process for good, so this never reaches a reused pid: a reaped process
/// gives `ESRCH`, while its group, still alive without it, is signalled.
// HOST(escape): a signal to a process
pub fn pidfd_send_signal(pidfd: std::os::fd::BorrowedFd<'_>, signal: i32, group: bool) -> io::Result<()> {
    owner_guard("pidfd_send_signal");
    effect(Class::Escape, || format!("pidfd signal {signal}"))?;
    sys::pidfd_send_signal(pidfd, signal, if group { PIDFD_SIGNAL_PROCESS_GROUP } else { 0 })
}

/// prctl(PR_SET_PDEATHSIG): SIGNAL once the thread that made this process
/// exits. The caller checks `parent_pid` after, for a parent gone before.
// HOST(escape): sets the kernel's death signal: a process attribute the host keeps
pub fn set_parent_death_signal(signal: i32) -> io::Result<()> {
    owner_guard("set_parent_death_signal");
    effect(Class::Escape, || "pdeathsig".into())?;
    let signal = rustix::process::Signal::from_named_raw(signal).ok_or_else(|| io::Error::from_raw_os_error(libc::EINVAL))?;
    rustix::process::set_parent_process_death_signal(Some(signal)).map_err(os)
}

// HOST(pure, live): a process, user or system query
pub fn parent_pid() -> i32 {
    owner_guard("parent_pid");
    if building() {
        p_read(Fact::Pid, "ppid".into());
        return 0;
    }
    crate::flight::value("ppid", || std::os::unix::process::parent_id() as i32)
}

/// The worker's end of an isolate's signals: SIGUSR1 notes an interrupt for
/// the engine's safepoints, SIGTERM a termination for its loop. Either
/// also writes a byte to the wake pipe, which the worker's isolate wait
/// polls: the signal may land on any of the process's threads (the main
/// one waits in a join), so only the pipe reliably ends a blocked wait.
static INTERRUPT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static TERMINATE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// Seconds a worker has to end after its first SIGTERM, or 0: no limit
/// (`limit_termination`).
static TERMINATE_LIMIT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
/// The wake pipe's read and write ends, or -1.
static WAKE_READ: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(-1);
static WAKE_WRITE: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(-1);

fn wake_isolate_wait() {
    let fd = WAKE_WRITE.load(std::sync::atomic::Ordering::SeqCst);
    // Async-signal-safe; a full pipe already wakes the wait.
    if fd >= 0 { sys::wake(fd); }
}
extern "C" fn note_interrupt(_: libc::c_int) {
    INTERRUPT.store(true, std::sync::atomic::Ordering::SeqCst);
    wake_isolate_wait();
}
extern "C" fn note_terminate(_: libc::c_int) {
    use std::sync::atomic::Ordering;
    let first = !TERMINATE.swap(true, Ordering::SeqCst);
    // alarm(2) is async-signal-safe; SIGALRM's default action ends the
    // process, whatever it is blocked in.
    let seconds = TERMINATE_LIMIT.load(Ordering::SeqCst);
    if first && seconds > 0 { sys::alarm(seconds); }
    wake_isolate_wait();
}

/// The read end of the wake pipe, once `catch_isolate_signals' made it.
// HOST(pure, internal-skipped): the wake pipe's descriptor number
pub fn isolate_wake_fd() -> Option<std::os::fd::RawFd> {
    if owner_skips() { return None; }
    let fd = WAKE_READ.load(std::sync::atomic::Ordering::SeqCst);
    (fd >= 0).then_some(fd)
}
/// Empty the wake pipe: the flags, not the bytes, say what happened.
// HOST(take): empties the wake pipe: consumed host input
pub fn drain_isolate_wake() {
    owner_guard("drain_isolate_wake");
    counted(Class::Take);
    if let Some(fd) = isolate_wake_fd() {
        sys::drain(fd);
    }
}

/// For `romacs--test-block' alone (prims/block_test_hooks.rs): write the
/// file READY, then sleep SECONDS polling nothing, std's sleep retrying a
/// signal's EINTR, so no signal ends the wait. Test builds only.
// HOST(acquisition): the test hook that blocks, but first makes the file READY (acquisition comes first)
#[cfg(any(test, feature = "test-hooks"))]
pub fn test_block(ready: &Path, seconds: u64) -> io::Result<()> {
    owner_guard("test_block");
    counted(Class::Acquisition);
    std::fs::write(ready, b"")?;
    std::thread::sleep(std::time::Duration::from_secs(seconds));
    Ok(())
}

/// A worker ends within SECONDS of its first SIGTERM: a termination is a
/// flag its loop reads, which a worker blocked inside a primitive never
/// does, and with its spawner gone nothing else would end it.
// HOST(pure, internal): a process-wide flag of this process: no host access
pub fn limit_termination(seconds: u32) {
    TERMINATE_LIMIT.store(seconds, std::sync::atomic::Ordering::SeqCst);
}

// HOST(acquisition): installs the SIGUSR1 and SIGTERM handlers and makes the wake pipe
pub fn catch_isolate_signals() -> io::Result<()> {
    owner_guard("catch_isolate_signals");
    if WAKE_READ.load(std::sync::atomic::Ordering::SeqCst) < 0 {
        use rustix::pipe::PipeFlags;
        use std::os::fd::IntoRawFd;
        effect(Class::Acquisition, || "isolate wake pipe".into())?;
        let (read, write) = rustix::pipe::pipe_with(PipeFlags::CLOEXEC | PipeFlags::NONBLOCK).map_err(os)?;
        // For the process's life: a handler may write to it at any time.
        WAKE_WRITE.store(write.into_raw_fd(), std::sync::atomic::Ordering::SeqCst);
        WAKE_READ.store(read.into_raw_fd(), std::sync::atomic::Ordering::SeqCst);
    }
    for (signal, handler) in [(libc::SIGUSR1, note_interrupt as extern "C" fn(libc::c_int)), (libc::SIGTERM, note_terminate)] {
        effect(Class::Acquisition, || format!("handle signal {signal}"))?;
        sys::catch_signal(signal, handler, 0)?;
    }
    Ok(())
}

/// An interrupt or a termination was signalled and not yet taken: two
/// relaxed loads, for the engine's safepoints.
// HOST(pure, internal-skipped): looks at a signal flag, takes nothing
#[inline(always)]
pub fn interrupt_pending() -> bool {
    if owner_skips() { return false; }
    INTERRUPT.load(std::sync::atomic::Ordering::Relaxed) || TERMINATE.load(std::sync::atomic::Ordering::Relaxed)
}
/// What the engine's safepoints poll: an interrupt or termination, or a
/// user signal that arrived since one last looked, which may be a debug
/// event (`Vm::take_debug_event'). Three relaxed loads.
// HOST(pure, internal-skipped): looks at a signal flag, takes nothing
#[inline(always)]
pub fn safepoint_pending() -> bool {
    if owner_skips() { return false; }
    interrupt_pending() || USER_SIGNAL_ARRIVED.load(std::sync::atomic::Ordering::Relaxed)
}
/// keyboard.c handle_user_signal: SIGUSR1 and SIGUSR2 are input, counted
/// here until read as `sigusr1' and `sigusr2' events, never the end of the
/// process. An isolate worker gives SIGUSR1 its own meaning afterwards
/// (`catch_isolate_signals').
static USER_SIGNALS: [std::sync::atomic::AtomicU32; 2] =
    [std::sync::atomic::AtomicU32::new(0), std::sync::atomic::AtomicU32::new(0)];
/// In the order store_user_signal_events reads them: GNU's list holds
/// SIGUSR2 first, the one registered last.
const USER_SIGNAL_EVENTS: [(libc::c_int, &str); 2] = [(libc::SIGUSR2, "sigusr2"), (libc::SIGUSR1, "sigusr1")];
/// A user signal arrived since a safepoint last looked: it may name
/// `debug-on-event', which GNU's handler acts on at once
/// (`Vm::take_debug_event').
static USER_SIGNAL_ARRIVED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
extern "C" fn note_user_signal(signal: libc::c_int) {
    use std::sync::atomic::Ordering;
    let index = usize::from(signal == libc::SIGUSR1);
    USER_SIGNALS[index].fetch_add(1, Ordering::SeqCst);
    USER_SIGNAL_ARRIVED.store(true, Ordering::SeqCst);
    // SIGUSR2 also asks for a snapshot, which `debug-on-event' leaves alone.
    if signal == libc::SIGUSR2 && INSPECT_ENABLED.load(Ordering::SeqCst) {
        INSPECT_REQUESTED.fetch_add(1, Ordering::SeqCst);
    }
    // A waiting session wakes to read it, as GNU's select returns on a
    // signal; write(2) is async-signal-safe, and the end is non-blocking.
    let fd = TERMINATION_PIPE.load(Ordering::SeqCst);
    if fd >= 0 { sys::wake(fd); }
}
/// Forget that a user signal arrived: the safepoints stop asking.
// HOST(pure, internal-skipped): clears a flag of this process: no host access
pub fn clear_user_signal_arrival() {
    if owner_skips() { return; }
    USER_SIGNAL_ARRIVED.store(false, std::sync::atomic::Ordering::SeqCst);
}
/// The user signal events, in USER_SIGNAL_EVENTS's order: bit I of a mask
/// is the Ith.
pub const USER_SIGNAL_NAMES: [&str; 2] = [USER_SIGNAL_EVENTS[0].1, USER_SIGNAL_EVENTS[1].1];
/// Whether a user signal of MASK is pending: one relaxed load each, for a
/// native probe (a search, a process wait) to stop for a debug event.
// HOST(pure, internal-skipped): looks at a signal flag, takes nothing
#[inline]
pub fn user_signal_waiting(mask: u8) -> bool {
    if owner_skips() { return false; }
    USER_SIGNALS.iter().enumerate().any(|(i, count)| mask & 1 << i != 0 && count.load(std::sync::atomic::Ordering::Relaxed) != 0)
}
/// Take one pending user signal of each event in MASK: whether any was.
// HOST(take): takes a signal the host delivered: consumed, nonblocking
pub fn take_user_signals(mask: u8) -> bool {
    owner_guard("take_user_signals");
    counted(Class::Take);
    USER_SIGNALS.iter().enumerate().filter(|&(i, count)| {
        mask & 1 << i != 0 && count.fetch_update(std::sync::atomic::Ordering::SeqCst, std::sync::atomic::Ordering::SeqCst, |n| n.checked_sub(1)).is_ok()
    }).count() != 0
}
// HOST(acquisition): installs the SIGUSR1 and SIGUSR2 handlers
pub fn catch_user_signals() -> io::Result<()> {
    owner_guard("catch_user_signals");
    counted(Class::Acquisition);
    for (signal, _) in USER_SIGNAL_EVENTS {
        sys::catch_signal(signal, note_user_signal, libc::SA_RESTART)?;
    }
    Ok(())
}
/// A pending user signal's event, SIGUSR2's first, taking it.
// HOST(take): takes a signal the host delivered: consumed, nonblocking
pub fn take_user_signal() -> Option<&'static str> {
    owner_guard("take_user_signal");
    counted(Class::Take);
    USER_SIGNALS.iter().zip(USER_SIGNAL_EVENTS).find_map(|(count, (_, event))| {
        count.fetch_update(std::sync::atomic::Ordering::SeqCst, std::sync::atomic::Ordering::SeqCst, |n| n.checked_sub(1))
            .ok().map(|_| event)
    })
}

/// Take the pending interrupt, if any.
// HOST(take): takes a signal the host delivered: consumed, nonblocking
pub fn take_interrupt() -> bool {
    owner_guard("take_interrupt");
    counted(Class::Take);
    INTERRUPT.swap(false, std::sync::atomic::Ordering::SeqCst)
}
// HOST(pure, internal-skipped): looks at a signal flag, takes nothing
pub fn terminate_pending() -> bool {
    if owner_skips() { return false; }
    TERMINATE.load(std::sync::atomic::Ordering::SeqCst)
}
/// A termination's one `quit`: true the first time after SIGTERM, so the
/// engine leaves the Lisp it runs once and the worker's loop can end.
static TERMINATE_QUIT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
// HOST(take): takes a signal the host delivered: consumed, nonblocking
pub fn take_terminate_quit() -> bool {
    owner_guard("take_terminate_quit");
    counted(Class::Take);
    TERMINATE.load(std::sync::atomic::Ordering::SeqCst) && !TERMINATE_QUIT.swap(true, std::sync::atomic::Ordering::SeqCst)
}

/// A worker process: PROGRAM with ARGS after `--isolate 0`, SOCKET as its
/// standard input, this process's stderr. Its standard output is null: a
/// worker's Lisp is batch, but the output it would write (`ding''s BEL,
/// `princ' to t) is no one's, and this process's may be a session's log.
/// Its pid; the caller reaps.
/// Spawned, never forked, as a world builder is (`World::start_builder`):
/// no pre_exec, so no driver's atfork handler runs.
// HOST(acquisition): starts a child process (a spawn)
pub fn spawn_isolate(program: &Path, args: &[OsString], socket: OwnedFd) -> io::Result<i32> {
    owner_guard("spawn_isolate");
    counted(Class::Acquisition);
    let mut command = command(program)?;
    command.arg("--isolate").arg("0").args(args).stdin(socket).stdout(std::process::Stdio::null());
    Ok(command.spawn()?.id() as i32)
}

/// End this process now with CODE: no destructor, atexit handler or
/// buffered output of it runs, so a forked child leaves nothing it shares
/// with its parent flushed twice.
// HOST(escape): ends the process: its parent sees it
pub fn exit_at_once(code: i32) -> ! {
    owner_guard("exit_at_once");
    counted(Class::Escape);
    sys::exit_at_once(code)
}

/// This process was forked from a zygote (`fork_isolate`).
static FORKED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The threads of this process other than its main thread and the
/// caller (/proc/self/task): those a fork from the caller would lose.
// HOST(pure, live): reads /proc/self/task
pub fn other_threads() -> io::Result<Vec<i32>> {
    owner_guard("other_threads");
    let (main, caller) = (std::process::id() as i32, rustix::thread::gettid().as_raw_nonzero().get());
    let mut others = Vec::new();
    for entry in std::fs::read_dir("/proc/self/task")? {
        let tid = entry?.file_name().to_string_lossy().parse::<i32>().map_err(io::Error::other)?;
        if tid != main && tid != caller { others.push(tid); }
    }
    Ok(others)
}

/// fork(2) from a zygote isolate, which checked that no thread but the
/// caller and its parked main thread exists (`other_threads`): 0 in the child, whose one
/// thread is the caller, else the child's pid. The child resets what is
/// its own with `forked_child_reset`.
// HOST(acquisition): starts a child process (a spawn)
pub fn fork_isolate() -> io::Result<i32> {
    owner_guard("fork_isolate");
    counted(Class::Acquisition);
    // Every signal is blocked across the fork: the parent puts its mask back
    // at once, the child only at the end of `forked_child_reset`, so a signal
    // sent the child meanwhile (its spawner's held SIGTERM, at the fork
    // report) waits in the kernel instead of being cleared with the zygote's.
    let saved = sys::block_signals();
    let pid = fork();
    match pid {
        Ok(0) => {
            FORKED.store(true, std::sync::atomic::Ordering::SeqCst);
            *FORK_MASK.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(saved);
        }
        _ => sys::restore_signals(&saved),
    }
    pid
}

/// In a child `fork_isolate` made: the signal mask to put back once its
/// reset is done. Only the forking thread touches it, the child's only one.
static FORK_MASK: std::sync::Mutex<Option<sys::SignalMask>> = std::sync::Mutex::new(None);

/// The signal mask a forked child puts back when its reset ends, however
/// it ends (`forked_child_reset`).
struct RestoreForkMask(Option<sys::SignalMask>);

impl Drop for RestoreForkMask {
    // HOST(pure, internal): this thread's own signal mask, which no other party observes, put back
    fn drop(&mut self) {
        if let Some(mask) = self.0.take() { sys::restore_signals(&mask); }
    }
}

/// fork(2) from a process whose other threads run on (a mark twin's,
/// `twin.rs`): 0 in the child, else the child's pid. The child has the
/// caller's thread alone, so a lock another thread held stays held in it:
/// the allocator's is held across the fork (`arena::across_fork`), and the
/// child takes no other lock and ends with `exit_at_once`. It reads only
/// what the forking thread itself wrote, which is what lets the fork be a
/// lazy one where the heap is in a file (`romacs_allocator::file_heap`). It
/// dies with the forking thread, even one that ends without unwinding
/// (`_exit`), and ends at once if that thread was gone before it could ask.
// HOST(acquisition): starts a child process (a spawn)
pub(crate) fn fork_threaded() -> io::Result<i32> {
    owner_guard("fork_threaded");
    counted(Class::Acquisition);
    let parent = std::process::id();
    let pid = crate::world::arena::across_fork(|| romacs_allocator::file_heap::lazily(fork))?;
    if pid == 0 && (set_parent_death_signal(libc::SIGKILL).is_err() || std::os::unix::process::parent_id() != parent) {
        exit_at_once(0);
    }
    Ok(pid)
}

fn fork() -> io::Result<i32> {
    effect(Class::Acquisition, || "fork".into())?;
    sys::fork()
}

/// Whether this process is a child forked from a zygote: it ends with
/// `exit`, since no main thread is left to return to.
// HOST(pure, live): a process, user or system query
pub fn forked_child() -> bool {
    owner_guard("forked_child");
    FORKED.load(std::sync::atomic::Ordering::SeqCst)
}

/// In a child just forked from ZYGOTE: its process name, no signal noted
/// yet, a wake pipe of its own (the zygote's would wake both), SIGTERM
/// once the zygote is gone (fork clears it), and its own instruction
/// counter (the inherited one counts the zygote's thread).
// HOST(acquisition): in a forked child: its own wake pipe and handlers, then its name and death signal
pub fn forked_child_reset(zygote: i32) -> io::Result<()> {
    owner_guard("forked_child_reset");
    use std::sync::atomic::Ordering;
    counted(Class::Acquisition);
    // What was sent the child since the fork is its own: delivered once the
    // reset is done, however it ends.
    let _restore = RestoreForkMask(FORK_MASK.lock().unwrap_or_else(std::sync::PoisonError::into_inner).take());
    set_process_name("romacs-worker")?;
    // Every signal the zygote had pending is the zygote's, not the child's:
    // its quits, its termination, its user signals (input the zygote never
    // read), and an inspection asked of it.
    INTERRUPT.store(false, Ordering::SeqCst);
    TERMINATE.store(false, Ordering::SeqCst);
    TERMINATE_QUIT.store(false, Ordering::SeqCst);
    TERMINATION.store(0, Ordering::SeqCst);
    for count in &USER_SIGNALS { count.store(0, Ordering::SeqCst); }
    USER_SIGNAL_ARRIVED.store(false, Ordering::SeqCst);
    inspect_forget_inherited();
    for end in [WAKE_READ.swap(-1, Ordering::SeqCst), WAKE_WRITE.swap(-1, Ordering::SeqCst)] {
        if end >= 0 { let _ = sys::close(end); }
    }
    catch_isolate_signals()?;
    INSTRUCTION_COUNTER.with(|counter| counter.replace(None));
    set_parent_death_signal(libc::SIGTERM)?;
    if parent_pid() != zygote {
        return Err(io::Error::other(format!("zygote {zygote} is gone")));
    }
    Ok(())
}

/// The calling thread's id.
// HOST(pure, live): a process, user or system query
pub fn thread_id() -> i32 {
    owner_guard("thread_id");
    crate::flight::value("tid", || rustix::thread::gettid().as_raw_nonzero().get())
}

/// The processors thread TID may run on: how many, and a digest of which;
/// None once it is gone.
// HOST(pure, live): a process, user or system query
pub fn thread_affinity(tid: i32) -> Option<(u32, u64)> {
    owner_guard("thread_affinity");
    use std::hash::{Hash, Hasher};
    let cpus = rustix::thread::sched_getaffinity(rustix::process::Pid::from_raw(tid)).ok()?;
    let (mut count, mut digest) = (0, std::collections::hash_map::DefaultHasher::new());
    for cpu in 0..rustix::thread::CpuSet::MAX_CPU {
        let set = cpus.is_set(cpu);
        count += u32::from(set);
        set.hash(&mut digest);
    }
    Some((count, digest.finish()))
}

/// PID's proportional set size, in kilobytes (/proc/PID/smaps_rollup);
/// None once it is gone.
// HOST(pure, live): a process, user or system query
pub fn process_pss(pid: i32) -> Option<u64> {
    owner_guard("process_pss");
    let rollup = std::fs::read_to_string(format!("/proc/{pid}/smaps_rollup")).ok()?;
    rollup.lines().find_map(|line| line.strip_prefix("Pss:")?.split_whitespace().next()?.parse().ok())
}

/// Wait at GATE, a pipe's read end, until one byte arrives (true) or the
/// write end closes unwritten (false); a termination ends the wait too.
// HOST(escape): waits for the gate's byte, then closes its read end, which a later write sees as
// EPIPE (rule 1: escape first)
pub fn await_gate(gate: OwnedFd) -> bool {
    owner_guard("await_gate");
    counted(Class::Escape);
    let mut byte = [0u8];
    loop {
        match rustix::io::read(&gate, &mut byte) {
            Ok(1) => return true,
            Err(rustix::io::Errno::INTR) if !terminate_pending() => {}
            _ => return false,
        }
    }
}

/// Open GATE, the write end `await_gate` waits on: one byte, then closed.
// HOST(escape): writes the gate's byte, waking the process that waits
pub fn open_gate(gate: OwnedFd) -> io::Result<()> {
    owner_guard("open_gate");
    effect(Class::Escape, || "gate".into())?;
    rustix::io::write(&gate, &[1u8]).map(drop).map_err(os)
}

/// The process umask, from /proc/self/status (GNU reads it once at
/// startup, fileio.c realmask). Checked by a flight as the mask alone:
/// the rest of the file (the pid, memory counters) is this process's.
// HOST(pure, live): a process, user or system query
pub fn umask() -> io::Result<u32> {
    owner_guard("umask");
    let status = crate::flight::without(|| read_to_string("/proc/self/status"))?;
    let mask = status.lines().find_map(|line| line.strip_prefix("Umask:")).and_then(|mask| u32::from_str_radix(mask.trim(), 8).ok())
        .ok_or_else(|| io::Error::other("no Umask in /proc/self/status"));
    crate::flight::checked("umask", String::new, || mask, |r| crate::flight::outcome(r, |&m| u64::from(m)))
}

/// Name this process NAME (the kernel keeps 15 bytes): its thread-group
/// leader's name, the one `ps` and `pgrep` show, from any of its threads.
// HOST(escape): a name `ps` shows: others observe it
pub fn set_process_name(name: &str) -> io::Result<()> {
    owner_guard("set_process_name");
    effect(Class::Escape, || "process-name".into())?;
    std::fs::write("/proc/self/comm", name)
}

/// `emacs_pipe`: a close-on-exec pipe (read end, write end).
// HOST(acquisition): a pipe, socket pair, eventfd or pty: a descriptor made
pub fn pipe() -> io::Result<(OwnedFd, OwnedFd)> {
    owner_guard("pipe");
    effect(Class::Acquisition, || "pipe".into())?;
    rustix::pipe::pipe_with(rustix::pipe::PipeFlags::CLOEXEC).map_err(os)
}

/// The SIGTERM or SIGHUP noted and not yet taken, else 0.
static TERMINATION: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(0);
/// The write end of the pipe the termination and user-signal handlers wake
/// `catch_termination_signals''s thread with.
static TERMINATION_PIPE: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(-1);

extern "C" fn note_termination(signal: libc::c_int) {
    use std::sync::atomic::Ordering;
    TERMINATION.store(signal, Ordering::SeqCst);
    let fd = TERMINATION_PIPE.load(Ordering::SeqCst);
    // Only async-signal-safe calls here: the store and write(2).
    if fd >= 0 { sys::wake(fd); }
}

/// sysdep.c init_signals's SIGTERM and SIGHUP, for an embedder that ends
/// its session as emacs.c terminate_due_to_signal does, with `kill-emacs':
/// the handler notes the signal and a thread of its own calls WAKE, which
/// a handler may not. `termination_signal' takes it.
// HOST(acquisition): a wake pipe, its reader thread and the SIGTERM and SIGHUP handlers
pub fn catch_termination_signals(wake: std::sync::Arc<dyn Fn() + Send + Sync>) -> io::Result<()> {
    owner_guard("catch_termination_signals");
    use std::os::fd::IntoRawFd;
    let (reader, writer) = pipe()?;
    // The handlers never block: a full pipe already holds a wake. A new
    // pipe's end has no other status flag to keep.
    rustix::fs::fcntl_setfl(&writer, rustix::fs::OFlags::NONBLOCK).map_err(os)?;
    TERMINATION_PIPE.store(writer.into_raw_fd(), std::sync::atomic::Ordering::SeqCst);
    std::thread::Builder::new().name("romacs-signals".into()).spawn(move || {
        let mut byte = [0u8];
        while rustix::io::read(&reader, &mut byte) == Ok(1) {
            wake();
        }
    })?;
    for signal in [libc::SIGTERM, libc::SIGHUP] {
        effect(Class::Acquisition, || format!("handle signal {signal}"))?;
        sys::catch_signal(signal, note_termination, libc::SA_RESTART)?;
    }
    Ok(())
}

/// profiler.c's SIGPROF timer, as a thread that only counts: every
/// INTERVAL nanoseconds it looks at the calling thread, and when that
/// thread is running, adds one to TICKS. A late wake samples once: the
/// thread's state over the intervals it missed is unknown. The evaluator
/// takes them at its next call boundary, a moment later, under the stack
/// that was running. A sample is never counted for a thread that waits,
/// so like GNU's CLOCK_THREAD_CPUTIME_ID timer the samples measure the
/// thread's CPU time, and no wait is charged with work done before it.
/// Running means on a CPU: the thread's CPU clock advances between two
/// reads. Its scheduler state would not do, since `R' also holds while a
/// woken thread waits for a CPU, and on a loaded host that wait follows
/// every sleep. (A thread CPU-time timer itself
/// is not used: under a zero RLIMIT_RTTIME hard limit Linux kills a
/// thread whose CPU timer fires.) Dropping the sender ends the thread.
// HOST(acquisition): a sampler thread with its clock and /proc descriptors, in place of a signal timer
pub fn cpu_sampler(interval: u64, ticks: std::sync::Arc<std::sync::atomic::AtomicU64>) -> io::Result<std::sync::mpsc::Sender<()>> {
    owner_guard("cpu_sampler");
    effect(Class::Acquisition, || "cpu profiler sampler".into())?;
    let clock = sys::ThreadCpuClock::of_this_thread()?;
    let cpu_time = move || clock.now();
    // A thread allowed only one CPU shares it with the sampler, which
    // never sees it there: for it, runnable has to stand for running.
    // Read once: an affinity changed later takes a profiler restart.
    let alone = rustix::thread::sched_getaffinity(None).map_err(os)?.count() == 1;
    let stat = File::open("/proc/thread-self/stat")?;
    // stat's third field, after the parenthesized command name.
    let runnable = move || {
        use std::os::unix::fs::FileExt;
        let mut text = [0u8; 512];
        let n = stat.read_at(&mut text, 0).ok()?;
        let close = text[..n].iter().rposition(|&b| b == b')')?;
        Some(text.get(close + 2) == Some(&b'R'))
    };
    // A clock read is a system call, so a thread on a CPU has run between
    // two of them; a waiting one has not.
    let running = move || Some(cpu_time()? < cpu_time()? || alone && runnable()?);
    running().ok_or_else(|| io::Error::other("unreadable thread CPU clock"))?;
    let (stop, stopped) = std::sync::mpsc::channel::<()>();
    let period = std::time::Duration::from_nanos(interval.max(100_000));
    std::thread::Builder::new().name("romacs-profiler".into()).stack_size(64 * 1024).spawn(move || {
        let mut due = Instant::now() + period;
        loop {
            match stopped.recv_timeout(due.saturating_duration_since(Instant::now())) {
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
                _ => break,
            }
            due = next_sample(due, Instant::now(), period);
            // The profiled thread is gone: its clock no longer reads.
            let Some(running) = running() else { break };
            if running {
                ticks.fetch_add((period.as_nanos() as u64 / interval).max(1), std::sync::atomic::Ordering::Relaxed);
            }
        }
    })?;
    Ok(stop)
}

/// The first sampling deadline after NOW, on DUE's period: a late wake
/// skips the deadlines it missed.
fn next_sample(due: Instant, now: Instant, period: std::time::Duration) -> Instant {
    let into = now.saturating_duration_since(due).as_nanos() % period.as_nanos();
    now.max(due) + period - std::time::Duration::from_nanos(into as u64)
}

/// The termination signal `catch_termination_signals' noted since the
/// last call, taken; `pending' only looks.
// HOST(take): takes a signal the host delivered: consumed, nonblocking
pub fn termination_signal(pending: bool) -> Option<i32> {
    owner_guard("termination_signal");
    use std::sync::atomic::Ordering;
    counted(Class::Take);
    let signal = if pending { TERMINATION.load(Ordering::SeqCst) } else { TERMINATION.swap(0, Ordering::SeqCst) };
    (signal != 0).then_some(signal)
}

static MESSAGES_TO_STDERR: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

/// Whether `message' also writes to stderr while `noninteractive' is nil.
/// GNU's xdisp.c message_to_stderr writes only in batch; a bare VM's tools
/// and test runners report through stderr, so that is the default, and an
/// interactive embedder (the GUI) turns it off: its echo area is no log.
// HOST(pure, internal): a process-wide flag of this process: no host access
pub fn set_messages_to_stderr(on: bool) {
    MESSAGES_TO_STDERR.store(on, std::sync::atomic::Ordering::Relaxed);
}

// HOST(pure, live): a process, user or system query
pub fn messages_to_stderr() -> bool {
    owner_guard("messages_to_stderr");
    MESSAGES_TO_STDERR.load(std::sync::atomic::Ordering::Relaxed)
}

/// uname's release (editfns.c init_editfns).
// HOST(pure, live): a process, user or system query
pub fn os_release() -> String {
    owner_guard("os_release");
    rustix::system::uname().release().to_string_lossy().into_owned()
}

/// sysconf (_SC_ARG_MAX) / 4, GNU's crude bytes to characters (callproc.c:2249).
// HOST(pure, live): a process, user or system query
pub fn command_line_max() -> i64 {
    owner_guard("command_line_max");
    match sys::sysconf(libc::_SC_ARG_MAX) { n if n > 0 => n as i64 / 4, _ => 4096 }
}

/// The server this process is, as GNU's `--fg-daemon=NAME' is a daemon
/// (emacs.c daemon_type, `IS_DAEMON'): set once, at the command line,
/// for the whole process.
static DAEMON: std::sync::OnceLock<String> = std::sync::OnceLock::new();

// HOST(pure, internal): a process-wide flag of this process: no host access
pub fn set_daemon(name: &str) {
    let _ = DAEMON.set(name.to_owned());
}

/// The name `daemonp' answers, while this process is a server.
// HOST(pure, live): a process, user or system query
pub fn daemon() -> Option<&'static str> {
    owner_guard("daemon");
    DAEMON.get().map(String::as_str)
}

/// A close-on-exec, nonblocking eventfd: a wakeup counter no file names.
// HOST(acquisition): a pipe, socket pair, eventfd or pty: a descriptor made
pub fn eventfd() -> io::Result<OwnedFd> {
    owner_guard("eventfd");
    use rustix::event::EventfdFlags;
    effect(Class::Acquisition, || "eventfd".into())?;
    rustix::event::eventfd(0, EventfdFlags::CLOEXEC | EventfdFlags::NONBLOCK).map_err(os)
}

/// allocate_pty with posix_openpt: the master and the slave's name.
// HOST(acquisition): a pipe, socket pair, eventfd or pty: a descriptor made
pub fn allocate_pty() -> io::Result<(OwnedFd, Vec<u8>)> {
    owner_guard("allocate_pty");
    use rustix::pty::OpenptFlags;
    effect(Class::Acquisition, || "pty".into())?;
    let master = rustix::pty::openpt(OpenptFlags::RDWR | OpenptFlags::NOCTTY | OpenptFlags::CLOEXEC).map_err(os)?;
    rustix::pty::grantpt(&master).and_then(|()| rustix::pty::unlockpt(&master)).map_err(os)?;
    let name = rustix::pty::ptsname(&master, Vec::with_capacity(64)).map_err(os)?;
    Ok((master, name.into_bytes()))
}

/// The pty slave NAME, opened without becoming the controlling terminal.
// HOST(acquisition): a pipe, socket pair, eventfd or pty: a descriptor made
pub fn open_tty(name: &[u8]) -> io::Result<OwnedFd> {
    owner_guard("open_tty");
    effect(Class::Acquisition, || format!("terminal {}", String::from_utf8_lossy(name)))?;
    use rustix::fs::OFlags;
    let path = std::ffi::CString::new(name).map_err(|_| io::Error::from(io::ErrorKind::InvalidInput))?;
    rustix::fs::open(&*path, OFlags::RDWR | OFlags::NOCTTY | OFlags::CLOEXEC, rustix::fs::Mode::empty()).map_err(os)
}

// Sockets.

/// HOST:PORT's addresses, from the C library's resolver.
// HOST(block): asks the resolver, which can wait on a DNS server
pub fn resolve(host: &str, port: u16) -> io::Result<Vec<SocketAddr>> {
    owner_guard("resolve");
    effect(Class::Block, || format!("resolve {host}:{port}"))?;
    use std::net::ToSocketAddrs;
    (host, port).to_socket_addrs().map(Iterator::collect)
}

/// NAME's IP addresses as the C library's resolver gives them, one for each
/// datagram socket address (GNU's `network-lookup-address-info'): FAMILY
/// is `AF_UNSPEC', `AF_INET' or `AF_INET6'; NUMERIC treats NAME as a
/// numeric address (`AI_NUMERICHOST'), with no DNS.  Err is the
/// resolver's reason (`gai_strerror'), or, in build mode, that no build performs it.
// HOST(block): asks the resolver, which can wait on a DNS server
pub fn lookup_addresses(name: &str, family: i32, numeric: bool) -> Result<Vec<std::net::IpAddr>, String> {
    owner_guard("lookup_addresses");
    effect(Class::Block, || format!("resolve {name}")).map_err(|e| e.to_string())?;
    let c_name = std::ffi::CString::new(name).map_err(|_| "Name contains a NUL".to_string())?;
    sys::lookup_addresses(&c_name, family, numeric)
}

// HOST(acquisition): a socket: a listener or a connection
pub fn listen(addr: SocketAddr) -> io::Result<TcpListener> {
    owner_guard("listen");
    effect(Class::Acquisition, || format!("listen {addr}"))?;
    TcpListener::bind(addr)
}

// HOST(acquisition): a socket: a listener or a connection
pub fn connect(addr: SocketAddr) -> io::Result<TcpStream> {
    owner_guard("connect");
    effect(Class::Acquisition, || format!("connect {addr}"))?;
    TcpStream::connect(addr)
}

/// `sqlite-open` of NAME is about to open it: the connection is a live
/// resource of this process, which no image holds, and SQLite reads and
/// writes the file itself, past this boundary. In a build the open is an
/// effect, so it is not made: a definition form that opens one is deferred
/// to restore, and any other form leaves its entry to load in the session.
// HOST(acquisition): the world build's guard on `sqlite-open`; its `Connection::open` is classed
// where it runs
pub fn sqlite_open(name: &[u8]) -> io::Result<()> {
    owner_guard("sqlite_open");
    effect(Class::Acquisition, || format!("open sqlite database {}", String::from_utf8_lossy(name)))
}

// sockaddr_un's sun_path holds the name and its NUL.
pub(crate) const LOCAL_SOCKET_PATH_MAX: usize = 107;

/// A listening local (Unix domain) stream socket bound to PATH.
// HOST(acquisition): a socket: a listener or a connection
pub fn listen_local(path: &Path) -> io::Result<std::os::unix::net::UnixListener> {
    owner_guard("listen_local");
    effect(Class::Acquisition, || format!("listen {}", bytes(path)))?;
    std::os::unix::net::UnixListener::bind(path)
}

// HOST(acquisition): a socket: a listener or a connection
pub fn connect_local(path: &Path) -> io::Result<std::os::unix::net::UnixStream> {
    owner_guard("connect_local");
    effect(Class::Acquisition, || format!("connect {}", bytes(path)))?;
    std::os::unix::net::UnixStream::connect(path)
}

/// connect_network_socket's nonblocking connect to the local socket PATH:
/// a close-on-exec stream socket, connected or (EINPROGRESS) connecting.
// HOST(acquisition): a socket: a listener or a connection
pub fn connect_local_nonblocking(path: &Path) -> io::Result<OwnedFd> {
    owner_guard("connect_local_nonblocking");
    effect(Class::Acquisition, || format!("connect {}", bytes(path)))?;
    if path.as_os_str().len() > LOCAL_SOCKET_PATH_MAX {
        return Err(io::Error::from_raw_os_error(libc::ENAMETOOLONG));
    }
    let address = rustix::net::SocketAddrUnix::new(path).map_err(os)?;
    connect_in_progress(rustix::net::AddressFamily::UNIX, &address)
}

/// A close-on-exec, nonblocking stream socket of FAMILY to ADDRESS,
/// connected or (EINPROGRESS, or EINTR, which leaves a nonblocking connect
/// in progress) connecting.
fn connect_in_progress(family: rustix::net::AddressFamily, address: &impl rustix::net::addr::SocketAddrArg) -> io::Result<OwnedFd> {
    use rustix::net::{SocketFlags, SocketType};
    let socket = rustix::net::socket_with(family, SocketType::STREAM, SocketFlags::NONBLOCK | SocketFlags::CLOEXEC, None).map_err(os)?;
    match rustix::net::connect(&socket, address) {
        Ok(()) | Err(rustix::io::Errno::INPROGRESS | rustix::io::Errno::INTR) => Ok(socket),
        Err(error) => Err(os(error)),
    }
}

/// The C library's text for the error ERRNO (`emacs_strerror`).
// HOST(pure, live): a process, user or system query
#[must_use]
pub fn error_text(errno: i32) -> String {
    owner_guard("error_text");
    sys::error_text(errno)
}

/// The C library's text for the signal SIGNAL, None if it has none.
// HOST(pure, live): a process, user or system query
#[must_use]
pub fn signal_text(signal: i32) -> Option<String> {
    owner_guard("signal_text");
    sys::signal_text(signal)
}

/// umask(2): replace the process's file mode creation mask with MASK.
// HOST(escape): the umask (`set-default-file-modes`)
pub fn set_umask(mask: u32) {
    owner_guard("set_umask");
    counted(Class::Escape);
    rustix::process::umask(rustix::fs::Mode::from_raw_mode(mask));
}

/// close(2) of FILE, with its error, which dropping it discards.
///
/// # Errors
/// What close(2) reports.
// HOST(escape): closes a descriptor, with no inverse (the closing rule)
pub fn close_file(file: File) -> io::Result<()> {
    owner_guard("close_file");
    counted(Class::Escape);
    sys::close_owned(file.into())
}

/// accept4 on the listening socket LISTENER: the connection, close-on-exec,
/// and the peer's address, if the kernel names one.
///
/// # Errors
/// A refused effect, or what accept4(2) reports.
// HOST(acquisition): a socket: a listener or a connection
pub fn accept(listener: std::os::fd::BorrowedFd<'_>) -> io::Result<(OwnedFd, Option<rustix::net::SocketAddrAny>)> {
    owner_guard("accept");
    effect(Class::Acquisition, || format!("accept on {}", std::os::fd::AsRawFd::as_raw_fd(&listener)))?;
    Ok(rustix::net::acceptfrom_with(listener, rustix::net::SocketFlags::CLOEXEC)?)
}

/// connect_network_socket's nonblocking connect: a close-on-exec stream
/// socket to ADDR, connected or (EINPROGRESS) connecting.
// HOST(acquisition): a socket: a listener or a connection
pub fn connect_nonblocking(addr: SocketAddr) -> io::Result<OwnedFd> {
    owner_guard("connect_nonblocking");
    effect(Class::Acquisition, || format!("connect {addr}"))?;
    let family = match addr { SocketAddr::V4(_) => rustix::net::AddressFamily::INET, SocketAddr::V6(_) => rustix::net::AddressFamily::INET6 };
    connect_in_progress(family, &addr)
}

#[cfg(test)]
mod tests {

    /// A `schedstat`'s second figure is the run delay; one the kernel does
    /// not fill is no delay read, and a thread's own only grows.
    #[test]
    fn a_threads_run_delay_is_read() {
        assert_eq!(run_delay("370074 1500000 2\n"), Some(std::time::Duration::from_micros(1500)));
        assert_eq!(run_delay(""), None);
        assert_eq!(run_delay("12 x 3"), None);
        assert_eq!(run_delay("12 0 3\n"), Some(std::time::Duration::ZERO));
        assert_eq!(run_delay("0 0 0\n"), None);
        let Some(first) = thread_run_delay() else { return };
        assert!(thread_run_delay() >= Some(first));
    }

    /// A copy of a development build names its tree in a file beside it:
    /// absolute, or relative to the file. No file, no tree.
    #[test]
    fn a_copied_executable_reads_the_tree_named_beside_it() {
        let dir = std::env::temp_dir().join(format!("romacs-runtime-record-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("bin")).unwrap();
        let exe = dir.join("bin/romacs-vm-gui");
        assert_eq!(recorded_root(&exe), None);
        std::fs::write(dir.join("bin").join(RUNTIME_RECORD), "../tree\n").unwrap();
        assert_eq!(recorded_root(&exe), Some(dir.join("bin/../tree")), "a tree that is not there keeps the name given");
        std::fs::create_dir_all(dir.join("tree")).unwrap();
        assert_eq!(recorded_root(&exe), Some(std::fs::canonicalize(dir.join("tree")).unwrap()), "one that is there has its own name, with no parent steps");
        std::fs::write(dir.join("bin").join(RUNTIME_RECORD), "/somewhere/else\n").unwrap();
        assert_eq!(recorded_root(&exe), Some(PathBuf::from("/somewhere/else")));
        std::fs::write(dir.join("bin").join(RUNTIME_RECORD), "\n").unwrap();
        assert_eq!(recorded_root(&exe), None);
        std::fs::remove_dir_all(&dir).unwrap();
    }
    /// Only an executable in a target directory its tree was built into may
    /// assume that tree. The directory's list decides, not its shape:
    /// another build's target, and any other directory, give it nothing to
    /// assume. (Made-up directories only: this test's own executable may
    /// have been carried off by an archive, with its tree said outright.)
    #[test]
    fn only_an_executable_in_a_target_its_tree_built_into_assumes_that_tree() {
        let tree = build_root();
        let dir = std::env::temp_dir().join(format!("romacs-runtime-target-{}", std::process::id()));
        for sub in ["gate/deps", "gate/examples", "gate/.fingerprint", "gate/build"] {
            std::fs::create_dir_all(dir.join(sub)).unwrap();
        }
        let places = ["gate/romacs-vm-gui", "gate/deps/some_test-0123456789abcdef", "gate/examples/demo"];
        assert!(places.iter().all(|place| !in_build_target(&dir.join(place), &tree)), "a target's shape is no list");
        std::fs::write(dir.join("gate").join(BUILD_TREES), "/another/checkout\n").unwrap();
        assert!(places.iter().all(|place| !in_build_target(&dir.join(place), &tree)), "another build's target");
        std::fs::write(dir.join("gate").join(BUILD_TREES), format!("/another/checkout\n{}\n", tree.display())).unwrap();
        assert!(places.iter().all(|place| in_build_target(&dir.join(place), &tree)));
        assert!(!in_build_target(&dir.join("gate/elsewhere/romacs-vm-gui"), &tree));
        std::fs::remove_dir_all(&dir).unwrap();
    }
    /// A tree has one name however it is named: itself, a link to it, and
    /// an installation's top directory linking its lisp/ and etc/ are the
    /// tree; a directory linking them into two trees is itself.
    #[test]
    fn a_runtime_tree_is_named_by_where_its_lisp_and_etc_lie() {
        let dir = std::env::temp_dir().join(format!("romacs-true-tree-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let tree = dir.join("install/share/romacs");
        for sub in ["lisp", "etc"] {
            std::fs::create_dir_all(tree.join(sub)).unwrap();
            std::os::unix::fs::symlink(Path::new("share/romacs").join(sub), dir.join("install").join(sub)).unwrap();
        }
        std::os::unix::fs::symlink(&tree, dir.join("link")).unwrap();
        std::os::unix::fs::symlink(dir.join("install"), dir.join("current")).unwrap();
        let tree = std::fs::canonicalize(&tree).unwrap();
        for name in ["install/share/romacs", "link", "install", "current"] {
            assert_eq!(true_tree(&dir.join(name)), tree, "{name}");
        }
        std::fs::create_dir_all(dir.join("other/etc")).unwrap();
        std::fs::create_dir(dir.join("mixed")).unwrap();
        std::os::unix::fs::symlink(tree.join("lisp"), dir.join("mixed/lisp")).unwrap();
        std::os::unix::fs::symlink(dir.join("other/etc"), dir.join("mixed/etc")).unwrap();
        assert_eq!(true_tree(&dir.join("mixed")), std::fs::canonicalize(dir.join("mixed")).unwrap());
        std::fs::create_dir_all(dir.join("renamed/custom-lisp")).unwrap();
        std::fs::create_dir(dir.join("renamed/etc")).unwrap();
        std::fs::create_dir(dir.join("aliased")).unwrap();
        std::os::unix::fs::symlink(dir.join("renamed/custom-lisp"), dir.join("aliased/lisp")).unwrap();
        std::os::unix::fs::symlink(dir.join("renamed/etc"), dir.join("aliased/etc")).unwrap();
        assert_eq!(true_tree(&dir.join("aliased")), std::fs::canonicalize(dir.join("aliased")).unwrap(), "lisp/ under another name");
        std::fs::remove_dir_all(&dir).unwrap();
    }
    /// A tree is the executable's own only with its generation: a directory
    /// that is no tree, a tree with no generation and a tree of another are
    /// each noted, by name.
    #[test]
    fn a_runtime_tree_must_be_of_the_executables_generation() {
        assert_eq!(runtime_tree(&build_root()), Ok(()));
        let dir = std::env::temp_dir().join(format!("romacs-runtime-tree-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert!(runtime_tree(&dir).unwrap_err().contains("not a Romacs runtime tree"));
        std::fs::create_dir_all(dir.join("lisp")).unwrap();
        std::fs::create_dir_all(dir.join("etc")).unwrap();
        assert!(runtime_tree(&dir).unwrap_err().contains("has no runtime generation"));
        let fragments = dir.join(runtime_epoch::DIRECTORY);
        std::fs::create_dir(&fragments).unwrap();
        for entry in std::fs::read_dir(build_root().join(runtime_epoch::DIRECTORY)).unwrap() {
            std::fs::write(fragments.join(entry.unwrap().file_name()), "Unrelated wording\n").unwrap();
        }
        assert_eq!(runtime_tree(&dir), Ok(()));
        std::fs::write(fragments.join("2026-11-26-extra-test-fragment"), "New contract\n").unwrap();
        let found = runtime_epoch::digest(read_dir(fragments).unwrap().map(|entry| entry.map(|entry| entry.file_name()))).unwrap();
        let reason = runtime_tree(&dir).unwrap_err();
        assert!(reason.contains(&format!("generation {found}")), "{reason}");
        assert!(reason.contains(&format!("generation {RUNTIME_EPOCH}")), "{reason}");
        std::fs::remove_dir_all(&dir).unwrap();
    }
    /// The build tree is a directory name with no `..` in it, so the
    /// runtime directories built from it are what they expand to.
    #[test]
    fn the_build_root_has_no_parent_steps() {
        let root = build_root();
        assert!(root.is_absolute(), "{}", root.display());
        assert!(!root.components().any(|c| matches!(c, std::path::Component::ParentDir)), "{}", root.display());
        assert!(root.join("lisp").is_dir() && root.join("etc").is_dir(), "{}", root.display());
    }
    /// A world built from a checkout keys only the kinds of the tree's
    /// entries, never their times, so editing the tree leaves it valid.
    #[test]
    fn source_directory_keys_no_times_of_the_tree() {
        enter_build(Pinned { clock: SystemTime::UNIX_EPOCH, pid: 0, seed: [0; 4] });
        begin_recipe();
        let found = source_directory();
        let trace = leave_build().expect("a build trace");
        let root = build_root();
        let watched = [root.join("crates/romacs-vm/src/prims"), root.join(".git")];
        let probes: Vec<_> = trace["records"].as_array().unwrap().iter()
            .filter(|r| r["kind"] == "probe" && watched.iter().any(|p| decoded(&r["path"]).as_deref() == Some(p.as_os_str().as_bytes())))
            .map(|r| r["probe"].as_str().unwrap_or("").to_owned())
            .collect();
        assert!(!probes.is_empty(), "the tree checks are recorded");
        assert!(probes.iter().all(|p| p == "IsDir" || p == "entry-type"), "{probes:?}, found {found:?}");
    }
    /// An installed runtime holds no Rust: its `source` link names the
    /// tree; the variable comes first. The build's own checkout only for a
    /// runtime tree that is that checkout, or none: an installation never
    /// names the checkout it was built from.
    #[test]
    fn source_directory_follows_the_runtime_trees_link() {
        let dir = std::env::temp_dir().join(format!("romacs-source-link-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let tree = |name: &str| {
            let tree = dir.join(name);
            std::fs::create_dir_all(tree.join("crates/romacs-vm/src/prims")).unwrap();
            std::fs::canonicalize(tree).unwrap()
        };
        let (checkout, build, named) = (tree("checkout"), tree("build"), tree("named"));
        std::fs::create_dir(build.join(".git")).unwrap();
        let runtime = dir.join("runtime");
        std::fs::create_dir(&runtime).unwrap();
        std::os::unix::fs::symlink(&checkout, runtime.join(SOURCE_LINK)).unwrap();
        let found = |value: Option<&Path>, runtime: &Path| {
            source_directory_from(value.map(|v| v.as_os_str().to_owned()), || Some(runtime.to_path_buf()), &build)
        };
        assert_eq!(found(None, &runtime), Some(checkout.clone()), "the link before the build's checkout");
        assert_eq!(found(Some(&named), &runtime), Some(named.clone()), "the variable before the link");
        assert_eq!(found(None, &dir.join("unlinked")), None, "an installed tree without a link: none, not the build's checkout");
        assert_eq!(found(None, &build), Some(build.clone()), "the runtime tree is the build's checkout: it");
        assert_eq!(source_directory_from(None, || None, &build), Some(build.clone()), "no runtime tree: the build's checkout");
        std::fs::remove_dir_all(&checkout).unwrap();
        assert_eq!(found(None, &runtime), None, "a link to no tree: none");
        let _ = std::fs::remove_dir_all(&dir);
    }
    /// A file's stat holds whatever its device and inode, which a copy
    /// changes; any other field still decides, and other kinds compare whole.
    #[test]
    fn a_stat_holds_across_a_copy_of_the_file() {
        let stat = |dev: u64, ino: u64, len: u64| json!({"kind": "probe", "path": "/t/f.el", "probe": "fstat",
            "result": {"mode": 33188, "len": len, "mtime": [1, 2], "dev": dev, "ino": ino, "nlink": 1, "uid": 1, "gid": 1}});
        assert!(same_fact(&stat(1, 2, 3), &stat(9, 8, 3)), "another device and inode");
        let mut linked = stat(1, 2, 3);
        linked["result"]["nlink"] = json!(2);
        assert!(same_fact(&linked, &stat(1, 2, 3)), "another link count: a hard-linked file and its copy");
        assert!(!same_fact(&stat(1, 2, 3), &stat(1, 2, 4)), "another length");
        let other = |result: u64| json!({"kind": "probe", "path": "/t", "probe": "fs-type", "result": result});
        assert!(!same_fact(&other(1), &other(2)), "no field of another kind is left out");
    }
    /// A world built by an installation, whose runtime tree is not the
    /// checkout its binary was built from, records nothing of that
    /// checkout: it holds once the checkout is gone.
    #[test]
    fn an_installations_build_records_nothing_of_its_checkout() {
        let dir = std::env::temp_dir().join(format!("romacs-installed-build-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let checkout = dir.join("checkout");
        std::fs::create_dir_all(checkout.join("crates/romacs-vm/src/prims")).unwrap();
        std::fs::create_dir(checkout.join(".git")).unwrap();
        let installed = dir.join("share/romacs");
        std::fs::create_dir_all(&installed).unwrap();
        enter_build(Pinned { clock: SystemTime::UNIX_EPOCH, pid: 0, seed: [0; 4] });
        begin_recipe();
        let found = source_directory_from(None, || Some(installed.clone()), &checkout);
        let trace = leave_build().expect("a build trace");
        assert_eq!(found, None);
        let named: Vec<_> = trace["records"].as_array().unwrap().iter()
            .filter(|r| decoded(&r["path"]).is_some_and(|p| p.starts_with(checkout.as_os_str().as_bytes())))
            .collect();
        assert!(named.is_empty(), "records of the checkout: {named:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }
    /// Whether PWD names the working directory is asked of the host, and
    /// a build records nothing of it: the builder's pinned directory is
    /// another file in every copy of its store.
    #[test]
    fn whether_pwd_names_the_working_directory_is_no_input() {
        let here = std::env::current_dir().unwrap();
        enter_build(Pinned { clock: SystemTime::UNIX_EPOCH, pid: 0, seed: [0; 4] });
        begin_recipe();
        let same = names_working_directory(&here);
        let other = names_working_directory(Path::new("/"));
        let trace = leave_build().expect("a build trace");
        assert!(same && (other == (here == Path::new("/"))));
        let probes: Vec<_> = trace["records"].as_array().unwrap().iter().filter(|r| r["kind"] == "probe").collect();
        assert!(probes.is_empty(), "{probes:?}");
    }
    /// A late wake samples once, at the next deadline after it.
    #[test]
    fn a_late_sampler_wake_skips_the_deadlines_it_missed() {
        let ms = std::time::Duration::from_millis(1);
        let due = super::Instant::now();
        assert_eq!(super::next_sample(due, due, ms), due + ms);
        assert_eq!(super::next_sample(due, due + ms * 150 + ms / 2, ms), due + ms * 151);
    }
    /// A build's walk of the account database replays as the same walk.
    #[test]
    fn account_name_walks_replay() {
        for (groups, key) in [(false, "users"), (true, "groups")] {
            enter_build(Pinned { clock: SystemTime::UNIX_EPOCH, pid: 0, seed: [0; 4] });
            begin_recipe();
            account_names(groups);
            let trace = leave_build().expect("a build trace");
            let record = trace["records"].as_array().unwrap().iter()
                .find(|r| r["kind"] == "user-db" && r["key"] == key).expect("the walk is recorded").clone();
            let mut answer = replay(&record).expect("the walk replays");
            let mut recorded = record;
            recorded.as_object_mut().unwrap().remove("site");
            answer.as_object_mut().unwrap().remove("site");
            assert_eq!(answer["result"], recorded["result"], "{key}");
        }
    }
    use super::*;

    /// A writer that never ends holds a stop for its bound, and no longer.
    #[test]
    fn a_stop_waits_for_the_store_writer_at_most_its_bound() {
        let store = InspectStore::default();
        let started = Instant::now();
        assert!(!store.stop(INSPECT_STOP_WAIT), "no writer said it ended");
        let waited = started.elapsed();
        eprintln!("a stop past its bound took {waited:?}");
        assert!(waited >= INSPECT_STOP_WAIT && waited < std::time::Duration::from_secs(1), "{waited:?}");
        store.end();
        assert!(store.stop(INSPECT_STOP_WAIT), "an ended writer is seen at once");
    }

    /// An unpacked release finds its runtime tree beside its `bin/`; a
    /// development binary under `target/` has none there.
    #[test]
    fn installed_root_is_share_romacs_beside_bin() {
        let prefix = std::env::temp_dir().join(format!("romacs-installed-root-{}", std::process::id()));
        let exe = prefix.join("bin/romacs-vm-gui");
        assert_eq!(installed_root(&exe), None);
        std::fs::create_dir_all(prefix.join("share/romacs/lisp")).unwrap();
        assert_eq!(installed_root(&exe), Some(prefix.join("share/romacs")));
        std::fs::remove_dir_all(&prefix).unwrap();
    }

}

/// A deadline on one call the host admits (quit.rs `DEADLINE') (an agent's evaluation): out of
/// band, as the host's C-g, since a Lisp timer cannot reach a CPU loop.
/// One thread waits for the armed deadline; at expiry it marks the shared
/// word (`DEADLINE') with the call's generation recorded, whatever the
/// evaluator's state. The evaluator takes it at a safepoint while busy, as
/// a quit, only while that generation is still the current call: a call
/// that ended first (`disarm') retired its generation, so its deadline can
/// never reach a later command. A deadline that passes while the call waits
/// for input is kept until the call runs again. Cooperative like C-g:
/// `inhibit-quit', a long primitive or a compile defer it.
pub mod call_deadline {
    use crate::QuitSignal;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::{Arc, Condvar, Mutex, OnceLock};
    use std::time::{Duration, Instant};

    /// The current call's generation, 0 for none, and the one whose
    /// deadline passed.
    static CURRENT: AtomicU64 = AtomicU64::new(0);
    static EXPIRED: AtomicU64 = AtomicU64::new(0);

    struct Armed { generation: u64, at: Instant, signal: Arc<QuitSignal> }
    // CELL(Plain)
    struct Waiter { armed: Mutex<Option<Armed>>, changed: Condvar }

    static WAITER: OnceLock<&'static Waiter> = OnceLock::new();

    fn waiter() -> &'static Waiter {
        WAITER.get_or_init(|| {
            let waiter: &'static Waiter = Box::leak(Box::new(Waiter { armed: Mutex::new(None), changed: Condvar::new() }));
            std::thread::Builder::new().name("call-deadline".into()).spawn(move || run(waiter)).expect("deadline thread");
            waiter
        })
    }

    fn run(waiter: &'static Waiter) {
        let mut armed = waiter.armed.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            armed = match armed.as_ref().map(|a| a.at.saturating_duration_since(Instant::now())) {
                None => waiter.changed.wait(armed).unwrap_or_else(|e| e.into_inner()),
                Some(left) if left > Duration::ZERO => waiter.changed.wait_timeout(armed, left).unwrap_or_else(|e| e.into_inner()).0,
                Some(_) => {
                    let Armed { generation, signal, .. } = armed.take().expect("armed");
                    EXPIRED.store(generation, Ordering::Release);
                    signal.set_deadline(true);
                    armed
                }
            };
        }
    }

    /// Call GENERATION (nonzero) starts with BUDGET before its quit.
    // HOST(logged-inverse): the agent call's deadline: arming logs the previous pair, replay
    // re-arms it; its waiter thread is in-process (rule 5)
    pub fn arm(signal: Arc<QuitSignal>, generation: u64, budget: Duration) {
        super::owner_guard("arm");
        super::counted(super::Class::LoggedInverse);
        CURRENT.store(generation, Ordering::Release);
        let waiter = waiter();
        *waiter.armed.lock().unwrap_or_else(|e| e.into_inner()) = Some(Armed { generation, at: Instant::now() + budget, signal });
        waiter.changed.notify_one();
    }

    /// The call ended: its deadline, passed or not, reaches nothing more.
    // HOST(logged-inverse): the agent call's deadline: arming logs the previous pair, replay
    // re-arms it (L1 §2.3)
    pub fn disarm(signal: &QuitSignal) {
        super::owner_guard("disarm");
        super::counted(super::Class::LoggedInverse);
        CURRENT.store(0, Ordering::Release);
        if let Some(waiter) = WAITER.get() {
            *waiter.armed.lock().unwrap_or_else(|e| e.into_inner()) = None;
            waiter.changed.notify_one();
        }
        signal.set_deadline(false);
    }

    // HOST(pure, internal-skipped): looks at the deadline flags
    pub(crate) fn expired_is_current() -> bool {
        if super::owner_skips() { return false; }
        let current = CURRENT.load(Ordering::Acquire);
        current != 0 && EXPIRED.load(Ordering::Acquire) == current
    }
}

// Inspecting a busy evaluator (inspect.rs). A request is a generation: the
// listener and SIGUSR2 raise REQUESTED, the evaluator's next poll answers
// with a snapshot and raises SERVED. The bytes are in the slot before any
// disk work, so a stalled store never delays a reply. Each process has one
// evaluator, and only a session's own process starts a listener.
static INSPECT_ENABLED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static INSPECT_REQUESTED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
static INSPECT_SERVED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
static INSPECT_SLOT: std::sync::Mutex<Option<InspectSnapshot>> = std::sync::Mutex::new(None);
static INSPECT_LISTENER: std::sync::Mutex<Option<InspectListener>> = std::sync::Mutex::new(None);
/// How long a client waits for the evaluator's next safe point.
const INSPECT_WAIT: std::time::Duration = std::time::Duration::from_secs(2);
/// How long a client has to send its line, and to take the reply. Absolute,
/// as one client at a time is served.
const INSPECT_IO: std::time::Duration = std::time::Duration::from_millis(500);
/// Snapshots waiting for the store; past it the oldest goes.
const INSPECT_PENDING: usize = 4;
/// The snapshot files kept.
const INSPECT_KEEP: usize = 8;
/// How long a stop waits for the store's writer, well inside the one-second
/// rule: on a sound disk it ends in milliseconds ([`inspect_stop`]).
const INSPECT_STOP_WAIT: std::time::Duration = std::time::Duration::from_millis(500);

#[derive(Clone)]
struct InspectSnapshot {
    generation: u64,
    at: Instant,
    json: std::sync::Arc<str>,
}

/// One listener's store queue, so a stopped writer never takes a later
/// listener's snapshots.
#[derive(Default)]
struct InspectStore {
    // CELL(Plain)
    queue: std::sync::Mutex<InspectQueue>,
    changed: std::sync::Condvar,
}

#[derive(Default)]
struct InspectQueue {
    pending: std::collections::VecDeque<InspectSnapshot>,
    stopped: bool,
    /// The writer has ended: it makes no file call any more.
    ended: bool,
}

impl InspectStore {
    fn lock(&self) -> std::sync::MutexGuard<'_, InspectQueue> {
        self.queue.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }
    fn push(&self, snapshot: InspectSnapshot) {
        let mut queue = self.lock();
        if queue.pending.len() >= INSPECT_PENDING { queue.pending.pop_front(); }
        queue.pending.push_back(snapshot);
        self.changed.notify_one();
    }
    fn stopped(&self) -> bool {
        self.lock().stopped
    }
    fn end(&self) {
        self.lock().ended = true;
        self.changed.notify_all();
    }
    /// Stop the writer, and wait up to WAIT for it to end: whether it did.
    fn stop(&self, wait: std::time::Duration) -> bool {
        let mut queue = self.lock();
        queue.stopped = true;
        self.changed.notify_all();
        queue = self.changed.wait_timeout_while(queue, wait, |queue| !queue.ended)
            .map_or_else(|poisoned| poisoned.into_inner().0, |(queue, _)| queue);
        queue.ended
    }
    /// The next snapshot to save, or None once stopped.
    fn next(&self) -> Option<InspectSnapshot> {
        let mut queue = self.lock();
        loop {
            if queue.stopped { return None; }
            if let Some(snapshot) = queue.pending.pop_front() { return Some(snapshot); }
            queue = self.changed.wait(queue).unwrap_or_else(|poisoned| poisoned.into_inner());
        }
    }
}

struct InspectListener {
    path: PathBuf,
    /// The socket's device and inode: a path another process has since
    /// taken is not unlinked.
    identity: (u64, u64),
    stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
    store: Option<std::sync::Arc<InspectStore>>,
}

fn inspect_lock<T>(mutex: &'static std::sync::Mutex<T>) -> std::sync::MutexGuard<'static, T> {
    mutex.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Which thread answers inspections: the evaluator's, the one that started
/// listening (or, in a test, the one that raised the request).  Every VM in
/// the process polls, worker VMs too, and only that thread's may answer, so
/// a worker's backtrace is never taken for the evaluator's.  A count, not a
/// thread id: each registration takes the next one, and the thread keeps
/// its own copy, so the check is two relaxed loads.
static INSPECT_TARGET: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
thread_local! {
    static INSPECT_HERE: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// Make the current thread the one that answers inspections.
fn inspect_target_here() {
    let token = INSPECT_TARGET.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
    INSPECT_HERE.with(|here| here.set(token));
}

/// A request this thread's evaluator has not answered. Two relaxed loads per
/// poll; whose thread answers is read only while a request waits.
// HOST(pure, internal-skipped): reads the inspection state between this process's threads
#[inline(always)]
pub fn inspect_pending() -> bool {
    if owner_skips() { return false; }
    use std::sync::atomic::Ordering::Relaxed;
    INSPECT_SERVED.load(Relaxed) != INSPECT_REQUESTED.load(Relaxed)
        && INSPECT_HERE.with(std::cell::Cell::get) == INSPECT_TARGET.load(Relaxed)
}
/// Whether a listener runs or the stall watchdog watches, so that a native
/// loop should poll for requests.
// HOST(pure, internal-skipped): reads the inspection state between this process's threads
pub fn inspect_enabled() -> bool {
    if owner_skips() { return false; }
    INSPECT_ENABLED.load(std::sync::atomic::Ordering::Relaxed) || INSPECT_WATCHED.load(std::sync::atomic::Ordering::Relaxed)
}
/// Raise a request, as a client does, for this thread's evaluator to answer.
#[cfg(test)]
pub fn inspect_request() {
    inspect_target_here();
    INSPECT_REQUESTED.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
}
/// Whether native loops poll for requests, as a listener makes them.
#[cfg(test)]
pub fn inspect_enable(on: bool) {
    INSPECT_ENABLED.store(on, std::sync::atomic::Ordering::Relaxed);
}
/// The JSON of the newest answer.
#[cfg(test)]
pub fn inspect_answer() -> Option<String> {
    inspect_lock(&INSPECT_SLOT).as_ref().map(|snapshot| snapshot.json.to_string())
}
/// The stall watchdog watches the calling thread, the evaluator's: it
/// answers inspections, unless a listener already named one
/// (`inspect_listen'), and native loops poll for them (`inspect_enabled'),
/// with a listener or without, for as long as the process runs.
// HOST(pure, internal-skipped): sets flags shared between this process's threads; the watchdog thread is the GUI's
pub fn inspect_watch() {
    if owner_skips() { return; }
    if INSPECT_TARGET.load(std::sync::atomic::Ordering::SeqCst) == 0 { inspect_target_here(); }
    INSPECT_WATCHED.store(true, std::sync::atomic::Ordering::SeqCst);
}
/// The stall watchdog asks for inspections (`inspect_watch').
static INSPECT_WATCHED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// In a child just forked: no inspection is pending (one asked of the zygote
/// is the zygote's), and none is listened or watched for, since the threads
/// that did so are not in the child.
fn inspect_forget_inherited() {
    use std::sync::atomic::Ordering::SeqCst;
    INSPECT_SERVED.store(INSPECT_REQUESTED.load(SeqCst), SeqCst);
    INSPECT_ENABLED.store(false, SeqCst);
    INSPECT_WATCHED.store(false, SeqCst);
}
/// Raise a request, as the stall watchdog does from its own thread, for
/// the target's evaluator to answer at its next safe point: its generation.
// HOST(pure, internal-skipped): raises a request between this process's threads: no host access
pub fn inspect_raise() -> u64 {
    if owner_skips() { return 0; }
    INSPECT_REQUESTED.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1
}
/// The newest answer's JSON, once it answers GENERATION or a later request.
// HOST(pure, internal-skipped): reads the inspection state between this process's threads
pub fn inspect_answer_since(generation: u64) -> Option<String> {
    if owner_skips() { return None; }
    inspect_lock(&INSPECT_SLOT).as_ref().filter(|s| s.generation >= generation).map(|s| s.json.to_string())
}

/// The main VM's stalls the watchdog recorded, as JSON lines, until the
/// usage log takes them (`romacs--take-stalls'), at most [`STALLS_KEPT`].
static STALLS: std::sync::Mutex<(Vec<String>, u64)> = std::sync::Mutex::new((Vec::new(), 0));
/// The record of a stall still going, while one is.
static ONGOING_STALL: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);
/// Keep LINE as the record of the stall still going, or none.
// HOST(pure, internal-skipped): keeps a stall record between this process's threads: no host access
pub fn note_ongoing_stall(line: Option<String>) {
    if owner_skips() { return; }
    *inspect_lock(&ONGOING_STALL) = line;
}
const STALLS_KEPT: usize = 256;
/// Keep LINE, a stall's record, for the usage log.
// HOST(pure, internal-skipped): keeps a stall record between this process's threads: no host access
pub fn note_stall(line: String) {
    if owner_skips() { return; }
    let mut stalls = inspect_lock(&STALLS);
    if stalls.0.len() < STALLS_KEPT { stalls.0.push(line); } else { stalls.1 += 1; }
}
/// What brings the stall records up to date at once (the watchdog's look),
/// for a take while the session ends.
static STALL_LOOK: std::sync::OnceLock<fn()> = std::sync::OnceLock::new();
/// Let LOOK bring the stall records up to date before the session's last
/// take (`take_stalls').
// HOST(pure, internal-skipped): keeps the watchdog's look function: no host access
pub fn on_stall_take(look: fn()) {
    if owner_skips() { return; }
    let _ = STALL_LOOK.set(look);
}

/// The stalls kept since the last call, oldest first, and, when the
/// session is ENDING, the records brought up to date first and the stall
/// still going last (it ends inside it), and how many were dropped
/// meanwhile.
// HOST(escape): drains stall records kept between threads; when ENDING, the watchdog's look may
// print a stall to stderr
pub fn take_stalls(ending: bool) -> (Vec<String>, u64) {
    owner_guard("take_stalls");
    counted(Class::Escape);
    if ending && let Some(look) = STALL_LOOK.get() { look(); }
    let (mut lines, dropped) = std::mem::take(&mut *inspect_lock(&STALLS));
    if ending { lines.extend(inspect_lock(&ONGOING_STALL).take()); }
    (lines, dropped)
}

/// The newest request, which a snapshot taken now answers.
// HOST(pure, internal-skipped): reads the inspection state between this process's threads
pub fn inspect_generation() -> u64 {
    if owner_skips() { return 0; }
    INSPECT_REQUESTED.load(std::sync::atomic::Ordering::SeqCst)
}
/// Publish JSON as the answer to GENERATION, then queue it for the store.
// HOST(pure, refused): in-process: hands a snapshot to this process's own inspect listener, which a client
// reads off the mutator, as a debugger reads memory: an observation of the turn, never its effect
pub fn inspect_publish(generation: u64, json: String) {
    owner_guard("inspect_publish");
    let snapshot = InspectSnapshot { generation, at: Instant::now(), json: json.into() };
    *inspect_lock(&INSPECT_SLOT) = Some(snapshot.clone());
    INSPECT_SERVED.store(generation, std::sync::atomic::Ordering::SeqCst);
    if let Some(store) = inspect_lock(&INSPECT_LISTENER).as_ref().and_then(|listener| listener.store.as_ref()) {
        store.push(snapshot);
    }
}

fn inspect_reply(answered: bool) -> String {
    let status = if answered { r#""status":"ok""# } else { r#""status":"busy","detail":"no safe point""# };
    match &*inspect_lock(&INSPECT_SLOT) {
        Some(s) => format!(r#"{{"v":1,{status},"generation":{},"age_ms":{},"snapshot":{}}}"#, s.generation, s.at.elapsed().as_millis(), s.json),
        None => format!(r#"{{"v":1,{status},"snapshot":null}}"#),
    }
}

/// The peer's uid, from the kernel's record of who connected.
fn peer_uid(stream: &std::os::unix::net::UnixStream) -> Option<u32> {
    rustix::net::sockopt::socket_peercred(stream).ok().map(|credentials| credentials.uid.as_raw())
}

/// The client's line, within DEADLINE however slowly it comes.
fn inspect_line(stream: &mut std::os::unix::net::UnixStream, deadline: Instant) -> Option<([u8; 16], usize)> {
    use std::io::Read;
    let mut line = [0u8; 16];
    let mut length = 0;
    while length < line.len() && !line[..length].contains(&b'\n') {
        let left = deadline.checked_duration_since(Instant::now()).filter(|left| !left.is_zero())?;
        stream.set_read_timeout(Some(left)).ok()?;
        match stream.read(&mut line[length..]) {
            Ok(n) if n > 0 => length += n,
            _ => return None,
        }
    }
    Some((line, length))
}

/// BYTES to the client, within DEADLINE however slowly it reads.
fn inspect_write(stream: &mut std::os::unix::net::UnixStream, mut bytes: &[u8], deadline: Instant) {
    use std::io::Write;
    while !bytes.is_empty() {
        let Some(left) = deadline.checked_duration_since(Instant::now()).filter(|left| !left.is_zero()) else { return };
        if stream.set_write_timeout(Some(left)).is_err() { return; }
        match stream.write(bytes) {
            Ok(n) if n > 0 => bytes = &bytes[n..],
            _ => return,
        }
    }
}

/// One client: the line `inspect', answered once. STOP ends the wait.
fn inspect_serve(mut stream: std::os::unix::net::UnixStream, stop: &std::sync::atomic::AtomicBool) {
    use std::sync::atomic::Ordering::SeqCst;
    if peer_uid(&stream) != Some(rustix::process::geteuid().as_raw()) { return; }
    let Some((line, length)) = inspect_line(&mut stream, Instant::now() + INSPECT_IO) else { return };
    if &line[..length] != b"inspect\n" { return; }
    let generation = INSPECT_REQUESTED.fetch_add(1, SeqCst) + 1;
    let deadline = Instant::now() + INSPECT_WAIT;
    while INSPECT_SERVED.load(SeqCst) < generation && Instant::now() < deadline && !stop.load(SeqCst) {
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    let mut reply = inspect_reply(INSPECT_SERVED.load(SeqCst) >= generation);
    reply.push('\n');
    inspect_write(&mut stream, reply.as_bytes(), Instant::now() + INSPECT_IO);
}

/// A store directory is used only if it is a real directory of ours that
/// no one else may read.
fn inspect_store_ready(store: &Path) -> bool {
    use std::os::unix::fs::{DirBuilderExt, MetadataExt};
    if std::fs::DirBuilder::new().recursive(true).mode(0o700).create(store).is_err() { return false; }
    std::fs::symlink_metadata(store).is_ok_and(|meta| {
        meta.is_dir() && meta.uid() == rustix::process::geteuid().as_raw() && meta.mode() & 0o077 == 0
    })
}

/// Save SNAPSHOT in STORE, then keep the newest [`INSPECT_KEEP`]. Each file
/// call after the first looks at LIVE first: stopped, none follows, and an
/// unfinished snapshot's temporary file goes.
fn inspect_save(store: &Path, snapshot: &InspectSnapshot, live: &InspectStore) -> io::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let pid = std::process::id();
    let time = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let name = format!("inspect-{pid}-{}.json", snapshot.generation);
    let temporary = store.join(format!(".{name}.tmp"));
    let mut file = OpenOptions::new().write(true).create_new(true).mode(0o600).open(&temporary)?;
    write!(file, r#"{{"v":1,"pid":{pid},"time":{time},"generation":{},"snapshot":{}}}"#, snapshot.generation, snapshot.json)?;
    file.sync_all()?;
    if live.stopped() { return std::fs::remove_file(&temporary); }
    std::fs::rename(&temporary, store.join(name))?;
    let mut saved: Vec<(SystemTime, PathBuf)> = std::fs::read_dir(store)?.filter_map(Result::ok)
        .take_while(|_| !live.stopped())
        .filter(|entry| entry.file_name().to_string_lossy().starts_with("inspect-"))
        .filter_map(|entry| Some((entry.metadata().ok()?.modified().ok()?, entry.path())))
        .collect();
    saved.sort();
    let surplus = saved.len().saturating_sub(INSPECT_KEEP);
    for (_, path) in &saved[..surplus] {
        if live.stopped() { break; }
        let _ = std::fs::remove_file(path);
    }
    Ok(())
}

fn inspect_store_thread(directory: &Path, store: &InspectStore) {
    if !store.stopped() && inspect_store_ready(directory) {
        while let Some(snapshot) = store.next() {
            let _ = inspect_save(directory, &snapshot, store);
        }
    }
    store.end();
}

/// Listen for inspect requests at DIRECTORY/inspect.sock, and keep snapshots
/// in STORE when given. DIRECTORY is private to this user (`romacs-mcp-start'
/// checks it). A socket no one answers on is a dead session's and is replaced.
// HOST(acquisition): a listening socket and its store
pub fn inspect_listen(directory: &str, store: Option<&str>) -> io::Result<()> {
    owner_guard("inspect_listen");
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    use std::os::unix::net::{UnixListener, UnixStream};
    use std::sync::atomic::Ordering::SeqCst;
    effect(Class::Acquisition, || "inspect listener".into())?;
    inspect_stop();
    let path = Path::new(directory).join("inspect.sock");
    match UnixStream::connect(&path) {
        Ok(_) => return Err(io::Error::from(io::ErrorKind::AddrInUse)),
        Err(error) if error.kind() == io::ErrorKind::ConnectionRefused => std::fs::remove_file(&path)?,
        Err(_) => {}
    }
    let listener = UnixListener::bind(&path)?;
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))?;
    let meta = std::fs::symlink_metadata(&path)?;
    let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let accepting = stop.clone();
    std::thread::Builder::new().name("romacs-inspect".into()).spawn(move || {
        for stream in listener.incoming() {
            if accepting.load(SeqCst) { return; }
            if let Ok(stream) = stream { inspect_serve(stream, &accepting); }
        }
    })?;
    let store = match store.map(PathBuf::from) {
        Some(directory) => {
            let store = std::sync::Arc::<InspectStore>::default();
            let storing = store.clone();
            std::thread::Builder::new().name("romacs-inspect-store".into())
                .spawn(move || inspect_store_thread(&directory, &storing))?;
            Some(store)
        }
        None => None,
    };
    *inspect_lock(&INSPECT_LISTENER) = Some(InspectListener { path, identity: (meta.dev(), meta.ino()), stop, store });
    inspect_target_here();
    INSPECT_ENABLED.store(true, SeqCst);
    Ok(())
}

/// Stop listening: the threads end and the socket goes, if it is still ours.
/// The store's writer has ended when this returns, so its directory can be
/// removed (a test's private state is, at once): it looks at its stop before
/// each file call, and this waits for it at most [`INSPECT_STOP_WAIT`]. Past
/// that, a file system stalled in the one call under way, this returns anyway;
/// that call may still complete, and the writer then ends making nothing more
/// (it removes its own unfinished temporary file).
// HOST(acquisition): connects to the listener to wake it (a socket, rule 1: acquisition first),
// then removes its file
pub fn inspect_stop() {
    owner_guard("inspect_stop");
    use std::os::unix::fs::MetadataExt;
    use std::sync::atomic::Ordering::SeqCst;
    counted(Class::Acquisition);
    let Some(listener) = inspect_lock(&INSPECT_LISTENER).take() else { return };
    INSPECT_ENABLED.store(false, SeqCst);
    listener.stop.store(true, SeqCst);
    if let Some(store) = &listener.store { store.stop(INSPECT_STOP_WAIT); }
    // The accept loop looks at its flag once a connection wakes it.
    let _ = std::os::unix::net::UnixStream::connect(&listener.path);
    let ours = std::fs::symlink_metadata(&listener.path).is_ok_and(|meta| (meta.dev(), meta.ino()) == listener.identity);
    if ours { let _ = std::fs::remove_file(&listener.path); }
}

// The keeper (crate romacs-keeper): the process that holds this session's
// kept descriptors and is its kept children's parent (`keeper.rs`).

/// Attach to the keeper listening at PATH.
///
/// # Errors
/// An effect a build did not perform, or the keeper's own refusal, in words.
// HOST(acquisition): a connection to the keeper
pub fn keeper_attach(path: &Path) -> Result<romacs_keeper::Client, String> {
    owner_guard("keeper_attach");
    effect(Class::Acquisition, || format!("keeper {}", bytes(path))).map_err(|e| e.to_string())?;
    romacs_keeper::Client::attach(path)
}

/// Find CLIENT's keeper again where it listens, after its exec in place.
///
/// # Errors
/// An effect a build did not perform, or no keeper of the same epoch there, in words.
// HOST(acquisition): a connection to the keeper
pub fn keeper_reconnect(client: &mut romacs_keeper::Client) -> Result<(), String> {
    owner_guard("keeper_reconnect");
    effect(Class::Acquisition, || format!("keeper {}", bytes(client.path()))).map_err(|e| e.to_string())?;
    client.reconnect()
}

/// Have CLIENT's keeper exec the binary at PROGRAM in place, and find it
/// again where it listens.
///
/// # Errors
/// An effect a build did not perform, the keeper's refusal of PROGRAM, or no keeper of the
/// same epoch after it, in words.
// HOST(acquisition): has the keeper exec in place, then reconnects to it (rule 1: acquisition first)
pub fn keeper_exec(client: &mut romacs_keeper::Client, program: &Path) -> Result<(), String> {
    owner_guard("keeper_exec");
    effect(Class::Acquisition, || format!("keeper {} exec {}", bytes(client.path()), bytes(program))).map_err(|e| e.to_string())?;
    client.exec(program)
}
