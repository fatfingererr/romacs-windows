//! Session summary rows read directly from session directories on disk
//! (`manifest.json`, `status.json`, `host.json`, `journal.jsonl`, and
//! stop/cancel markers), without `SQLite`.
//!
//! Single keyed resolver rule (`read_one`): `status.json` is authoritative when
//! `host.json` exists, is not `notesOnly`, has a non-empty `hostRun` matching
//! `status.json`, and `status.json`'s `harness` matches `manifest.json`
//! (regardless of `ring`). Any pre-ring or stale directory derives its row
//! directly from `manifest.json`, markers, and `journal.jsonl` mtime.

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

/// Result of an ID-only candidate selection scan (`read_candidates`).
#[derive(Clone, Debug, Default)]
pub struct CandidatesResult {
    /// Non-excluded IDs whose `status.json` sniffed an attention state.
    pub attention: Vec<String>,
    /// Page `[offset, offset + limit)` of non-excluded `(id, mtime_secs)`
    /// candidates ordered newest-first.
    pub recent: Vec<(String, f64)>,
    /// Remaining non-excluded candidates after this page.
    pub more: usize,
    /// Total session directories found in the root.
    pub total: usize,
}

/// One candidate discovered by `read_dir` + `statx` / fast status sniff.
#[derive(Clone, Debug)]
struct CandidateEntry {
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

fn rel_path<'a>(rel: &'a mut String, id: &str, suffix: &str) -> &'a str {
    rel.clear();
    rel.push_str(id);
    rel.push_str(suffix);
    rel.as_str()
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
        if prefix.is_none_or(|p| id.starts_with(p)) && statx_exists(&root_fd, rel_path(&mut rel, &id, "/manifest.json")) {
            ids.push(id);
        }
    }
    ids.sort();
    Ok(ids)
}

fn skip_ws_colon(mut rest: &[u8]) -> &[u8] {
    while let Some(&b) = rest.first() {
        if matches!(b, b' ' | b'\t' | b'\r' | b'\n' | b':') { rest = &rest[1..]; } else { break; }
    }
    rest
}

/// Fast single-pass byte prefilter over raw `status.json`: returns false only
/// when the status definitely has no active/ask/failed/plan-offer attention state.
fn status_bytes_maybe_attention(bytes: &[u8]) -> bool {
    let not_in = |rest: &[u8], ignore: &[u8]| skip_ws_colon(rest).first().is_some_and(|b| !ignore.contains(b));
    for i in memchr::memchr_iter(b'"', bytes) {
        let rest = &bytes[i + 1..];
        let matched = match rest.first() {
            Some(b'a') => rest.starts_with(b"ask\"") || (rest.starts_with(b"attention\"") && not_in(&rest[10..], b"0")),
            Some(b'r') => rest.starts_with(b"running\""),
            Some(b's') => rest.starts_with(b"starting\""),
            Some(b'w') => rest.starts_with(b"waiting-approval\""),
            Some(b'f') => rest.starts_with(b"failed\"") && not_in(&rest[7..], b"nf"),
            Some(b'p') => rest.starts_with(b"planOffer\"") && not_in(&rest[10..], b"n"),
            _ => false,
        };
        if matched { return true; }
    }
    false
}

fn sniff_status_at(root_fd: &OwnedFd, id: &str, rel: &mut String) -> Option<(Stamp, bool)> {
    let flags = rustix::fs::OFlags::RDONLY | rustix::fs::OFlags::CLOEXEC | rustix::fs::OFlags::NOFOLLOW;
    // HOST(rustix::file, acquisition): open status.json once for fstat + sniff.
    let fd = rustix::fs::openat(root_fd, rel_path(rel, id, "/status.json"), flags, rustix::fs::Mode::empty()).ok()?;
    // HOST(rustix::file, pure): read mtime from the already-open status.json fd.
    let st = rustix::fs::fstat(&fd).ok()?;
    let stamp = (st.st_mtime, i64::try_from(st.st_mtime_nsec).unwrap_or(0));
    let mut stack = [0u8; 1024];
    let n = File::from(fd).read(&mut stack).unwrap_or(0);
    let maybe = n == stack.len() || status_bytes_maybe_attention(&stack[..n]);
    Some((stamp, maybe))
}

