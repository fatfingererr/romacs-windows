//! Memory-only whole-turn ring and atomic `status.json` for `romacs-agent-host --ring`.
//!
//! Keeps only what the harness log does not provably hold yet: the run's
//! handshake, whole turns not yet evidenced in the log (oldest first), and
//! unanswered asks. A finished turn is dropped only once its start and end
//! markers (`uuid` on its `user` and final `assistant`/`user` records) appear
//! in the harness log, scanned incrementally from the last verified byte offset.
//!
//! `chat_snapshot` returns one atomic cut: `logEnd` (always an exact byte
//! offset in `logPath`, never `null`/EOF — strictly before the oldest turn
//! when any non-gapped turn is held, else the host's last verified complete
//! line offset), all held non-gap turn records + unanswered asks, `gap`,
//! `refillEpoch`, and the host's current `seq`. Nothing of the ring goes to disk.

use serde_json::{Value as Json, json};
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::fs::File;
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

/// Default memory cap for retained turn records (64 MiB).
pub const DEFAULT_RING_CAP: usize = 64 << 20;

/// High-water reservation stride persisted to `status.json` before advancing
/// past it, so a crash never reuses a sequence number.
const SEQ_RESERVE: u64 = 4096;

/// Maximum handshake records kept for one run.
const HANDSHAKE_CAP: usize = 64;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HostState {
    Starting,
    Running,
    Ask,
    Idle,
    Exited,
}

impl HostState {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Starting => "starting",
            Self::Running => "running",
            Self::Ask => "ask",
            Self::Idle => "idle",
            Self::Exited => "exited",
        }
    }
}

#[derive(Clone, Debug)]
struct RingEntry {
    seq: u64,
    text: String,
}

#[derive(Clone, Debug)]
struct RingTurn {
    start_seq: u64,
    start_uuid: Option<String>,
    end_uuid: Option<String>,
    end_msg_id: Option<String>,
    finished: bool,
    gap: bool,
    bytes: usize,
    records: Vec<RingEntry>,
}

impl RingTurn {
    fn new(start_seq: u64, start_uuid: Option<String>) -> Self {
        Self {
            start_seq,
            start_uuid,
            end_uuid: None,
            end_msg_id: None,
            finished: false,
            gap: false,
            bytes: 0,
            records: Vec::new(),
        }
    }

    fn is_evidenced(
        &self,
        seen_uuids: &HashMap<String, u64>,
        seen_msg_ids: &HashMap<String, u64>,
        last_assistant_offset: Option<u64>,
    ) -> bool {
        let Some(start) = self.start_uuid.as_deref() else {
            return false;
        };
        let Some(&start_off) = seen_uuids.get(start) else {
            return false;
        };
        if let Some(end) = self.end_uuid.as_deref() {
            return seen_uuids.get(end).is_some_and(|&end_off| end_off >= start_off);
        }
        if let Some(mid) = self.end_msg_id.as_deref() {
            return seen_msg_ids.get(mid).is_some_and(|&end_off| end_off >= start_off);
        }
        last_assistant_offset.is_some_and(|end_off| end_off > start_off)
    }
}

struct LogLineInfo {
    uuid: String,
    is_assistant: bool,
    msg_id: Option<String>,
}

fn log_line_info(line: &[u8]) -> Option<LogLineInfo> {
    if !line.windows(6).any(|w| w == b"\"uuid\"") {
        return None;
    }
    let doc: Json = serde_json::from_slice(line).ok()?;
    let kind = doc.get("type").and_then(Json::as_str)?;
    if !matches!(kind, "user" | "assistant") {
        return None;
    }
    let uuid = doc.get("uuid").and_then(Json::as_str)?.to_owned();
    let is_assistant = kind == "assistant";
    let msg_id = if is_assistant {
        doc.pointer("/message/id").and_then(Json::as_str).map(ToOwned::to_owned)
    } else {
        None
    };
    Some(LogLineInfo { uuid, is_assistant, msg_id })
}

pub struct RingStore {
    dir: PathBuf,
    log_path: Option<PathBuf>,
    verified_log_offset: u64,
    seen_uuids: HashMap<String, u64>,
    seen_msg_ids: HashMap<String, u64>,
    last_assistant_offset: Option<u64>,
    cap: usize,
    state: HostState,
    seq: u64,
    seq_reserved: u64,
    done_seq: u64,
    refill_epoch: u64,
    pending_refill: bool,
    failed: Option<String>,
    exit_code: Option<i32>,
    handshake: Vec<RingEntry>,
    turns: VecDeque<RingTurn>,
    total_turn_bytes: usize,
    asks: Vec<(String, RingEntry)>,
}

/// Pure view of a record passed into `RingStore::keep`.
pub struct RingRecord<'a> {
    pub seq: u64,
    pub kind: &'a str,
    pub text: &'a str,
}

impl RingStore {
    pub fn open(dir: &Path, log_path: Option<PathBuf>, cap: usize, seq_floor: u64) -> Result<Self, String> {
        let base = initial_seq(dir, seq_floor);
        let verified_log_offset = log_size(log_path.as_deref());
        let store = Self {
            dir: dir.to_path_buf(),
            log_path,
            verified_log_offset,
            seen_uuids: HashMap::new(),
            seen_msg_ids: HashMap::new(),
            last_assistant_offset: None,
            cap: cap.max(1),
            state: HostState::Starting,
            seq: base,
            seq_reserved: base.saturating_add(SEQ_RESERVE),
            done_seq: 0,
            refill_epoch: 0,
            pending_refill: false,
            failed: None,
            exit_code: None,
            handshake: Vec::new(),
            turns: VecDeque::new(),
            total_turn_bytes: 0,
            asks: Vec::new(),
        };
        store.write_status()?;
        Ok(store)
    }

