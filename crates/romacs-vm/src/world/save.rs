//! Live images (lane live-image, S1): the live VM copied at idle into the
//! save arena (`arena::open_save`) and written as an image a worker adopts
//! in place of the world (`image::restore_live`).
//!
//! A pass copies the VM in steps (`Schema::copy_step`) of at most the
//! budget its caller gives, from the command loop's idle: the VM is read,
//! never written, and the copy's allocations come from the save arena
//! (`arena::Routing`), so it shares nothing with the live heap. If anything
//! ran between two steps (Lisp, or a collection, or an allocation through
//! the funnels), the pass is abandoned and its arena dropped whole; the
//! next one starts over. A completed copy is written by a thread of its
//! own, which owns it from then on, and the arena is dropped once it is
//! written. The image's generation is the slots' write generation when
//! the pass began (`Slots::advance`): what was written since is what a
//! worker of the image has not seen.
use super::arena;
use crate::Vm;
use romacs_snapshot::{Copier, Partial, Schema};
use std::mem::ManuallyDrop;
use std::path::PathBuf;
use std::time::Duration;

/// What a step did (`Vm::live_image_step`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stepped {
    /// No pass is running or asked for.
    Idle,
    /// The copy goes on at the next step.
    Copying,
    /// The pass ended without a copy: something ran since the last step, or
    /// the VM could not be copied (`Saver::refused`).
    Abandoned,
    /// The copy is done, and being written.
    Copied,
}

/// One image written, and how its pass went.
#[derive(Clone, Debug)]
pub struct Written {
    pub path: PathBuf,
    /// When it was written.
    pub at: std::time::SystemTime,
    pub generation: u32,
    pub key: [u8; 32],
    pub bytes: usize,
    pub pass: Report,
}

/// How a pass went: its steps' durations, in microseconds, its length,
/// and the save arena's size once the copy was done.
#[derive(Clone, Debug, Default)]
pub struct Report {
    pub steps: Vec<u32>,
    /// Each step's CPU time on the VM's thread, in microseconds: its wall
    /// time less what the scheduler gave other threads meanwhile.
    pub cpu: Vec<u32>,
    pub elapsed: Duration,
    /// The arena's span used, and the bytes its memory file held, as the
    /// writer found them.
    pub arena: (usize, u64),
    /// Shared allocations copied once.
    pub shared: usize,
    /// The free entries of the VM's tables, which the copy keeps as entries
    /// no value names (`Table::copied`), and the bytes they take.
    pub tombstones: (usize, usize),
    /// How long the writer took, once written.
    pub written: Duration,
    /// The slowest steps by their CPU time: each one's microseconds, where
    /// it began and where it ended (`Partial::path`), the slowest first.
    pub slowest: Vec<(u32, Vec<usize>, Vec<usize>)>,
}

/// The slow steps a report keeps.
const SLOWEST: usize = 8;

/// The live image a session asks for (`romacs--live-image-start`): where
/// it goes, and the world it derives from.
#[derive(Clone)]
struct Asked {
    dir: PathBuf,
    world: [u8; 32],
}

/// What a live image held of each symbol beyond its value, by slot: its
/// function's version (`Slot::version`), whether and how it may be
/// buffer-local, whether it is declared special, and whether its value
/// cell was bound. A spawn from the image carries a written symbol's value
/// and plist only while the first three are as the image held them
/// (`Vm::live_image_delta`); one void in the image and void still is as the
/// image held it, whatever wrote it meanwhile (a `let', a `put'). Taken as
/// the pass begins, in this process's heap, never the arena's.
#[derive(Clone, Default)]
pub(crate) struct Marks(Vec<Mark>);

/// One symbol's `Marks`.
#[derive(Clone, Copy)]
struct Mark {
    version: u64,
    localness: crate::Localness,
    special: bool,
    bound: bool,
}

impl Marks {
    /// What VM holds of each symbol now.
    fn of(vm: &Vm) -> Self {
        Self(vm.slots.iter().enumerate().map(|(at, slot)| Mark { version: slot.version, localness: slot.localness,
                                                             special: slot.declared_special, bound: vm.var(at) != crate::Value::UNBOUND }).collect())
    }
}

