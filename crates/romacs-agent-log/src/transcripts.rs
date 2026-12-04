//! Direct filesystem scanner and bounded-head describer for Claude Code and
//! Codex CLI harness transcripts (`romacs-agent-history`), without `SQLite`
//! or a batch subprocess.
//!
//! Discovers up to `limit` newest transcripts per configured place using
//! `statx` for `(size, mtime)`, skips reading any file whose `(path, size, mtime)`
//! is already in the caller's cache, and describes uncached files from bounded
//! escalating heads (`128 KiB`, `512 KiB`, `1 MiB`), data-parallel across
//! uncached files when there are at least 16.

use serde::Deserialize;
use serde_json::Value as Json;
use std::collections::HashMap;
use std::fs::File;
use std::hash::BuildHasher;
use std::io::Read;
use std::path::{Path, PathBuf};

/// Escalating head sizes matching `romacs-agent-history--heads`.
const HEADS: [u64; 3] = [131_072, 524_288, 1_048_576];

/// Harness kinds supported by the native transcript scanner.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TranscriptHarness {
    Claude,
    Codex,
}

impl TranscriptHarness {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Claude => "claude",
            Self::Codex => "codex",
        }
    }
}

/// One configured harness history directory to scan.
#[derive(Clone, Debug)]
pub struct TranscriptPlace {
    pub dir: PathBuf,
    pub harness: TranscriptHarness,
    pub provider: String,
    pub config_dir: Option<String>,
}

/// One transcript entry returned by `scan_transcripts`.
///
/// When `cached` is `true`, the file was not opened and `id`, `cwd`, `prompt`
/// are `None` so the caller reuses its cached description.
#[derive(Clone, Debug, PartialEq)]
pub struct ScannedTranscript {
    pub cached: bool,
    pub path: String,
    pub size: u64,
    pub mtime: f64,
    pub harness: TranscriptHarness,
    pub provider: String,
    pub config_dir: Option<String>,
    pub id: Option<String>,
    pub cwd: Option<String>,
    pub prompt: Option<String>,
}

/// Candidate discovered by directory walk + `statx` that needs head reading.
struct Candidate {
    slot: usize,
    path: PathBuf,
    path_str: String,
    size: u64,
    mtime: f64,
    harness: TranscriptHarness,
    provider: String,
    config_dir: Option<String>,
}

#[derive(Default)]
struct ParsedHead {
    id: Option<String>,
    cwd: Option<String>,
    prompt: Option<String>,
}

/// Read `(size, mtime_f64)` of `path` with `statx`, or `None` if inaccessible.
#[expect(clippy::cast_precision_loss, reason = "Unix epoch timestamps fit in f64 with sub-microsecond precision")]
fn statx_size_mtime(path: &Path) -> Option<(u64, f64)> {
    let mask = rustix::fs::StatxFlags::SIZE | rustix::fs::StatxFlags::MTIME;
    // HOST(rustix::file, pure): read transcript file size and mtime without opening it
    let st = rustix::fs::statx(rustix::fs::CWD, path, rustix::fs::AtFlags::empty(), mask).ok()?;
    let mtime = st.stx_mtime.tv_sec as f64 + f64::from(st.stx_mtime.tv_nsec) * 1e-9;
    Some((st.stx_size, mtime))
}

fn is_claude_transcript_name(name: &str) -> bool {
    let Some(stem) = name.strip_suffix(".jsonl") else {
        return false;
    };
    stem.len() == 36 && stem.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f' | b'-'))
}

fn is_uuid(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 36
        && b[8] == b'-'
        && b[13] == b'-'
        && b[18] == b'-'
        && b[23] == b'-'
        && b.iter().enumerate().all(|(i, &c)| {
            matches!(i, 8 | 13 | 18 | 23) || matches!(c, b'0'..=b'9' | b'a'..=b'f')
        })
}

