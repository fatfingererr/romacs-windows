//! The host class census (L1-0): a child of
//! `host_boundary_lint`, whose scanner lists its rows (`file_scan`) and reads
//! the HOST comments that class them.
use super::{BOUNDARY, BOUNDARY_MODULES, CLASSES, CRATES, Code, PURE_KINDS, Row, Tag, class_word, fences_state, file_scan, known, qualifier, repository, roots, scan, tokens, views};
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

/// The host functions L1b §3.2 lists as runtime-internal, each with why:
/// tagged `internal`, they count no crossing and their callers wrap
/// nothing; each keeps its world-build gate. No other function may claim it.
const RUNTIME_INTERNAL: &[(&str, &str)] = &[
    ("send_control", "the owner's channel to its master: its pings and pongs"),
    ("sealed_memfd", "a frozen region's private backing, published only by a frame's send"),
];

/// Whether the host function at ROW is tagged `internal`.
fn internal(row: &Row, comments: &[Tag]) -> bool {
    // A pure access's `internal` is its kind for a thread owner (`PURE_KINDS`).
    comments.iter().any(|t| t.path == row.path && t.item == Some(row.line)
        && t.apis.iter().any(|a| a == "internal") && !t.apis.iter().any(|a| a == "pure"))
}

/// Each classed host function gates its effect in its own body (L1b §3.2),
/// unless it is runtime-internal, which only `RUNTIME_INTERNAL`'s may be.
fn effect_faults(rows: &[Row], comments: &[Tag]) -> Vec<(String, Row)> {
    rows.iter().filter(|row| row.path == BOUNDARY).filter_map(|row| {
        let classes: Vec<&str> = comments.iter().filter(|t| t.path == row.path && t.item == Some(row.line))
            .flat_map(|t| t.apis.iter().map(String::as_str)).filter(|a| CLASSES.contains(a)).collect();
        let name = row.what.strip_prefix("fn ").unwrap_or("");
        let fault = match classes.as_slice() {
            _ if internal(row, comments) && !RUNTIME_INTERNAL.iter().any(|(f, _)| *f == name) =>
                "internal, but L1b §3.2 lists only RUNTIME_INTERNAL's functions".to_owned(),
            _ if internal(row, comments) => return None,
            [] => "unclassed, so its effect( cannot be checked".to_owned(),
            [class] if *class != "pure" && !row.effect => format!("{class}, but its body calls no effect("),
            _ => return None,
        };
        Some((fault, row.clone()))
    }).collect()
}

/// Look only in the closure passed to a wrapper named in NAMES (`vm.NAME(`,
/// `self.`, `cx.`, `Vm::` or `host::`), since the arguments are evaluated
/// before the wrapper runs.
fn wrapper_bodies(code: &Code<'_>, names: &[&str]) -> Vec<std::ops::Range<usize>> {
    (3..code.toks.len()).filter(|&i| {
        names.contains(&code.word(i)) && code.punct(i + 1, b'(')
            && ((matches!(code.word(i - 3), "Vm" | "host") && code.punct(i - 2, b':') && code.punct(i - 1, b':'))
                || (matches!(code.word(i - 2), "vm" | "self" | "cx") && code.punct(i - 1, b'.')))
    }).filter_map(|i| {
        let end = super::matching(&code.toks, i + 1);
        let mut start = i + 2;
        while start < end {
            let argument = start == i + 2 || code.punct(start - 1, b',');
            if argument && code.word(start) == "move" { start += 1; }
            if argument && code.punct(start, b'|') {
                let body = (start + 1..end).find(|&j| code.punct(j, b'|'))? + 1;
                // Wrapper closures are the final argument.
                return Some(body..end);
            }
            if [b'(', b'[', b'{'].iter().any(|&b| code.punct(start, b)) {
                start = super::matching(&code.toks, start);
            }
            start += 1;
        }
        None
    }).collect()
}

/// The wrappers a CLASS of effect runs in: a wait for a blocking one, an
/// issuance or a kept disposition (`KEPT`) for an escaping one.
fn required_wrappers(class: &str) -> Option<&'static [&'static str]> {
    match class {
        "block" => Some(&["wait"]),
        "escape" | "acquisition" => Some(&["issue", "issue_marked", "issue_with", "issue_marked_with", "kept"]),
        _ => None,
    }
}

/// CODE's wrapper bodies for CLASS.
fn bodies_for(code: &Code<'_>, class: &str) -> Vec<std::ops::Range<usize>> {
    required_wrappers(class).map_or_else(Vec::new, |names| wrapper_bodies(code, names))
}

fn host_call_faults(rel: &str, source: &str, classes: &BTreeMap<&str, &str>) -> Vec<(String, Row)> {
    let mut view = views(source);
    for (from, to) in super::outline(&view).tests {
        for byte in &mut view.code[from..to] {
            if *byte != b'\n' { *byte = b' '; }
        }
    }
    let code = Code { toks: tokens(&view.code), code: &view.code };
    let (wait, issue) = (bodies_for(&code, "block"), bodies_for(&code, "escape"));
    let newlines: Vec<usize> = source.match_indices('\n').map(|(offset, _)| offset).collect();
    (3..code.toks.len()).filter_map(|i| {
        if code.word(i - 3) != "host" || !code.punct(i - 2, b':')
            || !code.punct(i - 1, b':') || !code.punct(i + 1, b'(') {
            return None;
        }
        let name = code.word(i);
        let class = classes.get(name)?;
        required_wrappers(class)?;
        let bodies = if *class == "block" { &wait } else { &issue };
        if bodies.iter().any(|body| body.contains(&i)) { return None; }
        let wrapper = if *class == "block" { "wait" } else { "issue" };
        let line = newlines.partition_point(|&offset| offset < code.toks[i].0) + 1;
        Some((format!("{class} call outside Vm::{wrapper}("),
              Row { path: rel.to_owned(), line, what: format!("host::{name}"), effect: false }))
    }).collect()
}

/// The blocking helpers whose callers pair them, each one's own site
/// excused, by file and function, with why: the helper marks `Class::Block`
/// in its body. A caller of `poll` or `wait_blocking` that leaves it
/// unwrapped is caught at run time, as `:unpaired-waits` (L1c's gate), not
/// by this census, which cannot see such calls; a known one is tagged
/// `TODO(#436)` at its call.
const PAIRED_BY_CALLERS: &[(&str, &str, &str)] = &[
    ("subprocess.rs", "poll_millis", "the process wait under `poll`, which `Vm::wait` wraps at the paired callers"),
    ("subprocess.rs", "wait_blocking", "a child's reap, which call-process runs in `Vm::wait`"),
];

/// The block mark's one spelling a `PAIRED_BY_CALLERS` helper uses.
const BLOCK_MARK: &str = "crate::host::crossing(crate::host::Class::Block);";