/// Why a spawn cannot start from the last live image: a symbol written
/// since whose function, localness or special declaration changed, which
/// no value carried to the child can say.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Stale {
    Function,
    Local,
    Special,
}

/// A pass under way: the copy so far, in the save arena, and what the VM
/// was when the last step ended.
struct Pass {
    copier: ManuallyDrop<Copier>,
    partial: ManuallyDrop<Partial>,
    guard: Guard,
    generation: u32,
    started: std::time::Instant,
    tombstones: (usize, usize),
    timings: Timings,
}

/// A pass's steps so far, as its report gives them (`Report`).
#[derive(Default)]
struct Timings {
    wall: Vec<u32>,
    cpu: Vec<u32>,
    slowest: Vec<(u32, Vec<usize>, Vec<usize>)>,
}

impl Timings {
    /// A step from FROM (wall and CPU time) to now, which began at BEGAN
    /// and ended at ENDED (`Partial::path`).
    fn note(&mut self, from: (std::time::Instant, Duration), began: Vec<usize>, ended: Vec<usize>) {
        self.wall.push(micros(from.0.elapsed()));
        let took = micros(thread_cpu().saturating_sub(from.1));
        self.cpu.push(took);
        if self.slowest.len() < SLOWEST || self.slowest.last().is_some_and(|&(least, ..)| took > least) {
            self.slowest.push((took, began, ended));
            self.slowest.sort_unstable_by(|a, b| b.0.cmp(&a.0));
            self.slowest.truncate(SLOWEST);
        }
    }
}

/// What changes whenever anything runs in the VM: the calls entered (any
/// Lisp), what the funnels handed out, the last collection's epoch and the
/// function definitions.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Guard {
    calls: usize,
    allocated: u64,
    collected: u64,
    defined: u64,
}

impl Guard {
    fn of(vm: &Vm) -> Self {
        Self { calls: vm.calls_entered(), allocated: vm.allocation.allocated, collected: vm.allocation.since, defined: vm.world_version }
    }
}

/// This process's live images: the one asked for, the pass under way, the
/// writer, and what the last ones did. Never copied (`Vm::live_image`).
#[derive(Default)]
pub(crate) struct Saver {
    asked: Option<Asked>,
    pass: Option<Pass>,
    writer: Option<std::thread::JoinHandle<Result<(Written, Marks), String>>>,
    last: Option<Written>,
    /// The marks of the last image written.
    last_marks: Option<Marks>,
    /// Passes abandoned, and why the last one was.
    abandoned: u64,
    why: Option<String>,
}

impl Saver {
    /// Whether a pass should start: asked for, none running or writing.
    fn wants_start(&self) -> bool {
        self.asked.is_some() && self.pass.is_none() && self.writer.is_none()
    }

    /// Begin a pass at GENERATION, the VM being GUARD now, its copier with
    /// room for SHARED shared allocations; abandoned at once when no save
    /// arena could be opened. Its first step is its beginning, from BEGAN
    /// (wall and CPU time) on.
    fn begin(&mut self, generation: u32, guard: Guard, shared: usize, tombstones: (usize, usize), began: (std::time::Instant, Duration)) {
        if let Err(why) = arena::open_save() {
            self.abandon(&why);
            return;
        }
        let copier = {
            let _routing = arena::Routing::begin();
            Copier::with_room(shared)
        };
        let pass = Pass { copier: ManuallyDrop::new(copier), partial: ManuallyDrop::new(Partial::default()), guard,
                          generation, started: began.0, tombstones, timings: Timings::default() };
        // Its first step is its beginning.
        let pass = self.pass.insert(pass);
        pass.timings.note(began, Vec::new(), vec![0]);
    }

