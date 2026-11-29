//! Check host classes and thread-owner guards using the rows and HOST
//! comments from `host_boundary_lint`.
use super::{BOUNDARY, BOUNDARY_MODULES, CLASSES, CRATES, PURE_KINDS, Row, Tag, class_word, fences_state, file_scan, known, qualifier, repository, roots, scan};
use std::collections::{BTreeMap, BTreeSet};

/// The faults of ROWS and the classes their HOST COMMENTS name: none, unknown,
/// two, `pure` with an `effect(`, `pure` without one kind of `PURE_KINDS` (or
/// a kind without `pure`), or a class above nothing. A host.rs function is
/// classed above its item, a descriptor operation above its line, and an
/// exception site outside host.rs by its own comment.
fn census(rows: &[Row], comments: &[Tag]) -> Vec<(String, Row)> {
    let mut faults = Vec::new();
    let mut used = BTreeSet::new();
    let classify = |row: &Row, tags: &[&Tag], faults: &mut Vec<(String, Row)>| {
        let items: Vec<&str> = tags.iter().flat_map(|t| t.apis.iter().map(String::as_str)).collect();
        let classes: Vec<&str> = items.iter().copied().filter(|a| CLASSES.contains(a)).collect();
        // `internal` beside another class is L1b's qualifier, not a kind.
        let kinds: Vec<&str> = items.iter().copied().filter(|a| PURE_KINDS.contains(a) && (classes == ["pure"] || *a != "internal")).collect();
        let unknown: Vec<&str> = items.iter().copied().filter(|a| !class_word(a) && !known(a) && !fences_state(a) && !qualifier(a)).collect();
        let fault = if !unknown.is_empty() {
            Some(format!("unknown class `{}`", unknown.join("`, `")))
        } else if classes.is_empty() {
            Some("unclassed".to_owned())
        } else if classes.len() > 1 {
            Some(format!("two classes `{}`", classes.join("`, `")))
        } else if classes == ["pure"] && row.effect {
            Some("pure, but its body calls effect(".to_owned())
        } else if classes == ["pure"] && kinds.len() != 1 {
            Some(format!("pure needs one kind of {PURE_KINDS:?}"))
        } else if classes != ["pure"] && !kinds.is_empty() {
            Some(format!("a kind `{}` without pure", kinds.join("`, `")))
        } else {
            None
        };
        faults.extend(fault.map(|f| (f, row.clone())));
    };
    for row in rows {
        let boundary = row.path == BOUNDARY;
        let above: Vec<&Tag> = comments.iter().filter(|t| t.path == row.path
            && if boundary { t.item == Some(row.line) } else { t.covers == Some(row.line) }).collect();
        used.extend(above.iter().map(|t| (t.path.clone(), t.line)));
        classify(row, &above, &mut faults);
    }
    for site in exception_sites(comments) {
        used.extend(site.iter().map(|t| (t.path.clone(), t.line)));
        let what = site.iter().map(|t| t.apis.join(", ")).collect::<Vec<_>>().join("; ");
        let row = Row { path: site[0].path.clone(), line: site[0].line, what: format!("HOST({what})"), effect: false };
        classify(&row, &site, &mut faults);
    }
    for t in comments.iter().filter(|t| t.apis.iter().any(|a| CLASSES.contains(&a.as_str()))) {
        if !used.contains(&(t.path.clone(), t.line)) {
            let row = Row { path: t.path.clone(), line: t.line, what: format!("HOST({})", t.apis.join(", ")), effect: false };
            faults.push(("a class above nothing it classes".to_owned(), row));
        }
    }
    faults.sort_by(|a, b| (&a.1.path, a.1.line, &a.0).cmp(&(&b.1.path, b.1.line, &b.0)));
    faults
}

