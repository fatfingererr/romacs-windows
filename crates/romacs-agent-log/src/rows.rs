//! Session summary rows read directly from session directories (`manifest.json`
//! and optional `status.json`), without `SQLite`.
//!
//! Directory ordering uses `statx` mtime on `status.json` (falling back to
//! `manifest.json`) relative to the opened root directory fd, so an initial
//! board window reads only the manifests it needs to show.

use rustix::fd::OwnedFd;
use serde_json::Value as Json;
use std::collections::HashSet;
use std::fs::File;
use std::hash::BuildHasher;
use std::io::{self, Read};
use std::path::Path;

/// Maximum bytes read from a single `manifest.json` or `status.json`.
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

/// Result of a bounded visible-window scan (`read_window`).
#[derive(Clone, Debug)]
pub struct WindowResult {
    pub rows: Vec<SessionRow>,
    /// Unread session directories remaining beyond the window.
    pub more: usize,
    /// Total session directories found in the root.
    pub total: usize,
    /// Number of session directories whose `manifest.json` was read.
    pub scanned_files: usize,
}

/// One candidate directory discovered by `read_dir` + `statx`.
#[derive(Clone, Debug)]
struct StatEntry {
    id: String,
    stamp: Stamp,
    has_status: bool,
}

/// Open `root` as a directory fd, or `None` when `root` does not exist.
fn open_root(root: &Path) -> io::Result<Option<OwnedFd>> {
    // HOST(rustix::file, acquisition): open agent state root directory for relative statx and reads
    match rustix::fs::open(root, rustix::fs::OFlags::PATH | rustix::fs::OFlags::DIRECTORY | rustix::fs::OFlags::CLOEXEC, rustix::fs::Mode::empty()) {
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

/// Read `rel` under `root_fd` into `buf` as parsed JSON, or `None` if missing/invalid.
fn read_json_at(root_fd: &OwnedFd, rel: &str, buf: &mut Vec<u8>) -> Option<Json> {
    let flags = rustix::fs::OFlags::RDONLY | rustix::fs::OFlags::CLOEXEC | rustix::fs::OFlags::NONBLOCK;
    // HOST(rustix::file, acquisition): open session metadata JSON non-blocking relative to root fd
    let fd = rustix::fs::openat(root_fd, rel, flags, rustix::fs::Mode::empty()).ok()?;
    buf.clear();
    let file = File::from(fd);
    file.take(MAX_JSON_BYTES).read_to_end(buf).ok()?;
    serde_json::from_slice(buf).ok()
}

/// Whether a directory name in the state root can be a session directory.
fn is_candidate_name(name: &str) -> bool {
    !name.is_empty() && !name.starts_with('.') && name != "marks"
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

/// Discover every session directory in `root` and its `statx` mtime, with zero
/// file reads.  When `both` is true, returns `max(status.json, manifest.json)`
/// mtime; otherwise prefers `status.json` and falls back to `manifest.json`.
fn scan_entries(root: &Path, root_fd: &OwnedFd, both: bool) -> io::Result<Vec<StatEntry>> {
    let names = dir_names(root)?;
    let mut entries = Vec::with_capacity(names.len());
    let mut rel = String::with_capacity(64);
    for id in names {
        if let Some(entry) = stat_entry(root_fd, id, &mut rel, both) {
            entries.push(entry);
        }
    }
    Ok(entries)
}

/// Stat one candidate session directory relative to `root_fd`.
fn stat_entry(root_fd: &OwnedFd, id: String, rel: &mut String, both: bool) -> Option<StatEntry> {
    rel.clear();
    rel.push_str(&id);
    rel.push_str("/status.json");
    let status_mtime = statx_mtime(root_fd, rel);
    if let Some(st) = status_mtime
        && !both
    {
        return Some(StatEntry { id, stamp: st, has_status: true });
    }
    rel.truncate(id.len());
    rel.push_str("/manifest.json");
    let manifest_mtime = statx_mtime(root_fd, rel);
    let stamp = match (status_mtime, manifest_mtime) {
        (Some(a), Some(b)) => a.max(b),
        (Some(a), None) => a,
        (None, Some(b)) => b,
        (None, None) => return None,
    };
    Some(StatEntry { id, stamp, has_status: status_mtime.is_some() })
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

/// Overlay dynamic `status.json` metrics onto a manifest-derived `SessionRow`.
fn apply_status(row: &mut SessionRow, status: &Json) {
    if let Some(model) = json_str(status, "model") {
        row.model = Some(model);
    }
    if let Some(updated) = json_f64(status, "updated") {
        row.last_time = Some(updated);
    }
    if let Some(done) = json_i64(status, "doneSeq") {
        row.done_seq = done;
    }
    if let Some(input) = json_i64(status, "seq").or_else(|| json_i64(status, "doneSeq")) {
        row.input_seq = Some(input);
    }
    row.cost = json_f64(status, "cost");
    row.permission_mode = json_str(status, "permissionMode");
    row.context_used = json_i64(status, "contextUsed");
    row.context_window = json_i64(status, "contextWindow");
    row.failed = matches!(status.get("failed"), Some(Json::String(_) | Json::Bool(true)));
    row.plan_offer = json_i64(status, "planOffer");
}

/// Build a `SessionRow` purely from parsed `manifest.json`, optional
/// `status.json`, and directory metadata.
fn build_row(
    fallback_id: &str,
    dir: String,
    manifest: &Json,
    status: Option<&Json>,
    state: String,
    mtime_secs: f64,
) -> Option<SessionRow> {
    if !manifest.is_object() {
        return None;
    }
    let harness = json_str(manifest, "harness").unwrap_or_else(|| "claude".to_owned());
    let options = manifest.get("options").filter(|v| v.is_object());
    let seen_seq = json_i64(manifest, "seenSeq");
    let mut row = SessionRow {
        id: json_str(manifest, "id").unwrap_or_else(|| fallback_id.to_owned()),
        dir,
        provider: json_str(manifest, "provider").unwrap_or_else(|| harness.clone()),
        harness,
        model: options.and_then(|o| json_str(o, "model")),
        title: json_str(manifest, "title"),
        cwd: json_str(manifest, "cwd"),
        parent: options.and_then(|o| json_str(o, "parent")),
        state,
        last_time: Some(mtime_secs).or_else(|| json_f64(manifest, "created")),
        cost: None,
        input_seq: seen_seq,
        done_seq: seen_seq.unwrap_or(0),
        seen_seq,
        settled_seq: json_i64(manifest, "settledSeq"),
        effort: options.and_then(|o| json_str(o, "effort")),
        plan: options.and_then(|o| o.get("plan")).and_then(Json::as_bool).unwrap_or(false),
        permission_mode: None,
        context_used: None,
        context_window: None,
        resume_time: json_f64(manifest, "resumeAt"),
        failed: false,
        plan_offer: None,
        request: options.and_then(|o| json_str(o, "request")),
    };
    if let Some(st) = status {
        apply_status(&mut row, st);
    }
    Some(row)
}

/// Read `dir/stopped` marker when present: `"idle"` for `"reaped"`, else `"ended"`.
fn read_stopped_state(root_fd: &OwnedFd, id: &str, rel: &mut String, buf: &mut Vec<u8>) -> Option<&'static str> {
    rel.clear();
    rel.push_str(id);
    rel.push_str("/stopped");
    if !statx_exists(root_fd, rel) {
        return None;
    }
    let flags = rustix::fs::OFlags::RDONLY | rustix::fs::OFlags::CLOEXEC | rustix::fs::OFlags::NONBLOCK;
    // HOST(rustix::file, acquisition): open stopped marker file relative to root fd
    let Ok(fd) = rustix::fs::openat(root_fd, rel.as_str(), flags, rustix::fs::Mode::empty()) else {
        return Some("ended");
    };
    buf.clear();
    let _ = File::from(fd).take(64).read_to_end(buf);
    Some(if buf.as_slice() == b"reaped" { "idle" } else { "ended" })
}

/// Derive a session's state string from `cancelled`, `stopped`, `status.json`,
/// or legacy files.
fn derive_state(
    status: Option<&Json>,
    cancelled: bool,
    stopped: Option<&'static str>,
    has_journal: bool,
    has_seen: bool,
) -> String {
    if cancelled {
        return "ended".to_owned();
    }
    if let Some(st) = stopped {
        return st.to_owned();
    }
    if let Some(s) = status
        && let Some(raw) = s.get("state").and_then(Json::as_str)
    {
        return map_host_state(raw).to_owned();
    }
    if has_journal || has_seen { "idle".to_owned() } else { "detached".to_owned() }
}

/// Read one session directory into a `SessionRow`, reusing `rel` and `buf`.
fn read_dir_row(
    root: &Path,
    root_fd: &OwnedFd,
    entry: &StatEntry,
    rel: &mut String,
    buf: &mut Vec<u8>,
) -> Option<SessionRow> {
    rel.clear();
    rel.push_str(&entry.id);
    rel.push_str("/manifest.json");
    let manifest = read_json_at(root_fd, rel, buf)?;
    let status = if entry.has_status {
        rel.truncate(entry.id.len());
        rel.push_str("/status.json");
        read_json_at(root_fd, rel, buf)
    } else {
        None
    };
    rel.truncate(entry.id.len());
    rel.push_str("/cancelled");
    let cancelled = statx_exists(root_fd, rel);
    let stopped = if cancelled { None } else { read_stopped_state(root_fd, &entry.id, rel, buf) };
    let (has_journal, effective_stamp) = if status.is_some() {
        (false, entry.stamp)
    } else {
        rel.clear();
        rel.push_str(&entry.id);
        rel.push_str("/journal.jsonl");
        match statx_mtime(root_fd, rel) {
            Some(jm) => (true, entry.stamp.max(jm)),
            None => (false, entry.stamp),
        }
    };
    let has_seen = json_i64(&manifest, "seenSeq").is_some();
    let state = derive_state(status.as_ref(), cancelled, stopped, has_journal, has_seen);
    let dir = root.join(&entry.id).to_string_lossy().into_owned();
    build_row(&entry.id, dir, &manifest, status.as_ref(), state, stamp_secs(effective_stamp))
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

/// Read a single session's row by `id`, or `None` if absent/unreadable.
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
    let Some(entry) = stat_entry(&root_fd, id.to_owned(), &mut rel, false) else {
        return Ok(None);
    };
    let mut buf = Vec::with_capacity(4096);
    Ok(read_dir_row(root, &root_fd, &entry, &mut rel, &mut buf))
}

/// Read the newest `limit` matching session rows ordered by `statx` mtime,
/// reading manifests only for the visible window.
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
        return Ok(WindowResult { rows: Vec::new(), more: 0, total: 0, scanned_files: 0 });
    };
    let mut entries = scan_entries(root, &root_fd, false)?;
    let total = entries.len();
    entries.sort_by(|a, b| b.stamp.cmp(&a.stamp).then_with(|| b.id.cmp(&a.id)));
    let max_reads = limit.saturating_mul(3).max(limit);
    let mut rows = Vec::with_capacity(limit.min(total));
    let mut rel = String::with_capacity(64);
    let mut buf = Vec::with_capacity(4096);
    let mut scanned_files = 0usize;
    let mut more = 0usize;
    for (idx, entry) in entries.iter().enumerate() {
        if exclude.contains(&entry.id) {
            continue;
        }
        if rows.len() >= limit || (max_reads > 0 && scanned_files >= max_reads) {
            more = entries[idx..].iter().filter(|e| !exclude.contains(&e.id)).count();
            break;
        }
        scanned_files += 1;
        let Some(row) = read_dir_row(root, &root_fd, entry, &mut rel, &mut buf) else {
            continue;
        };
        if (!include_children && row.parent.is_some())
            || (!include_settled && row.settled_seq == Some(-1))
        {
            continue;
        }
        rows.push(row);
    }
    sort_rows_desc(&mut rows);
    Ok(WindowResult { rows, more, total, scanned_files })
}

/// Read every non-excluded session row in `root` (optionally filtered to
/// direct children of `parent`), sorted newest first.
///
/// # Errors
/// Returns an I/O error if `root` exists but cannot be opened or listed.
pub fn read_all<S: BuildHasher>(
    root: &Path,
    parent: Option<&str>,
    exclude: &HashSet<String, S>,
) -> io::Result<Vec<SessionRow>> {
    let Some(root_fd) = open_root(root)? else {
        return Ok(Vec::new());
    };
    let entries = scan_entries(root, &root_fd, false)?;
    let mut rows = Vec::with_capacity(if parent.is_some() { 16 } else { entries.len() });
    let mut rel = String::with_capacity(64);
    let mut buf = Vec::with_capacity(4096);
    for entry in &entries {
        if exclude.contains(&entry.id) {
            continue;
        }
        if let Some(row) = read_dir_row(root, &root_fd, entry, &mut rel, &mut buf)
            && parent.is_none_or(|p| row.parent.as_deref() == Some(p))
        {
            rows.push(row);
        }
    }
    sort_rows_desc(&mut rows);
    Ok(rows)
}

/// Return `(changed_ids, max_stamp)` for sessions whose `status.json` or
/// `manifest.json` mtime is strictly newer than `since`, with zero file reads.
/// When `since` is `None`, returns `(empty, max_stamp)`.
///
/// # Errors
/// Returns an I/O error if `root` exists but cannot be opened or listed.
pub fn rows_since(root: &Path, since: Option<Stamp>) -> io::Result<(Vec<String>, Stamp)> {
    let Some(root_fd) = open_root(root)? else {
        return Ok((Vec::new(), since.unwrap_or((0, 0))));
    };
    let entries = scan_entries(root, &root_fd, true)?;
    let mut max_stamp = since.unwrap_or((0, 0));
    let mut changed = Vec::new();
    for entry in entries {
        if entry.stamp > max_stamp {
            max_stamp = entry.stamp;
        }
        if let Some(floor) = since
            && entry.stamp > floor
        {
            changed.push(entry.id);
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
    let mut entries = scan_entries(root, &root_fd, false)?;
    entries.sort_by(|a, b| b.stamp.cmp(&a.stamp).then_with(|| b.id.cmp(&a.id)));
    let mut rel = String::with_capacity(64);
    let mut buf = Vec::with_capacity(4096);
    for entry in &entries {
        if exclude.contains(&entry.id) {
            continue;
        }
        rel.clear();
        rel.push_str(&entry.id);
        rel.push_str("/manifest.json");
        let Some(manifest) = read_json_at(&root_fd, &rel, &mut buf) else {
            continue;
        };
        let options = manifest.get("options").filter(|v| v.is_object());
        let req_match = options.and_then(|o| o.get("request")).and_then(Json::as_str) == Some(request);
        let par_match = options.and_then(|o| o.get("parent")).and_then(Json::as_str) == parent;
        if req_match && par_match {
            return Ok(Some(json_str(&manifest, "id").unwrap_or_else(|| entry.id.clone())));
        }
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustix::fs::{Timestamps, Timespec};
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
    fn reads_claude_codex_agy_and_cancelled() {
        let tmp = TempDir::new().unwrap();
        write_session(
            tmp.path(),
            "s-claude",
            "claude",
            None,
            None,
            Some(json!({"state": "ask", "seq": 9, "doneSeq": 8, "failed": "boom", "updated": 1_700_000_100.5})),
            1_700_000_100,
        );
        write_session(tmp.path(), "s-codex", "codex", None, None, None, 1_700_000_050);
        std::fs::write(tmp.path().join("s-codex/journal.jsonl"), "{}\n").unwrap();
        set_mtime(&tmp.path().join("s-codex/journal.jsonl"), 1_700_000_080, 0);
        write_session(tmp.path(), "s-agy", "agy", None, Some(-1), None, 1_700_000_020);
        std::fs::write(tmp.path().join("s-agy/cancelled"), "").unwrap();

        let claude = read_one(tmp.path(), "s-claude").unwrap().unwrap();
        assert_eq!(claude.state, "waiting-approval");
        assert!(claude.failed);
        assert_eq!(claude.done_seq, 8);
        assert_eq!(claude.input_seq, Some(9));
        assert_eq!(claude.last_time, Some(1_700_000_100.5));

        let codex = read_one(tmp.path(), "s-codex").unwrap().unwrap();
        assert_eq!(codex.harness, "codex");
        assert_eq!(codex.state, "idle");
        assert!(!codex.failed);
        assert_eq!(codex.last_time, Some(1_700_000_080.0));

        let agy = read_one(tmp.path(), "s-agy").unwrap().unwrap();
        assert_eq!(agy.state, "ended");
        assert_eq!(agy.settled_seq, Some(-1));
    }

    #[test]
    fn window_reads_only_visible_slice_and_skips_children_and_settled() {
        let tmp = TempDir::new().unwrap();
        std::fs::create_dir_all(tmp.path().join("marks")).unwrap();
        std::fs::write(tmp.path().join("sessions.sqlite"), "ignored").unwrap();
        for i in 0..40_i64 {
            let id = format!("{i:08x}-0000-4000-8000-{i:012x}");
            let parent = (i % 4 == 3).then(|| format!("{:08x}-0000-4000-8000-{:012x}", i - 1, i - 1));
            let settled = (i < 20).then_some(-1);
            let st = json!({"state": "idle", "seq": 2, "doneSeq": 2, "failed": null, "updated": stamp_secs((1_700_000_000 + i, 0))});
            write_session(tmp.path(), &id, "claude", parent.as_deref(), settled, Some(st), 1_700_000_000 + i);
        }
        let win = read_window(tmp.path(), 5, &HashSet::new(), false, false).unwrap();
        assert_eq!(win.total, 40);
        assert_eq!(win.rows.len(), 5);
        assert!(win.scanned_files <= 10, "scanned {} files for limit 5", win.scanned_files);
        assert!(win.more > 0);
        assert!(win.rows.iter().all(|r| r.parent.is_none() && r.settled_seq.is_none()));
        assert_eq!(win.rows[0].id, format!("{:08x}-0000-4000-8000-{:012x}", 38, 38));
    }

    #[test]
    fn list_ids_and_rows_since_and_requested() {
        let tmp = TempDir::new().unwrap();
        write_session(tmp.path(), "aa000001", "claude", None, None, None, 1_700_000_010);
        write_session(tmp.path(), "bb000002", "codex", Some("aa000001"), None, None, 1_700_000_020);
        let mpath = tmp.path().join("bb000002/manifest.json");
        let mut m: Json = serde_json::from_str(&std::fs::read_to_string(&mpath).unwrap()).unwrap();
        m["options"]["request"] = json!("req-42");
        std::fs::write(&mpath, m.to_string()).unwrap();
        set_mtime(&mpath, 1_700_000_020, 0);

        assert_eq!(list_ids(tmp.path(), None).unwrap(), vec!["aa000001", "bb000002"]);
        assert_eq!(list_ids(tmp.path(), Some("bb")).unwrap(), vec!["bb000002"]);

        let (initial_ids, place) = rows_since(tmp.path(), None).unwrap();
        assert!(initial_ids.is_empty());
        assert_eq!(place, (1_700_000_020, 0));

        set_mtime(&tmp.path().join("aa000001/manifest.json"), 1_700_000_025, 123);
        let (changed, next) = rows_since(tmp.path(), Some(place)).unwrap();
        assert_eq!(changed, vec!["aa000001"]);
        assert_eq!(next, (1_700_000_025, 123));

        let req = find_requested(tmp.path(), Some("aa000001"), "req-42", &HashSet::new()).unwrap();
        assert_eq!(req.as_deref(), Some("bb000002"));
    }

    #[test]
    fn corrupt_manifest_and_missing_root_are_safe() {
        let tmp = TempDir::new().unwrap();
        let bad = tmp.path().join("bad-session");
        std::fs::create_dir_all(&bad).unwrap();
        std::fs::write(bad.join("manifest.json"), "{not json").unwrap();
        assert!(read_one(tmp.path(), "bad-session").unwrap().is_none());
        assert!(read_all(tmp.path(), None, &HashSet::new()).unwrap().is_empty());
        assert!(read_all(&tmp.path().join("nonexistent"), None, &HashSet::new()).unwrap().is_empty());
    }
}