    /// Abandon the pass for WHY, or refuse one: its copy is given up with
    /// the arena, unread, and none starts until Lisp asks again, after its
    /// own quiet time (lisp/vm/live-image.el).
    fn abandon(&mut self, why: &str) {
        if self.pass.take().is_some() {
            arena::close_save();
        }
        self.asked = None;
        self.why = Some(why.to_owned());
        self.abandoned += 1;
    }

    /// The writer's outcome, once it ended.
    fn poll_writer(&mut self) {
        if self.writer.as_ref().is_some_and(std::thread::JoinHandle::is_finished) {
            match self.writer.take().map(std::thread::JoinHandle::join) {
                Some(Ok(Ok((written, marks)))) => {
                    self.last = Some(written);
                    self.last_marks = Some(marks);
                }
                Some(Ok(Err(why))) => self.why = Some(why),
                Some(Err(_)) => self.why = Some("the live image's writer panicked".into()),
                None => {}
            }
        }
    }

    /// One step of the pass under way on VM, of at most BUDGET.
    fn step(&mut self, vm: &Vm, budget: Duration) -> Stepped {
        let Some(pass) = &mut self.pass else { return Stepped::Idle };
        if pass.guard != Guard::of(vm) {
            self.abandon("the VM ran between two steps");
            return Stepped::Abandoned;
        }
        // HOST(Instant::now, pure): a step's start, for its budget and its report
        let start = std::time::Instant::now();
        let cpu = thread_cpu();
        let path = pass.partial.path();
        pass.copier.until(Some(start + budget));
        let copied = {
            let Some(_routing) = arena::Routing::begin() else {
                self.abandon("the save arena is gone");
                return Stepped::Abandoned;
            };
            let (copier, partial) = (&mut *pass.copier, &mut *pass.partial);
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| vm.copy_step(partial, copier)))
        };
        match copied {
            Ok(None) => {
                let ended = pass.partial.path();
                pass.timings.note((start, cpu), path, ended);
                Stepped::Copying
            }
            Ok(Some(copy)) => {
                self.finish(copy, (start, cpu), path);
                Stepped::Copied
            }
            Err(panic) => {
                let why = panic.downcast_ref::<String>().cloned().or_else(|| panic.downcast_ref::<&str>().map(|s| (*s).to_owned()));
                drop(panic);
                self.abandon(&format!("the copy panicked: {}", why.unwrap_or_default()));
                Stepped::Abandoned
            }
        }
    }

    /// The pass's COPY is done, in the step from STEP (wall and CPU time)
    /// on, which began at PATH: handed to a writer with the pass's
    /// bookkeeping, which the writer frees.
    fn finish(&mut self, copy: Vm, step: (std::time::Instant, Duration), path: Vec<usize>) {
        let (Some(pass), Some(asked)) = (self.pass.take(), self.asked.take()) else { return };
        let Pass { copier, partial, generation, started, tombstones, mut timings, .. } = pass;
        let shared = copier.shared_count();
        let copy = {
            let _routing = arena::Routing::begin();
            Copy { vm: Box::new(copy), copier: ManuallyDrop::into_inner(copier), partial: ManuallyDrop::into_inner(partial) }
        };
        timings.note(step, path, Vec::new());
        let Timings { wall, cpu, slowest } = timings;
        let report = Report { steps: wall, cpu, elapsed: started.elapsed(), arena: (0, 0), shared, tombstones, written: Duration::ZERO, slowest };
        let previous = self.last.as_ref().map(|written| written.path.clone());
        let spawned = std::thread::Builder::new().name("romacs-live-image".into())
            // HOST(pure): starts a thread of this process, no outside resource (rule 5)
            .spawn(move || write(copy, &asked, generation, previous, report));
        match spawned {
            Ok(writer) => self.writer = Some(writer),
            Err(error) => {
                // The copy went with the closure the spawn dropped.
                arena::close_save();
                self.why = Some(format!("no writer thread: {error}"));
            }
        }
    }
}

/// TIME in whole microseconds, saturated.
fn micros(time: Duration) -> u32 {
    u32::try_from(time.as_micros()).unwrap_or(u32::MAX)
}