    pub const fn last_numbered(&self) -> u64 {
        self.seq
    }

    pub fn has_gap_turn(&self) -> bool {
        self.turns.iter().any(|t| t.gap)
    }

    pub fn take_refill(&mut self) -> Option<u64> {
        if self.pending_refill {
            self.pending_refill = false;
            Some(self.refill_epoch)
        } else {
            None
        }
    }

    pub fn poll_gap_evidence(&mut self) -> Option<u64> {
        if !self.has_gap_turn() {
            return None;
        }
        self.sync_log_evidence();
        if self.prune_evidenced_turns() {
            let _ = self.write_status();
        }
        self.take_refill()
    }

    pub fn keep(&mut self, records: &[RingRecord<'_>]) -> Result<(), String> {
        let mut dirty = false;
        for rec in records {
            self.seq = self.seq.max(rec.seq);
            dirty |= self.apply(rec);
        }
        if self.has_gap_turn() {
            self.sync_log_evidence();
            dirty |= self.prune_evidenced_turns();
        }
        if self.seq >= self.seq_reserved {
            self.seq_reserved = self.seq.saturating_add(SEQ_RESERVE);
            dirty = true;
        }
        if dirty {
            self.write_status()?;
        }
        Ok(())
    }

    fn active_turn(&self) -> Option<&RingTurn> {
        self.turns.back().filter(|t| !t.finished)
    }

    fn active_turn_mut(&mut self) -> Option<&mut RingTurn> {
        self.turns.back_mut().filter(|t| !t.finished)
    }

    fn active_turn_seq(&self) -> Option<u64> {
        self.active_turn().map(|t| t.start_seq)
    }

    pub fn ack_json(&self, id: u64, harness: bool) -> Json {
        let mut ack = json!({
            "attached": id,
            "ring": true,
            "state": self.state.as_str(),
            "seq": self.seq,
            "turnSeq": self.active_turn_seq(),
            "doneSeq": self.done_seq,
            "gap": self.has_gap_turn(),
            "refillEpoch": self.refill_epoch,
        });
        if !harness {
            ack["notesOnly"] = json!(true);
        }
        ack
    }

    /// Return one atomic chat snapshot: `(RECORDS, META)`.
    ///
    /// `META.logEnd` is always an exact byte offset in `META.logPath` (never
    /// `null`/EOF): strictly before the oldest turn when any non-gapped turn
    /// is held, else the host's last verified complete line offset.
    pub fn chat_snapshot(&mut self) -> (Vec<String>, Json) {
        self.sync_log_evidence();
        self.prune_evidenced_turns();
        let (log_end, boundary_uuid, gap) = self.snapshot_boundary();
        let mut merged = BTreeMap::new();
        for turn in &self.turns {
            if !turn.gap {
                for entry in &turn.records {
                    merged.insert(entry.seq, entry.text.clone());
                }
            }
        }
        for (_, entry) in &self.asks {
            merged.entry(entry.seq).or_insert_with(|| entry.text.clone());
        }
        let meta = json!({
            "ring": true,
            "state": self.state.as_str(),
            "seq": self.seq,
            "turnSeq": self.active_turn_seq(),
            "logEnd": log_end,
            "logPath": self.log_path.as_deref().and_then(Path::to_str),
            "boundaryUuid": boundary_uuid,
            "doneSeq": self.done_seq,
            "gap": gap,
            "refillEpoch": self.refill_epoch,
        });
        (merged.into_values().collect(), meta)
    }

    fn snapshot_boundary(&self) -> (u64, Option<String>, bool) {
        let gap = self.has_gap_turn();
        let Some(front) = self.turns.front() else {
            return (self.verified_log_offset, None, false);
        };
        if !self.turns.iter().any(|t| !t.gap) {
            return (self.verified_log_offset, front.start_uuid.clone(), true);
        }
        let offset = self
            .turns
            .iter()
            .filter_map(|t| t.start_uuid.as_deref().and_then(|u| self.seen_uuids.get(u).copied()))
            .min()
            .unwrap_or(self.verified_log_offset);
        (offset, front.start_uuid.clone(), gap)
    }

    pub fn replay(&mut self, from: u64, mut each: impl FnMut(&str) -> bool) -> bool {
        self.sync_log_evidence();
        self.prune_evidenced_turns();
        let gap = self.needs_gap(from);
        if gap {
            let line = json!({ "gap": self.active_turn_seq().unwrap_or(self.seq) }).to_string();
            if !each(&line) {
                return false;
            }
        }
        let mut merged = BTreeMap::new();
        for entry in &self.handshake {
            if from == 0 || entry.seq >= from {
                merged.insert(entry.seq, entry.text.as_str());
            }
        }
        if from == 0 {
            if let Some(active) = self.active_turn().filter(|t| !t.gap) {
                for entry in &active.records {
                    merged.insert(entry.seq, entry.text.as_str());
                }
            }
        } else {
            for turn in &self.turns {
                if !turn.gap {
                    for entry in &turn.records {
                        if entry.seq >= from {
                            merged.insert(entry.seq, entry.text.as_str());
                        }
                    }
                }
            }
        }
        for (_, entry) in &self.asks {
            if from == 0 || gap || entry.seq >= from {
                merged.insert(entry.seq, entry.text.as_str());
            }
        }
        for line in merged.into_values() {
            if !each(line) {
                return false;
            }
        }
        true
    }

    fn needs_gap(&self, from: u64) -> bool {
        if self.has_gap_turn() {
            return true;
        }
        if from == 0 || from >= self.seq {
            return false;
        }
        let oldest_retained = self.turns.iter().filter(|t| !t.gap).map(|t| t.start_seq).min();
        match oldest_retained {
            Some(start) => from < start,
            None => self.done_seq > from,
        }
    }

    fn apply(&mut self, rec: &RingRecord<'_>) -> bool {
        match rec.kind {
            "note" => self.apply_note(rec),
            "in" => self.apply_in(rec),
            "written" => {
                if self.active_turn().is_some() {
                    return self.push_turn(rec);
                }
                false
            }
            "out" => self.apply_out(rec),
            "exit" => self.apply_exit(rec),
            _ => false,
        }
    }

    fn apply_note(&mut self, rec: &RingRecord<'_>) -> bool {
        if let Some(note) = parse_field(rec.text, "note") {
            let kind = note.get("type").and_then(Json::as_str);
            if kind == Some("run") {
                self.push_handshake(rec);
                return false;
            }
            if kind == Some("log")
                && let Some(path) = note.get("path").and_then(Json::as_str)
                && !path.is_empty()
            {
                let next = PathBuf::from(path);
                if self.log_path.as_deref() != Some(next.as_path()) {
                    self.verified_log_offset = if self.turns.is_empty() {
                        log_size(Some(next.as_path()))
                    } else {
                        0
                    };
                    self.clear_evidence_index();
                    self.log_path = Some(next);
                }
                return false;
            }
        }
        if self.active_turn().is_some() {
            return self.push_turn(rec);
        }
        false
    }

    fn apply_in(&mut self, rec: &RingRecord<'_>) -> bool {
        let mut dirty = false;
        if let Some(payload) = parse_field(rec.text, "in") {
            if let Some(id) = answer_id(&payload) {
                dirty |= self.resolve_ask(&id);
            }
            if self.active_turn().is_none() && is_input_turn_start(&payload) {
                let uuid = payload.get("uuid").and_then(Json::as_str).map(ToOwned::to_owned);
                self.begin_turn(rec.seq, uuid);
                dirty = true;
            }
        }
        if self.active_turn().is_some() {
            dirty |= self.push_turn(rec);
        } else {
            self.push_handshake(rec);
        }
        dirty
    }

    fn apply_out(&mut self, rec: &RingRecord<'_>) -> bool {
        if !out_needs_parse(rec.text, self.active_turn().is_none()) {
            if self.active_turn().is_some() {
                return self.push_turn(rec);
            }
            return false;
        }
        let Some(payload) = parse_field(rec.text, "out") else {
            if self.active_turn().is_some() {
                return self.push_turn(rec);
            }
            return false;
        };
        self.apply_out_payload(rec, &payload)
    }

    fn apply_out_payload(&mut self, rec: &RingRecord<'_>, payload: &Json) -> bool {
        let mut dirty = false;
        let kind = payload.get("type").and_then(Json::as_str);
        let method = payload.get("method").and_then(Json::as_str);
        if is_turn_end(kind, method, payload, self.active_turn().is_some()) {
            self.finish_turn(rec, payload);
            return true;
        }
        if method == Some("turn/started") && self.active_turn().is_none() {
            self.begin_turn(rec.seq, None);
            dirty = true;
        }
        if let Some(id) = ask_id(kind, payload) {
            self.record_ask(id, rec);
            dirty = true;
        }
        if is_handshake_out(kind, method, payload, self.active_turn().is_none()) {
            self.push_handshake(rec);
            if self.state == HostState::Starting {
                self.state = HostState::Idle;
                dirty = true;
            }
            return dirty;
        }
        if matches!(kind, Some("assistant" | "user"))
            && let Some(uuid) = payload.get("uuid").and_then(Json::as_str)
            && let Some(active) = self.active_turn_mut()
        {
            active.end_uuid = Some(uuid.to_owned());
        } else if kind == Some("stream_event")
            && payload.pointer("/event/type").and_then(Json::as_str) == Some("message_start")
            && let Some(mid) = payload.pointer("/event/message/id").and_then(Json::as_str)
            && let Some(active) = self.active_turn_mut()
        {
            active.end_msg_id = Some(mid.to_owned());
        }
        if self.active_turn().is_some() {
            dirty |= self.push_turn(rec);
        }
        dirty
    }

    fn apply_exit(&mut self, rec: &RingRecord<'_>) -> bool {
        let code = parse_field(rec.text, "exit")
            .and_then(|v| v.as_i64())
            .and_then(|c| i32::try_from(c).ok());
        self.exit_code = code;
        self.state = HostState::Exited;
        self.turns.clear();
        self.total_turn_bytes = 0;
        self.clear_evidence_index();
        self.pending_refill = false;
        self.asks.clear();
        if let Some(c) = code
            && c != 0
            && self.failed.is_none()
        {
            self.failed = Some(format!("exited {c}"));
        }
        true
    }

    fn begin_turn(&mut self, seq: u64, start_uuid: Option<String>) {
        self.sync_log_evidence();
        self.prune_evidenced_turns();
        self.turns.push_back(RingTurn::new(seq, start_uuid));
        self.failed = None;
        self.state = if self.asks.is_empty() { HostState::Running } else { HostState::Ask };
    }

    fn finish_turn(&mut self, rec: &RingRecord<'_>, payload: &Json) {
        self.done_seq = rec.seq;
        if let Some(reason) = result_error(payload) {
            self.failed = Some(reason);
        }
        let _ = self.push_turn(rec);
        if let Some(active) = self.active_turn_mut() {
            active.finished = true;
        }
        self.sync_log_evidence();
        self.prune_evidenced_turns();
        self.state = if self.asks.is_empty() { HostState::Idle } else { HostState::Ask };
    }

    fn push_handshake(&mut self, rec: &RingRecord<'_>) {
        if self.handshake.len() < HANDSHAKE_CAP {
            self.handshake.push(RingEntry { seq: rec.seq, text: rec.text.to_owned() });
        }
    }

    fn push_turn(&mut self, rec: &RingRecord<'_>) -> bool {
        if self.active_turn().is_none_or(|t| t.gap) {
            return false;
        }
        let len = rec.text.len();
        let mut dirty = false;
        if self.total_turn_bytes.saturating_add(len) > self.cap {
            self.sync_log_evidence();
            dirty |= self.prune_evidenced_turns();
            dirty |= self.evict_older_to_gap(len);
        }
        if self.total_turn_bytes.saturating_add(len) > self.cap {
            if let Some(active) = self.turns.back_mut().filter(|t| !t.finished) {
                let dropped = active.bytes;
                active.records.clear();
                active.bytes = 0;
                active.gap = true;
                self.total_turn_bytes = self.total_turn_bytes.saturating_sub(dropped);
                return true;
            }
            return dirty;
        }
        if let Some(active) = self.turns.back_mut().filter(|t| !t.finished) {
            active.bytes += len;
            active.records.push(RingEntry { seq: rec.seq, text: rec.text.to_owned() });
            self.total_turn_bytes += len;
        }
        dirty
    }

    /// Under cap pressure, turn oldest unevidenced non-active turns into gap
    /// turns (dropping their records while keeping their boundary markers).
    fn evict_older_to_gap(&mut self, incoming: usize) -> bool {
        let mut dirty = false;
        let older_count = self.turns.len().saturating_sub(1);
        for idx in 0..older_count {
            if self.total_turn_bytes.saturating_add(incoming) <= self.cap {
                break;
            }
            if let Some(turn) = self.turns.get_mut(idx)
                && !turn.gap
            {
                let dropped = turn.bytes;
                turn.records.clear();
                turn.bytes = 0;
                turn.gap = true;
                self.total_turn_bytes = self.total_turn_bytes.saturating_sub(dropped);
                dirty = true;
            }
        }
        dirty
    }

    fn clear_evidence_index(&mut self) {
        self.seen_uuids.clear();
        self.seen_msg_ids.clear();
        self.last_assistant_offset = None;
    }

    fn sync_log_evidence(&mut self) {
        if self.log_path.is_none() {
            return;
        }
        let size = log_size(self.log_path.as_deref());
        if size < self.verified_log_offset {
            self.verified_log_offset = 0;
            self.clear_evidence_index();
        }
        if size == self.verified_log_offset {
            if self.turns.is_empty() {
                self.clear_evidence_index();
            }
            return;
        }
        let Some(path) = self.log_path.as_deref() else {
            return;
        };
        let Ok(mut file) = File::open(path) else {
            return;
        };
        if file.seek(SeekFrom::Start(self.verified_log_offset)).is_err() {
            return;
        }
        let mut buf = Vec::new();
        if file.read_to_end(&mut buf).is_err() {
            return;
        }
        if self.turns.is_empty() {
            if let Some(last_nl) = buf.iter().rposition(|&b| b == b'\n') {
                self.verified_log_offset += (last_nl + 1) as u64;
            }
            self.clear_evidence_index();
            return;
        }
        self.scan_evidence_lines(&buf);
    }

    fn scan_evidence_lines(&mut self, buf: &[u8]) {
        let mut cursor = 0usize;
        while let Some(nl) = buf[cursor..].iter().position(|&b| b == b'\n') {
            let line = &buf[cursor..cursor + nl];
            let line_offset = self.verified_log_offset + cursor as u64;
            if let Some(info) = log_line_info(line) {
                self.seen_uuids.entry(info.uuid).or_insert(line_offset);
                if info.is_assistant {
                    if let Some(mid) = info.msg_id {
                        self.seen_msg_ids.insert(mid, line_offset);
                    }
                    self.last_assistant_offset = Some(line_offset);
                }
            }
            cursor += nl + 1;
        }
        self.verified_log_offset += cursor as u64;
    }

    fn prune_evidenced_turns(&mut self) -> bool {
        let mut pruned_gap = false;
        while let Some(front) = self.turns.front() {
            if !front.finished
                || !front.is_evidenced(
                    &self.seen_uuids,
                    &self.seen_msg_ids,
                    self.last_assistant_offset,
                )
            {
                break;
            }
            if let Some(popped) = self.turns.pop_front() {
                self.total_turn_bytes = self.total_turn_bytes.saturating_sub(popped.bytes);
                if popped.gap {
                    pruned_gap = true;
                }
            }
        }
        if pruned_gap {
            self.refill_epoch = self.refill_epoch.saturating_add(1);
            self.pending_refill = true;
        }
        if self.turns.is_empty() {
            self.clear_evidence_index();
        }
        pruned_gap
    }

    fn record_ask(&mut self, id: String, rec: &RingRecord<'_>) {
        self.asks.retain(|(existing, _)| existing != &id);
        self.asks.push((id, RingEntry { seq: rec.seq, text: rec.text.to_owned() }));
        self.state = HostState::Ask;
    }

    fn resolve_ask(&mut self, id: &str) -> bool {
        let before = self.asks.len();
        self.asks.retain(|(existing, _)| existing != id);
        if self.asks.len() == before {
            return false;
        }
        if self.asks.is_empty() && self.state == HostState::Ask {
            self.state = if self.active_turn().is_some() { HostState::Running } else { HostState::Idle };
        }
        true
    }

    fn asks_bytes(&self) -> usize {
        self.asks.iter().map(|(_, entry)| entry.text.len()).sum()
    }

    fn write_status(&self) -> Result<(), String> {
        let status = json!({
            "state": self.state.as_str(),
            "seq": self.seq,
            "seqReserved": self.seq_reserved,
            "turnSeq": self.active_turn_seq(),
            "doneSeq": self.done_seq,
            "attention": self.asks.len(),
            "asksBytes": self.asks_bytes(),
            "failed": self.failed,
            "exitCode": self.exit_code,
            "updated": now_secs(),
        });
        let path = self.dir.join("status.json");
        let tmp = self.dir.join("status.tmp");
        std::fs::write(&tmp, status.to_string())
            .and_then(|()| std::fs::rename(&tmp, &path))
            .map_err(|e| format!("{}: {e}", path.display()))
    }
}

fn now_secs() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64())
}