/// The exception comments outside host.rs that name a host API, grouped by
/// the line they cover: one site, however many comments are stacked above it.
fn exception_sites(comments: &[Tag]) -> Vec<Vec<&Tag>> {
    let mut sites: BTreeMap<(&str, usize, usize), Vec<&Tag>> = BTreeMap::new();
    for t in comments {
        let inside = t.path == BOUNDARY || t.path.starts_with(BOUNDARY_MODULES);
        let host = t.apis.iter().any(|a| !class_word(a) && !fences_state(a) && !qualifier(a));
        if !inside && host {
            // A comment that covers no line is a site of its own.
            let key = t.covers.map_or((t.path.as_str(), 0, t.line), |c| (t.path.as_str(), c, 0));
            sites.entry(key).or_default().push(t);
        }
    }
    sites.into_values().collect()
}

/// L1-0's closing rule: every host access names exactly one class.
#[test]
fn host_classes_hold() {
    let base = repository();
    let (_, comments, rows) = scan(&base, CRATES.iter().flat_map(|c| roots(&base.join(c))).collect());
    let faults = census(&rows, &comments);
    assert!(faults.is_empty(), "host classes: {} of {} host accesses need one class, `// HOST(CLASS): REASON` above \
                                each host.rs function and descriptor operation, and `// HOST(API, ..., CLASS): REASON` at \
                                an exception site; a class is one of {CLASSES:?}:\n{}",
            faults.len(), rows.len() + comments.iter().filter(|t| t.path != BOUNDARY
                && t.apis.iter().any(|a| !class_word(a) && !fences_state(a))).count(),
            faults.iter().map(|(f, r)| format!("  {f}: {}:{} {}", r.path, r.line, r.what)).collect::<Vec<_>>().join("\n"));
}

/// The census of one source file REL: each fault with what it names, no line.
fn census_of(rel: &str, source: &str) -> Vec<(String, String)> {
    let (_, comments, _, rows) = file_scan(rel, source);
    census(&rows, &comments).into_iter().map(|(fault, row)| (fault, row.what)).collect()
}

fn pairs(expected: &[(&str, &str)]) -> Vec<(String, String)> {
    expected.iter().map(|&(f, w)| (f.to_owned(), w.to_owned())).collect()
}

#[test]
fn census_lists_what_host_rs_gives_the_workspace() {
    let source = "\
pub fn open(path: &Path) -> io::Result<File> { File::open(path) }
pub(crate) fn wait(child: &Child) -> io::Result<i32> { child.wait() }
fn helper() {}
pub fn outer() {
    fn nested() {}
}
pub struct Input(File);
impl Input {
    pub fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> { self.0.read(buf) }
    fn private(&self) {}
}
impl Iterator for ReadDir {
    type Item = io::Result<DirEntry>;
    fn next(&mut self) -> Option<Self::Item> { None }
}
impl<'a> Drop for Guard<'a> {
    fn drop(&mut self) {}
}
pub trait Probe {
    fn probe(&self);
}
pub mod call_deadline {
    pub fn arm() {}
    pub(super) fn waiter() {}
    fn run() {}
}
pub unsafe extern \"C\" fn handler(signal: i32) {}
pub fn lookup(buf: [u8; 16]) -> Option<([u8; 16], usize)> { None }
#[cfg(test)]
mod tests {
    pub fn fixture() {}
}
";
    let listed: Vec<String> = census_of(BOUNDARY, source).into_iter().map(|(_, what)| what).collect();
    assert_eq!(listed, [
        "fn open", "fn wait", "fn outer", "fn Input::read", "fn ReadDir::next", "fn Guard::drop",
        "fn call_deadline::arm", "fn handler", "fn lookup",
    ]);
}

#[test]
fn a_class_above_a_host_function_classes_it() {
    let source = "\
// HOST(acquisition): makes the file
pub fn create(path: &Path) -> io::Result<File> {
    effect(|| format!(\"create {}\", bytes(path)))?;
    File::create(path)
}
/// The doc comment and attributes may come between.
// HOST(pure, internal): a regular file's bytes
#[inline]
#[allow(
    clippy::x,
)]
pub fn read_file(path: &Path) -> io::Result<Vec<u8>> { std::fs::read(path) }
// HOST(block): waits for the child
/// Either order.
pub fn wait(child: &Child) -> io::Result<i32> { child.wait() }
impl Iterator for ReadDir {
    type Item = io::Result<DirEntry>;
    // HOST(pure, internal): the next entry of a directory host.rs opened
    fn next(&mut self) -> Option<Self::Item> { None }
}
";
    assert_eq!(census_of(BOUNDARY, source), pairs(&[]));
}