/// This thread's CPU time so far.
fn thread_cpu() -> Duration {
    // HOST(rustix::query, pure): this thread's CPU clock, for a pass's report
    let now = rustix::time::clock_gettime(rustix::time::ClockId::ThreadCPUTime);
    Duration::new(u64::try_from(now.tv_sec).unwrap_or(0), u32::try_from(now.tv_nsec).unwrap_or(0))
}

/// A completed copy, which its writer thread owns, with the pass's
/// bookkeeping, which points into it.
struct Copy {
    vm: Box<Vm>,
    copier: Copier,
    partial: Partial,
}

// UNSAFE(a VM is !Send for its Rc's; the copy is moved to the one thread that uses it)
// SAFETY: every allocation the copy and the pass's bookkeeping hold was
// made by the pass, in the save arena (`arena::Routing`), and nothing
// outside them refers to any: no `Rc`, `Arc` or cell of the copy is shared
// with the live VM or any other value (`romacs_snapshot::copy`), and the
// copier's pointers are to the copy's. They are moved whole to the writer,
// which alone uses them from then on.
unsafe impl Send for Copy {}

/// The key of the live image of WORLD at GENERATION, for this build.
#[must_use]
pub fn live_key(world: &[u8; 32], generation: u32) -> [u8; 32] {
    use sha2::Digest;
    let mut hash = sha2::Sha256::new();
    hash.update(b"live image\n");
    hash.update(crate::isolate::build_id().as_bytes());
    hash.update(b"\n");
    hash.update(world);
    hash.update(generation.to_le_bytes());
    hash.finalize().into()
}

/// The file of this session's live image at GENERATION in DIR.
fn image_path(dir: &std::path::Path, generation: u32) -> PathBuf {
    // HOST(std::process::id, pure): the session's process names its images
    dir.join(format!("live-{}.{generation}.rwi", std::process::id()))
}

/// Write COPY as the live image ASKED for, at GENERATION, replacing the
/// image PREVIOUS: settled in the arena, written to a temporary file that
/// is synced and renamed into place. The arena is dropped either way.
fn write(copy: Copy, asked: &Asked, generation: u32, previous: Option<PathBuf>, mut report: Report) -> Result<(Written, Marks), String> {
    crate::host::assert_off_mutator();
    // HOST(Instant::now, pure): the writer's start, for the pass's report
    let start = std::time::Instant::now();
    report.arena = arena::save_census().map_or((0, 0), |(census, held)| (census.used, held));
    let key = live_key(&asked.world, generation);
    let written = write_copy(copy, &asked.dir, generation, key);
    arena::close_save();
    let (path, bytes, marks) = written?;
    if let Some(previous) = previous.filter(|previous| *previous != path) {
        // HOST(thread): the writer's thread, which holds no session's Vm, removes the image it replaces
        let _ = crate::host::remove_file(previous);
    }
    report.written = start.elapsed();
    // HOST(SystemTime::now, pure): when the image was written, for its report
    Ok((Written { path, at: std::time::SystemTime::now(), generation, key, bytes, pass: report }, marks))
}