fn legacy_stamp_at(root_fd: &OwnedFd, id: &str, rel: &mut String) -> Option<Stamp> {
    statx_mtime(root_fd, rel_path(rel, id, "/journal.jsonl"))
        .or_else(|| statx_mtime(root_fd, rel_path(rel, id, "/manifest.json")))
}

fn scan_candidates(root: &Path, root_fd: &OwnedFd, sniff: bool) -> io::Result<Vec<CandidateEntry>> {
    let names = dir_names(root)?;
    let (mut out, mut rel) = (Vec::with_capacity(names.len()), String::with_capacity(64));
    for id in names {
        let found = if sniff {
            sniff_status_at(root_fd, &id, &mut rel)
                .or_else(|| legacy_stamp_at(root_fd, &id, &mut rel).map(|s| (s, false)))
        } else {
            statx_mtime(root_fd, rel_path(&mut rel, &id, "/status.json"))
                .or_else(|| legacy_stamp_at(root_fd, &id, &mut rel))
                .map(|s| (s, false))
        };
        if let Some((stamp, maybe_attention)) = found {
            out.push(CandidateEntry { id, stamp, maybe_attention });
        }
    }
    Ok(out)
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

/// Status authority check: `host.json` must not be `notesOnly`, its non-empty
/// `hostRun` must match `status.json`, and `status.json`'s `harness` must match
/// `manifest.json` (regardless of whether `ring` is set).
fn status_matches(manifest: &Json, status: &Json, host: &Json) -> bool {
    if host.get("notesOnly").and_then(Json::as_bool) == Some(true) {
        return false;
    }
    let Some(host_run) = host.get("hostRun").and_then(Json::as_str).filter(|s| !s.is_empty()) else {
        return false;
    };
    if status.get("hostRun").and_then(Json::as_str) != Some(host_run) {
        return false;
    }
    let Some(m_harness) = manifest.get("harness").and_then(Json::as_str).filter(|s| !s.is_empty()) else {
        return false;
    };
    status.get("harness").and_then(Json::as_str) == Some(m_harness)
}

fn read_stopped_state(root_fd: &OwnedFd, id: &str, rel: &mut String, buf: &mut Vec<u8>) -> Option<&'static str> {
    let path = rel_path(rel, id, "/stopped");
    statx_exists(root_fd, path).then(|| {
        if read_bytes_at(root_fd, path, buf) && buf.as_slice() == b"reaped" { "idle" } else { "ended" }
    })
}

fn derive_state(
    root_fd: &OwnedFd,
    id: &str,
    manifest: &Json,
    status: Option<&Json>,
    has_journal: bool,
    rel: &mut String,
    buf: &mut Vec<u8>,
) -> &'static str {
    if statx_exists(root_fd, rel_path(rel, id, "/cancelled")) {
        "ended"
    } else if let Some(st) = read_stopped_state(root_fd, id, rel, buf) {
        st
    } else if let Some(st) = status {
        map_host_state(st.get("state").and_then(Json::as_str).unwrap_or("detached"))
    } else if has_journal || json_i64(manifest, "seenSeq").is_some() {
        "idle"
    } else {
        "unstarted"
    }
}

