//! Session summary rows read directly from ring session directories
//! (`manifest.json`, `status.json`, optional `host.json` and stop/cancel
//! markers), without `SQLite`.
//!
//! Two-source rule: a session comes from disk only when `status.json` exists
//! and matches `manifest.json`'s current harness and `host.json`'s current
//! host run.  Sessions without a matching ring status (Codex, agy, pre-ring
//! legacy, or stale status left across a harness switch) are counted in
//! `legacy_count` and read from `SQLite` by the caller.

use rustix::fd::OwnedFd;
use serde_json::Value as Json;
use std::collections::HashSet;
use std::fs::File;
use std::hash::BuildHasher;
use std::io::{self, Read};
use std::path::Path;

/// Maximum bytes read from a single session metadata JSON file.
const MAX_JSON_BYTES: u64 = 4 * 1024 * 1024;

/// A nanosecond wall-clock timestamp `(seconds, nanoseconds)`.
pub type Stamp = (i64, i64);

/// A session's summary row, matching the 23 columns of
/// `romacs-agent-store--row-columns` plus `request` for idempotency lookups.
#[derive(Clone, Debug, PartialEq)]
pub struct SessionRow {
    pub id: String,
    pub dir: String,
    pub harness: String,
    pub provider: String,
    pub model: Option<String>,
    pub title: Option<String>,
    pub cwd: Option<String>,
    pub parent: Option<String>,
    pub state: String,
    pub last_time: Option<f64>,
    pub cost: Option<f64>,
    pub input_seq: Option<i64>,
    pub done_seq: i64,
    pub seen_seq: Option<i64>,
    pub settled_seq: Option<i64>,
    pub effort: Option<String>,
    pub plan: bool,
    pub permission_mode: Option<String>,
    pub context_used: Option<i64>,
    pub context_window: Option<i64>,
    pub resume_time: Option<f64>,
    pub failed: bool,
    pub plan_offer: Option<i64>,
    pub request: Option<String>,
}

/// Result of an attention-first visible-window scan (`read_window`).
#[derive(Clone, Debug)]
pub struct WindowResult {
    pub rows: Vec<SessionRow>,
    /// Unread ring session directories remaining beyond the window.
    pub more: usize,
    /// Total session directories found in the root.
    pub total: usize,
    /// Number of ring directories whose `manifest.json` was read.
    pub scanned_files: usize,
    /// Directories without a matching ring `status.json` (served from `SQLite`).
    pub legacy_count: usize,
    /// Ancestor IDs of attention rows not satisfied by a ring directory.
    pub missing_parents: Vec<String>,
}

/// Result of a full ring scan (`read_all`).
#[derive(Clone, Debug)]
pub struct AllResult {
    pub rows: Vec<SessionRow>,
    /// Directories without a matching ring `status.json` (served from `SQLite`).
    pub legacy_count: usize,
}

/// One ring candidate discovered by `read_dir` + `statx` + fast status sniff.
#[derive(Clone, Debug)]
struct RingEntry {
    id: String,
    stamp: Stamp,
    maybe_attention: bool,
}

/// Open `root` as a directory fd, or `None` when `root` does not exist.
fn open_root(root: &Path) -> io::Result<Option<OwnedFd>> {
    let flags = rustix::fs::OFlags::PATH | rustix::fs::OFlags::DIRECTORY | rustix::fs::OFlags::CLOEXEC;
    // HOST(rustix::file, acquisition): open agent state root directory for relative statx and reads
    match rustix::fs::open(root, flags, rustix::fs::Mode::empty()) {
        Ok(fd) => Ok(Some(fd)),
        Err(rustix::io::Errno::NOENT | rustix::io::Errno::NOTDIR) => Ok(None),
        Err(err) => Err(io::Error::from(err)),
    }
}

/// Read the `mtime` of `rel` under `root_fd` using `statx`, or `None` if absent.
fn statx_mtime(root_fd: &OwnedFd, rel: &str) -> Option<Stamp> {
    // HOST(rustix::file, pure): read session metadata mtime without opening the file
    let st = rustix::fs::statx(root_fd, rel, rustix::fs::AtFlags::empty(), rustix::fs::StatxFlags::MTIME).ok()?;
    Some((st.stx_mtime.tv_sec, i64::from(st.stx_mtime.tv_nsec)))
}

/// Whether `rel` exists under `root_fd`.
fn statx_exists(root_fd: &OwnedFd, rel: &str) -> bool {
    // HOST(rustix::file, pure): check presence of session marker file without opening it
    rustix::fs::statx(root_fd, rel, rustix::fs::AtFlags::empty(), rustix::fs::StatxFlags::TYPE).is_ok()
}