/// COPY written as the image KEY to DIR, at GENERATION: its path, its
/// length, and what it holds of each symbol (`Marks`).
fn write_copy(copy: Copy, dir: &std::path::Path, generation: u32, key: [u8; 32]) -> Result<(PathBuf, usize, Marks), String> {
    crate::host::assert_off_mutator();
    let Copy { vm, copier, partial } = copy;
    // The pass's bookkeeping is the arena's: freed into it, with the copies
    // only weak pointers met (`Copier::rc_weak`).
    drop(partial);
    drop(copier);
    // The copy's symbols are the session's as they were when its pass began.
    let marks = Marks::of(&vm);
    let fields = {
        let routing = arena::Routing::begin().ok_or("the save arena is gone")?;
        let prepared = super::image::prepare_live(*vm, key);
        // A refusal is said outside the arena, which goes before it is read.
        drop(routing);
        prepared.map_err(|why| why.as_str().to_owned())?
    };
    // HOST(thread): the writer's thread, which holds no session's Vm, makes the images' directory
    crate::host::create_dir_all(dir).map_err(|e| format!("live image directory: {e}"))?;
    let path = image_path(dir, generation);
    let temporary = path.with_extension("tmp");
    // HOST(thread): the writer's thread, which holds no session's Vm, makes the image's file
    let file = crate::host::open_store_file(&temporary, crate::host::StoreOpen::Write { create: true, truncate: true })
        .map_err(|e| format!("live image: {e}"))?;
    // UNSAFE(write_save's root is a promise only this caller can keep)
    // SAFETY: FIELDS' root is the box `prepare_live` leaked in the arena for
    // this image, which the image owns from here and its restore takes back.
    let bytes = unsafe { arena::write_save(&file, fields) }.map_err(|e| format!("live image: {e}"))?;
    // HOST(thread, escape): the writer's thread, which holds no session's Vm, forces the image's writes to disk before it is renamed into place
    file.sync_all().map_err(|e| format!("live image: {e}"))?;
    // HOST(thread): the writer's thread, which holds no session's Vm, puts the image in place
    crate::host::rename(&temporary, &path).map_err(|e| format!("live image: {e}"))?;
    // HOST(thread): the writer's thread, which holds no session's Vm, makes the rename durable
    let _ = crate::host::sync_dir(dir);
    Ok((path, bytes, marks))
}

impl Vm {
    /// Ask for live images written to DIR, derived from the world WORLD:
    /// the next idle starts a pass (`live_image_step`).
    pub(crate) fn live_image_ask(&mut self, dir: PathBuf, world: [u8; 32]) {
        self.live_image.asked = Some(Asked { dir, world });
    }

    /// One step of the live image asked for, of at most BUDGET: a pass
    /// begins when none runs or writes, and the VM is at rest
    /// (`copy_at_rest`). The command loop's idle calls it while no input
    /// waits (romacs-vm-gui).
    pub fn live_image_step(&mut self, budget: Duration) -> Stepped {
        let mut saver = std::mem::take(&mut self.live_image);
        saver.poll_writer();
        if saver.wants_start() {
            // HOST(Instant::now, pure): a pass's beginning is its first step
            let began = (std::time::Instant::now(), thread_cpu());
            match self.copy_at_rest() {
                // The image holds what was written before this generation.
                Ok(()) => {
                    // The last pass's count and an eighth, or before the first
                    // twice the functions: each is shared, about half of them.
                    let shared = saver.last.as_ref().map_or(2 * self.functions.len(), |last| last.pass.shared + last.pass.shared / 8);
                    saver.begin(self.slots.advance(), Guard::of(self), shared, self.tombstones(), began);
                }
                Err(why) => saver.abandon(&why),
            }
        }
        let stepped = saver.step(self, budget);
        self.live_image = saver;
        stepped
    }

    /// Abandon the live image's pass under way, or the one asked for, for
    /// WHY: the command loop's, as input arrives or a pass held timers and
    /// process output too long (romacs-vm-gui's `live_image`).
    pub fn live_image_abandon(&mut self, why: &str) {
        if self.live_image_wanted() {
            self.live_image.abandon(why);
        }
    }

    /// Whether a live image's pass runs or is asked for: the command loop's
    /// idle steps it before it blocks.
    #[must_use]
    pub fn live_image_wanted(&self) -> bool {
        self.live_image.asked.is_some() || self.live_image.pass.is_some()
    }

    /// The free entries of the VM's tables, and the bytes they take: what a
    /// copy keeps of them as tombstones (`Table::copied`).
    fn tombstones(&self) -> (usize, usize) {
        fn of<T>(table: &crate::table::Table<T>) -> (usize, usize) {
            (table.unused(), table.unused() * size_of::<T>())
        }
        [of(&self.closures), of(&self.cells), of(&self.conses), of(&self.objects)]
            .into_iter().fold((0, 0), |(entries, bytes), (more, more_bytes)| (entries + more, bytes + more_bytes))
    }