/// Build a `SessionRow` from `manifest.json` plus optional validated `status.json`.
fn build_row(
    fallback_id: &str,
    dir: String,
    manifest: &Json,
    status: Option<&Json>,
    state: String,
    fallback_time: Option<f64>,
) -> Option<SessionRow> {
    if !manifest.is_object() {
        return None;
    }
    let harness = json_str(manifest, "harness").unwrap_or_else(|| "claude".to_owned());
    let options = manifest.get("options").filter(|v| v.is_object());
    let seen_seq = json_i64(manifest, "seenSeq");
    let last_time = status
        .and_then(|s| json_f64(s, "updated"))
        .or(fallback_time)
        .or_else(|| json_f64(manifest, "created"));
    Some(SessionRow {
        id: json_str(manifest, "id").unwrap_or_else(|| fallback_id.to_owned()),
        dir,
        provider: json_str(manifest, "provider").unwrap_or_else(|| harness.clone()),
        harness,
        model: status.and_then(|s| json_str(s, "model")).or_else(|| options.and_then(|o| json_str(o, "model"))),
        title: json_str(manifest, "title"),
        cwd: json_str(manifest, "cwd"),
        parent: options.and_then(|o| json_str(o, "parent")),
        state,
        last_time,
        cost: status.and_then(|s| json_f64(s, "cost")),
        input_seq: status.and_then(|s| json_i64(s, "turnSeq")),
        done_seq: status.and_then(|s| json_i64(s, "doneSeq")).or(seen_seq).unwrap_or(0),
        seen_seq,
        settled_seq: json_i64(manifest, "settledSeq"),
        effort: options.and_then(|o| json_str(o, "effort")),
        plan: options.and_then(|o| o.get("plan")).and_then(Json::as_bool).unwrap_or(false),
        permission_mode: status.and_then(|s| json_str(s, "permissionMode")),
        context_used: status.and_then(|s| json_i64(s, "contextUsed")),
        context_window: status.and_then(|s| json_i64(s, "contextWindow")),
        resume_time: json_f64(manifest, "resumeAt"),
        failed: status.is_some_and(|s| matches!(s.get("failed"), Some(Json::String(_) | Json::Bool(true)))),
        plan_offer: status.and_then(|s| json_i64(s, "planOffer")),
        request: options.and_then(|o| json_str(o, "request")),
    })
}

/// Read one session directory into `SessionRow` (using validated `status.json`
/// when `host.json` matches, else deriving legacy state from `manifest.json`,
/// markers, and `journal.jsonl`).
fn read_dir_row(
    root: &Path,
    root_fd: &OwnedFd,
    id: &str,
    hint_stamp: Option<Stamp>,
    parent_filter: Option<&str>,
    rel: &mut String,
    buf: &mut Vec<u8>,
) -> Option<SessionRow> {
    if !read_bytes_at(root_fd, rel_path(rel, id, "/manifest.json"), buf) {
        return None;
    }
    if parent_filter.is_some_and(|p| memchr::memmem::find(buf, p.as_bytes()).is_none()) {
        return None;
    }
    let manifest: Json = serde_json::from_slice(buf).ok()?;
    let valid_status = read_json_at(root_fd, rel_path(rel, id, "/status.json"), buf)
        .zip(read_json_at(root_fd, rel_path(rel, id, "/host.json"), buf))
        .filter(|(st, host)| status_matches(&manifest, st, host))
        .map(|(st, _)| st);
    let journal_stamp = if valid_status.is_none() {
        statx_mtime(root_fd, rel_path(rel, id, "/journal.jsonl"))
    } else {
        None
    };
    let state = derive_state(root_fd, id, &manifest, valid_status.as_ref(), journal_stamp.is_some(), rel, buf);
    let fallback_time = if valid_status.is_some() {
        hint_stamp
            .or_else(|| statx_mtime(root_fd, rel_path(rel, id, "/status.json")))
            .map(stamp_secs)
    } else {
        journal_stamp
            .map(stamp_secs)
            .or_else(|| json_f64(&manifest, "created"))
            .or_else(|| statx_mtime(root_fd, rel_path(rel, id, "/manifest.json")).map(stamp_secs))
    };
    let dir = root.join(id).to_string_lossy().into_owned();
    build_row(id, dir, &manifest, valid_status.as_ref(), state.to_owned(), fallback_time)
}

fn sort_rows_desc(rows: &mut [SessionRow]) {
    rows.sort_by(|a, b| b.last_time.unwrap_or(0.0).total_cmp(&a.last_time.unwrap_or(0.0)).then_with(|| b.id.cmp(&a.id)));
}