/// Read raw bytes of `rel` under `root_fd` into `buf` (bounded), returning true on success.
fn read_bytes_at(root_fd: &OwnedFd, rel: &str, buf: &mut Vec<u8>) -> bool {
    let flags = rustix::fs::OFlags::RDONLY | rustix::fs::OFlags::CLOEXEC | rustix::fs::OFlags::NONBLOCK;
    // HOST(rustix::file, acquisition): open session metadata file non-blocking relative to root fd
    let Ok(fd) = rustix::fs::openat(root_fd, rel, flags, rustix::fs::Mode::empty()) else {
        return false;
    };
    buf.clear();
    File::from(fd).take(MAX_JSON_BYTES).read_to_end(buf).is_ok()
}

/// Read `rel` under `root_fd` into `buf` as parsed JSON, or `None` if missing/invalid.
fn read_json_at(root_fd: &OwnedFd, rel: &str, buf: &mut Vec<u8>) -> Option<Json> {
    read_bytes_at(root_fd, rel, buf).then(|| serde_json::from_slice(buf).ok()).flatten()
}

/// Whether a directory name in the state root can be a session directory.
fn is_candidate_name(name: &str) -> bool {
    !name.is_empty() && !name.starts_with('.') && name != "marks"
}

/// List candidate subdirectory names in `root` using `d_type` when available.
fn dir_names(root: &Path) -> io::Result<Vec<String>> {
    // HOST(std::fs, read_dir, pure): list session directories under the agent state root
    let entries = match std::fs::read_dir(root) {
        Ok(it) => it,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(err) => return Err(err),
    };
    let mut out = Vec::new();
    for entry in entries.flatten() {
        let Ok(ft) = entry.file_type() else { continue };
        // HOST(Path::is_dir, Path::is_symlink, pure): inspect DirEntry d_type without extra stat
        if !ft.is_dir() && !ft.is_symlink() {
            continue;
        }
        let Ok(name) = entry.file_name().into_string() else { continue };
        if is_candidate_name(&name) {
            out.push(name);
        }
    }
    Ok(out)
}

/// List session directory names under `root`, optionally matching `prefix`,
/// checking `manifest.json` presence via `statx` with zero file reads.
///
/// # Errors
/// Returns an I/O error if `root` exists but cannot be opened or listed.
pub fn list_ids(root: &Path, prefix: Option<&str>) -> io::Result<Vec<String>> {
    let Some(root_fd) = open_root(root)? else {
        return Ok(Vec::new());
    };
    let mut ids = Vec::new();
    let mut rel = String::with_capacity(64);
    for id in dir_names(root)? {
        if let Some(p) = prefix
            && !id.starts_with(p)
        {
            continue;
        }
        rel.clear();
        rel.push_str(&id);
        rel.push_str("/manifest.json");
        if statx_exists(&root_fd, &rel) {
            ids.push(id);
        }
    }
    ids.sort();
    Ok(ids)
}

/// Check whether the JSON value immediately after a field key has its first
/// non-whitespace/colon byte outside `ignore`.
fn value_not_in(mut rest: &[u8], ignore: &[u8]) -> bool {
    while let Some(&b) = rest.first() {
        if matches!(b, b' ' | b'\t' | b'\r' | b'\n' | b':') {
            rest = &rest[1..];
        } else {
            return !ignore.contains(&b);
        }
    }
    false
}

/// Fast single-pass byte prefilter over raw `status.json`: returns false only
/// when the status definitely has no active/ask/failed/plan-offer attention state.
fn status_bytes_maybe_attention(bytes: &[u8]) -> bool {
    for i in memchr::memchr_iter(b'"', bytes) {
        let rest = &bytes[i + 1..];
        let matched = match rest.first() {
            Some(b'a') => {
                rest.starts_with(b"ask\"")
                    || (rest.starts_with(b"attention\"") && value_not_in(&rest[10..], b"0"))
            }
            Some(b'r') => rest.starts_with(b"running\""),
            Some(b's') => rest.starts_with(b"starting\""),
            Some(b'w') => rest.starts_with(b"waiting-approval\""),
            Some(b'f') => rest.starts_with(b"failed\"") && value_not_in(&rest[7..], b"nf"),
            Some(b'p') => rest.starts_with(b"planOffer\"") && value_not_in(&rest[10..], b"n"),
            _ => false,
        };
        if matched {
            return true;
        }
    }
    false
}