    /// Why this VM cannot be copied now: execution state that only the
    /// running VM holds, which a copy cannot leave behind.
    fn copy_at_rest(&self) -> Result<(), String> {
        let checks = [
            ("stack", self.mutator.stack.is_empty() && self.mutator.stack.depth() == 0),
            ("dynamic", self.mutator.dynamic.is_empty()),
            ("eval_depth", self.mutator.eval_depth == 0),
            ("signal_handlers", self.mutator.signal_handlers.is_empty()),
            ("external_roots", self.mutator.external_roots.is_empty()),
            ("propagated_escape", self.mutator.propagated_escape.is_none()),
            ("running_engines", self.mutator.running_engines == 0),
            ("gc_holds", self.mutator.gc_holds == 0),
            ("unwinding", self.mutator.unwinding == 0),
            ("rooted_write", !self.mutator.rooted_write),
            ("deferred_writes", self.mutator.deferred_writes.is_empty()),
            // A frozen region's values point into a mapping of this process.
            ("regions", self.regions_empty()),
            // A mapped body reads the code image, which is never dropped.
            ("image", self.image.is_none()),
        ];
        if let Some((field, _)) = checks.iter().find(|(_, ok)| !ok) {
            return Err(format!("no live image: {field} is not at rest"));
        }
        self.require_no_l1_images()
    }

    /// The last live image written, without running Lisp
    /// (`romacs--live-image-state' runs it, which ends a pass).
    #[must_use]
    pub fn live_image_last(&self) -> Option<&Written> {
        self.live_image.last.as_ref()
    }

    /// What a spawn from the last live image must carry to its child: the
    /// symbols of the initial obarray written since the image (`Slots::
    /// advance`), but those EXCLUDED lists, the VM's own (named `#:...`),
    /// and those void then and now, by slot, whose values and plists go
    /// with the spawn. Or the first that cannot be carried and why: its
    /// function, localness or special declaration changed since. None
    /// without an image.
    pub(crate) fn live_image_delta(&self, excluded: &std::collections::HashSet<usize>) -> Option<Result<Vec<usize>, (usize, Stale)>> {
        let generation = self.live_image.last.as_ref()?.generation;
        let marks = self.live_image.last_marks.as_ref()?;
        let mut written = Vec::new();
        for (slot, cell) in self.slots.iter().enumerate() {
            // A symbol no name reaches is read only through what holds it;
            // the VM's own cells (the current buffer, a frame) are this
            // process's.
            if !cell.written_after(generation) || excluded.contains(&slot) || !self.initial_obarray.get(slot).copied().unwrap_or(false)
                || self.symbol_names.get(slot).is_some_and(|name| name.starts_with("#:")) {
                continue;
            }
            let fresh = Mark { version: 1, localness: crate::Localness::Never, special: false, bound: false };
            let mark = marks.0.get(slot).copied().unwrap_or(fresh);
            if !mark.bound && self.var(slot) == crate::Value::UNBOUND && cell.version == mark.version {
                continue;
            }
            // A symbol made since is new to the image: its function too.
            let unchanged_function = cell.version == mark.version && (marks.0.get(slot).is_some() || cell.function == crate::Value::UNBOUND);
            let stale = if !unchanged_function { Some(Stale::Function) }
                else if cell.localness != mark.localness { Some(Stale::Local) }
                else if cell.declared_special != mark.special { Some(Stale::Special) }
                else { None };
            if let Some(stale) = stale {
                return Some(Err((slot, stale)));
            }
            written.push(slot);
        }
        Some(Ok(written))
    }

    /// Take the writer's outcome when it ended: what the state says next.
    pub(crate) fn live_image_poll(&mut self) {
        self.live_image.poll_writer();
    }

    /// The live images' state: (asked, running, abandoned, why the last
    /// pass ended without one, the last written).
    pub(crate) fn live_image_state(&self) -> (bool, bool, u64, Option<&str>, Option<&Written>) {
        let saver = &self.live_image;
        (saver.asked.is_some(), saver.pass.is_some() || saver.writer.is_some(), saver.abandoned, saver.why.as_deref(), saver.last.as_ref())
    }
}