/// Whether SITE, a blocking site in REL, is a `PAIRED_BY_CALLERS` helper's,
/// marked for itself: the code line just before it, comments aside, is
/// exactly `BLOCK_MARK`, a statement of its own, unconditional at the site's
/// depth, after a line that ends a statement or opens or closes a block: so
/// no attribute, on one line or several, ends above it. A mark commented
/// out, inside an `if` or any other condition, under an attribute (a `cfg`
/// compiles it out), or beside another site excuses nothing.
fn paired_by_callers(rel: &str, source: &str, site: usize) -> bool {
    let functions = functions(source);
    let Some((name, from, _)) = functions.iter().filter(|(_, from, to)| (*from..=*to).contains(&site))
        .min_by_key(|(_, from, to)| to - from) else { return false };
    if !PAIRED_BY_CALLERS.iter().any(|(file, function, _)| rel == format!("crates/romacs-vm/src/{file}") && function == name) {
        return false;
    }
    let code = views(source).code;
    let lines: Vec<&str> = std::str::from_utf8(&code).unwrap_or("").lines().collect();
    let mut above = (*from..site).rev().map(|n| lines.get(n - 1).copied().unwrap_or("").trim()).filter(|line| !line.is_empty());
    above.next() == Some(BLOCK_MARK) && above.next().is_some_and(|line| line.ends_with(['{', '}', ';']))
}

/// An exception or descriptor operation runs in the wrapper its class needs
/// (`required_wrappers`): a crossing mark records progress only, it
/// excuses nothing, except a `PAIRED_BY_CALLERS` helper's blocking site.
fn exception_effect_faults(rel: &str, source: &str, rows: &[Row], comments: &[Tag]) -> Vec<(String, Row)> {
    let view = views(source);
    let code = Code { toks: tokens(&view.code), code: &view.code };
    let newlines: Vec<usize> = source.match_indices('\n').map(|(offset, _)| offset).collect();
    let line = |i: usize| newlines.partition_point(|&offset| offset < code.toks[i].0) + 1;
    let (wait, issue) = (bodies_for(&code, "block"), bodies_for(&code, "escape"));
    let descriptors = rows.iter().filter(|r| r.path == rel).map(|r| (r.line, r.what.clone()));
    let exceptions = exception_sites(comments).into_iter().filter_map(|site| {
        let tag = site[0];
        (tag.path == rel).then_some((tag.covers?, format!("HOST({})", tag.apis.join(", "))))
    });
    let sites: BTreeMap<_, _> = exceptions.chain(descriptors).collect();
    let mut faults = Vec::new();
    for (site, what) in sites {
        let classes = comments.iter().filter(|tag| tag.path == rel && tag.covers == Some(site))
            .flat_map(|tag| tag.apis.iter().map(String::as_str));
        for class in classes {
            if required_wrappers(class).is_none() { continue }
            let (bodies, gate) = if class == "block" { (&wait, "Vm::wait(") } else { (&issue, "Vm::issue(") };
            if bodies.iter().any(|body| line(body.start) <= site && site <= line(body.end)) {
                continue;
            }
            if class == "block" && paired_by_callers(rel, source, site) {
                continue;
            }
            faults.push((format!("{class} site without {gate}"),
                         Row { path: rel.to_owned(), line: site, what: what.clone(), effect: false }));
        }
    }
    faults
}

/// FAULTS less the sites their own HOST comment qualifies (L1b-0's ruling
/// on mixed files): `thread`, a site only off the mutator, holds unless the
/// mutator reaches its function (`Reach`); `via FUNCTION`, a site whose
/// caller wraps it, holds when FUNCTION calls its function inside the
/// wrapper the fault's class needs. A qualifier that does not hold is the
/// site's fault.
fn qualified(faults: Vec<(String, Row)>, comments: &[Tag], sources: &[(String, String)], reach: &Reach) -> Vec<(String, Row)> {
    faults.into_iter().filter_map(|(fault, row)| {
        let tag = comments.iter().find(|t| t.path == row.path && t.covers == Some(row.line)
            && t.apis.iter().any(|a| qualifier(a)));
        let Some(tag) = tag else { return Some((fault, row)) };
        let item = tag.apis.iter().find(|a| qualifier(a)).expect("a qualifier");
        let source = &sources.iter().find(|(rel, _)| *rel == row.path)?.1;
        let function = enclosing(&functions(source), row.line).unwrap_or_default();
        let class = fault.split(' ').next().unwrap_or("");
        qualifier_fault(item, class, (&row.path, &function), reach).map(|fault| (fault, row))
    }).collect()
}

/// The module a file REL is: its stem, or its directory's for a `mod.rs`.
fn module(rel: &str) -> &str {
    let path = std::path::Path::new(rel);
    let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("");
    if stem == "mod" { path.parent().and_then(|p| p.file_name()).and_then(|s| s.to_str()).unwrap_or("") } else { stem }
}

/// A qualified site's fault, given the CLASS of its effect and the file
/// and FUNCTION it is in: a `thread` site the mutator reaches, or a `via`
/// whose caller wraps no call of it in the wrapper CLASS needs.
fn qualifier_fault(item: &str, class: &str, (rel, function): (&str, &str), reach: &Reach)
                   -> Option<String> {
    if item == "thread" {
        return reach.path(rel, function).map(|path| format!("thread, but the mutator reaches {function}: {path}"));
    }
    let caller = item.strip_prefix("via ")?;
    let wrappers = required_wrappers(class)?;
    if !reach.wraps(caller, wrappers, (rel, function)) {
        return Some(format!("via {caller}, which reaches {function} in no {}( closure", wrappers.join("( or ")));
    }
    // Every route must be wrapped, not only CALLER's.
    reach.path(rel, function).map(|path| format!("via {caller}, but the mutator reaches {function} unwrapped: {path}"))
}

/// The functions of SOURCE with a body: each name, first and last line.
fn functions(source: &str) -> Vec<(String, usize, usize)> {
    let view = views(source);
    let code = Code { toks: tokens(&view.code), code: &view.code };
    let newlines: Vec<usize> = source.match_indices('\n').map(|(offset, _)| offset).collect();
    let line = |i: usize| newlines.partition_point(|&offset| offset < code.toks[i].0) + 1;
    (0..code.toks.len()).filter(|&i| code.function(i)).filter_map(|i| {
        let open = code.signature_end(i);
        code.punct(open, b'{').then(|| (code.word(i + 1).to_owned(), line(i), line(code.body_end(open))))
    }).collect()
}

/// The qualified sites of REL, SOURCE whose innermost function makes no
/// call of the qualifier's runtime check: `host::assert_off_mutator()`
/// for `thread`, `host::assert_wrapped(` for `via`. It catches, in every
/// test and debug build, the method calls `Reach` does not follow.
fn unasserted_qualifiers(rel: &str, source: &str, comments: &[Tag]) -> Vec<(String, Row)> {
    let functions = functions(source);
    let lines: Vec<&str> = source.lines().collect();
    comments.iter().filter(|t| t.path == rel).filter_map(|t| {
        let check = if t.apis.iter().any(|a| a == "thread") { "assert_off_mutator()" }
            else if t.apis.iter().any(|a| a.starts_with("via ")) { "assert_wrapped(" } else { return None };
        let line = t.covers.unwrap_or(t.line);
        let (_, from, to) = functions.iter().filter(|(_, from, to)| (*from..=*to).contains(&line))
            .min_by_key(|(_, from, to)| to - from)?;
        let asserted = lines.get(from - 1..*to).is_some_and(|body| body.iter().any(|l| l.contains(check)));
        (!asserted).then(|| (format!("qualified site whose function calls no host::{check}"),
                             Row { path: rel.to_owned(), line, what: format!("HOST({})", t.apis.join(", ")), effect: false }))
    }).collect()
}