/// Open `rel` under `root_fd` once, returning its mtime and whether its bytes
/// match `status_bytes_maybe_attention` (conservatively true if > 1 KiB).
fn sniff_status_at(root_fd: &OwnedFd, rel: &str) -> Option<(Stamp, bool)> {
    let flags = rustix::fs::OFlags::RDONLY | rustix::fs::OFlags::CLOEXEC | rustix::fs::OFlags::NOFOLLOW;
    // HOST(rustix::file, acquisition): open status.json once for fstat + sniff.
    let fd = rustix::fs::openat(root_fd, rel, flags, rustix::fs::Mode::empty()).ok()?;
    // HOST(rustix::file, pure): read mtime from the already-open status.json fd.
    let st = rustix::fs::fstat(&fd).ok()?;
    let stamp = (st.st_mtime, i64::try_from(st.st_mtime_nsec).unwrap_or(0));
    let mut stack = [0u8; 1024];
    let mut file = File::from(fd);
    let n = file.read(&mut stack).unwrap_or(0);
    let maybe = n == stack.len() || status_bytes_maybe_attention(&stack[..n]);
    Some((stamp, maybe))
}

/// Scan `root` for ring candidates (`status.json` present) and count legacy
/// session directories (`manifest.json` present without `status.json`).
fn scan_ring_candidates(root: &Path, root_fd: &OwnedFd, sniff_attention: bool) -> io::Result<(Vec<RingEntry>, usize)> {
    let names = dir_names(root)?;
    let mut ring = Vec::with_capacity(names.len());
    let mut legacy = 0usize;
    let mut rel = String::with_capacity(64);
    for id in names {
        rel.clear();
        rel.push_str(&id);
        rel.push_str("/status.json");
        let found = if sniff_attention {
            sniff_status_at(root_fd, &rel)
        } else {
            statx_mtime(root_fd, &rel).map(|s| (s, false))
        };
        if let Some((stamp, maybe_attention)) = found {
            ring.push(RingEntry { id, stamp, maybe_attention });
        } else {
            rel.truncate(id.len());
            rel.push_str("/manifest.json");
            if statx_exists(root_fd, &rel) {
                legacy += 1;
            }
        }
    }
    Ok((ring, legacy))
}

/// Convert a `(sec, nsec)` stamp to floating-point Unix seconds.
#[expect(clippy::cast_precision_loss, reason = "Unix epoch timestamps fit in f64 with sub-microsecond precision")]
fn stamp_secs(stamp: Stamp) -> f64 {
    stamp.0 as f64 + (stamp.1 as f64) * 1e-9
}

/// Map a ring host `status.json` state string to the board/row state name.
fn map_host_state(raw: &str) -> &'static str {
    match raw {
        "ask" | "waiting-approval" => "waiting-approval",
        "exited" | "ended" => "ended",
        "starting" => "starting",
        "running" => "running",
        "idle" => "idle",
        "unstarted" => "unstarted",
        _ => "detached",
    }
}

/// Extract an optional non-null string field from a JSON object.
fn json_str(obj: &Json, key: &str) -> Option<String> {
    obj.get(key).and_then(Json::as_str).map(str::to_owned)
}

/// Extract an optional integer field from a JSON object.
fn json_i64(obj: &Json, key: &str) -> Option<i64> {
    obj.get(key).and_then(Json::as_i64)
}

/// Extract an optional finite floating-point field from a JSON object.
fn json_f64(obj: &Json, key: &str) -> Option<f64> {
    obj.get(key).and_then(Json::as_f64).filter(|v| v.is_finite())
}

/// Verify that `status.json` belongs to `manifest.json`'s current harness and
/// `host.json`'s current host run.
fn status_matches(manifest: &Json, status: &Json, host: Option<&Json>) -> bool {
    if !status.is_object() {
        return false;
    }
    let m_harness = manifest.get("harness").and_then(Json::as_str).unwrap_or("claude");
    match status.get("harness").and_then(Json::as_str) {
        Some(s_harness) if s_harness != m_harness => return false,
        None if m_harness != "claude" => return false,
        _ => {}
    }
    if let Some(h) = host.filter(|v| v.is_object())
        && h.get("notesOnly").and_then(Json::as_bool) != Some(true)
    {
        if h.get("ring").and_then(Json::as_bool) != Some(true) {
            return false;
        }
        if let Some(h_run) = h.get("hostRun").and_then(Json::as_str)
            && status.get("hostRun").and_then(Json::as_str) != Some(h_run)
        {
            return false;
        }
    }
    true
}