fn fallback_codex_id(path: &str) -> Option<String> {
    let stem = path.strip_suffix(".jsonl")?;
    if stem.len() < 36 {
        return None;
    }
    let tail = &stem[stem.len() - 36..];
    let bytes = tail.as_bytes();
    let ok = bytes[..8].iter().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
        && bytes[8] == b'-'
        && bytes[9..].iter().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f' | b'-'));
    ok.then(|| tail.to_owned())
}

fn read_dir_entries(dir: &Path) -> Vec<(String, PathBuf)> {
    // HOST(std::fs, read_dir, pure): list directory entries for transcript discovery
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in entries.flatten() {
        if let Some(name) = entry.file_name().to_str() {
            out.push((name.to_owned(), entry.path()));
        }
    }
    out
}

fn discover_claude(dir: &Path, limit: usize) -> Vec<(PathBuf, u64, f64)> {
    let projects = dir.join("projects");
    let mut found = Vec::new();
    for (proj_name, proj_path) in read_dir_entries(&projects) {
        if proj_name.starts_with('.') {
            continue;
        }
        // HOST(Path::is_dir, pure): check whether project entry under Claude projects is a directory
        if !proj_path.is_dir() {
            continue;
        }
        for (name, path) in read_dir_entries(&proj_path) {
            if is_claude_transcript_name(&name)
                && let Some((size, mtime)) = statx_size_mtime(&path)
            {
                found.push((path, size, mtime));
            }
        }
    }
    found.sort_by(|a, b| b.2.total_cmp(&a.2).then_with(|| a.0.cmp(&b.0)));
    found.truncate(limit);
    found
}

fn numeric_subdirs_desc(parent: &Path) -> Vec<PathBuf> {
    let mut subs: Vec<(String, PathBuf)> = read_dir_entries(parent)
        .into_iter()
        .filter(|(name, _)| !name.is_empty() && name.bytes().all(|b| b.is_ascii_digit()))
        .collect();
    subs.sort_by(|a, b| b.0.cmp(&a.0));
    subs.into_iter().map(|(_, p)| p).collect()
}

fn discover_codex(dir: &Path, limit: usize) -> Vec<(PathBuf, u64, f64)> {
    let mut found = Vec::new();
    'walk: for year in numeric_subdirs_desc(&dir.join("sessions")) {
        for month in numeric_subdirs_desc(&year) {
            for day in numeric_subdirs_desc(&month) {
                for (name, path) in read_dir_entries(&day) {
                    if name.starts_with("rollout-")
                        && name.strip_suffix(".jsonl").is_some()
                        && let Some((size, mtime)) = statx_size_mtime(&path)
                    {
                        found.push((path, size, mtime));
                    }
                }
                if found.len() >= limit {
                    break 'walk;
                }
            }
        }
    }
    found.sort_by(|a, b| b.2.total_cmp(&a.2).then_with(|| a.0.cmp(&b.0)));
    found.truncate(limit);
    found
}

fn trim_elisp(s: &str) -> &str {
    s.trim_matches(|c| matches!(c, ' ' | '\t' | '\n' | '\r'))
}

fn is_valid_prompt(s: &str) -> bool {
    let trimmed = trim_elisp(s);
    !trimmed.is_empty() && !trimmed.starts_with('<') && !trimmed.starts_with("# AGENTS.md instructions")
}

fn is_image_caption(s: &str) -> bool {
    s.starts_with("[Attached image saved at: ") && s.ends_with(']') && !s.contains('\n')
}

fn text_of_blocks(blocks: &[Json]) -> String {
    let mut out = String::new();
    for block in blocks {
        if let Some(text) = block.as_object().and_then(|o| o.get("text")).and_then(Json::as_str)
            && !is_image_caption(text)
        {
            out.push_str(text);
        }
    }
    out
}