/// The name of the innermost of FUNCTIONS around LINE.
fn enclosing(functions: &[(String, usize, usize)], line: usize) -> Option<String> {
    functions.iter().filter(|(_, from, to)| (*from..=*to).contains(&line))
        .min_by_key(|(_, from, to)| to - from).map(|(name, ..)| name.clone())
}

/// A function of the crate: its file and name.
type Function = (String, String);

/// The crate's calls by name (`Reach::of`): each function's calls outside
/// any wrapper closure, and those inside one, by the wrapper's name. A call
/// resolves by its path (`module::f(` to the functions `f` of files that
/// are MODULE, `Self::f(` to the caller's own file, a bare `f(` to the
/// caller's own file's, else to every `f`, one a `use` may have brought in);
/// a method call (`.f(`) is not followed for `thread`, since its
/// receiver's type is not in the source: `host::assert_off_mutator()`,
/// which every `thread` site calls (`unasserted_threads`), catches that
/// case at run time in every test and debug build.
struct Reach {
    plain: BTreeMap<Function, Vec<Function>>,
    wrapped: BTreeMap<Function, Vec<(String, Function)>>,
    /// Each function's method calls (`.f(`) outside a wrapper, by name:
    /// followed only from a wrapper's closure (`wraps`), where the receiver
    /// may be any type and over-reaching costs a missed fault, never a false one.
    methods: BTreeMap<Function, Vec<Function>>,
    /// The functions of `prim/` and `prims/`: the mutator's entries.
    primitives: Vec<Function>,
}

/// The wrappers whose closures a call graph separates from plain calls.
const WRAPPERS: &[&str] = &["wait", "issue", "issue_marked", "issue_with", "issue_marked_with", "kept"];

impl Reach {
    fn of(sources: &[(String, String)]) -> Reach {
        let parsed: Vec<_> = sources.iter().map(|(rel, source)| (rel, views(source))).collect();
        let (impls, no_impls) = (impl_files(sources), BTreeMap::new());
        let call_sites = calls_by_name(&parsed);
        let mut defs: BTreeMap<String, Vec<Function>> = BTreeMap::new();
        let mut reach = Reach { plain: BTreeMap::new(), wrapped: BTreeMap::new(), methods: BTreeMap::new(), primitives: Vec::new() };
        for (rel, view) in &parsed {
            let code = Code { toks: tokens(&view.code), code: &view.code };
            for i in (0..code.toks.len()).filter(|&i| code.function(i)) {
                let function = ((*rel).clone(), code.word(i + 1).to_owned());
                defs.entry(function.1.clone()).or_default().push(function.clone());
                // A primitive's file's function is an entry unless it is
                // only ever called inside a wrapper's closure.
                let entry = call_sites.get(&function.1).is_none_or(|plain| *plain);
                if (rel.contains("/src/prim/") || rel.contains("/src/prims/")) && entry { reach.primitives.push(function); }
            }
        }
        for (rel, view) in &parsed {
            let code = Code { toks: tokens(&view.code), code: &view.code };
            let aliases = aliases(&code);
            let bodies: Vec<(&str, std::ops::Range<usize>)> = WRAPPERS.iter()
                .flat_map(|w| wrapper_bodies(&code, &[w]).into_iter().map(move |b| (*w, b))).collect();
            for i in (0..code.toks.len()).filter(|&i| code.function(i)) {
                let open = code.signature_end(i);
                if !code.punct(open, b'{') { continue }
                let caller = ((*rel).clone(), code.word(i + 1).to_owned());
                for j in open..code.body_end(open) {
                    let wrapper_here = bodies.iter().find(|(_, b)| b.contains(&j)).map(|(w, _)| *w);
                    if code.punct(j + 1, b'(') && j > 0 && code.punct(j - 1, b'.') && let Some(named) = defs.get(code.word(j)) {
                        match bodies.iter().find(|(_, b)| b.contains(&j)) {
                            Some((wrapper, _)) => reach.wrapped.entry(caller.clone()).or_default()
                                .extend(named.iter().map(|f| ((*wrapper).to_owned(), f.clone()))),
                            None => reach.methods.entry(caller.clone()).or_default().extend(named.iter().cloned()),
                        }
                    }
                    // A `Type::f(` call is followed only from a wrapper's closure, as a method is.
                    let resolved = if wrapper_here.is_some() { &impls } else { &no_impls };
                    for callee in callees(&code, (rel, &aliases, resolved), j, &defs) {
                        match wrapper_here {
                            Some(wrapper) => reach.wrapped.entry(caller.clone()).or_default().push((wrapper.to_owned(), callee)),
                            None => reach.plain.entry(caller.clone()).or_default().push(callee),
                        }
                    }
                }
            }
        }
        reach
    }

    /// Every function reached from FROM, each with the one it was reached
    /// from, by plain calls, and with ALL by wrapped ones too.
    fn closure(&self, from: Vec<Function>, all: bool) -> BTreeMap<Function, Option<Function>> {
        let mut seen = BTreeMap::new();
        let mut stack: Vec<(Function, Option<Function>)> = from.into_iter().map(|f| (f, None)).collect();
        while let Some((at, parent)) = stack.pop() {
            if seen.contains_key(&at) { continue }
            seen.insert(at.clone(), parent);
            let wrapped = self.wrapped.get(&at).into_iter().flatten().filter(|_| all).map(|(_, f)| f);
            let methods = self.methods.get(&at).into_iter().flatten().filter(|_| all);
            for next in self.plain.get(&at).into_iter().flatten().chain(wrapped).chain(methods) {
                stack.push((next.clone(), Some(at.clone())));
            }
        }
        seen
    }

    /// The chain from a primitive to REL's FUNCTION by plain calls, if the
    /// mutator reaches it outside its waits and issuances.
    fn path(&self, rel: &str, function: &str) -> Option<String> {
        let seen = self.closure(self.primitives.clone(), false);
        let mut at = (rel.to_owned(), function.to_owned());
        seen.get(&at)?;
        let mut chain = vec![format!("{}:{}", at.0, at.1)];
        while let Some(Some(parent)) = seen.get(&at) {
            chain.push(format!("{}:{}", parent.0, parent.1));
            at = parent.clone();
        }
        Some(chain.join(" <- "))
    }

    /// Whether CALLER (any function of that name) calls, inside a closure
    /// of one of WRAPPERS, what reaches REL's FUNCTION: by any call, a
    /// method's by name included, since all of it runs in that wrapper.
    fn wraps(&self, caller: &str, wrappers: &[&str], (rel, function): (&str, &str)) -> bool {
        let starts: Vec<Function> = self.wrapped.iter().filter(|((_, name), _)| name == caller)
            .flat_map(|(_, calls)| calls.iter().filter(|(w, _)| wrappers.contains(&w.as_str())).map(|(_, f)| f.clone()))
            .collect();
        self.closure(starts, true).contains_key(&(rel.to_owned(), function.to_owned()))
    }
}