fn log_size(path: Option<&Path>) -> u64 {
    path.and_then(|p| std::fs::metadata(p).ok()).map_or(0, |m| m.len())
}

fn initial_seq(dir: &Path, seq_floor: u64) -> u64 {
    let from_status = std::fs::read_to_string(dir.join("status.json"))
        .ok()
        .and_then(|text| serde_json::from_str::<Json>(&text).ok())
        .map_or(0, |doc| {
            let s = doc.get("seq").and_then(Json::as_u64).unwrap_or(0);
            let r = doc.get("seqReserved").and_then(Json::as_u64).unwrap_or(0);
            s.max(r)
        });
    let from_journal = journal_last_seq(&dir.join("journal.jsonl"));
    seq_floor.max(from_status).max(from_journal)
}

fn journal_last_seq(path: &Path) -> u64 {
    let Ok(file) = File::open(path) else {
        return 0;
    };
    let mut seq = 0u64;
    for line in BufReader::new(file).lines().map_while(Result::ok) {
        if let Ok(doc) = serde_json::from_str::<Json>(&line)
            && let Some(n) = doc.get("seq").and_then(Json::as_u64)
        {
            seq = seq.max(n);
        }
    }
    seq
}

fn parse_field(text: &str, field: &str) -> Option<Json> {
    let mut doc: Json = serde_json::from_str(text).ok()?;
    doc.as_object_mut()?.remove(field)
}