fn claude_prompt(content: &Json) -> Option<String> {
    match content {
        Json::String(s) => is_valid_prompt(s).then(|| s.clone()),
        Json::Array(blocks) => {
            let has_tool_result = blocks.iter().any(|b| {
                b.as_object().and_then(|o| o.get("type")).and_then(Json::as_str) == Some("tool_result")
            });
            if has_tool_result {
                return None;
            }
            let text = text_of_blocks(blocks);
            is_valid_prompt(&text).then_some(text)
        }
        _ => None,
    }
}

#[derive(Deserialize)]
struct ClaudeLine {
    #[serde(rename = "type")]
    kind: Option<Json>,
    #[serde(rename = "isSidechain")]
    is_sidechain: Option<Json>,
    #[serde(rename = "isMeta")]
    is_meta: Option<Json>,
    cwd: Option<Json>,
    message: Option<ClaudeMessage>,
}

#[derive(Deserialize)]
struct ClaudeMessage {
    content: Option<Json>,
}

fn feed_claude_line(line: &[u8], state: &mut ParsedHead) {
    if memchr::memmem::find(line, b"\"user\"").is_none() {
        return;
    }
    let Ok(rec) = serde_json::from_slice::<ClaudeLine>(line) else {
        return;
    };
    if rec.kind.as_ref().and_then(Json::as_str) != Some("user") {
        return;
    }
    if rec.is_sidechain.as_ref().and_then(Json::as_bool) == Some(true) {
        return;
    }
    if state.cwd.is_none()
        && let Some(cwd) = rec.cwd.as_ref().and_then(Json::as_str)
    {
        state.cwd = Some(cwd.to_owned());
    }
    if state.prompt.is_none()
        && rec.is_meta.as_ref().and_then(Json::as_bool) != Some(true)
        && let Some(content) = rec.message.and_then(|m| m.content)
    {
        state.prompt = claude_prompt(&content);
    }
}

#[derive(Deserialize)]
struct CodexLine {
    #[serde(rename = "type")]
    kind: Option<Json>,
    payload: Option<CodexPayload>,
}

#[derive(Deserialize)]
struct CodexPayload {
    #[serde(rename = "type")]
    kind: Option<Json>,
    id: Option<Json>,
    cwd: Option<Json>,
    message: Option<Json>,
    item: Option<CodexItem>,
}

#[derive(Deserialize)]
struct CodexItem {
    #[serde(rename = "type")]
    kind: Option<Json>,
    content: Option<Json>,
}

fn codex_prompt(payload: &CodexPayload) -> Option<String> {
    match payload.kind.as_ref().and_then(Json::as_str)? {
        "user_message" => payload.message.as_ref().and_then(Json::as_str).map(str::to_owned),
        "item_completed" => {
            let item = payload.item.as_ref()?;
            if item.kind.as_ref().and_then(Json::as_str) != Some("UserMessage") {
                return None;
            }
            match item.content.as_ref()? {
                Json::String(s) => Some(s.clone()),
                Json::Array(blocks) => Some(text_of_blocks(blocks)),
                _ => None,
            }
        }
        _ => None,
    }
}

fn feed_codex_line(line: &[u8], state: &mut ParsedHead) {
    let Ok(rec) = serde_json::from_slice::<CodexLine>(line) else {
        return;
    };
    let Some(payload) = rec.payload else {
        return;
    };
    match rec.kind.as_ref().and_then(Json::as_str) {
        Some("session_meta") => {
            state.id = payload.id.as_ref().and_then(Json::as_str).map(str::to_owned);
            state.cwd = payload.cwd.as_ref().and_then(Json::as_str).map(str::to_owned);
        }
        Some("event_msg") => {
            if state.prompt.is_none()
                && let Some(text) = codex_prompt(&payload)
                && is_valid_prompt(&text)
            {
                state.prompt = Some(text);
            }
        }
        _ => {}
    }
}