/// The files that `impl` each type, by its name.
fn impl_files(sources: &[(String, String)]) -> BTreeMap<String, BTreeSet<String>> {
    let mut types: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for (rel, source) in sources {
        let view = views(source);
        let code = Code { toks: tokens(&view.code), code: &view.code };
        for i in (0..code.toks.len()).filter(|&i| code.word(i) == "impl") {
            let open = (i..code.toks.len()).find(|&j| code.punct(j, b'{') || code.punct(j, b';')).unwrap_or(i);
            let name = (i + 1..open).rev().map(|j| code.word(j)).find(|w| w.starts_with(char::is_uppercase));
            if let Some(name) = name { types.entry(name.to_owned()).or_default().insert(rel.clone()); }
        }
    }
    types
}

/// Each name called anywhere in PARSED: whether some call of it is outside
/// every wrapper's closure (a name called only inside them is false).
fn calls_by_name(parsed: &[(&String, super::Views)]) -> BTreeMap<String, bool> {
    let mut called: BTreeMap<String, bool> = BTreeMap::new();
    for (_, view) in parsed {
        let code = Code { toks: tokens(&view.code), code: &view.code };
        let bodies = wrapper_bodies(&code, WRAPPERS);
        for j in 1..code.toks.len() {
            if !code.punct(j + 1, b'(') || code.word(j).is_empty() || code.word(j - 1) == "fn" { continue }
            let plain = !bodies.iter().any(|b| b.contains(&j));
            *called.entry(code.word(j).to_owned()).or_default() |= plain;
        }
    }
    called
}

/// The functions the call at token J of CODE, in file REL with its module
/// ALIASES and the files that `impl` each type, resolves to: `Type::f(` to
/// the `f` of the files that impl TYPE.
fn callees(code: &Code<'_>, (rel, aliases, types): (&str, &BTreeMap<String, String>, &BTreeMap<String, BTreeSet<String>>), j: usize,
           defs: &BTreeMap<String, Vec<Function>>) -> Vec<Function> {
    if !code.punct(j + 1, b'(') || code.word(j).is_empty() || j < 3 || code.punct(j - 1, b'.') { return Vec::new() }
    let Some(named) = defs.get(code.word(j)) else { return Vec::new() };
    let pathed = code.punct(j - 1, b':') && code.punct(j - 2, b':');
    let module_name = if pathed { code.word(j - 3) } else { "self" };
    let module_name = aliases.get(module_name).map_or(module_name, String::as_str);
    match module_name {
        "host" | "" => Vec::new(),
        "Self" | "self" => named.iter().filter(|f| f.0 == rel).cloned().collect(),
        m if m.starts_with(char::is_uppercase) => named.iter().filter(|f| types.get(m).is_some_and(|files| files.contains(&f.0))).cloned().collect(),
        m => named.iter().filter(|f| module(&f.0) == m).cloned().collect(),
    }
}

/// CODE's module aliases: `use PATH::{self as ALIAS}` and `use PATH::MODULE
/// as ALIAS`, each ALIAS to the module it names.
fn aliases(code: &Code<'_>) -> BTreeMap<String, String> {
    alias_sites(code).into_iter().map(|(_, alias, module)| (alias, module)).collect()
}

/// `aliases`, each with its `as` token's index.
fn alias_sites(code: &Code<'_>) -> Vec<(usize, String, String)> {
    (2..code.toks.len()).filter(|&i| code.word(i) == "as" && code.punct(i + 2, b'}') | code.punct(i + 2, b';') | code.punct(i + 2, b','))
        .filter_map(|i| {
            let named = code.word(i - 1);
            let module = if named == "self" {
                (0..i).rev().find(|&k| code.punct(k, b'{')).and_then(|k| (k >= 3).then(|| code.word(k - 3)))?
            } else { named };
            Some((i, code.word(i + 1).to_owned(), module.to_owned()))
        }).filter(|(_, alias, module)| !alias.is_empty() && !module.is_empty()).collect()
}

/// Whether the `use` in tokens FROM..TO globs module J's group, `J::{..., *}`,
/// at the group's own level.
fn globs_group(code: &Code<'_>, j: usize, to: usize) -> bool {
    if !(code.punct(j + 1, b':') && code.punct(j + 2, b':') && code.punct(j + 3, b'{')) { return false }
    let mut depth = 0usize;
    for k in j + 3..to {
        if code.punct(k, b'{') { depth += 1 }
        if code.punct(k, b'}') { depth -= 1; if depth == 0 { return false } }
        if depth == 1 && code.punct(k, b'*') { return true }
    }
    false
}

/// The files whose code never runs on a mutator inside a segment (L1b
/// §3.2's runtime-internal sites), so none of their host access sits in
/// `Vm::wait` or `Vm::issue`: each with why. A file that mixes mutator
/// code with such code is not here.
const OFF_MUTATOR: &[(&str, &str)] = &[
    ("main.rs", "romacs-vm's batch driver: its stdio and exits come before or after an evaluation, never inside one"),
    ("bin/romacs-vm-census.rs", "a standalone tool binary, no session"),
    ("bin/romacs-vm-image.rs", "a standalone image tool binary, no session"),
    ("bin/romacs-vm-isolate.rs", "the isolate worker's entry: its stderr and exit come before or after the worker's VM runs"),
    ("bin/romacs-vm-load.rs", "a standalone load tool binary, no session"),
    ("bin/romacs-vm-read.rs", "a standalone reader tool binary, no session"),
    ("compiled_lisp/background.rs", "the background compiler's host thread, which holds paths and strings, never the heap"),
];

/// The files that run an escape in `host::kept(`, with the disposition
/// DESIGN §2.3 gives it there (`cache` or `owned`) and why.
const KEPT: &[(&str, &str)] = &[
    ("compiled_lisp/store.rs", "cache: the compiled-Lisp store, content-keyed, its writes during a load derived"),
    ("compiled_lisp/mod.rs", "cache: a compile's own record file, and a stored artifact's inputs asked again"),
    ("image.rs", "cache: an image store's content-addressed files, the source cache's among them"),
    ("source_cache/persistent.rs", "cache: the source cache's store, derived (DESIGN §1.1)"),
    ("source_cache.rs", "cache: the source cache's directory and its clearing, derived (DESIGN §1.1)"),
    ("prims/filelock.rs", "owned: a fresh, uncontended lock file, which replay removes while it still names this session"),
    ("world/store.rs", "cache: the world store's identity check, its facts asked again and its digest cache"),
];

/// Whether REL is compiled for a test only (a `_tests.rs` file or a
/// `tests` directory's), so no session runs it.
fn test_only(rel: &str) -> bool {
    // prims/block_test_hooks.rs builds under the `test-hooks` feature alone (build.rs `source_gate`).
    rel.ends_with("_tests.rs") || rel.ends_with("/tests.rs") || rel.contains("/tests/") || rel.ends_with("/prims/block_test_hooks.rs")
}