fn out_needs_parse(text: &str, idle: bool) -> bool {
    if idle {
        return true;
    }
    text.contains("\"result\"")
        || text.contains("\"control_request\"")
        || text.contains("\"requestApproval\"")
        || text.contains("\"requestUserInput\"")
        || text.contains("\"request_permission\"")
        || text.contains("\"turn/completed\"")
        || text.contains("\"turn/started\"")
        || text.contains("\"stopReason\"")
        || text.contains("\"system\"")
        || text.contains("\"assistant\"")
        || text.contains("\"user\"")
        || text.contains("\"message_start\"")
}

fn is_input_turn_start(payload: &Json) -> bool {
    let kind = payload.get("type").and_then(Json::as_str);
    let method = payload.get("method").and_then(Json::as_str);
    kind == Some("user") || method == Some("session/prompt") || payload.get("prompt").is_some()
}

fn is_turn_end(kind: Option<&str>, method: Option<&str>, payload: &Json, in_turn: bool) -> bool {
    kind == Some("result")
        || method == Some("turn/completed")
        || (in_turn && payload.get("result").and_then(|r| r.get("stopReason")).is_some())
}

fn is_handshake_out(kind: Option<&str>, method: Option<&str>, payload: &Json, idle: bool) -> bool {
    if kind == Some("system") && payload.get("subtype").and_then(Json::as_str) == Some("init") {
        return true;
    }
    if kind == Some("control_response") && idle {
        return true;
    }
    if idle && payload.get("id").is_some() && payload.get("result").is_some() && method.is_none() {
        return true;
    }
    false
}