#[test]
fn an_unclassed_host_write_fails() {
    let source = "\
pub fn remove_file(path: &Path) -> io::Result<()> {
    effect(|| format!(\"remove {}\", bytes(path)))?;
    std::fs::remove_file(path)
}
// Renames FROM to TO: a comment, but no HOST class.
pub fn rename(from: &Path, to: &Path) -> io::Result<()> { std::fs::rename(from, to) }
";
    assert_eq!(census_of(BOUNDARY, source), pairs(&[("unclassed", "fn remove_file"), ("unclassed", "fn rename")]));
}

#[test]
fn an_unknown_class_fails() {
    let source = "\
// HOST(escapes): a misspelt class
pub fn rename(from: &Path, to: &Path) -> io::Result<()> { std::fs::rename(from, to) }
// HOST(Escape): classes are lower case
pub fn remove(path: &Path) -> io::Result<()> { std::fs::remove_file(path) }
";
    assert_eq!(census_of(BOUNDARY, source), pairs(&[
        ("unknown class `escapes`", "fn rename"),
        ("unknown class `Escape`", "fn remove"),
    ]));
}

#[test]
fn two_classes_on_one_site_fail() {
    let source = "\
// HOST(acquisition, block): spawns, then waits
pub fn call_process(argv: &[CString]) -> io::Result<i32> { spawn(argv)?.wait() }
// HOST(escape): writes
// HOST(pure, internal): and reads
pub fn write(file: &File, bytes: &[u8]) -> io::Result<()> { Ok(()) }
";
    assert_eq!(census_of(BOUNDARY, source), pairs(&[
        ("two classes `acquisition`, `block`", "fn call_process"),
        ("two classes `escape`, `pure`", "fn write"),
    ]));
}

#[test]
fn a_pure_host_function_that_performs_an_effect_fails() {
    let source = "\
// HOST(pure, internal): claims to be a query
pub fn chmod(path: &Path, mode: u32) -> io::Result<()> {
    effect(|| format!(\"chmod {}\", bytes(path)))?;
    sys::chmod(path, mode)
}
// HOST(pure, internal): a method named effect is no effect
pub fn describe(fact: &Fact) -> String { fact.effect().to_string() }
";
    assert_eq!(census_of(BOUNDARY, source), pairs(&[("pure, but its body calls effect(", "fn chmod")]));
}

#[test]
fn a_pure_access_names_one_kind() {
    let source = "\
// HOST(pure): no kind
pub fn pid() -> u32 { 0 }
// HOST(pure, live, internal): two kinds
pub fn uid() -> u32 { 0 }
// HOST(escape, live): a kind on another class
pub fn exit() {}
// HOST(pure, internal-skipped): one kind
pub fn pending() -> bool { false }
";
    let kinds = format!("pure needs one kind of {PURE_KINDS:?}");
    assert_eq!(census_of(BOUNDARY, source), pairs(&[
        (&kinds, "fn pid"),
        (&kinds, "fn uid"),
        ("a kind `live` without pure", "fn exit"),
    ]));
}

#[test]
fn a_class_above_nothing_fails() {
    let source = "\
// HOST(escape): above a private helper, which carries none
fn helper() {}
// HOST(pure, internal): a blank line away

pub fn pid() -> u32 { 0 }
";
    assert_eq!(census_of(BOUNDARY, source), pairs(&[
        ("a class above nothing it classes", "HOST(escape)"),
        ("a class above nothing it classes", "HOST(pure, internal)"),
        ("unclassed", "fn pid"),
    ]));
}

#[test]
fn an_exception_site_outside_host_rs_names_its_class() {
    let source = "\
fn store(path: &Path, bytes: &[u8]) -> Result<(), String> {
    // HOST(std::fs): the code-image store
    std::fs::create_dir_all(path).map_err(|e| e.to_string())?;
    // HOST(std::fs, acquisition): the code-image store's new file
    std::fs::write(path.join(\"pages\"), bytes).map_err(|e| e.to_string())?;
    // HOST(std::env::var, pure, block): two classes
    let knob = std::env::var(\"KNOB\").ok();
    // HOST(std::env::var, pur): an unknown class
    let other = std::env::var(\"OTHER\").ok();
    Ok(())
}
fn state(vm: &Vm) {
    // HOST(dynamic:saved): the VM's own binding stack: no host access, no class
    let saved = vm.dynamic.last();
}
";
    assert_eq!(census_of("src/lib.rs", source), pairs(&[
        ("unclassed", "HOST(std::fs)"),
        ("two classes `pure`, `block`", "HOST(std::env::var, pure, block)"),
        ("unknown class `pur`", "HOST(std::env::var, pur)"),
    ]));
}

#[test]
fn a_descriptor_operation_outside_host_rs_names_its_class() {
    let source = "\
fn send(fd: BorrowedFd<'_>, buf: &[u8]) -> io::Result<usize> {
    rustix::net::send(fd, buf, rustix::net::SendFlags::NOSIGNAL)
}
fn wait(set: &mut [libc::pollfd]) -> i32 {
    // HOST(block): waits for a process's output
    unsafe { libc::poll(set.as_mut_ptr(), set.len() as libc::nfds_t, -1) }
}
fn print(bytes: &[u8]) {
    // HOST(escape): stdout is a send
    std::io::stdout().write_all(bytes).unwrap();
    eprintln!(\"done\");
    let text = \"println!(not code)\";
}
fn save(file: &mut File, bytes: &[u8]) -> io::Result<()> {
    // HOST(OpenOptions, std::fs, acquisition): one comment classes the API and the write
    std::fs::OpenOptions::new().append(true).open(\"log\")?.write_all(bytes)
}
#[cfg(test)]
mod tests {
    fn t() { println!(\"test output\"); }
}
";
    assert_eq!(census_of("src/lib.rs", source), pairs(&[
        ("unclassed", "descriptor:write `rustix::net::send(fd, buf, rustix::net::SendFlags::NOSIGNAL)`"),
        ("unclassed", "stdio `eprintln!(\"done\");`"),
    ]));
}

#[test]
fn stacked_classes_over_one_exception_site_fail() {
    let source = "\
fn create(path: &Path) -> std::io::Result<File> {
    // HOST(std::fs, acquisition): makes the file
    // HOST(OpenOptions, block): and claims to wait
    std::fs::OpenOptions::new().create_new(true).write(true).open(path)
}
fn read(path: &Path) -> std::io::Result<Vec<u8>> {
    // HOST(std::fs, block): a read by path
    // HOST(std::env::var): one class covers the site
    std::fs::read(std::env::var(\"P\").unwrap_or_default())
}
";
    assert_eq!(census_of("src/lib.rs", source), pairs(&[
        ("two classes `acquisition`, `block`", "HOST(std::fs, acquisition; OpenOptions, block)"),
    ]));
}

#[test]
fn a_qualified_effect_call_counts_and_a_nested_function_does_not() {
    let source = "\
// HOST(pure, internal): claims to be a query
pub fn chmod(path: &Path, mode: u32) -> io::Result<()> {
    self::effect(|| format!(\"chmod {}\", bytes(path)))?;
    sys::chmod(path, mode)
}
// HOST(pure, internal): claims to be a query
pub fn remove(path: &Path) -> io::Result<()> {
    crate::host::effect(|| format!(\"remove {}\", bytes(path)))?;
    sys::remove(path)
}
// HOST(pure, internal): another type's effect is no gate
pub fn describe(fact: &Fact) -> String { Fact::effect(fact).to_string() }
// HOST(pure, internal): a nested helper's gate is not this body's
pub fn pid() -> u32 {
    fn helper() -> io::Result<()> { effect(|| String::new()) }
    0
}
";
    assert_eq!(census_of(BOUNDARY, source), pairs(&[
        ("pure, but its body calls effect(", "fn chmod"),
        ("pure, but its body calls effect(", "fn remove"),
    ]));
}

#[test]
fn a_process_operation_outside_host_rs_names_its_class() {
    let source = "\
fn run(mut command: Command) -> io::Result<()> {
    let mut child = command.spawn()?;
    let _ = command.output()?;
    let _ = command.status()?;
    let _ = child.try_wait()?;
    let _ = child.wait()?;
    let db = Connection::open(name, false, true, true);
    // HOST(acquisition): starts the child its guard let through
    let other = command.spawn()?;
    Ok(())
}
";
    let found = census_of("src/lib.rs", source);
    assert_eq!(found, pairs(&[
        ("unclassed", "process `let mut child = command.spawn()?;`"),
        ("unclassed", "process `let _ = command.output()?;`"),
        ("unclassed", "process `let _ = command.status()?;`"),
        ("unclassed", "process `let _ = child.try_wait()?;`"),
        ("unclassed", "process `let _ = child.wait()?;`"),
        ("unclassed", "process `let db = Connection::open(name, false, true, true);`"),
    ]));
}

#[test]
fn a_descriptor_mutation_duplicate_or_query_names_its_class() {
    let source = "\
fn file(output: &File, times: FileTimes, fd: BorrowedFd<'_>) -> io::Result<()> {
    output.set_times(times)?;
    rustix::fs::fallocate(fd, FallocateFlags::empty(), 0, 4096)?;
    let copy = output.try_clone()?;
    let error = rustix::net::sockopt::socket_error(fd);
    let modes = rustix::termios::tcgetattr(fd);
    // HOST(escape): the child's own session, before exec
    unsafe { libc::setsid() };
    Ok(())
}
";
    assert_eq!(census_of("src/lib.rs", source), pairs(&[
        ("unclassed", "descriptor:write `output.set_times(times)?;`"),
        ("unclassed", "descriptor:write `rustix::fs::fallocate(fd, FallocateFlags::empty(), 0, 4096)?;`"),
        ("unclassed", "descriptor:dup `let copy = output.try_clone()?;`"),
        ("unclassed", "descriptor:read `let error = rustix::net::sockopt::socket_error(fd);`"),
        ("unclassed", "descriptor:query `let modes = rustix::termios::tcgetattr(fd);`"),
    ]));
}

#[test]
fn an_unclassed_kill_or_exit_fails() {
    let source = "\
fn stop(mut child: Child) {
    let _ = child.kill();
    // HOST(escape): the watchdog's exit, which its parent sees as the child's status
    std::process::exit(124);
}
fn give_up() {
    std::process::exit(1);
}
";
    assert_eq!(census_of("src/lib.rs", source), pairs(&[
        ("unclassed", "process `let _ = child.kill();`"),
        ("unclassed", "process `std::process::exit(1);`"),
    ]));
}

#[test]
fn a_vm_wait_is_no_process_wait() {
    let source = "\
fn pair(vm: &mut Vm, cx: &mut Leaf, child: &mut Child, kvm: &mut Child) {
    vm.wait(what, || ());
    cx.wait(\"named\", || ());
    let _ = child.wait();
    let _ = kvm.wait();
}
";
    assert_eq!(census_of("src/lib.rs", source), pairs(&[
        ("unclassed", "process `let _ = child.wait();`"),
        ("unclassed", "process `let _ = kvm.wait();`"),
    ]));
}

/// Classes a thread owner refuses (owner-heaps P1, rule 1): every class but
/// `pure`, and `pure` when it is `live` or `refused`.
fn owner_guarded(t: &Tag) -> bool {
    let has = |w: &str| t.apis.iter().any(|a| a == w);
    CLASSES.iter().any(|c| *c != "pure" && has(c)) || (has("pure") && (has("live") || has("refused")))
}

/// Where a guarded host access needs no thread owner's guard, and why.
const OWNER_GUARD_EXEMPT: &[(&str, &str)] = &[
    ("crates/romacs-vm/src/bin/", "other processes' adapters: no thread owner runs in them"),
    ("crates/romacs-vm/src/main.rs", "another process's entry: no thread owner runs in it"),
    ("crates/romacs-vm/src/owner_thread.rs", "the refusal path's own accesses: a guard would refuse again"),
    ("crates/romacs-vm/src/table/storage.rs", "the abort a master dropped under a live view ends in: the refusal path"),
    ("crates/romacs-vm/src/gap_probe.rs", "a test build's probe of the quit polls, off in every shipped build"),
    ("crates/romacs-vm/src/world/arena.rs", "the allocator: any thread's allocation reaches it, and a refusal allocates"),
    ("crates/romacs-vm/src/image.rs", "the vm2 adapter's code-image store (--image, --code-image, --cache-store), which no GUI \
        session reaches, its thread owners included"),
];

/// The operations of a row that act on a handle host.rs or a guarded site
/// made (a descriptor; a `Command` or the `Child` it spawned). One needs no
/// guard of its own only where a thread owner cannot hold such a handle at
/// all, each path's guarantee said in `HANDLES_UNREACHED`: a handle made
/// before the phase, on the master, would otherwise be a thread owner's too.
const ON_A_GUARDED_HANDLE: &[&str] = &[".spawn(", ".wait(", ".output(", ".status(", ".try_wait(", ".kill("];

/// Where no thread owner holds a handle an operation acts on, and why.
const HANDLES_UNREACHED: &[(&str, &str)] = &[
    ("crates/romacs-vm/src/prims/filesave.rs", "copy_staged's files are opened through host.rs's guarded opens, in the same call"),
    ("crates/romacs-vm/src/process_jobs.rs", "Jobs::start refuses a thread owner, and run and drain are the job's own thread's"),
    ("crates/romacs-vm/src/world/store.rs", "a world build's child is host::command's, made in the same call, which refuses a thread owner"),
    ("crates/romacs-vm/src/prim/leaf/keeper.rs", "keeper_call, every keeper operation's one entry, refuses a thread owner"),
];

/// Whether ROW acts on a guarded handle (`ON_A_GUARDED_HANDLE`): a
/// descriptor operation, or a process one on a `Command` or `Child`.
fn on_a_guarded_handle(row: &Row) -> bool {
    row.what.starts_with("descriptor:")
        || (row.what.starts_with("process ") && ON_A_GUARDED_HANDLE.iter().any(|m| row.what.contains(m)))
}

/// Whether a site in REL needs the guard: romacs-vm's own code (a crate it
/// depends on cannot reach host.rs), outside its tests and `OWNER_GUARD_EXEMPT`.
fn owner_guard_applies(rel: &str) -> bool {
    rel.starts_with("crates/romacs-vm/src/") && !rel.ends_with("_tests.rs")
        && !OWNER_GUARD_EXEMPT.iter().any(|(path, _)| rel.starts_with(path))
}

/// Whether a statement may follow LINE: it ends one, or opens a block that is
/// no `match`'s arms.
fn statement_follows(line: &str) -> bool {
    let line = line.trim_end();
    let opens_arms = line.ends_with('{') && line.split_whitespace().any(|w| w == "match");
    (line.is_empty() || line.ends_with(';') || line.ends_with('{') || line.ends_with('}')) && !opens_arms
}

/// The index of the statement LINE (an index) is part of: above it, its own
/// comments, and L1b's own marks beside a site (an assert or a count, which
/// a thread owner's guard comes before).
fn statement_start(lines: &[&str], line: usize) -> usize {
    let mark = |l: &str| ["assert_wrapped(", "assert_off_mutator(", "host::crossing("].iter().any(|m| l.contains(m)) && l.trim_end().ends_with(';');
    let mut j = line;
    loop {
        while j > 0 && (lines[j - 1].trim_start().starts_with("//") || mark(lines[j - 1])) {
            j -= 1;
        }
        if j == 0 || statement_follows(lines[j - 1]) {
            return j;
        }
        j -= 1;
    }
}

/// The line (an index) of the issuance (`Vm::issue` and its kin) whose
/// closure LINE is in, by its indentation, within its function.
fn issuance_of(lines: &[&str], line: usize) -> Option<usize> {
    let indent = |l: &str| l.len() - l.trim_start().len();
    let mut within = indent(lines[line]);
    for k in (0..line).rev().filter(|&k| !lines[k].trim().is_empty()) {
        if indent(lines[k]) >= within { continue; }
        within = indent(lines[k]);
        if [".issue(", ".issue_with(", ".issue_marked(", ".issue_marked_with("].iter().any(|w| lines[k].contains(w)) { return Some(k); }
        if lines[k].trim_start().starts_with("fn ") || lines[k].contains(" fn ") { return None; }
    }
    None
}

/// The faults of SOURCE (REL) against rule 1's guard, `owner_guard(NAME)`:
/// first in each host.rs function a guarded class heads, and the statement
/// before each guarded exception site elsewhere (before its comments, or
/// before the statement the site is part of); and against its skip, `if
/// owner_skips()`, first in each host.rs `internal-skipped` probe. Each
/// fault names its line.
fn guard_faults(rel: &str, source: &str, comments: &[Tag], rows: &[Row]) -> Vec<(String, usize)> {
    let lines: Vec<&str> = source.split('\n').collect();
    let mut faults = Vec::new();
    if rel == BOUNDARY {
        let skipped = |t: &Tag| t.apis.iter().any(|a| a == "internal-skipped");
        for t in comments.iter().filter(|t| t.path == rel && (owner_guarded(t) || skipped(t))) {
            let Some(item) = t.item else { continue };
            let open = (item - 1..lines.len()).find(|&k| lines[k].trim_end().ends_with('{'));
            let first = open.and_then(|k| lines.get(k + 1)).map_or("", |l| l.trim_start());
            // `super::` from one of host.rs's inline modules.
            let (first, want) = match first.strip_prefix("if ") {
                Some(rest) if skipped(t) => (rest.trim_start_matches("super::"), "owner_skips()"),
                _ => (first.trim_start_matches("super::"), if skipped(t) { "if owner_skips()" } else { "owner_guard(" }),
            };
            if !first.starts_with(want) {
                let want = if skipped(t) { "if owner_skips()" } else { "owner_guard" };
                faults.push((format!("not first in its function: {want} (HOST({}))", t.apis.join(", ")), t.line));
            }
        }
        return faults;
    }
    if !owner_guard_applies(rel) {
        return faults;
    }
    // Each site's comments, stacked over the line they cover: an exception
    // site's, or a descriptor operation's class.
    let mut sites: BTreeMap<usize, Vec<&Tag>> = BTreeMap::new();
    for t in comments.iter().filter(|t| t.path == rel) {
        if let Some(covers) = t.covers {
            sites.entry(covers).or_default().push(t);
        }
    }
    for (covers, site) in sites {
        if !site.iter().any(|t| owner_guarded(t)) {
            continue;
        }
        // A class alone over an operation on a guarded handle: its making
        // was the guard (`on_a_guarded_handle`).
        let classes_only = site.iter().all(|t| t.apis.iter().all(|a| class_word(a)));
        let unreached = HANDLES_UNREACHED.iter().any(|(path, _)| rel == *path);
        if classes_only && unreached && rows.iter().any(|r| r.path == rel && r.line == covers && on_a_guarded_handle(r)) {
            continue;
        }
        let start = site.iter().map(|t| t.line).min().unwrap_or(1) - 1;
        let guarded = |line: usize| {
            let j = statement_start(&lines, line);
            j > 0 && lines[j - 1].contains("owner_guard(")
        };
        // Before the site, or, for one inside an issuance, before the
        // issuance, whose own count the guard comes before.
        if !guarded(start) && !issuance_of(&lines, start).is_some_and(guarded) {
            let what = site.iter().map(|t| t.apis.join(", ")).collect::<Vec<_>>().join("; ");
            faults.push((format!("no owner_guard before the site (HOST({what}))"), site[0].line));
        }
    }
    faults
}

/// Rule 1's guard holds: a thread owner refuses each guarded host access
/// before it is made.
#[test]
fn thread_owner_guards_hold() {
    let base = repository();
    let (_, comments, rows) = scan(&base, CRATES.iter().flat_map(|c| roots(&base.join(c))).collect());
    let mut paths: Vec<&str> = comments.iter().map(|t| t.path.as_str()).collect();
    paths.dedup();
    let faults: Vec<String> = paths.iter().flat_map(|rel| {
        let source = std::fs::read_to_string(base.join(rel)).expect("a scanned file");
        guard_faults(rel, &source, &comments, &rows).into_iter().map(move |(f, line)| format!("  {f}: {rel}:{line}"))
    }).collect();
    assert!(faults.is_empty(), "thread owner guards: {} guarded host accesses lack `owner_guard(NAME)` (host.rs: first in \
                                the function; elsewhere `crate::host::owner_guard`, the statement before the site), or \
                                name an exemption in OWNER_GUARD_EXEMPT:\n{}", faults.len(), faults.join("\n"));
}

/// The guard faults of one source file REL.
fn guard_faults_of(rel: &str, source: &str) -> Vec<(String, usize)> {
    let (_, comments, _, rows) = file_scan(rel, source);
    guard_faults(rel, source, &comments, &rows)
}

#[test]
fn a_guarded_host_function_starts_with_the_guard() {
    let source = "\
// HOST(acquisition): makes the file
pub fn create(path: &Path) -> io::Result<File> {
    owner_guard(\"create\");
    File::create(path)
}
// HOST(pure, live): reads the clock
#[inline]
pub fn clock() -> u64 {
    let now = 0;
    owner_guard(\"clock\");
    now
}
// HOST(pure, internal): the recorder's own state
pub fn mode() -> u8 {
    0
}
// HOST(pure, internal-skipped): a probe between this process's threads
pub fn interrupt_pending() -> bool {
    if owner_skips() { return false; }
    PENDING.load(Ordering::Acquire)
}
// HOST(pure, internal-skipped): a probe that forgot its skip
pub fn terminate_pending() -> bool {
    TERMINATE.load(Ordering::Acquire)
}
";
    assert_eq!(guard_faults_of(BOUNDARY, source), vec![
        ("not first in its function: owner_guard (HOST(pure, live))".to_owned(), 6),
        ("not first in its function: if owner_skips() (HOST(pure, internal-skipped))".to_owned(), 22),
    ]);
}

#[test]
fn a_guarded_exception_site_has_the_guard_before_it() {
    let source = "\
fn ding() {
    crate::host::owner_guard(\"ding\");
    // HOST(escape): the terminal's bell
    let _ = std::io::stderr().write_all(b\"\\x07\");
}
fn manifest(store: &Path) -> Vec<u8> {
    crate::host::owner_guard(\"manifest\");
    let bytes =
        // HOST(std::fs, block): a read by path
        std::fs::read(store).unwrap();
    bytes
}
fn send(fd: BorrowedFd<'_>) {
    match rustix::net::send(fd, b\"\", SendFlags::NOSIGNAL) {
        // HOST(escape): a process or network send
        Err(_) => {}
        Ok(_) => {}
    }
}
fn bare() {
    // HOST(escape): stdout and stderr are sends another process reads
    println!(\"x\");
}
fn on_a_handle(output: &File, child: &mut Child) {
    // HOST(escape): writes the bytes to a file host.rs opened
    output.write_all(b\"x\").unwrap();
    // HOST(block): waits for the child a guarded spawn made
    let _ = child.wait();
}
";
    let rel = "crates/romacs-vm/src/prims/fixture.rs";
    let faults: Vec<usize> = guard_faults_of(rel, source).into_iter().map(|(_, line)| line).collect();
    assert_eq!(faults, vec![15, 21, 25, 27], "the match arm's site, the bare one, and the handle uses no guarantee covers");
    let unreached: Vec<usize> = guard_faults_of("crates/romacs-vm/src/prims/filesave.rs", source).into_iter().map(|(_, line)| line).collect();
    assert_eq!(unreached, vec![15, 21], "where a thread owner holds no handle, its uses need none");
    assert!(guard_faults_of("crates/romacs-vm/src/bin/fixture.rs", source).is_empty(), "exempt: another process");
    assert!(guard_faults_of("crates/romacs-face/src/fixture.rs", source).is_empty(), "a crate romacs-vm depends on");
}