/// SOURCE's `host::NAME(` calls, each a fault named FAULT.
fn host_calls(rel: &str, source: &str, name: &str, fault: &str) -> Vec<(String, Row)> {
    let view = views(source);
    let code = Code { toks: tokens(&view.code), code: &view.code };
    let newlines: Vec<usize> = source.match_indices('\n').map(|(offset, _)| offset).collect();
    (3..code.toks.len()).filter(|&i| code.word(i) == name && code.word(i - 3) == "host" && code.punct(i + 1, b'('))
        .map(|i| (fault.to_owned(), Row {
            path: rel.to_owned(), line: newlines.partition_point(|&offset| offset < code.toks[i].0) + 1,
            what: format!("host::{name}"), effect: false })).collect()
}

/// SOURCE's `host::kept(` calls, each a fault unless REL is in `KEPT`.
fn kept_faults(rel: &str, source: &str) -> Vec<(String, Row)> {
    if KEPT.iter().any(|(file, _)| rel == format!("crates/romacs-vm/src/{file}")) { return Vec::new() }
    host_calls(rel, source, "kept", "host::kept( outside KEPT")
}

/// SOURCE's `host::gap(` and `crossing::gap(` calls, each a fault until
/// `declared` finds its `GAP` tag: the runtime asserts permit exactly the
/// tagged gaps. A `use` of the helper is a fault of its own, so no bare or
/// renamed call escapes the tag; `host.rs`'s re-export is the one `use` of
/// it, and inside the host modules, where its bare name resolves, a bare
/// call is refused too.
fn gap_faults(rel: &str, source: &str) -> Vec<(String, Row)> {
    const FAULT: &str = "host::gap( without a TODO(#436) tag";
    let view = views(source);
    let code = Code { toks: tokens(&view.code), code: &view.code };
    let newlines: Vec<usize> = source.match_indices('\n').map(|(offset, _)| offset).collect();
    let row = |i: usize, what: &str| Row { path: rel.to_owned(), line: newlines.partition_point(|&offset| offset < code.toks[i].0) + 1,
                                           what: what.to_owned(), effect: false };
    // `use` statements' token ranges. The helper is called fully qualified
    // or not at all: a `use` naming it, aliasing `host` or `crossing`, or
    // globbing them is refused, so no other spelling can reach it.
    let uses: Vec<(usize, usize)> = (0..code.toks.len()).filter(|&i| code.word(i) == "use")
        .map(|i| (i, (i..code.toks.len()).find(|&j| code.punct(j, b';')).unwrap_or(code.toks.len()))).collect();
    let in_use = |i: usize| uses.iter().any(|&(from, to)| (from..to).contains(&i));
    let mut faults = Vec::new();
    for i in 3..code.toks.len() {
        if code.word(i) != "gap" || !matches!(code.word(i - 3), "host" | "crossing") || in_use(i) { continue }
        if code.punct(i + 1, b'(') {
            faults.push((FAULT.to_owned(), row(i, "host::gap")));
        } else {
            // A reference, to be called later: no tag would sit by its call.
            faults.push(("host::gap referenced, not called: call it as host::gap(".to_owned(), row(i, "host::gap")));
        }
    }
    if rel == BOUNDARY || rel.starts_with("crates/romacs-vm/src/host/") {
        for i in 1..code.toks.len() {
            let qualified = i >= 3 && code.punct(i - 1, b':') && matches!(code.word(i - 3), "host" | "crossing");
            if code.word(i) == "gap" && !qualified && code.word(i - 1) != "fn" && !in_use(i) {
                faults.push(("host::gap unqualified: call it as host::gap(".to_owned(), row(i, "host::gap")));
            }
        }
    }
    // An alias by the import parser's own reading (`aliases`), grouped
    // `{self as x}` included, and a glob plain or grouped.
    let alias_sites = alias_sites(&code);
    for &(from, to) in &uses {
        // The re-export: `host.rs`'s own `pub use crossing::{..., gap, ...}`.
        let reexport = rel == BOUNDARY && from > 0 && code.word(from - 1) == "pub" && code.word(from + 1) == "crossing";
        let module = |j: usize| matches!(code.word(j), "host" | "crossing");
        let names_gap = !reexport && (from..to).any(|j| code.word(j) == "gap");
        let aliased = alias_sites.iter().any(|(i, _, m)| (from..to).contains(i) && matches!(m.as_str(), "host" | "crossing"));
        let globbed = (from..to).any(|j| module(j) && (code.punct(j + 1, b':') && code.punct(j + 2, b':') && code.punct(j + 3, b'*')
            || globs_group(&code, j, to)));
        if names_gap || aliased || globbed {
            faults.push(("host::gap imported: call it as host::gap(".to_owned(), row(from, "use host::gap")));
        }
    }
    faults
}

/// The tag of a known gap in the write log's accounting, at its site, with
/// a one-line reason: romacs#436, which L1c's zero-late gate closes.
const GAP: &str = "TODO(#436)";

/// FAULTS less the declared gaps: a fault whose line has a `GAP` comment
/// in the comment lines just above it. A gap the census cannot see (a
/// connect that blocks inside its issuance) carries the tag too.
fn declared(faults: Vec<(String, Row)>, sources: &[(String, String)]) -> Vec<(String, Row)> {
    let comment = |line: &str| line.trim_start().starts_with("//");
    faults.into_iter().filter(|(fault, row)| {
        // The gap helper imported or taken as a value: no tag can sit by
        // the call it makes later, so none declares it.
        if ["host::gap imported", "host::gap referenced", "host::gap unqualified"].iter().any(|f| fault.starts_with(f)) { return true }
        let Some((_, source)) = sources.iter().find(|(rel, _)| *rel == row.path) else { return true };
        let lines: Vec<&str> = source.lines().collect();
        !(0..row.line.saturating_sub(1)).rev().take_while(|&i| comment(lines[i])).any(|i| lines[i].contains(GAP))
    }).collect()
}

#[test]
fn a_gap_tag_declares_the_fault_under_it_alone() {
    let rel = "crates/romacs-vm/src/lib.rs";
    let source = "\
fn a() {
    // TODO(#436): a wait not paired yet
    poll();
}
fn b() {
    poll();
}
";
    let row = |line: usize| Row { path: rel.to_owned(), line, what: "host::poll".to_owned(), effect: false };
    let faults = vec![("block call outside Vm::wait(".to_owned(), row(3)), ("block call outside Vm::wait(".to_owned(), row(6))];
    let open: Vec<(String, usize)> = declared(faults, &[(rel.to_owned(), source.to_owned())]).into_iter().map(|(f, r)| (f, r.line)).collect();
    assert_eq!(open, [("block call outside Vm::wait(".to_owned(), 6)]);
}

#[test]
fn a_gap_scope_needs_its_tag() {
    let rel = "crates/romacs-vm/src/lib.rs";
    let source = "\
fn a() {
    // TODO(#436): an identity made on the mutator
    let id = crate::host::gap(|| make());
}
fn b() {
    // a scope with no tag
    crate::host::gap(|| make());
}
";
    let sources = [(rel.to_owned(), source.to_owned())];
    let open: Vec<(String, usize)> = declared(gap_faults(rel, source), &sources).into_iter().map(|(f, r)| (f, r.line)).collect();
    assert_eq!(open, [("host::gap( without a TODO(#436) tag".to_owned(), 7)]);
}