fn scan_complete_lines(buf: &[u8], cursor: &mut usize, whole_end: bool, harness: TranscriptHarness, state: &mut ParsedHead) {
    while *cursor < buf.len() && state.prompt.is_none() {
        let rest = &buf[*cursor..];
        let (line, next) = match memchr::memchr(b'\n', rest) {
            Some(pos) => (&rest[..pos], *cursor + pos + 1),
            None if whole_end => (rest, buf.len()),
            None => break,
        };
        *cursor = next;
        match harness {
            TranscriptHarness::Claude => feed_claude_line(line, state),
            TranscriptHarness::Codex => feed_codex_line(line, state),
        }
    }
}

fn read_to_target(file: &mut File, buf: &mut Vec<u8>, target: usize) -> bool {
    let mut chunk = [0u8; 16384];
    while buf.len() < target {
        let want = (target - buf.len()).min(chunk.len());
        match file.read(&mut chunk[..want]) {
            Ok(0) => return true,
            Ok(n) => buf.extend_from_slice(&chunk[..n]),
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(_) => return false,
        }
    }
    false
}

fn describe_candidate(cand: &Candidate) -> ScannedTranscript {
    let mut state = ParsedHead::default();
    // HOST(File::open, acquisition): open transcript file for bounded head scan
    if let Ok(mut file) = File::open(&cand.path) {
        let mut buf = Vec::new();
        let mut cursor = 0usize;
        for &head in &HEADS {
            let target = usize::try_from(cand.size.min(head)).unwrap_or(usize::MAX);
            let eof = read_to_target(&mut file, &mut buf, target);
            let whole_end = eof || (buf.len() as u64) >= cand.size;
            scan_complete_lines(&buf, &mut cursor, whole_end, cand.harness, &mut state);
            if state.prompt.is_some() || cand.size <= head || eof {
                break;
            }
        }
    }
    let (id, cwd, prompt) = match cand.harness {
        TranscriptHarness::Claude => {
            let id = state.cwd.as_ref().and_then(|_| cand.path.file_stem().and_then(|s| s.to_str()).map(str::to_owned));
            if id.is_some() && state.cwd.is_some() { (id, state.cwd, state.prompt) } else { (None, None, None) }
        }
        TranscriptHarness::Codex => {
            let id = state.id.or_else(|| fallback_codex_id(&cand.path_str)).filter(|s| is_uuid(s));
            if id.is_some() && state.cwd.is_some() { (id, state.cwd, state.prompt) } else { (None, None, None) }
        }
    };
    ScannedTranscript {
        cached: false, path: cand.path_str.clone(), size: cand.size, mtime: cand.mtime,
        harness: cand.harness, provider: cand.provider.clone(), config_dir: cand.config_dir.clone(),
        id, cwd, prompt,
    }
}

fn describe_uncached(uncached: &[Candidate]) -> Vec<(usize, ScannedTranscript)> {
    if uncached.len() < 16 {
        return uncached.iter().map(|c| (c.slot, describe_candidate(c))).collect();
    }
    // HOST(available_parallelism, pure): query CPU parallelism for bounded data-parallel transcript head scan
    let threads = std::thread::available_parallelism().map_or(1, std::num::NonZeroUsize::get).min(8);
    let chunk_size = uncached.len().div_ceil(threads).max(1);
    std::thread::scope(|scope| {
        let handles: Vec<_> = uncached
            .chunks(chunk_size)
            // HOST(pure): spawn pure data-parallel read-only worker over independent transcript heads
            .map(|chunk| scope.spawn(move || chunk.iter().map(|c| (c.slot, describe_candidate(c))).collect::<Vec<_>>()))
            .collect();
        handles.into_iter().filter_map(|h| h.join().ok()).flatten().collect()
    })
}