/// Read `dir/stopped` marker when present: `"idle"` for `"reaped"`, else `"ended"`.
fn read_stopped_state(root_fd: &OwnedFd, id: &str, rel: &mut String, buf: &mut Vec<u8>) -> Option<&'static str> {
    rel.clear();
    rel.push_str(id);
    rel.push_str("/stopped");
    if !statx_exists(root_fd, rel) {
        return None;
    }
    if !read_bytes_at(root_fd, rel, buf) {
        return Some("ended");
    }
    Some(if buf.as_slice() == b"reaped" { "idle" } else { "ended" })
}

/// Build a `SessionRow` purely from validated ring `manifest.json` + `status.json`.
fn build_ring_row(
    fallback_id: &str,
    dir: String,
    manifest: &Json,
    status: &Json,
    state: String,
    mtime_secs: f64,
) -> Option<SessionRow> {
    if !manifest.is_object() {
        return None;
    }
    let harness = json_str(manifest, "harness").unwrap_or_else(|| "claude".to_owned());
    let options = manifest.get("options").filter(|v| v.is_object());
    let last_time = json_f64(status, "updated")
        .or_else(|| json_f64(manifest, "created"))
        .or(Some(mtime_secs));
    Some(SessionRow {
        id: json_str(manifest, "id").unwrap_or_else(|| fallback_id.to_owned()),
        dir,
        provider: json_str(manifest, "provider").unwrap_or_else(|| harness.clone()),
        harness,
        model: json_str(status, "model").or_else(|| options.and_then(|o| json_str(o, "model"))),
        title: json_str(manifest, "title"),
        cwd: json_str(manifest, "cwd"),
        parent: options.and_then(|o| json_str(o, "parent")),
        state,
        last_time,
        cost: json_f64(status, "cost"),
        input_seq: json_i64(status, "turnSeq"),
        done_seq: json_i64(status, "doneSeq").unwrap_or(0),
        seen_seq: json_i64(manifest, "seenSeq"),
        settled_seq: json_i64(manifest, "settledSeq"),
        effort: options.and_then(|o| json_str(o, "effort")),
        plan: options.and_then(|o| o.get("plan")).and_then(Json::as_bool).unwrap_or(false),
        permission_mode: json_str(status, "permissionMode"),
        context_used: json_i64(status, "contextUsed"),
        context_window: json_i64(status, "contextWindow"),
        resume_time: json_f64(manifest, "resumeAt"),
        failed: matches!(status.get("failed"), Some(Json::String(_) | Json::Bool(true))),
        plan_offer: json_i64(status, "planOffer"),
        request: options.and_then(|o| json_str(o, "request")),
    })
}

enum DirRow {
    Ring(Box<SessionRow>),
    FilteredOut,
    Legacy,
}

/// Read one validated ring session directory into a `SessionRow`.
/// Returns `DirRow::FilteredOut` when `parent_filter` misses the manifest bytes,
/// and `DirRow::Legacy` when `manifest.json` or `status.json` is missing,
/// invalid, or does not match the current harness / host run.
fn read_ring_dir_row(
    root: &Path,
    root_fd: &OwnedFd,
    id: &str,
    stamp: Stamp,
    parent_filter: Option<&str>,
    rel: &mut String,
    buf: &mut Vec<u8>,
) -> DirRow {
    rel.clear();
    rel.push_str(id);
    rel.push_str("/manifest.json");
    if !read_bytes_at(root_fd, rel, buf) {
        return DirRow::Legacy;
    }
    if let Some(p) = parent_filter
        && memchr::memmem::find(buf, p.as_bytes()).is_none()
    {
        return DirRow::FilteredOut;
    }
    let Ok(manifest) = serde_json::from_slice::<Json>(buf) else {
        return DirRow::Legacy;
    };
    rel.truncate(id.len());
    rel.push_str("/status.json");
    let Some(status) = read_json_at(root_fd, rel, buf) else {
        return DirRow::Legacy;
    };
    rel.truncate(id.len());
    rel.push_str("/host.json");
    let host = read_json_at(root_fd, rel, buf);
    if !status_matches(&manifest, &status, host.as_ref()) {
        return DirRow::Legacy;
    }
    rel.truncate(id.len());
    rel.push_str("/cancelled");
    let state = if statx_exists(root_fd, rel) {
        "ended".to_owned()
    } else if let Some(st) = read_stopped_state(root_fd, id, rel, buf) {
        st.to_owned()
    } else {
        map_host_state(status.get("state").and_then(Json::as_str).unwrap_or("detached")).to_owned()
    };
    let dir = root.join(id).to_string_lossy().into_owned();
    build_ring_row(id, dir, &manifest, &status, state, stamp_secs(stamp))
        .map_or(DirRow::Legacy, |row| DirRow::Ring(Box::new(row)))
}