#[test]
fn only_a_listed_helper_that_marks_its_block_is_paired_by_its_callers() {
    // S34: `poll_millis` is listed and marks its block; the same body
    // unmarked, or the mark in an unlisted function, excuses nothing.
    let rel = "crates/romacs-vm/src/subprocess.rs";
    let marked = "fn poll_millis() {\n    crate::host::crossing(crate::host::Class::Block);\n    let n = unsafe { libc::poll(p, 1, 5) };\n}\n";
    let unmarked = "fn poll_millis() {\n    let n = unsafe { libc::poll(p, 1, 5) };\n}\n";
    let unlisted = "fn poll_other() {\n    crate::host::crossing(crate::host::Class::Block);\n    let n = unsafe { libc::poll(p, 1, 5) };\n}\n";
    assert!(paired_by_callers(rel, marked, 3));
    assert!(!paired_by_callers(rel, unmarked, 2));
    assert!(!paired_by_callers(rel, unlisted, 3));
    assert!(!paired_by_callers("crates/romacs-vm/src/twin.rs", marked, 3));
    // S34: a mark commented out is none, and a mark beside one site
    // excuses no second site in the same body.
    let commented = "fn poll_millis() {\n    // crate::host::crossing(crate::host::Class::Block);\n    let n = unsafe { libc::poll(p, 1, 5) };\n}\n";
    assert!(!paired_by_callers(rel, commented, 3));
    let second = "fn poll_millis() {\n    crate::host::crossing(crate::host::Class::Block);\n    let n = unsafe { libc::poll(p, 1, 5) };\n    let m = unsafe { libc::poll(p, 1, 5) };\n}\n";
    assert!(paired_by_callers(rel, second, 3));
    assert!(!paired_by_callers(rel, second, 4));
    // A mark under a condition excuses nothing, inline or in a block.
    let guarded = "fn poll_millis() {\n    if millis == 0 { crate::host::crossing(crate::host::Class::Block); }\n    let n = unsafe { libc::poll(p, 1, 5) };\n}\n";
    assert!(!paired_by_callers(rel, guarded, 3));
    let never = "fn poll_millis() {\n    if false {\n        crate::host::crossing(crate::host::Class::Block);\n    }\n    let n = unsafe { libc::poll(p, 1, 5) };\n}\n";
    assert!(!paired_by_callers(rel, never, 5));
    // The site under its own condition, the mark unconditional before it.
    let branch = "fn poll_millis() {\n    let n = if millis != 0 {\n        crate::host::crossing(crate::host::Class::Block);\n        unsafe { libc::poll(p, 1, millis) }\n    } else { 0 };\n}\n";
    assert!(paired_by_callers(rel, branch, 4));
    // S34: a mark under any attribute, a `cfg` that compiles it out
    // included, or in another spelling, excuses nothing.
    let gated = "fn poll_millis() {\n    #[cfg(any(debug_assertions, feature = \"test-hooks\"))]\n    crate::host::crossing(crate::host::Class::Block);\n    let n = unsafe { libc::poll(p, 1, 5) };\n}\n";
    assert!(!paired_by_callers(rel, gated, 4));
    let attributed = "fn poll_millis() {\n    #[allow(unused)]\n    crate::host::crossing(crate::host::Class::Block);\n    let n = unsafe { libc::poll(p, 1, 5) };\n}\n";
    assert!(!paired_by_callers(rel, attributed, 4));
    let lines = "fn poll_millis() {\n    #[cfg(any(\n        debug_assertions,\n        feature = \"test-hooks\",\n    ))]\n    crate::host::crossing(crate::host::Class::Block);\n    let n = unsafe { libc::poll(p, 1, 5) };\n}\n";
    assert!(!paired_by_callers(rel, lines, 7));
    let spelled = "fn poll_millis() {\n    crate::host::crossing(if on { crate::host::Class::Block } else { crate::host::Class::Pure });\n    let n = unsafe { libc::poll(p, 1, 5) };\n}\n";
    assert!(!paired_by_callers(rel, spelled, 3));
}

#[test]
fn a_gap_scope_by_another_spelling_needs_its_tag_too() {
    // S33: the helper reached through `crossing`, or imported to be called
    // bare or renamed, is no way around the tag.
    let rel = "crates/romacs-vm/src/lib.rs";
    let source = "\
use crate::host::crossing::gap as hush;
fn a() {
    crate::host::crossing::gap(|| make());
    hush(|| make());
}
";
    let sources = [(rel.to_owned(), source.to_owned())];
    let open: Vec<(String, usize)> = declared(gap_faults(rel, source), &sources).into_iter().map(|(f, r)| (f, r.line)).collect();
    assert_eq!(open, [("host::gap( without a TODO(#436) tag".to_owned(), 3), ("host::gap imported: call it as host::gap(".to_owned(), 1)]);
}

#[test]
fn a_gap_scope_through_a_module_alias_or_a_value_needs_its_tag() {
    // S33: `host` aliased, and the helper through the alias, are refused
    // at their `use`; the helper taken as a value is refused, tagged or not.
    let rel = "crates/romacs-vm/src/lib.rs";
    let source = "\
use crate::host as h;
use h::gap as hush;
use crate::host::crossing::*;
fn a() {
    // TODO(#436): a value of it, tagged
    let quiet = crate::host::gap;
    hush(|| make());
}
";
    let sources = [(rel.to_owned(), source.to_owned())];
    let open: Vec<(String, usize)> = declared(gap_faults(rel, source), &sources).into_iter().map(|(f, r)| (f, r.line)).collect();
    assert_eq!(open, [("host::gap referenced, not called: call it as host::gap(".to_owned(), 6),
                      ("host::gap imported: call it as host::gap(".to_owned(), 1),
                      ("host::gap imported: call it as host::gap(".to_owned(), 2),
                      ("host::gap imported: call it as host::gap(".to_owned(), 3)]);
}

#[test]
fn a_bare_gap_call_in_the_host_modules_is_refused() {
    // S33: `gap` resolves bare in `host.rs` (its re-export) and in
    // `crossing.rs` (its definition); a call there is qualified and tagged
    // as anywhere else, and no `use` but the re-export names it.
    let source = "\
pub use crossing::{Class, gap};
use crossing::gap as hush;
pub fn gap<R>(f: impl FnOnce() -> R) -> R { f() }
fn a() {
    // TODO(#436): tagged, and still bare
    gap(|| make());
    // TODO(#436): qualified and tagged
    crossing::gap(|| make());
}
";
    let faults = |rel: &str| -> Vec<(String, usize)> {
        let sources = [(rel.to_owned(), source.to_owned())];
        declared(gap_faults(rel, source), &sources).into_iter().map(|(f, r)| (f, r.line)).collect()
    };
    let bare = ("host::gap unqualified: call it as host::gap(".to_owned(), 6);
    let imported = |line| ("host::gap imported: call it as host::gap(".to_owned(), line);
    assert_eq!(faults(BOUNDARY), [bare.clone(), imported(2)]);
    assert_eq!(faults("crates/romacs-vm/src/host/crossing.rs"), [bare, imported(1), imported(2)]);
}