/// Scan all configured `places` for up to `limit` newest transcripts per place.
///
/// Entries whose `(path, size, mtime)` match `cache` are returned with
/// `cached: true` without opening the file. Uncached entries are described
/// from bounded escalating heads (`128 KiB` -> `512 KiB` -> `1 MiB`),
/// preserving per-place newest-first order.
#[must_use]
pub fn scan_transcripts<S: BuildHasher>(
    places: &[TranscriptPlace],
    limit: usize,
    cache: &HashMap<String, (u64, f64), S>,
) -> Vec<ScannedTranscript> {
    if limit == 0 {
        return Vec::new();
    }
    let mut slots: Vec<Option<ScannedTranscript>> = Vec::new();
    let mut uncached = Vec::new();
    for place in places {
        let files = match place.harness {
            TranscriptHarness::Claude => discover_claude(&place.dir, limit),
            TranscriptHarness::Codex => discover_codex(&place.dir, limit),
        };
        for (path, size, mtime) in files {
            let path_str = path.to_string_lossy().into_owned();
            let slot = slots.len();
            if cache.get(&path_str).is_some_and(|&(cs, cm)| cs == size && cm.to_bits() == mtime.to_bits()) {
                slots.push(Some(ScannedTranscript {
                    cached: true, path: path_str, size, mtime, harness: place.harness,
                    provider: place.provider.clone(), config_dir: place.config_dir.clone(),
                    id: None, cwd: None, prompt: None,
                }));
            } else {
                slots.push(None);
                uncached.push(Candidate {
                    slot, path, path_str, size, mtime, harness: place.harness,
                    provider: place.provider.clone(), config_dir: place.config_dir.clone(),
                });
            }
        }
    }
    for (slot, item) in describe_uncached(&uncached) {
        slots[slot] = Some(item);
    }
    slots.into_iter().flatten().collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::TempDir;

    fn place(dir: &Path, harness: TranscriptHarness) -> TranscriptPlace {
        TranscriptPlace {
            dir: dir.to_path_buf(),
            harness,
            provider: harness.as_str().to_owned(),
            config_dir: Some(dir.to_string_lossy().into_owned()),
        }
    }

    #[test]
    fn scans_claude_and_codex_and_respects_cache() {
        let tmp = TempDir::new().unwrap();
        let claude_proj = tmp.path().join("claude/projects/-p-one");
        fs::create_dir_all(&claude_proj).unwrap();
        let cid = "c1c1c1c1-2222-4333-8444-555566667777";
        let cpath = claude_proj.join(format!("{cid}.jsonl"));
        fs::write(
            &cpath,
            concat!(
                "{\"type\":\"user\",\"isMeta\":true,\"cwd\":\"/p/one\",\"message\":{\"content\":\"<sys>\"}}\n",
                "{\"type\":\"user\",\"isSidechain\":true,\"cwd\":\"/wrong\",\"message\":{\"content\":\"side\"}}\n",
                "{\"type\":\"user\",\"cwd\":\"/p/one\",\"message\":{\"content\":[{\"type\":\"tool_result\",\"content\":\"x\"}]}}\n",
                "{\"type\":\"user\",\"cwd\":\"/p/one\",\"message\":{\"content\":[{\"type\":\"text\",\"text\":\"[Attached image saved at: /x.png]\"},{\"type\":\"text\",\"text\":\"real claude prompt\"}]}}\n",
            ),
        )
        .unwrap();

        let codex_day = tmp.path().join("codex/sessions/2026/11/02");
        fs::create_dir_all(&codex_day).unwrap();
        let xid = "01234567-89ab-4cde-8012-3456789abcde";
        let xpath = codex_day.join(format!("rollout-2026-11-02T10-00-00-{xid}.jsonl"));
        fs::write(
            &xpath,
            concat!(
                "{\"type\":\"session_meta\",\"payload\":{\"id\":\"01234567-89ab-4cde-8012-3456789abcde\",\"cwd\":\"/p/two\"}}\n",
                "{\"type\":\"event_msg\",\"payload\":{\"type\":\"user_message\",\"message\":\"# AGENTS.md instructions\\nfoo\"}}\n",
                "{\"type\":\"event_msg\",\"payload\":{\"type\":\"item_completed\",\"item\":{\"type\":\"UserMessage\",\"content\":[{\"type\":\"text\",\"text\":\"real codex prompt\"}]}}}\n",
            ),
        )
        .unwrap();

        let places = vec![
            place(&tmp.path().join("claude"), TranscriptHarness::Claude),
            place(&tmp.path().join("codex"), TranscriptHarness::Codex),
        ];
        let res = scan_transcripts(&places, 50, &HashMap::new());
        assert_eq!(res.len(), 2);
        let c = res.iter().find(|r| r.harness == TranscriptHarness::Claude).unwrap();
        assert!(!c.cached);
        assert_eq!(c.id.as_deref(), Some(cid));
        assert_eq!(c.cwd.as_deref(), Some("/p/one"));
        assert_eq!(c.prompt.as_deref(), Some("real claude prompt"));
        let x = res.iter().find(|r| r.harness == TranscriptHarness::Codex).unwrap();
        assert!(!x.cached);
        assert_eq!(x.id.as_deref(), Some(xid));
        assert_eq!(x.cwd.as_deref(), Some("/p/two"));
        assert_eq!(x.prompt.as_deref(), Some("real codex prompt"));

        let mut cache = HashMap::new();
        for item in &res {
            cache.insert(item.path.clone(), (item.size, item.mtime));
        }
        let warm = scan_transcripts(&places, 50, &cache);
        assert_eq!(warm.len(), 2);
        assert!(warm.iter().all(|r| r.cached && r.prompt.is_none()));
    }

    #[test]
    fn escalates_head_past_128k_for_late_codex_prompt() {
        let tmp = TempDir::new().unwrap();
        let day = tmp.path().join("sessions/2026/11/03");
        fs::create_dir_all(&day).unwrap();
        let xid = "11111111-2222-4333-8444-555566667777";
        let path = day.join(format!("rollout-2026-11-03-{xid}.jsonl"));
        let pad = "a".repeat(150_000);
        let body = format!(
            "{{\"type\":\"session_meta\",\"payload\":{{\"cwd\":\"/late\"}}}}\n\
             {{\"type\":\"response_item\",\"payload\":{{\"type\":\"message\",\"content\":\"{pad}\"}}}}\n\
             {{\"type\":\"event_msg\",\"payload\":{{\"type\":\"user_message\",\"message\":\"found past 128k\"}}}}\n"
        );
        fs::write(&path, body).unwrap();
        let res = scan_transcripts(&[place(tmp.path(), TranscriptHarness::Codex)], 10, &HashMap::new());
        assert_eq!(res.len(), 1);
        assert_eq!(res[0].id.as_deref(), Some(xid));
        assert_eq!(res[0].cwd.as_deref(), Some("/late"));
        assert_eq!(res[0].prompt.as_deref(), Some("found past 128k"));
    }

    #[test]
    fn ignores_corrupt_lines_and_handles_parallel_batch() {
        let tmp = TempDir::new().unwrap();
        let proj = tmp.path().join("projects/-batch");
        fs::create_dir_all(&proj).unwrap();
        for i in 0..20u32 {
            let id = format!("{i:08x}-1111-4222-8333-{i:012x}");
            let p = proj.join(format!("{id}.jsonl"));
            fs::write(
                &p,
                format!("not-json\n{{\"type\":\"user\",\"cwd\":\"/b\",\"message\":{{\"content\":\"prompt {i}\"}}}}\n"),
            )
            .unwrap();
        }
        let res = scan_transcripts(&[place(tmp.path(), TranscriptHarness::Claude)], 50, &HashMap::new());
        assert_eq!(res.len(), 20);
        assert!(res.iter().all(|r| r.prompt.is_some() && r.cwd.as_deref() == Some("/b")));
    }
}