/// Whether a ring row is settled (`romacs-agent-settled-p`).
fn row_is_settled(row: &SessionRow) -> bool {
    row.settled_seq.is_some_and(|s| s == -1 || s >= row.input_seq.unwrap_or(0).max(row.done_seq))
}

/// Whether a ring row needs user/board attention (approval, failed, working, plan offer).
fn row_needs_attention(row: &SessionRow) -> bool {
    if row.settled_seq == Some(-1) {
        return false;
    }
    matches!(row.state.as_str(), "starting" | "running" | "waiting-approval")
        || row.failed
        || row.plan_offer.is_some()
}

/// Sort rows newest-first by `last_time`, breaking ties by `id` descending.
fn sort_rows_desc(rows: &mut [SessionRow]) {
    rows.sort_by(|a, b| {
        b.last_time
            .unwrap_or(0.0)
            .total_cmp(&a.last_time.unwrap_or(0.0))
            .then_with(|| b.id.cmp(&a.id))
    });
}

/// Read a single validated ring session row by `id`, or `None` if absent or legacy.
///
/// # Errors
/// Returns an I/O error if `root` exists but cannot be opened.
pub fn read_one(root: &Path, id: &str) -> io::Result<Option<SessionRow>> {
    if !is_candidate_name(id) || id.contains('/') {
        return Ok(None);
    }
    let Some(root_fd) = open_root(root)? else {
        return Ok(None);
    };
    let mut rel = String::with_capacity(id.len() + 16);
    rel.push_str(id);
    rel.push_str("/status.json");
    let Some(stamp) = statx_mtime(&root_fd, &rel) else {
        return Ok(None);
    };
    let mut buf = Vec::with_capacity(4096);
    match read_ring_dir_row(root, &root_fd, id, stamp, None, &mut rel, &mut buf) {
        DirRow::Ring(row) => Ok(Some(*row)),
        DirRow::FilteredOut | DirRow::Legacy => Ok(None),
    }
}

#[derive(Clone, Copy)]
struct WindowQuery {
    limit: usize,
    include_children: bool,
    include_settled: bool,
}

struct WindowState {
    rows: Vec<SessionRow>,
    seen: HashSet<String>,
    missing_parents: Vec<String>,
    rel: String,
    buf: Vec<u8>,
    scanned_files: usize,
    legacy_count: usize,
}

impl WindowState {
    fn load_ancestors<S: BuildHasher>(
        &mut self,
        root: &Path,
        root_fd: &OwnedFd,
        mut next: Option<String>,
        exclude: &HashSet<String, S>,
    ) {
        while let Some(pid) = next.take() {
            if exclude.contains(&pid) || self.seen.contains(&pid) || !is_candidate_name(&pid) || pid.contains('/') {
                break;
            }
            self.rel.clear();
            self.rel.push_str(&pid);
            self.rel.push_str("/status.json");
            let Some(stamp) = statx_mtime(root_fd, &self.rel) else {
                self.missing_parents.push(pid);
                break;
            };
            let DirRow::Ring(ancestor) =
                read_ring_dir_row(root, root_fd, &pid, stamp, None, &mut self.rel, &mut self.buf)
            else {
                self.missing_parents.push(pid);
                break;
            };
            next.clone_from(&ancestor.parent);
            self.seen.insert(ancestor.id.clone());
            self.rows.push(*ancestor);
        }
    }

    fn collect_attention<S: BuildHasher>(
        &mut self,
        root: &Path,
        root_fd: &OwnedFd,
        entries: &[RingEntry],
        exclude: &HashSet<String, S>,
    ) {
        for entry in entries {
            if !entry.maybe_attention || exclude.contains(&entry.id) || self.seen.contains(&entry.id) {
                continue;
            }
            self.scanned_files += 1;
            let DirRow::Ring(row) =
                read_ring_dir_row(root, root_fd, &entry.id, entry.stamp, None, &mut self.rel, &mut self.buf)
            else {
                self.legacy_count += 1;
                self.seen.insert(entry.id.clone());
                continue;
            };
            if row_needs_attention(&row) {
                let parent = row.parent.clone();
                self.seen.insert(row.id.clone());
                self.rows.push(*row);
                self.load_ancestors(root, root_fd, parent, exclude);
            }
        }
    }

