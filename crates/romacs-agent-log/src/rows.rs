//! Session summary rows read directly from validated ring session directories
//! (`manifest.json`, `status.json`, `host.json`, and stop/cancel markers),
//! without `SQLite`.
//!
//! Single keyed resolver rule (`read_one`): a session comes from disk only when
//! `host.json` has `ring: true`, is not `notesOnly`, has a non-empty `hostRun`
//! matching `status.json`, and `status.json`'s `harness` matches `manifest.json`.
//! Any other session falls back to `SQLite` in Lisp.

use rustix::fd::OwnedFd;
use serde_json::Value as Json;
use std::collections::HashSet;
use std::fs::File;
use std::hash::BuildHasher;
use std::io::{self, Read};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;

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
    /// Non-excluded ring IDs whose `status.json` sniffed an attention state.
    pub attention: Vec<String>,
    /// Page `[offset, offset + limit)` of non-excluded ring `(id, mtime_secs)`
    /// candidates ordered newest-first.
    pub recent: Vec<(String, f64)>,
    /// Remaining non-excluded ring candidates after this page.
    pub more: usize,
    /// Total session directories found in the root.
    pub total: usize,
    /// Whether any non-ring / invalid-ring session or empty-disk `SQLite` store
    /// requires consulting `SQLite`.
    pub has_non_ring: bool,
}

/// Result of a full ring scan (`read_all`).
#[derive(Clone, Debug, Default)]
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

fn json_val_after<'a>(bytes: &'a [u8], key: &[u8]) -> Option<&'a [u8]> {
    let pos = memchr::memmem::find(bytes, key)?;
    Some(skip_ws_colon(&bytes[pos + key.len()..]))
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

fn json_str_slice<'a>(bytes: &'a [u8], key: &[u8]) -> Option<&'a [u8]> {
    let rest = json_val_after(bytes, key)?.strip_prefix(b"\"")?;
    let end = memchr::memchr(b'"', rest)?;
    (end > 0).then_some(&rest[..end])
}

fn host_matches_status(root_fd: &OwnedFd, id: &str, status_bytes: &[u8], rel: &mut String) -> bool {
    let Some(status_run) = json_str_slice(status_bytes, b"\"hostRun\"") else { return false };
    let flags = rustix::fs::OFlags::RDONLY | rustix::fs::OFlags::CLOEXEC | rustix::fs::OFlags::NOFOLLOW;
    // HOST(rustix::file, acquisition): open host.json to detect non-ring/switched hosts.
    let Ok(fd) = rustix::fs::openat(root_fd, rel_path(rel, id, "/host.json"), flags, rustix::fs::Mode::empty()) else {
        return false;
    };
    let mut hbuf = [0u8; 512];
    let n = File::from(fd).read(&mut hbuf).unwrap_or(0);
    let h = &hbuf[..n];
    json_val_after(h, b"\"ring\"").is_some_and(|v| v.starts_with(b"true"))
        && !json_val_after(h, b"\"notesOnly\"").is_some_and(|v| v.starts_with(b"true"))
        && json_str_slice(h, b"\"hostRun\"") == Some(status_run)
}

fn sniff_status_at(root_fd: &OwnedFd, id: &str, rel: &mut String, check_host: bool) -> Option<(Stamp, bool, bool)> {
    let flags = rustix::fs::OFlags::RDONLY | rustix::fs::OFlags::CLOEXEC | rustix::fs::OFlags::NOFOLLOW;
    // HOST(rustix::file, acquisition): open status.json once for fstat + sniff.
    let fd = rustix::fs::openat(root_fd, rel_path(rel, id, "/status.json"), flags, rustix::fs::Mode::empty()).ok()?;
    // HOST(rustix::file, pure): read mtime from the already-open status.json fd.
    let st = rustix::fs::fstat(&fd).ok()?;
    let stamp = (st.st_mtime, i64::try_from(st.st_mtime_nsec).unwrap_or(0));
    let mut stack = [0u8; 1024];
    let n = File::from(fd).read(&mut stack).unwrap_or(0);
    let bytes = &stack[..n];
    let maybe = n == stack.len() || status_bytes_maybe_attention(bytes);
    let host_ok = !check_host || host_matches_status(root_fd, id, bytes, rel);
    Some((stamp, maybe, host_ok))
}

fn scan_chunk(
    root_fd: &OwnedFd,
    ids: &[String],
    sniff: bool,
    check_host: bool,
    found_legacy: &AtomicBool,
) -> (Vec<RingEntry>, usize) {
    let (mut ring, mut legacy, mut rel) = (Vec::with_capacity(ids.len()), 0usize, String::with_capacity(64));
    for id in ids {
        let do_host = check_host && !found_legacy.load(Ordering::Relaxed);
        let found = if sniff {
            sniff_status_at(root_fd, id, &mut rel, do_host)
        } else {
            statx_mtime(root_fd, rel_path(&mut rel, id, "/status.json")).map(|s| (s, false, true))
        };
        match found {
            Some((stamp, maybe_attention, true)) => ring.push(RingEntry { id: id.clone(), stamp, maybe_attention }),
            Some((_, _, false)) => {
                found_legacy.store(true, Ordering::Relaxed);
                legacy += 1;
            }
            None if statx_exists(root_fd, rel_path(&mut rel, id, "/manifest.json")) => {
                found_legacy.store(true, Ordering::Relaxed);
                legacy += 1;
            }
            None => {}
        }
    }
    (ring, legacy)
}