/// Read a single session row by `id` from disk, or `None` if absent.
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
    let mut buf = Vec::with_capacity(4096);
    Ok(read_dir_row(root, &root_fd, id, None, None, &mut rel, &mut buf))
}

/// Select candidate IDs only (no `manifest.json` reads): attention IDs
/// (on `offset == 0`) plus page `[offset, offset + limit)` of non-excluded
/// `(id, mtime_secs)` pairs ordered newest-first.
///
/// # Errors
/// Returns an I/O error if `root` exists but cannot be opened or listed.
pub fn read_candidates<S: BuildHasher>(
    root: &Path,
    exclude: &HashSet<String, S>,
    offset: usize,
    limit: usize,
) -> io::Result<CandidatesResult> {
    let Some(root_fd) = open_root(root)? else { return Ok(CandidatesResult::default()) };
    let sniff = offset == 0;
    let mut entries = scan_candidates(root, &root_fd, sniff)?;
    let total = entries.len();
    entries.retain(|e| !exclude.contains(&e.id));
    let attention = if sniff { entries.iter().filter(|e| e.maybe_attention).map(|e| e.id.clone()).collect() } else { Vec::new() };
    entries.sort_by(|a, b| b.stamp.cmp(&a.stamp).then_with(|| b.id.cmp(&a.id)));
    let start = offset.min(entries.len());
    let end = start.saturating_add(limit).min(entries.len());
    let recent = entries[start..end].iter().map(|e| (e.id.clone(), stamp_secs(e.stamp))).collect();
    Ok(CandidatesResult { attention, recent, more: entries.len() - end, total })
}

/// Read every non-excluded session row in `root` (optionally filtered to
/// direct children of `parent`), sorted newest first.
///
/// # Errors
/// Returns an I/O error if `root` exists but cannot be opened or listed.
pub fn read_all<S: BuildHasher>(root: &Path, parent: Option<&str>, exclude: &HashSet<String, S>) -> io::Result<Vec<SessionRow>> {
    let Some(root_fd) = open_root(root)? else { return Ok(Vec::new()) };
    let entries = scan_candidates(root, &root_fd, false)?;
    let (mut rows, mut rel, mut buf) = (Vec::with_capacity(if parent.is_some() { 16 } else { entries.len() }), String::with_capacity(64), Vec::with_capacity(4096));
    for entry in &entries {
        if exclude.contains(&entry.id) { continue; }
        if let Some(row) = read_dir_row(root, &root_fd, &entry.id, Some(entry.stamp), parent, &mut rel, &mut buf)
            && parent.is_none_or(|p| row.parent.as_deref() == Some(p))
        {
            rows.push(row);
        }
    }
    sort_rows_desc(&mut rows);
    Ok(rows)
}