    fn collect_recent<S: BuildHasher>(
        &mut self,
        root: &Path,
        root_fd: &OwnedFd,
        entries: &[RingEntry],
        query: WindowQuery,
        exclude: &HashSet<String, S>,
    ) -> usize {
        let max_reads = query.limit.saturating_mul(3).max(query.limit);
        let mut recent = 0usize;
        let mut reads = 0usize;
        for (idx, entry) in entries.iter().enumerate() {
            if exclude.contains(&entry.id) || self.seen.contains(&entry.id) {
                continue;
            }
            if recent >= query.limit || (max_reads > 0 && reads >= max_reads) {
                return entries[idx..].iter().filter(|e| !exclude.contains(&e.id) && !self.seen.contains(&e.id)).count();
            }
            reads += 1;
            self.scanned_files += 1;
            let DirRow::Ring(row) =
                read_ring_dir_row(root, root_fd, &entry.id, entry.stamp, None, &mut self.rel, &mut self.buf)
            else {
                self.legacy_count += 1;
                self.seen.insert(entry.id.clone());
                continue;
            };
            if (!query.include_children && row.parent.is_some()) || (!query.include_settled && row_is_settled(&row)) {
                continue;
            }
            self.seen.insert(row.id.clone());
            self.rows.push(*row);
            recent += 1;
        }
        0
    }
}

/// Read attention ring rows (plus their ancestors) followed by the newest
/// `limit` non-settled root ring rows ordered by `statx` mtime.
///
/// # Errors
/// Returns an I/O error if `root` exists but cannot be opened or listed.
pub fn read_window<S: BuildHasher>(
    root: &Path,
    limit: usize,
    exclude: &HashSet<String, S>,
    include_children: bool,
    include_settled: bool,
) -> io::Result<WindowResult> {
    let Some(root_fd) = open_root(root)? else {
        return Ok(WindowResult { rows: Vec::new(), more: 0, total: 0, scanned_files: 0, legacy_count: 0, missing_parents: Vec::new() });
    };
    let (mut entries, legacy_count) = scan_ring_candidates(root, &root_fd, true)?;
    let total = entries.len() + legacy_count;
    let mut st = WindowState {
        rows: Vec::with_capacity(limit.min(entries.len())),
        seen: HashSet::new(),
        missing_parents: Vec::new(),
        rel: String::with_capacity(64),
        buf: Vec::with_capacity(4096),
        scanned_files: 0,
        legacy_count,
    };
    st.collect_attention(root, &root_fd, &entries, exclude);
    entries.sort_by(|a, b| b.stamp.cmp(&a.stamp).then_with(|| b.id.cmp(&a.id)));
    let query = WindowQuery { limit, include_children, include_settled };
    let more = st.collect_recent(root, &root_fd, &entries, query, exclude);
    sort_rows_desc(&mut st.rows);
    Ok(WindowResult {
        rows: st.rows,
        more,
        total,
        scanned_files: st.scanned_files,
        legacy_count: st.legacy_count,
        missing_parents: st.missing_parents,
    })
}

/// Read every validated non-excluded ring row in `root` (optionally filtered to
/// direct children of `parent`), sorted newest first, plus `legacy_count`.
///
/// # Errors
/// Returns an I/O error if `root` exists but cannot be opened or listed.
pub fn read_all<S: BuildHasher>(
    root: &Path,
    parent: Option<&str>,
    exclude: &HashSet<String, S>,
) -> io::Result<AllResult> {
    let Some(root_fd) = open_root(root)? else {
        return Ok(AllResult { rows: Vec::new(), legacy_count: 0 });
    };
    let (entries, mut legacy_count) = scan_ring_candidates(root, &root_fd, false)?;
    let mut rows = Vec::with_capacity(if parent.is_some() { 16 } else { entries.len() });
    let mut rel = String::with_capacity(64);
    let mut buf = Vec::with_capacity(4096);
    for entry in &entries {
        if exclude.contains(&entry.id) {
            continue;
        }
        match read_ring_dir_row(root, &root_fd, &entry.id, entry.stamp, parent, &mut rel, &mut buf) {
            DirRow::Ring(row) if parent.is_none_or(|p| row.parent.as_deref() == Some(p)) => rows.push(*row),
            DirRow::Legacy => legacy_count += 1,
            DirRow::Ring(_) | DirRow::FilteredOut => {}
        }
    }
    sort_rows_desc(&mut rows);
    Ok(AllResult { rows, legacy_count })
}

/// Maximum `statx` mtime across `status.json`, `manifest.json`, `stopped`, and `cancelled`.
fn max_session_mtime(root_fd: &OwnedFd, id: &str, rel: &mut String) -> Option<Stamp> {
    let mut best: Option<Stamp> = None;
    for suffix in ["/status.json", "/manifest.json", "/stopped", "/cancelled"] {
        rel.clear();
        rel.push_str(id);
        rel.push_str(suffix);
        if let Some(st) = statx_mtime(root_fd, rel) {
            best = Some(best.map_or(st, |cur| cur.max(st)));
        }
    }
    best
}