fn scan_ring_candidates(root: &Path, root_fd: &OwnedFd, sniff: bool, check_host: bool) -> io::Result<(Vec<RingEntry>, usize)> {
    let names = dir_names(root)?;
    let found_legacy = AtomicBool::new(false);
    let workers = if names.len() >= 256 {
        // HOST(available_parallelism, pure): size the directory-scan worker pool.
        thread::available_parallelism().map_or(1, usize::from).min(8)
    } else {
        1
    };
    if workers <= 1 {
        return Ok(scan_chunk(root_fd, &names, sniff, check_host, &found_legacy));
    }
    let chunk_size = names.len().div_ceil(workers);
    let parts = thread::scope(|s| {
        let handles: Vec<_> = names
            .chunks(chunk_size)
            .map(|chunk| {
                // HOST(acquisition): spawn scoped worker threads for independent directory stats.
                s.spawn(|| scan_chunk(root_fd, chunk, sniff, check_host, &found_legacy))
            })
            .collect();
        handles.into_iter().filter_map(|h| h.join().ok()).collect::<Vec<_>>()
    });
    let (mut ring, mut legacy) = (Vec::with_capacity(names.len()), 0usize);
    for (mut r, l) in parts {
        ring.append(&mut r);
        legacy += l;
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

/// Strict ring authority check: `host.json` must declare `ring: true`, must not
/// be `notesOnly`, and its non-empty `hostRun` must match `status.json`;
/// `status.json`'s `harness` must match `manifest.json`.
fn status_matches(manifest: &Json, status: &Json, host: &Json) -> bool {
    if host.get("ring").and_then(Json::as_bool) != Some(true)
        || host.get("notesOnly").and_then(Json::as_bool) == Some(true)
    {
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

/// Read one validated ring session directory into `SessionRow`.
/// Returns `Ok(None)` when `parent_filter` misses the manifest bytes,
/// `Err(())` when missing/invalid/non-ring, and `Ok(Some(row))` on match.
fn read_ring_dir_row(
    root: &Path,
    root_fd: &OwnedFd,
    id: &str,
    stamp: Stamp,
    parent_filter: Option<&str>,
    rel: &mut String,
    buf: &mut Vec<u8>,
) -> Result<Option<SessionRow>, ()> {
    if !read_bytes_at(root_fd, rel_path(rel, id, "/manifest.json"), buf) {
        return Err(());
    }
    if parent_filter.is_some_and(|p| memchr::memmem::find(buf, p.as_bytes()).is_none()) {
        return Ok(None);
    }
    let manifest: Json = serde_json::from_slice(buf).map_err(|_| ())?;
    let status = read_json_at(root_fd, rel_path(rel, id, "/status.json"), buf).ok_or(())?;
    let host = read_json_at(root_fd, rel_path(rel, id, "/host.json"), buf).ok_or(())?;
    if !status_matches(&manifest, &status, &host) {
        return Err(());
    }
    let state = if statx_exists(root_fd, rel_path(rel, id, "/cancelled")) {
        "ended"
    } else if let Some(st) = read_stopped_state(root_fd, id, rel, buf) {
        st
    } else {
        map_host_state(status.get("state").and_then(Json::as_str).unwrap_or("detached"))
    };
    let dir = root.join(id).to_string_lossy().into_owned();
    build_ring_row(id, dir, &manifest, &status, state.to_owned(), stamp_secs(stamp)).map(Some).ok_or(())
}

fn sort_rows_desc(rows: &mut [SessionRow]) {
    rows.sort_by(|a, b| b.last_time.unwrap_or(0.0).total_cmp(&a.last_time.unwrap_or(0.0)).then_with(|| b.id.cmp(&a.id)));
}

/// Read a single validated ring session row by `id`, or `None` if absent or invalid.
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
    let Some(stamp) = statx_mtime(&root_fd, rel_path(&mut rel, id, "/status.json")) else {
        return Ok(None);
    };
    let mut buf = Vec::with_capacity(4096);
    Ok(read_ring_dir_row(root, &root_fd, id, stamp, None, &mut rel, &mut buf).ok().flatten())
}

/// Select ring candidate IDs only (no `manifest.json` reads): attention IDs
/// (on `offset == 0`) plus page `[offset, offset + limit)` of non-excluded ring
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
    let has_sqlite = statx_exists(&root_fd, "sessions.sqlite");
    let sniff = offset == 0;
    let (mut entries, legacy_count) = scan_ring_candidates(root, &root_fd, sniff, has_sqlite)?;
    let total = entries.len() + legacy_count;
    let has_non_ring = has_sqlite && (legacy_count > 0 || entries.is_empty());
    entries.retain(|e| !exclude.contains(&e.id));
    let attention = if sniff { entries.iter().filter(|e| e.maybe_attention).map(|e| e.id.clone()).collect() } else { Vec::new() };
    entries.sort_by(|a, b| b.stamp.cmp(&a.stamp).then_with(|| b.id.cmp(&a.id)));
    let start = offset.min(entries.len());
    let end = start.saturating_add(limit).min(entries.len());
    let recent = entries[start..end].iter().map(|e| (e.id.clone(), stamp_secs(e.stamp))).collect();
    Ok(CandidatesResult { attention, recent, more: entries.len() - end, total, has_non_ring })
}

/// Read every validated non-excluded ring row in `root` (optionally filtered to
/// direct children of `parent`), sorted newest first, plus `legacy_count`.
///
/// # Errors
/// Returns an I/O error if `root` exists but cannot be opened or listed.
pub fn read_all<S: BuildHasher>(root: &Path, parent: Option<&str>, exclude: &HashSet<String, S>) -> io::Result<AllResult> {
    let Some(root_fd) = open_root(root)? else { return Ok(AllResult::default()) };
    let (entries, mut legacy_count) = scan_ring_candidates(root, &root_fd, false, false)?;
    let (mut rows, mut rel, mut buf) = (Vec::with_capacity(if parent.is_some() { 16 } else { entries.len() }), String::with_capacity(64), Vec::with_capacity(4096));
    for entry in &entries {
        if exclude.contains(&entry.id) { continue; }
        match read_ring_dir_row(root, &root_fd, &entry.id, entry.stamp, parent, &mut rel, &mut buf) {
            Ok(Some(row)) if parent.is_none_or(|p| row.parent.as_deref() == Some(p)) => rows.push(row),
            Err(()) => legacy_count += 1,
            Ok(_) => {}
        }
    }
    sort_rows_desc(&mut rows);
    Ok(AllResult { rows, legacy_count })
}

fn max_session_mtime(root_fd: &OwnedFd, id: &str, rel: &mut String) -> Option<Stamp> {
    ["/status.json", "/manifest.json", "/stopped", "/cancelled"]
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

        // Missing host.json or notesOnly host -> rejected (None).
        write_session(
            tmp.path(),
            "s-no-host",
            "claude",
            None,
            None,
            Some(json!({"harness": "claude", "hostRun": "r2", "state": "ask", "seq": 4, "doneSeq": 4})),
            1_700_000_080,
        );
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

        let claude = read_one(tmp.path(), "s-claude").unwrap().unwrap();
        assert_eq!(claude.input_seq, Some(5));
        assert_eq!(claude.done_seq, 6);
        assert_eq!(claude.settled_seq, Some(6));
        assert!(read_one(tmp.path(), "s-codex").unwrap().is_none());
        assert!(read_one(tmp.path(), "s-switch").unwrap().is_none());
        assert!(read_one(tmp.path(), "s-stale-run").unwrap().is_none());
        assert!(read_one(tmp.path(), "s-no-host").unwrap().is_none());
        assert!(read_one(tmp.path(), "s-notes").unwrap().is_none());
    }

    #[test]
    fn candidates_sniffs_attention_pages_recent_and_flags_non_ring() {
        let tmp = TempDir::new().unwrap();
        std::fs::write(tmp.path().join("sessions.sqlite"), "").unwrap();
        for i in 0..5_i64 {
            let id = format!("s{i:07x}");
            let st = if i == 0 { "ask" } else { "idle" };
            write_session(
                tmp.path(),
                &id,
                "claude",
                None,
                None,
                Some(json!({"harness": "claude", "hostRun": "r1", "state": st, "seq": 2, "doneSeq": 2, "failed": null})),
                1_700_000_100 + i,
            );
            std::fs::write(tmp.path().join(format!("{id}/host.json")), json!({"ring": true, "hostRun": "r1"}).to_string()).unwrap();
        }
        let page1 = read_candidates(tmp.path(), &HashSet::new(), 0, 2).unwrap();
        assert_eq!(page1.attention, vec!["s0000000"]);
        assert_eq!(page1.recent.len(), 2);
        assert_eq!(page1.more, 3);
        assert!(!page1.has_non_ring);
        let page2 = read_candidates(tmp.path(), &HashSet::new(), 2, 10).unwrap();
        assert_eq!(page2.recent.len(), 3);
        assert_eq!(page2.more, 0);
        // Switched host (ring: false) flags has_non_ring.
        write_session(
            tmp.path(),
            "switched",
            "codex",
            None,
            None,
            Some(json!({"harness": "claude", "hostRun": "r9", "state": "exited"})),
            1_700_000_001,
        );
        std::fs::write(tmp.path().join("switched/host.json"), json!({"ring": false, "hostRun": "r9"}).to_string()).unwrap();
        let with_switch = read_candidates(tmp.path(), &HashSet::new(), 0, 2).unwrap();
        assert!(with_switch.has_non_ring);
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