fn ask_id(kind: Option<&str>, payload: &Json) -> Option<String> {
    if kind == Some("control_request") {
        return payload.get("request_id").and_then(Json::as_str).map(ToOwned::to_owned);
    }
    if let Some(method) = payload.get("method").and_then(Json::as_str)
        && (method.contains("requestApproval")
            || method.contains("requestUserInput")
            || method.contains("request_permission"))
    {
        return payload.get("id").and_then(json_id_str);
    }
    None
}

fn answer_id(payload: &Json) -> Option<String> {
    if payload.get("type").and_then(Json::as_str) == Some("control_response") {
        return payload.pointer("/response/request_id").and_then(Json::as_str).map(ToOwned::to_owned);
    }
    if payload.get("result").is_some() || payload.get("error").is_some() {
        return payload.get("id").and_then(json_id_str);
    }
    None
}

fn json_id_str(val: &Json) -> Option<String> {
    match val {
        Json::String(s) => Some(s.clone()),
        Json::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

fn result_error(payload: &Json) -> Option<String> {
    if payload.get("is_error").and_then(Json::as_bool) != Some(true) {
        return None;
    }
    if let Some(arr) = payload.get("errors").and_then(Json::as_array) {
        let joined: Vec<String> = arr
            .iter()
            .map(|v| v.as_str().map_or_else(|| v.to_string(), ToOwned::to_owned))
            .collect();
        if !joined.is_empty() {
            return Some(joined.join("; "));
        }
    }
    payload.get("result").and_then(Json::as_str).map(ToOwned::to_owned)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("romacs-ring-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn rec(seq: u64, kind: &'static str, body: &Json) -> (u64, &'static str, String) {
        (seq, kind, json!({kind: body, "seq": seq, "t": 1.0}).to_string())
    }

    fn keep_one(store: &mut RingStore, seq: u64, kind: &'static str, body: &Json) {
        let (s, k, text) = rec(seq, kind, body);
        store.keep(&[RingRecord { seq: s, kind: k, text: &text }]).unwrap();
    }

    fn append_log(path: &Path, line: &Json) {
        let mut f = std::fs::OpenOptions::new().create(true).append(true).open(path).unwrap();
        writeln!(f, "{line}").unwrap();
    }

    fn replay_vec(store: &mut RingStore, from: u64) -> Vec<Json> {
        let mut out = Vec::new();
        assert!(store.replay(from, |line| {
            out.push(serde_json::from_str(line).unwrap());
            true
        }));
        out
    }

    #[test]
    fn ring_drops_finished_turn_only_on_complete_log_evidence() {
        let dir = temp_dir("evidence");
        let log = dir.join("claude.jsonl");
        append_log(&log, &json!({"type": "user", "uuid": "u-0"}));
        let initial_end = log_size(Some(&log));
        let mut store = RingStore::open(&dir, Some(log.clone()), DEFAULT_RING_CAP, 0).unwrap();

        keep_one(&mut store, 1, "note", &json!({"type": "run", "harness": "claude"}));
        keep_one(&mut store, 2, "out", &json!({"type": "system", "subtype": "init", "session_id": "s1"}));
        assert_eq!(store.state, HostState::Idle);

        // Turn 1: thinking + text blocks with distinct uuids, plus an ask.
        keep_one(&mut store, 3, "in", &json!({"type": "user", "uuid": "u-1", "message": {"role": "user", "content": "hi"}}));
        keep_one(&mut store, 4, "out", &json!({"type": "assistant", "uuid": "a-1-think", "message": {"id": "m1"}}));
        keep_one(&mut store, 5, "out", &json!({"type": "control_request", "request_id": "r1", "request": {"subtype": "can_use_tool"}}));
        let status_ask: Json = serde_json::from_str(&std::fs::read_to_string(dir.join("status.json")).unwrap()).unwrap();
        assert_eq!(status_ask["attention"], 1);
        assert!(status_ask["asksBytes"].as_u64().unwrap() > 0);

        keep_one(&mut store, 6, "in", &json!({"type": "control_response", "response": {"request_id": "r1"}}));
        keep_one(&mut store, 7, "out", &json!({"type": "assistant", "uuid": "a-1-text", "message": {"id": "m1"}}));
        keep_one(&mut store, 8, "out", &json!({"type": "result", "subtype": "success"}));
        assert_eq!(store.state, HostState::Idle);
        assert_eq!(store.turns.len(), 1);

        // Log has not flushed Turn 1 yet: snapshot keeps Turn 1 and bounds log at initial_end.
        let (snap1, meta1) = store.chat_snapshot();
        assert_eq!(snap1.len(), 6);
        assert_eq!(meta1["logEnd"], initial_end);
        assert_eq!(meta1["boundaryUuid"], "u-1");

        // Half-flushed log (user + thinking, missing final a-1-text): Turn 1 must NOT be dropped,
        // and logEnd must cut strictly before u-1 (at initial_end).
        append_log(&log, &json!({"type": "user", "uuid": "u-1"}));
        append_log(&log, &json!({"type": "assistant", "uuid": "a-1-think"}));
        let (snap2, meta2) = store.chat_snapshot();
        assert_eq!(snap2.len(), 6);
        assert_eq!(meta2["logEnd"], initial_end);

        // Turn 2 starts before Turn 1 finishes flushing: both turns stay in ring, logEnd still cuts before u-1.
        keep_one(&mut store, 9, "in", &json!({"type": "user", "uuid": "u-2"}));
        let (snap3, meta3) = store.chat_snapshot();
        assert_eq!(snap3.len(), 7);
        assert_eq!(meta3["logEnd"], initial_end);
        assert_eq!(meta3["boundaryUuid"], "u-1");

        // Now Turn 1's final block hits disk: Turn 1 drops on evidence; Turn 2 remains and logEnd advances past Turn 1!
        append_log(&log, &json!({"type": "assistant", "uuid": "a-1-text"}));
        let after_turn1 = log_size(Some(&log));
        let (snap4, meta4) = store.chat_snapshot();
        assert_eq!(snap4.len(), 1);
        assert_eq!(meta4["logEnd"], after_turn1);
        assert_eq!(meta4["boundaryUuid"], "u-2");

        // Once Turn 2 finishes and flushes completely, ring is empty and logEnd is the exact verified offset (never null).
        keep_one(&mut store, 10, "out", &json!({"type": "assistant", "uuid": "a-2"}));
        keep_one(&mut store, 11, "out", &json!({"type": "result", "subtype": "success"}));
        append_log(&log, &json!({"type": "user", "uuid": "u-2"}));
        append_log(&log, &json!({"type": "assistant", "uuid": "a-2"}));
        let after_turn2 = log_size(Some(&log));
        let (snap5, meta5) = store.chat_snapshot();
        assert!(snap5.is_empty());
        assert_eq!(meta5["logEnd"], after_turn2);
        assert_eq!(meta5["logPath"], log.to_str().unwrap());

        let status: Json = serde_json::from_str(&std::fs::read_to_string(dir.join("status.json")).unwrap()).unwrap();
        assert_eq!(status["state"], "idle");
        assert_eq!(status["asksBytes"], 0);
        assert_eq!(status["doneSeq"], 11);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn overflow_drops_active_turn_sets_gap_and_keeps_handshake_and_asks() {
        let dir = temp_dir("overflow");
        let log = dir.join("claude.jsonl");
        append_log(&log, &json!({"type": "user", "uuid": "u-0"}));
        let log_end = log_size(Some(&log));
        let mut store = RingStore::open(&dir, Some(log), 256, 0).unwrap();

        keep_one(&mut store, 1, "note", &json!({"type": "run"}));
        keep_one(&mut store, 2, "out", &json!({"type": "system", "subtype": "init"}));
        keep_one(&mut store, 3, "in", &json!({"type": "user", "uuid": "u-over"}));
        keep_one(&mut store, 4, "out", &json!({"type": "control_request", "request_id": "ask-1"}));
        keep_one(&mut store, 5, "out", &json!({"type": "assistant", "uuid": "a-over", "text": "x".repeat(400)}));

        assert!(store.has_gap_turn());
        assert_eq!(store.handshake.len(), 2);
        assert_eq!(store.asks.len(), 1);

        let (snap, meta) = store.chat_snapshot();
        assert_eq!(meta["gap"], true);
        assert_eq!(meta["logEnd"], log_end);
        assert_eq!(snap.len(), 1);
        assert_eq!(serde_json::from_str::<Json>(&snap[0]).unwrap()["seq"], 4);

        let replayed = replay_vec(&mut store, 0);
        assert_eq!(replayed[0]["gap"], 3);
        let seqs: Vec<u64> = replayed[1..].iter().filter_map(|v| v["seq"].as_u64()).collect();
        assert_eq!(seqs, vec![1, 2, 4]);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn pressure_turns_unevidenced_finished_turn_into_gap_and_refills_on_evidence() {
        let dir = temp_dir("pressure-gap");
        let log = dir.join("claude.jsonl");
        append_log(&log, &json!({"type": "user", "uuid": "u-0"}));
        let prior_end = log_size(Some(&log));
        let mut store = RingStore::open(&dir, Some(log.clone()), 600, 0).unwrap();

        // Turn 1 finishes without disk flush (~380 bytes).
        keep_one(&mut store, 1, "in", &json!({"type": "user", "uuid": "u-1"}));
        keep_one(&mut store, 2, "out", &json!({"type": "assistant", "uuid": "a-1", "text": "a".repeat(220)}));
        keep_one(&mut store, 3, "out", &json!({"type": "result", "subtype": "success"}));

        // Turn 2 crosses cap: Turn 1 becomes a gap turn (never dropped silently), Turn 2 stays in ring.
        keep_one(&mut store, 4, "in", &json!({"type": "user", "uuid": "u-2"}));
        keep_one(&mut store, 5, "out", &json!({"type": "assistant", "uuid": "a-2", "text": "b".repeat(220)}));

        let (snap1, meta1) = store.chat_snapshot();
        assert_eq!(meta1["gap"], true);
        assert_eq!(meta1["boundaryUuid"], "u-1");
        assert_eq!(meta1["logEnd"], prior_end);
        assert_eq!(snap1.len(), 2);

        // Partial flush (user only, or mid-line split): Turn 1 must remain a gap turn.
        append_log(&log, &json!({"type": "user", "uuid": "u-1"}));
        let full_a1 = format!("{}\n", json!({"type": "assistant", "uuid": "a-1"}));
        let mid = full_a1.len() / 2;
        std::fs::OpenOptions::new().append(true).open(&log).unwrap().write_all(&full_a1.as_bytes()[..mid]).unwrap();
        assert_eq!(store.poll_gap_evidence(), None);
        assert!(store.has_gap_turn());

        // Complete the split line: Turn 1 becomes evidenced, prunes, and triggers refillEpoch 1.
        std::fs::OpenOptions::new().append(true).open(&log).unwrap().write_all(&full_a1.as_bytes()[mid..]).unwrap();
        assert_eq!(store.poll_gap_evidence(), Some(1));
        assert!(!store.has_gap_turn());
        let after_t1 = log_size(Some(&log));
        let (snap2, meta2) = store.chat_snapshot();
        assert_eq!(meta2["gap"], false);
        assert_eq!(meta2["boundaryUuid"], "u-2");
        assert_eq!(meta2["logEnd"], after_t1);
        assert_eq!(meta2["refillEpoch"], 1);
        assert_eq!(snap2.len(), 2);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn gap_turn_without_wire_assistant_uuid_waits_for_both_endpoints_and_refills() {
        let dir = temp_dir("stream-gap");
        let log = dir.join("claude.jsonl");
        append_log(&log, &json!({"type": "user", "uuid": "u-0"}));
        let prior_end = log_size(Some(&log));
        let mut store = RingStore::open(&dir, Some(log.clone()), 256, 0).unwrap();

        keep_one(&mut store, 1, "in", &json!({"type": "user", "uuid": "u-gap"}));
        keep_one(&mut store, 2, "out", &json!({"type": "stream_event", "event": {"type": "message_start", "message": {"id": "m-gap"}}}));
        keep_one(&mut store, 3, "out", &json!({"type": "stream_event", "event": {"type": "content_block_delta", "delta": {"text": "x".repeat(400)}}}));
        keep_one(&mut store, 4, "out", &json!({"type": "result", "subtype": "success"}));

        // Finished gap turn without disk evidence MUST NOT be pruned on result.
        assert!(store.has_gap_turn());
        let (_, meta1) = store.chat_snapshot();
        assert_eq!(meta1["gap"], true);
        assert_eq!(meta1["logEnd"], prior_end);

        // User line alone is NOT enough evidence (requires both endpoints).
        append_log(&log, &json!({"type": "user", "uuid": "u-gap"}));
        assert_eq!(store.poll_gap_evidence(), None);
        assert!(store.has_gap_turn());

        // Assistant line with matching message.id completes evidence and triggers refill.
        append_log(&log, &json!({"type": "assistant", "uuid": "a-gap", "message": {"id": "m-gap"}}));
        assert_eq!(store.poll_gap_evidence(), Some(1));
        assert!(!store.has_gap_turn());
        let after = log_size(Some(&log));
        let (_, meta2) = store.chat_snapshot();
        assert_eq!(meta2["gap"], false);
        assert_eq!(meta2["logEnd"], after);
        assert_eq!(meta2["refillEpoch"], 1);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn seq_reserved_advances_and_prevents_reuse_across_runs() {
        let dir = temp_dir("seq-reserve");
        let mut store = RingStore::open(&dir, None, DEFAULT_RING_CAP, 0).unwrap();
        assert_eq!(store.last_numbered(), 0);
        keep_one(&mut store, 5, "out", &json!({"type": "assistant"}));
        drop(store);

        let mut next = RingStore::open(&dir, None, DEFAULT_RING_CAP, 0).unwrap();
        assert_eq!(next.last_numbered(), SEQ_RESERVE);
        keep_one(&mut next, SEQ_RESERVE * 2, "out", &json!({"type": "assistant"}));
        let status: Json = serde_json::from_str(&std::fs::read_to_string(dir.join("status.json")).unwrap()).unwrap();
        assert_eq!(status["seqReserved"], SEQ_RESERVE * 3);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn reconnect_mid_turn_replays_missing_records_without_gap() {
        let dir = temp_dir("reconnect");
        let log = dir.join("claude.jsonl");
        append_log(&log, &json!({"type": "user", "uuid": "u-0"}));
        let mut store = RingStore::open(&dir, Some(log), DEFAULT_RING_CAP, 100).unwrap();
        keep_one(&mut store, 101, "in", &json!({"type": "user", "uuid": "u-1"}));
        keep_one(&mut store, 102, "out", &json!({"type": "assistant", "uuid": "a-1"}));
        keep_one(&mut store, 103, "out", &json!({"type": "result", "subtype": "success"}));
        // Unflushed finished turn is still retained: reconnect from 102 gets 102 and 103 with no gap.
        let r = replay_vec(&mut store, 102);
        let seqs: Vec<u64> = r.iter().filter_map(|v| v["seq"].as_u64()).collect();
        assert_eq!(seqs, vec![102, 103]);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn codex_and_agy_turn_boundaries_update_state() {
        let dir = temp_dir("multi-harness");
        let mut store = RingStore::open(&dir, None, DEFAULT_RING_CAP, 0).unwrap();
        keep_one(&mut store, 1, "out", &json!({"method": "turn/started"}));
        assert_eq!(store.state, HostState::Running);
        keep_one(&mut store, 2, "out", &json!({"method": "turn/completed"}));
        assert_eq!(store.state, HostState::Idle);
        assert_eq!(store.done_seq, 2);

        keep_one(&mut store, 3, "in", &json!({"jsonrpc": "2.0", "id": 1, "method": "session/prompt"}));
        assert_eq!(store.state, HostState::Running);
        keep_one(&mut store, 4, "out", &json!({"jsonrpc": "2.0", "id": 1, "result": {"stopReason": "end_turn"}}));
        assert_eq!(store.state, HostState::Idle);
        assert_eq!(store.done_seq, 4);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