/// Return `(changed_ids, max_stamp)` for sessions whose `status.json`,
/// `manifest.json`, `stopped`, or `cancelled` mtime advanced past `since`,
/// with zero file reads.
///
/// # Errors
/// Returns an I/O error if `root` exists but cannot be opened or listed.
pub fn rows_since(root: &Path, since: Option<Stamp>) -> io::Result<(Vec<String>, Stamp)> {
    let Some(root_fd) = open_root(root)? else {
        return Ok((Vec::new(), since.unwrap_or((0, 0))));
    };
    let mut max_stamp = since.unwrap_or((0, 0));
    let mut changed = Vec::new();
    let mut rel = String::with_capacity(64);
    for id in dir_names(root)? {
        let Some(stamp) = max_session_mtime(&root_fd, &id, &mut rel) else {
            continue;
        };
        if stamp > max_stamp {
            max_stamp = stamp;
        }
        if let Some(floor) = since
            && stamp > floor
        {
            changed.push(id);
        }
    }
    changed.sort();
    Ok((changed, max_stamp))
}

/// Find the first non-excluded session in `root` (newest-first) whose manifest
/// matches `parent` and `request`.
///
/// # Errors
/// Returns an I/O error if `root` exists but cannot be opened or listed.
pub fn find_requested<S: BuildHasher>(
    root: &Path,
    parent: Option<&str>,
    request: &str,
    exclude: &HashSet<String, S>,
) -> io::Result<Option<String>> {
    let Some(root_fd) = open_root(root)? else {
        return Ok(None);
    };
    let mut rel = String::with_capacity(64);
    let mut scored: Vec<(Stamp, String)> = Vec::new();
    for id in dir_names(root)? {
        if exclude.contains(&id) {
            continue;
        }
        rel.clear();
        rel.push_str(&id);
        rel.push_str("/manifest.json");
        if let Some(st) = statx_mtime(&root_fd, &rel) {
            scored.push((st, id));
        }
    }
    scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.cmp(&a.1)));
    let mut buf = Vec::with_capacity(4096);
    for (_, id) in scored {
        rel.clear();
        rel.push_str(&id);
        rel.push_str("/manifest.json");
        if !read_bytes_at(&root_fd, &rel, &mut buf) || memchr::memmem::find(&buf, request.as_bytes()).is_none() {
            continue;
        }
        let Some(manifest) = serde_json::from_slice::<Json>(&buf).ok() else {
            continue;
        };
        let options = manifest.get("options").filter(|v| v.is_object());
        let req_match = options.and_then(|o| o.get("request")).and_then(Json::as_str) == Some(request);
        let par_match = options.and_then(|o| o.get("parent")).and_then(Json::as_str) == parent;
        if req_match && par_match {
            return Ok(Some(json_str(&manifest, "id").unwrap_or(id)));
        }
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustix::fs::{Timespec, Timestamps};
    use serde_json::json;
    use tempfile::TempDir;

    fn set_mtime(path: &Path, secs: i64, nsec: i64) {
        let ts = Timespec { tv_sec: secs, tv_nsec: nsec };
        let times = Timestamps { last_access: ts, last_modification: ts };
        rustix::fs::utimensat(rustix::fs::CWD, path, &times, rustix::fs::AtFlags::empty()).unwrap();
    }

    fn write_session(
        root: &Path,
        id: &str,
        harness: &str,
        parent: Option<&str>,
        settled: Option<i64>,
        status: Option<Json>,
        mtime: i64,
    ) {
        let dir = root.join(id);
        std::fs::create_dir_all(&dir).unwrap();
        let mut options = json!({"model": format!("{harness}-model"), "effort": "high", "plan": false});
        if let Some(p) = parent {
            options["parent"] = json!(p);
        }
        let manifest = json!({
            "id": id,
            "harness": harness,
            "provider": harness,
            "cwd": "/work/proj",
            "title": format!("Title {id}"),
            "created": stamp_secs((mtime - 10, 0)),
            "options": options,
            "seenSeq": 3,
            "settledSeq": settled,
        });
        let mpath = dir.join("manifest.json");
        std::fs::write(&mpath, manifest.to_string()).unwrap();
        set_mtime(&mpath, mtime, 0);
        if let Some(st) = status {
            let spath = dir.join("status.json");
            std::fs::write(&spath, st.to_string()).unwrap();
            set_mtime(&spath, mtime, 0);
        }
    }

    #[test]
    fn ring_validation_rejects_legacy_and_stale_harness_or_host_run() {
        let tmp = TempDir::new().unwrap();
        write_session(
            tmp.path(),
            "s-claude",
            "claude",
            None,
            Some(6),
            Some(json!({"harness": "claude", "hostRun": "r1", "state": "idle", "seq": 12, "turnSeq": 5, "doneSeq": 6, "failed": null, "updated": 1_700_000_100.5})),
            1_700_000_100,
        );
        std::fs::write(tmp.path().join("s-claude/host.json"), json!({"ring": true, "hostRun": "r1"}).to_string()).unwrap();
        // Codex without status -> None (falls back to SQLite).
        write_session(tmp.path(), "s-codex", "codex", None, None, None, 1_700_000_050);
        // Codex with leftover Claude status -> rejected (None).
        write_session(
            tmp.path(),
            "s-switch",
            "codex",
            None,
            None,
            Some(json!({"state": "exited", "seq": 4, "doneSeq": 4, "updated": 1_700_000_060.0})),
            1_700_000_060,
        );
        // Claude with mismatched hostRun -> rejected (None).
        write_session(
            tmp.path(),
            "s-stale-run",
            "claude",
            None,
            None,
            Some(json!({"harness": "claude", "hostRun": "old-run", "state": "idle", "seq": 4, "doneSeq": 4})),
            1_700_000_070,
        );
        std::fs::write(tmp.path().join("s-stale-run/host.json"), json!({"ring": true, "hostRun": "new-run"}).to_string()).unwrap();

        let claude = read_one(tmp.path(), "s-claude").unwrap().unwrap();
        assert_eq!(claude.input_seq, Some(5));
        assert_eq!(claude.done_seq, 6);
        assert_eq!(claude.settled_seq, Some(6));
        assert!(read_one(tmp.path(), "s-codex").unwrap().is_none());
        assert!(read_one(tmp.path(), "s-switch").unwrap().is_none());
        assert!(read_one(tmp.path(), "s-stale-run").unwrap().is_none());
    }

    #[test]
    fn window_ranks_attention_and_keeps_settled_parent_ancestor() {
        let tmp = TempDir::new().unwrap();
        write_session(
            tmp.path(),
            "p-settled",
            "claude",
            None,
            Some(-1),
            Some(json!({"state": "idle", "seq": 2, "doneSeq": 2, "failed": null, "updated": 1_700_000_001.0})),
            1_700_000_001,
        );
        write_session(
            tmp.path(),
            "c-waiting",
            "claude",
            Some("p-settled"),
            None,
            Some(json!({"state": "ask", "seq": 3, "doneSeq": 2, "attention": 1, "failed": null, "updated": 1_700_000_002.0})),
            1_700_000_002,
        );
        for i in 0..10_i64 {
            let id = format!("{i:08x}-0000-4000-8000-{i:012x}");
            write_session(
                tmp.path(),
                &id,
                "claude",
                None,
                None,
                Some(json!({"state": "idle", "seq": 2, "doneSeq": 2, "failed": null, "updated": stamp_secs((1_700_000_100 + i, 0))})),
                1_700_000_100 + i,
            );
        }
        let win = read_window(tmp.path(), 3, &HashSet::new(), false, false).unwrap();
        let ids: Vec<&str> = win.rows.iter().map(|r| r.id.as_str()).collect();
        assert!(ids.contains(&"c-waiting"), "missing waiting child: {ids:?}");
        assert!(ids.contains(&"p-settled"), "missing settled ancestor: {ids:?}");
        assert_eq!(win.legacy_count, 0);
        assert!(win.more > 0);
    }

    #[test]
    fn rows_since_detects_stopped_marker() {
        let tmp = TempDir::new().unwrap();
        write_session(
            tmp.path(),
            "aa000001",
            "claude",
            None,
            None,
            Some(json!({"state": "idle", "seq": 2, "doneSeq": 2, "updated": 1_700_000_010.0})),
            1_700_000_010,
        );
        let (_, place) = rows_since(tmp.path(), None).unwrap();
        let stopped = tmp.path().join("aa000001/stopped");
        std::fs::write(&stopped, "").unwrap();
        set_mtime(&stopped, 1_700_000_020, 5);
        let (changed, next) = rows_since(tmp.path(), Some(place)).unwrap();
        assert_eq!(changed, vec!["aa000001"]);
        assert_eq!(next, (1_700_000_020, 5));
    }
}