#[test]
fn a_gap_scope_through_a_grouped_alias_or_glob_needs_its_tag() {
    // S33: `host` aliased or globbed inside a group, beside other names,
    // is refused at its `use` as the plain forms are.
    let rel = "crates/romacs-vm/src/lib.rs";
    let source = "\
use crate::host::{self as effects, Class};
use crate::host::{*, Class};
use crate::host::crossing::{Class, *};
use crate::host::{Class, crossing::{self as c}};
use crate::host::{Class, Policy};
fn a() {
    effects::gap(|| make());
}
";
    let sources = [(rel.to_owned(), source.to_owned())];
    let open: Vec<(String, usize)> = declared(gap_faults(rel, source), &sources).into_iter().map(|(f, r)| (f, r.line)).collect();
    let imported = |line| ("host::gap imported: call it as host::gap(".to_owned(), line);
    assert_eq!(open, [imported(1), imported(2), imported(3), imported(4)]);
}

#[test]
fn host_effects_hold() {
    let base = repository();
    let (_, comments, rows) = scan(&base, CRATES.iter().flat_map(|c| roots(&base.join(c))).collect());
    let mut faults = effect_faults(&rows, &comments);
    // A runtime-internal function's callers wrap nothing.
    let classes: BTreeMap<&str, &str> = rows.iter().filter(|r| r.path == BOUNDARY && !internal(r, &comments))
        .filter_map(|r| {
            let name = r.what.strip_prefix("fn ")?;
            let class = comments.iter().filter(|t| t.path == BOUNDARY && t.item == Some(r.line))
                .flat_map(|t| t.apis.iter().map(String::as_str)).find(|a| CLASSES.contains(a))?;
            Some((name, class))
        }).collect();
    let sources: Vec<(String, String)> = super::rust_files(&base.join("crates/romacs-vm/src")).into_iter()
        .map(|path| (path.strip_prefix(&base).unwrap().to_string_lossy().into_owned(), std::fs::read_to_string(&path).unwrap()))
        .collect();
    let listed = |rel: &str, list: &[(&str, &str)]| list.iter().any(|(file, _)| rel == format!("crates/romacs-vm/src/{file}"));
    for (rel, source) in &sources {
        faults.extend(gap_faults(rel, source));
        let off = listed(rel, OFF_MUTATOR);
        if off || rel == BOUNDARY || rel.starts_with(BOUNDARY_MODULES) || test_only(rel) { continue }
        faults.extend(host_call_faults(rel, source, &classes));
        faults.extend(exception_effect_faults(rel, source, &rows, &comments));
        faults.extend(kept_faults(rel, source));
        faults.extend(unasserted_qualifiers(rel, source, &comments));
    }
    // The embedder may reach a gap scope too (`romacs_vm::host::gap`).
    let mut tagged = sources.clone();
    for path in super::rust_files(&base.join("crates/romacs-vm-gui/src")) {
        let rel = path.strip_prefix(&base).unwrap().to_string_lossy().into_owned();
        let source = std::fs::read_to_string(&path).unwrap();
        faults.extend(gap_faults(&rel, &source));
        tagged.push((rel, source));
    }
    let mutator: Vec<(String, String)> = sources.iter().filter(|(rel, _)| !test_only(rel)).cloned().collect();
    let faults = declared(qualified(faults, &comments, &sources, &Reach::of(&mutator)), &tagged);
    assert!(faults.is_empty(), "host effects: {} ungated host functions or unpaired sites:\n{}",
            faults.len(), faults.iter().map(|(f, r)| format!("  {f}: {}:{} {}", r.path, r.line, r.what)).collect::<Vec<_>>().join("\n"));
}

#[test]
fn a_thread_or_via_qualifier_holds_only_where_it_is_true() {
    let worker = "\
fn watch(child: &mut Child) {
    // HOST(process, thread, block): the job's watcher thread reaps its child
    let _ = child.wait();
}
fn reached(child: &mut Child) {
    // HOST(process, thread, block): claims a thread, but a primitive calls it through a helper
    let _ = child.wait();
}
pub(crate) fn helper(child: &mut Child) { reached(child) }
fn spawn_it(spec: &Spec) -> io::Result<i32> {
    // HOST(process, via wrapping_caller, acquisition): its caller issues it
    let child = command.spawn()?;
}
fn spawn_bare(spec: &Spec) -> io::Result<i32> {
    // HOST(process, via bare_caller, acquisition): names a caller that wraps nothing
    let child = command.spawn()?;
}
fn spawn_waited(spec: &Spec) -> io::Result<i32> {
    // HOST(process, via waiting_caller, acquisition): names a caller that waits, not issues
    let child = command.spawn()?;
}
fn spawn_both(spec: &Spec) -> io::Result<i32> {
    // HOST(process, via wrapping_both, acquisition): one caller issues it, another does not
    let child = command.spawn()?;
}
";
    let leaf = "\
fn primitive(cx: &mut Leaf, child: &mut Child) { crate::worker::helper(child); }
fn wrapping_caller(vm: &mut Vm) { vm.issue(Acquisition, || crate::worker::spawn_it(&spec)); }
fn bare_caller(vm: &mut Vm) { crate::worker::spawn_bare(&spec); }
fn waiting_caller(vm: &mut Vm) { vm.wait(\"spawn\", || crate::worker::spawn_waited(&spec)); }
fn wrapping_both(vm: &mut Vm) { vm.issue(Acquisition, || crate::worker::spawn_both(&spec)); }
fn bare_both(cx: &mut Leaf) { crate::worker::spawn_both(&spec); }
";
    let rel = "crates/romacs-vm/src/worker.rs";
    let sources = vec![(rel.to_owned(), worker.to_owned()), ("crates/romacs-vm/src/prim/leaf/fixture.rs".to_owned(), leaf.to_owned())];
    let (_, comments, _, rows) = file_scan(rel, worker);
    let faults = qualified(exception_effect_faults(rel, worker, &rows, &comments), &comments, &sources, &Reach::of(&sources));
    let faults: Vec<&str> = faults.iter().map(|(fault, _)| fault.as_str()).collect();
    assert_eq!(faults, [
        "thread, but the mutator reaches reached: crates/romacs-vm/src/worker.rs:reached <- crates/romacs-vm/src/worker.rs:helper \
         <- crates/romacs-vm/src/prim/leaf/fixture.rs:primitive",
        "via bare_caller, which reaches spawn_bare in no issue( or issue_marked( or issue_with( or issue_marked_with( or kept( closure",
        "via waiting_caller, which reaches spawn_waited in no issue( or issue_marked( or issue_with( or issue_marked_with( or kept( closure",
        "via wrapping_both, but the mutator reaches spawn_both unwrapped: crates/romacs-vm/src/worker.rs:spawn_both \
         <- crates/romacs-vm/src/prim/leaf/fixture.rs:bare_both",
    ]);
}

#[test]
fn a_thread_site_must_assert_it_runs_off_the_mutator() {
    let rel = "crates/romacs-vm/src/watcher.rs";
    let source = "\
fn asserted(child: &mut Child) {
    crate::host::assert_off_mutator();
    // HOST(process, thread, block): the watcher thread reaps its child
    let _ = child.wait();
}
fn bare(child: &mut Child) {
    // HOST(process, thread, block): claims a thread, with nothing to check it at run time
    let _ = child.wait();
}
";
    let (_, comments, _, _) = file_scan(rel, source);
    let faults = unasserted_qualifiers(rel, source, &comments);
    assert_eq!(faults.len(), 1, "{faults:?}");
    assert!(source.lines().nth(faults[0].1.line - 1).unwrap().contains("child.wait()"));
}