fn max_session_mtime(root_fd: &OwnedFd, id: &str, rel: &mut String) -> Option<Stamp> {
    ["/status.json", "/journal.jsonl", "/manifest.json", "/stopped", "/cancelled"]
        .into_iter()
        .filter_map(|suffix| statx_mtime(root_fd, rel_path(rel, id, suffix)))
        .max()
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
    fn status_validation_accepts_all_harnesses_and_derives_legacy_fallback() {
        let tmp = TempDir::new().unwrap();
        // Valid Claude ring host.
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

        // Valid non-ring Codex and agy hosts (no `ring: true`).
        write_session(
            tmp.path(),
            "s-codex",
            "codex",
            None,
            None,
            Some(json!({"harness": "codex", "hostRun": "rc", "state": "ask", "seq": 7, "turnSeq": 6, "doneSeq": 4, "attention": 1, "updated": 1_700_000_200.0})),
            1_700_000_200,
        );
        std::fs::write(tmp.path().join("s-codex/host.json"), json!({"hostRun": "rc"}).to_string()).unwrap();
        write_session(
            tmp.path(),
            "s-agy",
            "agy",
            None,
            None,
            Some(json!({"harness": "agy", "hostRun": "ra", "state": "running", "seq": 9, "turnSeq": 8, "doneSeq": 4, "updated": 1_700_000_210.0})),
            1_700_000_210,
        );
        std::fs::write(tmp.path().join("s-agy/host.json"), json!({"hostRun": "ra"}).to_string()).unwrap();

        // Pre-ring legacy dir without status.json -> derived from manifest + journal/markers.
        write_session(tmp.path(), "s-legacy", "codex", None, None, None, 1_700_000_050);
        let jpath = tmp.path().join("s-legacy/journal.jsonl");
        std::fs::write(&jpath, "{\"seq\":1}\n").unwrap();
        set_mtime(&jpath, 1_700_000_055, 0);

        // Notes-only host invalidates stale status.json -> falls back to derived idle (not ask).
        write_session(
            tmp.path(),
            "s-notes",
            "claude",
            None,
            None,
            Some(json!({"harness": "claude", "hostRun": "r3", "state": "ask", "seq": 4, "doneSeq": 4})),
            1_700_000_090,
        );
        std::fs::write(tmp.path().join("s-notes/host.json"), json!({"notesOnly": true}).to_string()).unwrap();

        // Mismatched harness or hostRun -> falls back to derived state (not stale status).
        write_session(
            tmp.path(),
            "s-stale",
            "codex",
            None,
            None,
            Some(json!({"harness": "claude", "hostRun": "old", "state": "ask", "seq": 4, "doneSeq": 4})),
            1_700_000_070,
        );
        std::fs::write(tmp.path().join("s-stale/host.json"), json!({"hostRun": "new"}).to_string()).unwrap();

        let claude = read_one(tmp.path(), "s-claude").unwrap().unwrap();
        assert_eq!(claude.input_seq, Some(5));
        assert_eq!(claude.done_seq, 6);
        assert_eq!(claude.settled_seq, Some(6));
        let codex = read_one(tmp.path(), "s-codex").unwrap().unwrap();
        assert_eq!(codex.state, "waiting-approval");
        assert_eq!(codex.harness, "codex");
        let agy = read_one(tmp.path(), "s-agy").unwrap().unwrap();
        assert_eq!(agy.state, "running");
        assert_eq!(agy.harness, "agy");
        let legacy = read_one(tmp.path(), "s-legacy").unwrap().unwrap();
        assert_eq!(legacy.state, "idle");
        assert_eq!(legacy.last_time, Some(1_700_000_055.0));
        assert_eq!(read_one(tmp.path(), "s-notes").unwrap().unwrap().state, "idle");
        assert_eq!(read_one(tmp.path(), "s-stale").unwrap().unwrap().state, "idle");
    }

    #[test]
    fn candidates_sniffs_attention_and_pages_recent_across_all_sessions() {
        let tmp = TempDir::new().unwrap();
        for i in 0..5_i64 {
            let id = format!("s{i:07x}");
            let st = if i == 0 { "ask" } else { "idle" };
            let harness = if i == 0 { "codex" } else { "claude" };
            write_session(
                tmp.path(),
                &id,
                harness,
                None,
                None,
                Some(json!({"harness": harness, "hostRun": "r1", "state": st, "seq": 2, "doneSeq": 2, "failed": null})),
                1_700_000_100 + i,
            );
            std::fs::write(tmp.path().join(format!("{id}/host.json")), json!({"hostRun": "r1"}).to_string()).unwrap();
        }
        write_session(tmp.path(), "slegacy1", "agy", None, None, None, 1_700_000_050);
        let page1 = read_candidates(tmp.path(), &HashSet::new(), 0, 2).unwrap();
        assert_eq!(page1.attention, vec!["s0000000"]);
        assert_eq!(page1.recent.len(), 2);
        assert_eq!(page1.more, 4);
        assert_eq!(page1.total, 6);
        let page2 = read_candidates(tmp.path(), &HashSet::new(), 2, 10).unwrap();
        assert_eq!(page2.recent.len(), 4);
        assert_eq!(page2.more, 0);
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