#[test]
fn a_file_with_only_a_host_call_is_scanned() {
    let rel = "crates/romacs-vm/src/prim/leaf/watcher.rs";
    let source = "\
fn add(cx: &mut Leaf) -> io::Result<i32> { host::inotify_add_watch(fd, name, mask) }
";
    let (_, comments, _, _) = file_scan(rel, source);
    assert!(comments.is_empty(), "the fixture carries no HOST comment");
    assert!(!test_only(rel) && !OFF_MUTATOR.iter().any(|(file, _)| rel.ends_with(file)));
    let classes = BTreeMap::from([("inotify_add_watch", "acquisition")]);
    let faults = host_call_faults(rel, source, &classes);
    assert_eq!(faults.len(), 1, "{faults:?}");
    assert_eq!(faults[0].0, "acquisition call outside Vm::issue(");
}

#[test]
fn a_classed_host_function_without_effect_fails() {
    let source = "\
// HOST(escape): truncates, but asks no gate
pub fn truncate(file: &File) -> io::Result<()> { file.set_len(0) }
// HOST(escape): asks the gate first
pub fn remove(path: &Path) -> io::Result<()> {
    effect(|| format!(\"remove {}\", bytes(path)))?;
    std::fs::remove_file(path)
}
// HOST(take): a signal taken, with no gate
pub fn take_interrupt() -> bool { INTERRUPT.swap(false, SeqCst) }
// HOST(pure): a query needs none
pub fn pid() -> u32 { 0 }
pub fn unclassed() {}
// HOST(escape, internal): the owner's channel, runtime-internal, gates no count
pub fn send_control(socket: BorrowedFd, bytes: &[u8]) -> io::Result<()> { sendmsg(socket, bytes) }
// HOST(escape, internal): claims L1b §3.2's exemption for a channel it does not list
pub fn send_report(socket: BorrowedFd, bytes: &[u8]) -> io::Result<()> { sendmsg(socket, bytes) }
";
    let (_, comments, _, rows) = file_scan(BOUNDARY, source);
    let faults: Vec<(String, String)> = effect_faults(&rows, &comments).into_iter().map(|(f, r)| (f, r.what)).collect();
    assert_eq!(faults, pairs(&[
        ("escape, but its body calls no effect(", "fn truncate"),
        ("take, but its body calls no effect(", "fn take_interrupt"),
        ("unclassed, so its effect( cannot be checked", "fn unclassed"),
        ("internal, but L1b §3.2 lists only RUNTIME_INTERNAL's functions", "fn send_report"),
    ]));

    let source = r"
fn unchecked_descriptor(output: &File, times: FileTimes) {
    // HOST(escape): timestamps are visible to other processes
    output.set_times(times);
}
fn checked_descriptor(vm: &mut Vm, output: &File, times: FileTimes) {
    vm.issue(Escape, || {
        // HOST(escape): timestamps are visible to other processes
        output.set_times(times)
    });
}
fn unchecked_exception(path: &Path) {
    // HOST(std::fs, escape): removes a directory entry
    std::fs::remove_file(path);
}
fn marked_exception(path: &Path) {
    // A crossing mark records progress only: it excuses nothing.
    host::crossing(Escape);
    // HOST(std::fs, escape): removes a directory entry
    std::fs::remove_file(path);
}
";
    let rel = "fixture.rs";
    let (_, comments, _, rows) = file_scan(rel, source);
    let faults = exception_effect_faults(rel, source, &rows, &comments);
    assert_eq!(faults.len(), 3, "{faults:?}");
    for ((fault, row), operation) in faults.iter().zip(["set_times(times)", "remove_file(path)", "remove_file(path)"]) {
        assert_eq!(fault, "escape site without Vm::issue(");
        assert!(source.lines().nth(row.line - 1).unwrap().contains(operation));
    }

    let source = std::fs::read_to_string(repository().join(BOUNDARY)).unwrap();
    let (_, comments, _, rows) = file_scan(BOUNDARY, &source);
    let truncate: Vec<_> = rows.into_iter().filter(|row| row.what == "fn truncate").collect();
    assert_eq!(truncate.len(), 1, "host truncate must stay in the census");
    let faults = effect_faults(&truncate, &comments);
    assert!(faults.is_empty(), "host truncate must call effect(: {faults:?}");
}

#[test]
fn l1b_converse_rejects_escape_outside_issue() {
    let source = r"
fn bad(vm: &mut Vm) {
    // Vm::issue(vm, Escape, || host::remove_file(path))
    host::remove_file(unwrapped);
}
fn good(vm: &mut Vm) {
    Vm::issue(vm, Escape, || host::remove_file(path));
}
fn before_issue(vm: &mut Vm) {
    Vm::issue(vm, host::remove_file(eager), || ());
}
";
    let classes = BTreeMap::from([("remove_file", "escape")]);
    let faults = host_call_faults("fixture.rs", source, &classes);
    assert_eq!(faults.len(), 2, "the unwrapped call and the eager argument: {faults:?}");
    for ((fault, row), call) in faults.iter().zip(["remove_file(unwrapped)", "remove_file(eager)"]) {
        assert_eq!(fault, "escape call outside Vm::issue(");
        assert_eq!(row.what, "host::remove_file");
        assert!(source.lines().nth(row.line - 1).unwrap().contains(call));
    }
    let rel = "crates/romacs-vm/src/prim/leaf/fileio.rs";
    let classes = BTreeMap::from([("close_file", "escape")]);
    let faults = host_call_faults(rel, &std::fs::read_to_string(repository().join(rel)).unwrap(), &classes);
    assert!(faults.is_empty(), "file close must issue through Vm::issue: {faults:?}");
}

#[test]
fn l1b_converse_rejects_unpaired_wait() {
    let source = r#"
fn bad(vm: &mut Vm) {
    let _ = "vm.wait(Block, || host::lookup_name(name))";
    host::lookup_name(unwrapped);
}
fn good(vm: &mut Vm) {
    vm.wait(Block, || { host::lookup_name(name) });
    host::lookalike(name);
}
"#;
    let classes = BTreeMap::from([("lookup_name", "block")]);
    let faults = host_call_faults("fixture.rs", source, &classes);
    assert_eq!(faults.len(), 1, "{faults:?}");
    assert_eq!(faults[0].0, "block call outside Vm::wait(");
    assert_eq!(faults[0].1.what, "host::lookup_name");
    assert!(source.lines().nth(faults[0].1.line - 1).unwrap().contains("lookup_name(unwrapped)"));

    let rel = "crates/romacs-vm/src/prim/leaf/fileio.rs";
    let source = std::fs::read_to_string(repository().join(rel)).unwrap();
    let (_, comments, _, rows) = file_scan(rel, &source);
    let faults = exception_effect_faults(rel, &source, &rows, &comments);
    let waits: Vec<_> = faults.iter().filter(|(fault, _)| fault.starts_with("block")).collect();
    assert!(waits.is_empty(), "FIFO descriptor poll must be paired: {waits:?}");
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
