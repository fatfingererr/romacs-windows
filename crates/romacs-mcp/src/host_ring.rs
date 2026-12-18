//! Memory-only whole-turn ring and atomic `status.json` for `romacs-agent-host --ring`,
//! and a journal host's hot tail: what a cold attach (`from` 0) replays of it.
//!
//! Keeps only what the harness log has not proven yet: the run's handshake,
//! whole turns not yet evidenced in the log (oldest first), and unanswered
//! asks. A finished turn is pruned only when its start `uuid` is in the log
//! and either its final wire record's `uuid` is in the log (at or after its
//! start) or the next turn's start `uuid` is in the log (after its start).
//!
//! `chat_snapshot` returns one atomic cut: `logEnd` (always an exact byte
//! offset in `logPath`, never `null`/EOF — strictly before the oldest held
//! turn, or the host's last verified complete newline offset when empty),
//! all held ring records + unanswered asks, and the host's current `seq`.
//! Nothing of the ring is written to disk, and no cap or background poll runs.

mod classify;

use classify::{
    answer_id, ask_id, handshake_model, is_agy_prompt_reply, is_claude_task_event, is_claude_turn_start,
    is_codex_plan_offer, is_handshake_error, is_handshake_out, is_input_turn_start, is_turn_end, out_needs_parse,
    parse_field, resolved_ask_id, result_error, rpc_error_message, rpc_id_prefix, settings_of,
};
use serde_json::{Value as Json, json};
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::fs::File;
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

/// High-water reservation stride persisted to `status.json` before advancing
/// past it, so a crash never reuses a sequence number.
const SEQ_RESERVE: u64 = 4096;

/// Maximum handshake records kept for one run.
const HANDSHAKE_CAP: usize = 64;

/// Maximum idle task-lifecycle records buffered between turns.
const PENDING_TASKS_CAP: usize = 256;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HostState {
    Starting,
    Running,
    Ask,
    Idle,
    Unstarted,
    Exited,
}

impl HostState {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Starting => "starting",
            Self::Running => "running",
            Self::Ask => "ask",
            Self::Idle => "idle",
            Self::Unstarted => "unstarted",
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
    start_uuid: Option<String>,
    start_log_offset: Option<u64>,
    end_uuid: Option<String>,
    finished: bool,
    records: Vec<RingEntry>,
}

impl RingTurn {
    fn new(start_uuid: Option<String>, start_log_offset: Option<u64>) -> Self {
        Self { start_uuid, start_log_offset, end_uuid: None, finished: false, records: Vec::new() }
    }

    fn is_evidenced(&self, next_start: Option<&str>, seen: &HashMap<String, u64>) -> bool {
        if let Some(start_u) = self.start_uuid.as_deref() {
            let Some(&start_off) = seen.get(start_u) else {
                return false;
            };
            if let Some(&end_off) = self.end_uuid.as_deref().and_then(|u| seen.get(u))
                && end_off >= start_off
            {
                return true;
            }
            return next_start.and_then(|u| seen.get(u)).is_some_and(|&next_off| next_off > start_off);
        }
        let floor = self.start_log_offset.unwrap_or(0);
        if let Some(&end_off) = self.end_uuid.as_deref().and_then(|u| seen.get(u))
            && end_off >= floor
        {
            return true;
        }
        next_start.and_then(|u| seen.get(u)).is_some_and(|&next_off| next_off >= floor)
    }
}

fn log_line_uuid(line: &[u8]) -> Option<String> {
    let has_uuid = line.windows(6).any(|w| w == b"\"uuid\"");
    let has_turn = !has_uuid && line.windows(9).any(|w| w == b"\"turn_id\"");
    if !has_uuid && !has_turn {
        return None;
    }
    let doc: Json = serde_json::from_slice(line).ok()?;
    match doc.get("type").and_then(Json::as_str)? {
        "user" | "assistant" => doc.get("uuid").and_then(Json::as_str).map(ToOwned::to_owned),
        "event_msg" => {
            let payload = doc.get("payload")?.as_object()?;
            let tid = payload.get("turn_id").and_then(Json::as_str)?;
            match payload.get("type").and_then(Json::as_str)? {
                "task_started" => Some(format!("codex:start:{tid}")),
                "task_complete" | "turn_aborted" => Some(format!("codex:done:{tid}")),
                _ => None,
            }
        }
        _ => None,
    }
}

/// Tracks host lifecycle state and writes atomic `status.json` for every
/// harness host (Claude, Codex, agy), with or without `--ring`.
pub struct StatusTracker {
    dir: PathBuf,
    harness: String,
    host_run: String,
    state: HostState,
    seq: u64,
    seq_reserved: u64,
    last_turn_seq: Option<u64>,
    done_seq: u64,
    turns: u64,
    in_turn: bool,
    saw_init: bool,
    active_prompt: Option<String>,
    superseded_prompts: VecDeque<String>,
    plan_offer: Option<u64>,
    asks: Vec<String>,
    failed: Option<String>,
    exit_code: Option<i32>,
    model: Option<String>,
    last_request: u64,
}

impl StatusTracker {
    /// The last prompt's request id is above `request_floor` and the last one
    /// a `status.json` there kept, so a new run's never reuses one.
    pub fn new_unwritten(dir: &Path, base_seq: u64, request_floor: u64, harness: String, host_run: String) -> Self {
        Self {
            dir: dir.to_path_buf(),
            harness,
            host_run,
            state: HostState::Starting,
            seq: base_seq,
            seq_reserved: base_seq.saturating_add(SEQ_RESERVE),
            last_turn_seq: None,
            done_seq: status_field(dir, "doneSeq"),
            turns: status_field(dir, "turns"),
            in_turn: false,
            saw_init: false,
            active_prompt: None,
            superseded_prompts: VecDeque::new(),
            plan_offer: None,
            asks: Vec::new(),
            failed: None,
            exit_code: None,
            model: None,
            last_request: status_field(dir, "lastRequest").max(request_floor),
        }
    }

    #[cfg(test)]
    pub fn open(dir: &Path, base_seq: u64, harness: String, host_run: String) -> Result<Self, String> {
        let tracker = Self::new_unwritten(dir, base_seq, 0, harness, host_run);
        tracker.write_status(0)?;
        Ok(tracker)
    }

    #[cfg(test)]
    pub fn keep(&mut self, records: &[RingRecord<'_>]) -> Result<(), String> {
        let mut dirty = false;
        for rec in records {
            self.seq = self.seq.max(rec.seq);
            dirty |= self.apply(rec);
        }
        if self.seq >= self.seq_reserved {
            self.seq_reserved = self.seq.saturating_add(SEQ_RESERVE);
            dirty = true;
        }
        if dirty {
            self.write_status(0)?;
        }
        Ok(())
    }

    fn apply(&mut self, rec: &RingRecord<'_>) -> bool {
        match rec.kind {
            "in" => parse_field(rec.text, "in").is_some_and(|p| self.apply_in(rec.seq, &p)),
            "out" if out_needs_parse(rec.text, !self.in_turn) => {
                parse_field(rec.text, "out").is_some_and(|p| self.apply_out(rec.seq, &p))
            }
            "note" if self.plan_offer.is_some() => parse_field(rec.text, "note").is_some_and(|n| self.apply_note(&n)),
            "exit" => self.apply_exit(rec),
            _ => false,
        }
    }

    fn apply_note(&mut self, note: &Json) -> bool {
        let kind = note.get("type").and_then(Json::as_str);
        let clear = matches!(kind, Some("rollback" | "mode"))
            || (kind == Some("plan") && note.get("on").and_then(Json::as_bool) == Some(false));
        if clear {
            return self.plan_offer.take().is_some();
        }
        false
    }

    fn apply_in(&mut self, seq: u64, payload: &Json) -> bool {
        let request = payload.get("romacsRequest").and_then(Json::as_u64).unwrap_or(0);
        let mut dirty = request > self.last_request;
        self.last_request = self.last_request.max(request);
        if let Some(id) = answer_id(payload) {
            dirty |= self.resolve_ask(&id);
        }
        if payload.get("method").and_then(Json::as_str) == Some("session/prompt") {
            let id = payload.get("id").and_then(Json::as_str).map(ToOwned::to_owned);
            if let Some(old) = self.active_prompt.take()
                && id.as_deref() != Some(old.as_str())
            {
                self.superseded_prompts.retain(|s| s != &old);
                self.superseded_prompts.push_front(old);
                self.superseded_prompts.truncate(16);
            }
            self.active_prompt = id;
            self.begin_turn(seq);
            dirty = true;
        } else if !self.in_turn && is_input_turn_start(payload) {
            self.begin_turn(seq);
            dirty = true;
        }
        dirty
    }

    fn consume_agy_prompt_reply(&mut self, payload: &Json) -> bool {
        if !is_agy_prompt_reply(payload) {
            return false;
        }
        let id = payload.get("id").and_then(Json::as_str);
        if let Some(id) = id
            && self.superseded_prompts.iter().any(|s| s == id)
        {
            self.superseded_prompts.retain(|s| s != id);
            return true;
        }
        if let Some(active) = self.active_prompt.as_deref()
            && id.is_some_and(|i| i != active)
        {
            return true;
        }
        self.active_prompt = None;
        false
    }

    fn apply_out(&mut self, seq: u64, payload: &Json) -> bool {
        if self.consume_agy_prompt_reply(payload) {
            return false;
        }
        let mut dirty = false;
        let kind = payload.get("type").and_then(Json::as_str);
        let method = payload.get("method").and_then(Json::as_str);
        if is_turn_end(kind, method, payload, self.in_turn) {
            self.finish_turn(seq, payload);
            return true;
        }
        if is_codex_plan_offer(method, payload) {
            self.plan_offer = Some(seq);
            dirty = true;
        }
        if !self.in_turn
            && (method == Some("turn/started") || is_claude_turn_start(&self.harness, kind, payload, self.saw_init))
        {
            self.begin_turn(seq);
            dirty = true;
        }
        if let Some(id) = resolved_ask_id(method, payload) {
            dirty |= self.resolve_ask(&id);
        }
        if let Some(id) = ask_id(kind, payload) {
            self.record_ask(id);
            dirty = true;
        }
        dirty |= self.apply_out_handshake(seq, kind, method, payload);
        dirty
    }

    fn apply_out_handshake(&mut self, seq: u64, kind: Option<&str>, method: Option<&str>, payload: &Json) -> bool {
        let is_init = kind == Some("system") && payload.get("subtype").and_then(Json::as_str) == Some("init");
        if is_handshake_out(kind, method, payload, !self.in_turn, self.saw_init) {
            if is_init {
                self.saw_init = true;
            }
            if let Some(m) = handshake_model(payload) {
                self.model = Some(m);
            }
            if self.state == HostState::Starting {
                self.state = HostState::Idle;
                return true;
            }
            return false;
        }
        if is_init && let Some(m) = handshake_model(payload) {
            self.model = Some(m);
            return false;
        }
        if !self.in_turn
            && is_handshake_error(payload)
            && let Some(msg) = payload.get("error").and_then(rpc_error_message)
        {
            self.failed = Some(msg);
            if self.harness == "agy" || rpc_id_prefix(payload, "session/new:") || rpc_id_prefix(payload, "session/resume:") {
                self.state = HostState::Unstarted;
                self.done_seq = seq;
            }
            return true;
        }
        false
    }

    fn apply_exit(&mut self, rec: &RingRecord<'_>) -> bool {
        let code = parse_field(rec.text, "exit")
            .and_then(|v| v.as_i64())
            .and_then(|c| i32::try_from(c).ok());
        self.exit_code = code;
        self.state = HostState::Exited;
        self.in_turn = false;
        self.active_prompt = None;
        self.superseded_prompts.clear();
        self.asks.clear();
        if let Some(c) = code
            && c != 0
            && self.failed.is_none()
        {
            self.failed = Some(format!("exited {c}"));
        }
        true
    }

    fn begin_turn(&mut self, seq: u64) {
        self.last_turn_seq = Some(seq);
        self.in_turn = true;
        self.failed = None;
        self.plan_offer = None;
        self.state = if self.asks.is_empty() { HostState::Running } else { HostState::Ask };
    }

    fn finish_turn(&mut self, seq: u64, payload: &Json) {
        self.done_seq = seq;
        self.turns = self.turns.saturating_add(1);
        if let Some(reason) = result_error(payload) {
            self.failed = Some(reason);
        }
        self.in_turn = false;
        self.saw_init = true;
        self.state = if self.asks.is_empty() { HostState::Idle } else { HostState::Ask };
    }

    fn record_ask(&mut self, id: String) {
        self.asks.retain(|existing| existing != &id);
        self.asks.push(id);
        self.state = HostState::Ask;
    }

    fn resolve_ask(&mut self, id: &str) -> bool {
        let before = self.asks.len();
        self.asks.retain(|existing| existing != id);
        if self.asks.len() == before {
            return false;
        }
        if self.asks.is_empty() && self.state == HostState::Ask {
            self.state = if self.in_turn { HostState::Running } else { HostState::Idle };
        }
        true
    }

    fn write_status(&self, asks_bytes: usize) -> Result<(), String> {
        let mut status = json!({
            "harness": self.harness,
            "hostRun": self.host_run,
            "state": self.state.as_str(),
            "seq": self.seq,
            "seqReserved": self.seq_reserved,
            "turnSeq": self.last_turn_seq,
            "doneSeq": self.done_seq,
            "turns": self.turns,
            "attention": self.asks.len(),
            "asksBytes": asks_bytes,
            "failed": self.failed,
            "planOffer": self.plan_offer,
            "exitCode": self.exit_code,
            "lastRequest": self.last_request,
            "updated": now_secs(),
        });
        if let Some(model) = &self.model {
            status["model"] = json!(model);
        }
        let path = self.dir.join("status.json");
        let tmp = self.dir.join("status.tmp");
        std::fs::write(&tmp, status.to_string())
            .and_then(|()| std::fs::rename(&tmp, &path))
            .map_err(|e| format!("{}: {e}", path.display()))
    }
}

pub struct RingStore {
    status: StatusTracker,
    log_path: Option<PathBuf>,
    verified_log_offset: u64,
    seen_uuids: HashMap<String, u64>,
    handshake: Vec<RingEntry>,
    turns: VecDeque<RingTurn>,
    last_finished: Option<RingTurn>,
    pending_tasks: VecDeque<RingEntry>,
    asks: Vec<(String, RingEntry)>,
    settings: [Option<RingEntry>; 2],
    /// The run's `policy` note, its editor's hold: every replay folds it, as
    /// it does the run note, so no turn pruned takes it away.
    policy: Option<RingEntry>,
}

/// Pure view of a record passed into `RingStore::keep` or `StatusTracker::keep`.
pub struct RingRecord<'a> {
    pub seq: u64,
    pub kind: &'a str,
    pub text: &'a str,
}

impl RingStore {
    /// A ring numbering on from BASE, exactly: `initial_seq` for a `--ring`
    /// host, the journal's last seq for a journal's hot tail; its prompts'
    /// request ids above `request_floor`, the journal's last.
    pub fn open_unwritten(dir: &Path, log_path: Option<PathBuf>, base: u64, request_floor: u64, harness: String, host_run: String) -> Self {
        let verified_log_offset = log_size(log_path.as_deref());
        let status = StatusTracker::new_unwritten(dir, base, request_floor, harness, host_run);
        Self {
            status,
            log_path,
            verified_log_offset,
            seen_uuids: HashMap::new(),
            handshake: Vec::new(),
            turns: VecDeque::new(),
            last_finished: None,
            pending_tasks: VecDeque::new(),
            asks: Vec::new(),
            settings: [None, None],
            policy: None,
        }
    }

    #[cfg(test)]
    pub fn open(
        dir: &Path,
        log_path: Option<PathBuf>,
        seq_floor: u64,
        harness: String,
        host_run: String,
    ) -> Result<Self, String> {
        let store = Self::open_unwritten(dir, log_path, initial_seq(dir, seq_floor), 0, harness, host_run);
        store.publish_status()?;
        Ok(store)
    }

    pub fn publish_status(&self) -> Result<(), String> {
        self.status.write_status(self.asks_bytes())
    }

    pub const fn last_numbered(&self) -> u64 {
        self.status.seq
    }

    pub fn keep(&mut self, records: &[RingRecord<'_>]) -> Result<(), String> {
        let mut dirty = false;
        for rec in records {
            self.status.seq = self.status.seq.max(rec.seq);
            dirty |= self.apply(rec);
        }
        if self.status.seq >= self.status.seq_reserved {
            self.status.seq_reserved = self.status.seq.saturating_add(SEQ_RESERVE);
            dirty = true;
        }
        if dirty {
            self.status.write_status(self.asks_bytes())?;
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
        self.active_turn().and_then(|t| t.records.first()).map(|e| e.seq)
    }

    /// The attachment ID's acknowledgement, the host's status in it: KIND
    /// (`ring`, or `coldSummary` for a journal's hot tail) says what was replayed.
    pub fn ack_json(&self, id: u64, harness: bool, kind: &str) -> Json {
        let mut ack = json!({
            "attached": id,
            kind: true,
            "state": self.status.state.as_str(),
            "seq": self.status.seq,
            "turnSeq": self.active_turn_seq(),
            "doneSeq": self.status.done_seq,
            "turns": self.status.turns,
            "lastRequest": self.status.last_request,
        });
        if !harness {
            ack["notesOnly"] = json!(true);
        }
        ack
    }

    /// Return one atomic chat snapshot: `(RECORDS, META)`.
    ///
    /// `META.logEnd` is always an exact byte offset in `META.logPath` (never
    /// `null`/EOF): strictly before the oldest held turn, or the host's last
    /// verified complete newline offset when no turns are held.
    pub fn chat_snapshot(&mut self) -> (Vec<String>, Json) {
        self.sync_log_evidence();
        self.prune_evidenced_turns();
        let (log_end, boundary_uuid) = self.snapshot_boundary();
        let mut merged = BTreeMap::new();
        if self.status.state == HostState::Unstarted {
            for entry in &self.handshake {
                merged.insert(entry.seq, entry.text.clone());
            }
        }
        for turn in &self.turns {
            for entry in &turn.records {
                merged.insert(entry.seq, entry.text.clone());
            }
        }
        for (_, entry) in &self.asks {
            merged.entry(entry.seq).or_insert_with(|| entry.text.clone());
        }
        let meta = json!({
            "ring": true,
            "state": self.status.state.as_str(),
            "seq": self.status.seq,
            "turnSeq": self.active_turn_seq(),
            "logEnd": log_end,
            "logPath": self.log_path.as_deref().and_then(Path::to_str),
            "boundaryUuid": boundary_uuid,
            "doneSeq": self.status.done_seq,
        });
        (merged.into_values().collect(), meta)
    }

    fn snapshot_boundary(&self) -> (u64, Option<String>) {
        let Some(front) = self.turns.front() else {
            return (self.verified_log_offset, None);
        };
        let offset = self
            .turns
            .iter()
            .filter_map(|t| match t.start_uuid.as_deref() {
                Some(u) => self.seen_uuids.get(u).copied(),
                None => t.start_log_offset,
            })
            .min()
            .unwrap_or(self.verified_log_offset);
        (offset, front.start_uuid.clone())
    }

    fn insert_entries<'a>(merged: &mut BTreeMap<u64, &'a str>, entries: &'a [RingEntry], from: u64) {
        for entry in entries {
            if from == 0 || entry.seq >= from {
                merged.insert(entry.seq, entry.text.as_str());
            }
        }
    }

    pub fn replay(&mut self, from: u64, mut each: impl FnMut(&str) -> bool) -> bool {
        self.sync_log_evidence();
        self.prune_evidenced_turns();
        let mut merged = BTreeMap::new();
        Self::insert_entries(&mut merged, &self.handshake, from);
        if from == 0 {
            if let Some(done) = self.turns.iter().rev().find(|t| t.finished).or(self.last_finished.as_ref()) {
                Self::insert_entries(&mut merged, &done.records, 0);
            }
            if let Some(active) = self.active_turn() {
                Self::insert_entries(&mut merged, &active.records, 0);
            }
        } else {
            if let Some(done) = &self.last_finished {
                Self::insert_entries(&mut merged, &done.records, from);
            }
            for turn in &self.turns {
                Self::insert_entries(&mut merged, &turn.records, from);
            }
        }
        for entry in self
            .asks
            .iter()
            .map(|(_, entry)| entry)
            .chain(self.settings.iter().flatten())
            .chain(self.policy.iter())
            .chain(self.pending_tasks.iter())
        {
            if from == 0 || entry.seq >= from {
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

    fn apply(&mut self, rec: &RingRecord<'_>) -> bool {
        match rec.kind {
            "note" => self.apply_note(rec),
            "in" => self.apply_in(rec),
            "written" => {
                self.push_turn(rec);
                false
            }
            "out" => self.apply_out(rec),
            "exit" => self.apply_exit(rec),
            _ => false,
        }
    }

    fn set_log_path(&mut self, next: PathBuf) {
        if self.log_path.as_deref() != Some(next.as_path()) {
            self.verified_log_offset = if self.turns.is_empty() {
                log_size(Some(next.as_path()))
            } else {
                0
            };
            self.seen_uuids.clear();
            self.log_path = Some(next);
        }
    }

    fn apply_note(&mut self, rec: &RingRecord<'_>) -> bool {
        let dirty = self.status.apply(rec);
        if let Some(note) = parse_field(rec.text, "note") {
            let kind = note.get("type").and_then(Json::as_str);
            if kind == Some("run") {
                self.push_handshake(rec);
                return dirty;
            }
            if kind == Some("log")
                && let Some(path) = note.get("path").and_then(Json::as_str)
                && !path.is_empty()
            {
                self.set_log_path(PathBuf::from(path));
                return dirty;
            }
            if kind == Some("policy") {
                self.policy = Some(RingEntry { seq: rec.seq, text: rec.text.to_owned() });
            }
        }
        self.push_turn(rec);
        dirty
    }

    fn apply_in(&mut self, rec: &RingRecord<'_>) -> bool {
        let mut dirty = false;
        if let Some(payload) = parse_field(rec.text, "in") {
            if let Some(id) = answer_id(&payload) {
                self.asks.retain(|(existing, _)| existing != &id);
            }
            dirty |= self.status.apply_in(rec.seq, &payload);
            if self.active_turn().is_none() && self.status.in_turn {
                let uuid = payload.get("uuid").and_then(Json::as_str).map(ToOwned::to_owned);
                self.begin_turn_ring(uuid);
            }
        }
        if self.active_turn().is_some() {
            self.push_turn(rec);
        } else {
            self.push_handshake(rec);
        }
        dirty
    }

    fn apply_out(&mut self, rec: &RingRecord<'_>) -> bool {
        for (slot, set) in self.settings.iter_mut().zip(settings_of(rec.text)) {
            if set { *slot = Some(RingEntry { seq: rec.seq, text: rec.text.to_owned() }); }
        }
        if !out_needs_parse(rec.text, !self.status.in_turn) {
            self.push_turn(rec);
            return false;
        }
        let Some(payload) = parse_field(rec.text, "out") else {
            self.push_turn(rec);
            return false;
        };
        self.apply_out_payload(rec, &payload)
    }

    fn apply_out_payload(&mut self, rec: &RingRecord<'_>, payload: &Json) -> bool {
        let was_in_turn = self.status.in_turn;
        let saw_init_before = self.status.saw_init;
        let dirty = self.status.apply_out(rec.seq, payload);
        let kind = payload.get("type").and_then(Json::as_str);
        let method = payload.get("method").and_then(Json::as_str);
        if !self.status.in_turn && is_turn_end(kind, method, payload, was_in_turn) {
            if !was_in_turn && self.active_turn().is_none() {
                self.begin_turn_ring(None);
            }
            if method == Some("turn/completed")
                && let Some(tid) = payload.pointer("/params/turn/id").and_then(Json::as_str)
                && let Some(active) = self.active_turn_mut()
            {
                active.end_uuid = Some(format!("codex:done:{tid}"));
            }
            self.finish_turn_ring(rec);
            return dirty;
        }
        self.apply_out_turn_and_asks(rec, kind, method, payload);
        if is_handshake_out(kind, method, payload, !was_in_turn, saw_init_before)
            || (!was_in_turn && (is_handshake_error(payload) || rpc_id_prefix(payload, "initialize:")))
        {
            self.push_handshake(rec);
            if let Some(path) = payload.pointer("/result/thread/path").and_then(Json::as_str)
                && !path.is_empty()
            {
                self.set_log_path(PathBuf::from(path));
            }
            return dirty;
        }
        if !self.status.in_turn && is_claude_task_event(kind, payload) {
            if self.pending_tasks.len() >= PENDING_TASKS_CAP {
                self.pending_tasks.pop_front();
            }
            self.pending_tasks.push_back(RingEntry { seq: rec.seq, text: rec.text.to_owned() });
            return dirty;
        }
        self.push_turn(rec);
        dirty
    }

    fn apply_out_turn_and_asks(&mut self, rec: &RingRecord<'_>, kind: Option<&str>, method: Option<&str>, payload: &Json) {
        let codex_start = (method == Some("turn/started"))
            .then(|| payload.pointer("/params/turn/id").and_then(Json::as_str))
            .flatten()
            .map(|tid| format!("codex:start:{tid}"));
        if let Some(active) = self.active_turn_mut() {
            if active.start_uuid.is_none() && codex_start.is_some() {
                active.start_uuid = codex_start;
            }
        } else if self.status.in_turn {
            self.begin_turn_ring(codex_start);
        }
        if let Some(id) = resolved_ask_id(method, payload) {
            self.asks.retain(|(existing, _)| existing != &id);
        }
        if let Some(id) = ask_id(kind, payload) {
            self.asks.retain(|(existing, _)| existing != &id);
            self.asks.push((id, RingEntry { seq: rec.seq, text: rec.text.to_owned() }));
        }
        if matches!(kind, Some("assistant" | "user"))
            && let Some(uuid) = payload.get("uuid").and_then(Json::as_str)
            && let Some(active) = self.active_turn_mut()
        {
            active.end_uuid = Some(uuid.to_owned());
        } else if kind == Some("stream_event")
            && payload.pointer("/event/type").and_then(Json::as_str) == Some("message_start")
            && let Some(active) = self.active_turn_mut()
        {
            active.end_uuid = None;
        }
    }

    fn apply_exit(&mut self, rec: &RingRecord<'_>) -> bool {
        self.turns.clear();
        self.last_finished = None;
        self.pending_tasks.clear();
        self.seen_uuids.clear();
        self.asks.clear();
        self.status.apply_exit(rec)
    }

    fn begin_turn_ring(&mut self, start_uuid: Option<String>) {
        self.sync_log_evidence();
        self.prune_evidenced_turns();
        let start_log_offset = self.log_path.is_some().then_some(self.verified_log_offset);
        let mut turn = RingTurn::new(start_uuid, start_log_offset);
        turn.records.extend(self.pending_tasks.drain(..));
        self.turns.push_back(turn);
    }

    fn finish_turn_ring(&mut self, rec: &RingRecord<'_>) {
        self.push_turn(rec);
        if let Some(active) = self.active_turn_mut() {
            active.finished = true;
        }
        self.sync_log_evidence();
        self.prune_evidenced_turns();
    }

    fn push_handshake(&mut self, rec: &RingRecord<'_>) {
        if self.handshake.len() < HANDSHAKE_CAP {
            self.handshake.push(RingEntry { seq: rec.seq, text: rec.text.to_owned() });
        }
    }

    fn push_turn(&mut self, rec: &RingRecord<'_>) {
        if let Some(active) = self.active_turn_mut() {
            active.records.push(RingEntry { seq: rec.seq, text: rec.text.to_owned() });
        }
    }

    fn sync_log_evidence(&mut self) {
        if self.log_path.is_none() {
            return;
        }
        let size = log_size(self.log_path.as_deref());
        if size < self.verified_log_offset {
            self.verified_log_offset = 0;
            self.seen_uuids.clear();
        }
        if size == self.verified_log_offset {
            if self.turns.is_empty() {
                self.seen_uuids.clear();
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
            self.seen_uuids.clear();
            return;
        }
        let mut cursor = 0usize;
        while let Some(nl) = buf[cursor..].iter().position(|&b| b == b'\n') {
            let line = &buf[cursor..cursor + nl];
            let line_offset = self.verified_log_offset + cursor as u64;
            if let Some(uuid) = log_line_uuid(line) {
                self.seen_uuids.entry(uuid).or_insert(line_offset);
            }
            cursor += nl + 1;
        }
        self.verified_log_offset += cursor as u64;
    }

    fn prune_evidenced_turns(&mut self) {
        while let Some(front) = self.turns.front() {
            if !front.finished {
                break;
            }
            if self.log_path.is_some() {
                let next_start = self.turns.get(1).and_then(|t| t.start_uuid.as_deref());
                if !front.is_evidenced(next_start, &self.seen_uuids) {
                    break;
                }
            }
            if let Some(popped) = self.turns.pop_front() {
                self.last_finished = Some(popped);
            }
        }
        if self.turns.is_empty() {
            self.seen_uuids.clear();
        }
    }

    fn asks_bytes(&self) -> usize {
        self.asks.iter().map(|(_, entry)| entry.text.len()).sum()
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

/// FIELD of DIR's `status.json`, a count, or 0.
fn status_field(dir: &Path, field: &str) -> u64 {
    std::fs::read_to_string(dir.join("status.json"))
        .ok()
        .and_then(|text| serde_json::from_str::<Json>(&text).ok())
        .and_then(|doc| doc.get(field).and_then(Json::as_u64))
        .unwrap_or(0)
}

pub fn initial_seq(dir: &Path, seq_floor: u64) -> u64 {
    let from_status = std::fs::read_to_string(dir.join("status.json"))
        .ok()
        .and_then(|text| serde_json::from_str::<Json>(&text).ok())
        .map_or(0, |doc| {
            let s = doc.get("seq").and_then(Json::as_u64).unwrap_or(0);
            let r = doc.get("seqReserved").and_then(Json::as_u64).unwrap_or(0);
            s.max(r)
        });
    let (from_journal, _) = journal_tip(&dir.join("journal.jsonl"));
    seq_floor.max(from_status).max(from_journal)
}

/// The last seq of the journal at PATH and its prompts' last request id,
/// 0 for none, in one read: a resumed host numbers on above both.
pub fn journal_tip(path: &Path) -> (u64, u64) {
    let Ok(file) = File::open(path) else { return (0, 0) };
    let mut tip = (0, 0);
    for doc in BufReader::new(file).lines().map_while(Result::ok).filter_map(|line| serde_json::from_str::<Json>(&line).ok()) {
        tip.0 = tip.0.max(doc.get("seq").and_then(Json::as_u64).unwrap_or(0));
        tip.1 = tip.1.max(doc.pointer("/in/romacsRequest").and_then(Json::as_u64).unwrap_or(0));
    }
    tip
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
        let mut store = RingStore::open(&dir, Some(log.clone()), 0, "claude".into(), "run-1".into()).unwrap();

        keep_one(&mut store, 1, "note", &json!({"type": "run", "harness": "claude"}));
        keep_one(&mut store, 2, "out", &json!({"type": "system", "subtype": "init", "session_id": "s1"}));
        assert_eq!(store.status.state, HostState::Idle);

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
        assert_eq!(store.status.state, HostState::Idle);
        assert_eq!(store.turns.len(), 1);

        // Log has not flushed Turn 1 yet: snapshot keeps Turn 1 and bounds log at initial_end.
        let (snap1, meta1) = store.chat_snapshot();
        assert_eq!(snap1.len(), 6);
        assert_eq!(meta1["logEnd"], initial_end);
        assert_eq!(meta1["boundaryUuid"], "u-1");

        // Half-flushed log (user + thinking, missing final a-1-text): Turn 1 stays in ring.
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

        // Split final line without newline: Turn 1 must STILL stay in ring.
        let full_a1 = format!("{}\n", json!({"type": "assistant", "uuid": "a-1-text"}));
        let mid = full_a1.len() / 2;
        std::fs::OpenOptions::new().append(true).open(&log).unwrap().write_all(&full_a1.as_bytes()[..mid]).unwrap();
        let (snap_split, _) = store.chat_snapshot();
        assert_eq!(snap_split.len(), 7);

        // Complete the newline: Turn 1 drops on exact evidence; Turn 2 remains and logEnd advances past Turn 1.
        std::fs::OpenOptions::new().append(true).open(&log).unwrap().write_all(&full_a1.as_bytes()[mid..]).unwrap();
        let after_turn1 = log_size(Some(&log));
        let (snap4, meta4) = store.chat_snapshot();
        assert_eq!(snap4.len(), 1);
        assert_eq!(meta4["logEnd"], after_turn1);
        assert_eq!(meta4["boundaryUuid"], "u-2");

        // Once Turn 2 finishes and flushes completely, ring is empty and logEnd is the exact verified offset.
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
    fn ring_never_drops_turn_before_evidence() {
        let dir = temp_dir("no-drop");
        let log = dir.join("claude.jsonl");
        append_log(&log, &json!({"type": "user", "uuid": "u-0"}));
        let prior_end = log_size(Some(&log));
        let mut store = RingStore::open(&dir, Some(log.clone()), 0, "claude".into(), "run-1".into()).unwrap();

        // Keep several large unevidenced turns: none are dropped without exact log evidence.
        for i in 1u64..=4 {
            let base = i * 10;
            keep_one(&mut store, base, "in", &json!({"type": "user", "uuid": format!("u-{i}")}));
            keep_one(&mut store, base + 1, "out", &json!({"type": "assistant", "uuid": format!("a-{i}"), "text": "x".repeat(65536)}));
            keep_one(&mut store, base + 2, "out", &json!({"type": "result", "subtype": "success"}));
        }
        assert_eq!(store.turns.len(), 4);
        let (snap, meta) = store.chat_snapshot();
        assert_eq!(snap.len(), 12);
        assert_eq!(meta["logEnd"], prior_end);
        assert_eq!(meta["boundaryUuid"], "u-1");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn interrupted_stream_stays_in_ring_until_next_turn_starts_in_log() {
        let dir = temp_dir("interrupted-stream");
        let log = dir.join("claude.jsonl");
        append_log(&log, &json!({"type": "user", "uuid": "u-0"}));
        let prior_end = log_size(Some(&log));
        let mut store = RingStore::open(&dir, Some(log.clone()), 0, "claude".into(), "run-1".into()).unwrap();

        // Turn 1: earlier assistant block, then new message_start + streamed text interrupted before its uuid.
        keep_one(&mut store, 1, "in", &json!({"type": "user", "uuid": "u-1"}));
        keep_one(&mut store, 2, "out", &json!({"type": "assistant", "uuid": "a-1-think", "message": {"id": "m-1"}}));
        keep_one(&mut store, 3, "out", &json!({"type": "stream_event", "event": {"type": "message_start", "message": {"id": "m-1"}}}));
        keep_one(&mut store, 4, "out", &json!({"type": "stream_event", "event": {"type": "content_block_delta", "delta": {"text": "streamed-tail"}}}));
        keep_one(&mut store, 5, "out", &json!({"type": "result", "subtype": "error_during_execution", "is_error": true, "errors": ["interrupted"]}));

        // Log has user + thinking prefix (same message.id and assistant offset > start), NOT the final block.
        append_log(&log, &json!({"type": "user", "uuid": "u-1"}));
        append_log(&log, &json!({"type": "assistant", "uuid": "a-1-think", "message": {"id": "m-1"}}));

        // Neither message_start id nor assistant offset nor prior end_uuid may prune Turn 1.
        let (snap1, meta1) = store.chat_snapshot();
        assert_eq!(store.turns.len(), 1);
        assert_eq!(snap1.len(), 5);
        assert_eq!(meta1["logEnd"], prior_end);

        // Once Turn 2 begins and Turn 2's start uuid lands in the log after u-1, Turn 1 is proven and prunes.
        keep_one(&mut store, 6, "in", &json!({"type": "user", "uuid": "u-2"}));
        let u2_off = log_size(Some(&log));
        append_log(&log, &json!({"type": "user", "uuid": "u-2"}));
        let (snap2, meta2) = store.chat_snapshot();
        assert_eq!(store.turns.len(), 1);
        assert_eq!(snap2.len(), 1);
        assert_eq!(meta2["logEnd"], u2_off);
        assert_eq!(meta2["boundaryUuid"], "u-2");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn an_initialize_answer_is_kept_in_the_handshake_while_starting() {
        let dir = temp_dir("initialize");
        let mut agy = RingStore::open(&dir, None, 0, "agy".into(), "run-i".into()).unwrap();
        keep_one(&mut agy, 1, "out", &json!({"jsonrpc": "2.0", "id": "initialize:1", "result": {}}));
        assert_eq!(agy.status.state, HostState::Starting);
        let seqs = |agy: &mut RingStore| replay_vec(agy, 0).iter().filter_map(|v| v["seq"].as_u64()).collect::<Vec<_>>();
        assert_eq!(seqs(&mut agy), [1]);
        keep_one(&mut agy, 2, "out", &json!({"jsonrpc": "2.0", "id": "session/new:2", "result": {"sessionId": "s1"}}));
        assert_eq!(agy.status.state, HostState::Idle);
        assert_eq!(seqs(&mut agy), [1, 2]);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn seq_reserved_advances_and_prevents_reuse_across_runs() {
        let dir = temp_dir("seq-reserve");
        let mut store = RingStore::open(&dir, None, 0, "claude".into(), "run-1".into()).unwrap();
        assert_eq!(store.last_numbered(), 0);
        keep_one(&mut store, 5, "out", &json!({"type": "assistant"}));
        drop(store);

        let mut next = RingStore::open(&dir, None, 0, "claude".into(), "run-2".into()).unwrap();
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
        let mut store = RingStore::open(&dir, Some(log), 100, "claude".into(), "run-1".into()).unwrap();
        keep_one(&mut store, 101, "in", &json!({"type": "user", "uuid": "u-1"}));
        keep_one(&mut store, 102, "out", &json!({"type": "assistant", "uuid": "a-1"}));
        keep_one(&mut store, 103, "out", &json!({"type": "result", "subtype": "success"}));
        let r = replay_vec(&mut store, 102);
        let seqs: Vec<u64> = r.iter().filter_map(|v| v["seq"].as_u64()).collect();
        assert_eq!(seqs, vec![102, 103]);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn codex_and_agy_turn_boundaries_update_state() {
        let dir = temp_dir("multi-harness");
        let mut store = RingStore::open(&dir, None, 0, "claude".into(), "run-1".into()).unwrap();
        keep_one(&mut store, 1, "out", &json!({"method": "turn/started"}));
        assert_eq!(store.status.state, HostState::Running);
        keep_one(&mut store, 2, "out", &json!({"method": "turn/completed"}));
        assert_eq!(store.status.state, HostState::Idle);
        assert_eq!(store.status.done_seq, 2);

        keep_one(&mut store, 3, "in", &json!({"jsonrpc": "2.0", "id": 1, "method": "session/prompt"}));
        assert_eq!(store.status.state, HostState::Running);
        keep_one(&mut store, 4, "out", &json!({"jsonrpc": "2.0", "id": 1, "result": {"stopReason": "end_turn"}}));
        assert_eq!(store.status.state, HostState::Idle);
        assert_eq!(store.status.done_seq, 4);
        std::fs::remove_dir_all(dir).unwrap();
    }

    fn keep_status(tracker: &mut StatusTracker, seq: u64, kind: &str, payload: &Json) {
        let text = json!({"seq": seq, "t": 1.0, kind: payload}).to_string();
        tracker.keep(&[RingRecord { seq, kind, text: &text }]).unwrap();
    }

    fn read_status(dir: &Path) -> Json {
        serde_json::from_str(&std::fs::read_to_string(dir.join("status.json")).unwrap()).unwrap()
    }

    #[test]
    fn codex_and_agy_status_tracker_writes_status_json() {
        let dir = temp_dir("codex-status");
        let mut codex = StatusTracker::open(&dir, 0, "codex".into(), "run-c".into()).unwrap();
        assert_eq!(read_status(&dir)["state"], "starting");
        keep_status(&mut codex, 1, "out", &json!({"id": "initialize:1", "result": {}}));
        assert_eq!(read_status(&dir)["state"], "starting");
        keep_status(&mut codex, 2, "out", &json!({"id": "thread/start:2", "result": {"thread": {"id": "t1"}, "model": "gpt-5.4"}}));
        let st = read_status(&dir);
        assert_eq!(st["state"], "idle");
        assert_eq!(st["harness"], "codex");
        assert_eq!(st["hostRun"], "run-c");
        assert_eq!(st["model"], "gpt-5.4");
        keep_status(&mut codex, 3, "in", &json!({"method": "turn/start", "id": "turn/start:3", "params": {"input": []}}));
        assert_eq!(read_status(&dir)["state"], "running");
        assert_eq!(read_status(&dir)["turnSeq"], 3);
        keep_status(&mut codex, 4, "out", &json!({"method": "item/commandExecution/requestApproval", "id": 9, "params": {}}));
        assert_eq!(read_status(&dir)["state"], "ask");
        assert_eq!(read_status(&dir)["attention"], 1);
        keep_status(&mut codex, 5, "out", &json!({"method": "serverRequest/resolved", "params": {"requestId": 9}}));
        assert_eq!(read_status(&dir)["state"], "running");
        keep_status(&mut codex, 6, "out", &json!({"method": "turn/completed", "params": {"turn": {"status": "failed", "error": {"message": "boom"}}}}));
        let st = read_status(&dir);
        assert_eq!(st["state"], "idle");
        assert_eq!(st["doneSeq"], 6);
        assert_eq!(st["failed"], "boom");
        assert_eq!(st["turns"], 1);
        std::fs::remove_dir_all(dir).unwrap();

        let adir = temp_dir("agy-status");
        let mut agy = StatusTracker::open(&adir, 0, "agy".into(), "run-a".into()).unwrap();
        keep_status(&mut agy, 1, "out", &json!({"jsonrpc": "2.0", "id": "session/new:2", "result": {"sessionId": "s1"}}));
        assert_eq!(read_status(&adir)["state"], "idle");
        keep_status(&mut agy, 2, "in", &json!({"jsonrpc": "2.0", "id": "session/prompt:3", "method": "session/prompt"}));
        assert_eq!(read_status(&adir)["state"], "running");
        keep_status(&mut agy, 3, "out", &json!({"jsonrpc": "2.0", "id": "p1", "method": "session/request_permission"}));
        assert_eq!(read_status(&adir)["state"], "ask");
        keep_status(&mut agy, 4, "in", &json!({"jsonrpc": "2.0", "id": "p1", "result": {"outcome": {"optionId": "allow_once"}}}));
        assert_eq!(read_status(&adir)["state"], "running");
        keep_status(&mut agy, 5, "out", &json!({"jsonrpc": "2.0", "id": "session/prompt:3", "error": {"message": "limit"}}));
        let st = read_status(&adir);
        assert_eq!(st["state"], "idle");
        assert_eq!(st["doneSeq"], 5);
        assert_eq!(st["failed"], "limit");
        assert_eq!(st["turns"], 1);
        // A later run of the session counts on from the turns it ended.
        let mut again = StatusTracker::open(&adir, 5, "agy".into(), "run-b".into()).unwrap();
        keep_status(&mut again, 6, "in", &json!({"jsonrpc": "2.0", "id": "session/prompt:7", "method": "session/prompt"}));
        keep_status(&mut again, 7, "out", &json!({"jsonrpc": "2.0", "id": "session/prompt:7", "result": {"stopReason": "end_turn"}}));
        assert_eq!(read_status(&adir)["turns"], 2);
        std::fs::remove_dir_all(adir).unwrap();
    }

    #[test]
    fn status_tracker_parity_steer_plan_offer_and_auth_refusal() {
        // S5A-02: agy steering supersedes old prompt id; cancelled old reply must not end turn.
        let sdir = temp_dir("agy-steer");
        let mut agy = StatusTracker::open(&sdir, 0, "agy".into(), "run-s".into()).unwrap();
        keep_status(&mut agy, 1, "out", &json!({"jsonrpc": "2.0", "id": "session/new:2", "result": {"sessionId": "s1"}}));
        keep_status(&mut agy, 2, "in", &json!({"jsonrpc": "2.0", "id": "session/prompt:3", "method": "session/prompt"}));
        keep_status(&mut agy, 3, "in", &json!({"jsonrpc": "2.0", "id": "session/prompt:4", "method": "session/prompt"}));
        keep_status(&mut agy, 4, "out", &json!({"jsonrpc": "2.0", "id": "session/prompt:3", "result": {"stopReason": "cancelled"}}));
        let interim = read_status(&sdir);
        assert_eq!(interim["state"], "running");
        assert_eq!(interim["turnSeq"], 3);
        assert_eq!(interim["doneSeq"], 0);
        assert!(interim["failed"].is_null());
        keep_status(&mut agy, 5, "out", &json!({"jsonrpc": "2.0", "id": "session/prompt:4", "result": {"stopReason": "end_turn"}}));
        let done = read_status(&sdir);
        assert_eq!(done["state"], "idle");
        assert_eq!(done["doneSeq"], 5);
        assert!(done["failed"].is_null());
        std::fs::remove_dir_all(sdir).unwrap();

        // S5A-03: Codex item/completed plan sets planOffer; new turn or plan-off note clears it.
        let pdir = temp_dir("codex-plan");
        let mut codex = StatusTracker::open(&pdir, 0, "codex".into(), "run-p".into()).unwrap();
        keep_status(&mut codex, 1, "out", &json!({"id": "thread/start:2", "result": {"thread": {"id": "t1"}}}));
        keep_status(&mut codex, 2, "in", &json!({"method": "turn/start", "id": "turn/start:3"}));
        keep_status(&mut codex, 3, "out", &json!({"method": "item/completed", "params": {"item": {"id": "p1", "type": "plan", "text": "1. Plan"}}}));
        keep_status(&mut codex, 4, "out", &json!({"method": "turn/completed", "params": {"turn": {"status": "completed"}}}));
        let offered = read_status(&pdir);
        assert_eq!(offered["state"], "idle");
        assert_eq!(offered["planOffer"], 3);
        keep_status(&mut codex, 5, "note", &json!({"type": "plan", "on": false}));
        assert!(read_status(&pdir)["planOffer"].is_null());
        // Mode note clears planOffer too, so re-entering plan mode does not revive it.
        keep_status(&mut codex, 6, "in", &json!({"method": "turn/start", "id": "turn/start:4"}));
        keep_status(&mut codex, 7, "out", &json!({"method": "item/completed", "params": {"item": {"id": "p2", "type": "plan", "text": "2. Plan"}}}));
        keep_status(&mut codex, 8, "out", &json!({"method": "turn/completed", "params": {"turn": {"status": "completed"}}}));
        assert_eq!(read_status(&pdir)["planOffer"], 7);
        keep_status(&mut codex, 9, "note", &json!({"type": "mode", "mode": "untrusted readOnly user"}));
        assert!(read_status(&pdir)["planOffer"].is_null());
        std::fs::remove_dir_all(pdir).unwrap();

        // S5A-08: agy auth_required on session/new marks unstarted + failed + doneSeq.
        let adir = temp_dir("agy-auth");
        let mut auth = StatusTracker::open(&adir, 0, "agy".into(), "run-auth".into()).unwrap();
        keep_status(&mut auth, 1, "out", &json!({"jsonrpc": "2.0", "id": "initialize:1", "result": {}}));
        keep_status(&mut auth, 2, "out", &json!({"jsonrpc": "2.0", "id": "session/new:2", "error": {"code": -32000, "message": "auth_required"}}));
        let refused = read_status(&adir);
        assert_eq!(refused["state"], "unstarted");
        assert_eq!(refused["failed"], "auth_required");
        assert_eq!(refused["doneSeq"], 2);
        std::fs::remove_dir_all(adir).unwrap();
    }

    #[test]
    fn ring_store_codex_rollout_discovery_and_evidence_and_agy_pruning() {
        // Codex: thread/start discovers rollout path; task_started/task_complete prune turn.
        let cdir = temp_dir("ring-codex");
        let rollout = cdir.join("rollout.jsonl");
        let mut codex = RingStore::open(&cdir, None, 0, "codex".into(), "run-c".into()).unwrap();
        let start = json!({"out": {"id": "thread/start:2", "result": {"thread": {"id": "th1", "path": rollout.to_str().unwrap()}}}, "seq": 1}).to_string();
        let prompt = json!({"in": {"id": "turn/start:3", "method": "turn/start"}, "seq": 2}).to_string();
        let started = json!({"out": {"method": "turn/started", "params": {"turn": {"id": "u1"}}}, "seq": 3}).to_string();
        let done = json!({"out": {"method": "turn/completed", "params": {"turn": {"id": "u1", "status": "completed"}}}, "seq": 4}).to_string();
        codex.keep(&[RingRecord { seq: 1, kind: "out", text: &start }]).unwrap();
        codex.keep(&[RingRecord { seq: 2, kind: "in", text: &prompt }]).unwrap();
        codex.keep(&[RingRecord { seq: 3, kind: "out", text: &started }]).unwrap();
        std::fs::write(&rollout, "{\"type\":\"event_msg\",\"payload\":{\"type\":\"task_started\",\"turn_id\":\"u1\"}}\n").unwrap();
        let (mid_recs, mid_meta) = codex.chat_snapshot();
        assert_eq!(mid_meta["logPath"], rollout.to_str().unwrap());
        assert_eq!(mid_meta["logEnd"], 0);
        assert_eq!(mid_recs.len(), 2);
        // Append task_complete before turn/completed -> pruned immediately, logEnd at EOF.
        let mut f = std::fs::OpenOptions::new().append(true).open(&rollout).unwrap();
        std::io::Write::write_all(&mut f, b"{\"type\":\"event_msg\",\"payload\":{\"type\":\"task_complete\",\"turn_id\":\"u1\"}}\n").unwrap();
        codex.keep(&[RingRecord { seq: 4, kind: "out", text: &done }]).unwrap();
        let (end_recs, end_meta) = codex.chat_snapshot();
        assert!(end_recs.is_empty());
        assert_eq!(end_meta["logEnd"], std::fs::metadata(&rollout).unwrap().len());
        std::fs::remove_dir_all(cdir).unwrap();

        // agy: logless ring holds active turn (ignoring superseded cancel) and prunes when finished.
        let adir = temp_dir("ring-agy");
        let mut agy = RingStore::open(&adir, None, 0, "agy".into(), "run-a".into()).unwrap();
        let p1 = json!({"in": {"id": "session/prompt:1", "method": "session/prompt"}, "seq": 1}).to_string();
        let p2 = json!({"in": {"id": "session/prompt:2", "method": "session/prompt"}, "seq": 2}).to_string();
        let c1 = json!({"out": {"id": "session/prompt:1", "result": {"stopReason": "cancelled"}}, "seq": 3}).to_string();
        let d2 = json!({"out": {"id": "session/prompt:2", "result": {"stopReason": "end_turn"}}, "seq": 4}).to_string();
        agy.keep(&[RingRecord { seq: 1, kind: "in", text: &p1 }]).unwrap();
        agy.keep(&[RingRecord { seq: 2, kind: "in", text: &p2 }]).unwrap();
        agy.keep(&[RingRecord { seq: 3, kind: "out", text: &c1 }]).unwrap();
        let (live_recs, live_meta) = agy.chat_snapshot();
        assert_eq!(live_meta["state"], "running");
        assert_eq!(live_recs.len(), 3);
        agy.keep(&[RingRecord { seq: 4, kind: "out", text: &d2 }]).unwrap();
        let (done_recs, done_meta) = agy.chat_snapshot();
        assert_eq!(done_meta["state"], "idle");
        assert!(done_recs.is_empty());
        // S5C-09: cold attach (from 0) replays handshake + last finished turn.
        let cold = replay_vec(&mut agy, 0);
        assert!(cold.iter().any(|v| v["seq"] == 4));
        std::fs::remove_dir_all(adir).unwrap();

        // S5C-05: rollout ahead of turn/started still bounds logEnd before turn 2.
        let rdir = temp_dir("ring-ahead");
        let rlog = rdir.join("rollout.jsonl");
        std::fs::write(&rlog, "{\"type\":\"event_msg\",\"payload\":{\"type\":\"task_complete\",\"turn_id\":\"u1\"}}\n").unwrap();
        let before_t2 = std::fs::metadata(&rlog).unwrap().len();
        let mut ahead = RingStore::open(&rdir, Some(rlog.clone()), 0, "codex".into(), "run-r".into()).unwrap();
        let t2 = json!({"in": {"id": "turn/start:4", "method": "turn/start"}, "seq": 5}).to_string();
        ahead.keep(&[RingRecord { seq: 5, kind: "in", text: &t2 }]).unwrap();
        let mut rf = std::fs::OpenOptions::new().append(true).open(&rlog).unwrap();
        std::io::Write::write_all(&mut rf, b"{\"type\":\"event_msg\",\"payload\":{\"type\":\"task_started\",\"turn_id\":\"u2\"}}\n{\"type\":\"event_msg\",\"payload\":{\"type\":\"user_message\",\"message\":\"turn two\"}}\n").unwrap();
        let (_recs, meta) = ahead.chat_snapshot();
        assert_eq!(meta["logEnd"], before_t2);
        std::fs::remove_dir_all(rdir).unwrap();

        // S5C-08: failed agy startup error stays in handshake and unstarted snapshot.
        let udir = temp_dir("ring-unstarted");
        let mut unstarted = RingStore::open(&udir, None, 0, "agy".into(), "run-u".into()).unwrap();
        let err = json!({"out": {"id": "session/new:2", "error": {"code": -32000, "message": "auth_required"}}, "seq": 2}).to_string();
        unstarted.keep(&[RingRecord { seq: 2, kind: "out", text: &err }]).unwrap();
        let (snap_recs, snap_meta) = unstarted.chat_snapshot();
        assert_eq!(snap_meta["state"], "unstarted");
        assert!(snap_recs.iter().any(|r| r.contains("auth_required")));
        assert!(replay_vec(&mut unstarted, 0).iter().any(|v| v["seq"] == 2));
        std::fs::remove_dir_all(udir).unwrap();
    }

    #[test]
    fn claude_background_task_completion_between_turns_replaces_stale_turn_on_cold_attach() {
        let dir = temp_dir("claude-bg-between-turns");
        let log = dir.join("claude.jsonl");
        let mut store = RingStore::open(&dir, Some(log.clone()), 0, "claude".into(), "run-1".into()).unwrap();

        // Startup + Turn 1 starts a background command and finishes while it is still running.
        keep_one(&mut store, 1, "note", &json!({"type": "run", "harness": "claude"}));
        keep_one(&mut store, 2, "out", &json!({"type": "control_response", "response": {"subtype": "success", "request_id": "romacs-init-1"}}));
        keep_one(&mut store, 3, "in", &json!({"type": "user", "uuid": "u-1", "message": {"role": "user", "content": "review"}}));
        keep_one(&mut store, 4, "out", &json!({"type": "system", "subtype": "init", "session_id": "s1", "model": "claude-opus-5-5"}));
        keep_one(&mut store, 5, "out", &json!({"type": "system", "subtype": "task_started", "task_id": "b1", "tool_use_id": "t1", "description": "find", "task_type": "local_bash"}));
        keep_one(&mut store, 6, "out", &json!({"type": "system", "subtype": "task_updated", "task_id": "b1", "patch": {"is_backgrounded": true}}));
        keep_one(&mut store, 7, "out", &json!({"type": "assistant", "uuid": "a-1", "message": {"id": "m1"}}));
        keep_one(&mut store, 8, "out", &json!({"type": "result", "subtype": "success", "result": "Turn 1 reply"}));
        append_log(&log, &json!({"type": "user", "uuid": "u-1"}));
        append_log(&log, &json!({"type": "assistant", "uuid": "a-1"}));
        let (snap1, _) = store.chat_snapshot();
        assert!(snap1.is_empty());

        // Between turns (idle): background command finishes, then Claude starts unsolicited Turn 2.
        keep_one(&mut store, 9, "out", &json!({"type": "system", "subtype": "task_updated", "task_id": "b1", "patch": {"status": "completed", "end_time": 1}}));
        keep_one(&mut store, 10, "out", &json!({"type": "system", "subtype": "task_notification", "task_id": "b1", "tool_use_id": "t1", "status": "completed", "summary": "done"}));
        keep_one(&mut store, 11, "out", &json!({"type": "system", "subtype": "background_tasks_changed", "tasks": []}));
        assert_eq!(store.status.state, HostState::Idle);

        keep_one(&mut store, 12, "out", &json!({"type": "system", "subtype": "init", "session_id": "s1", "model": "claude-opus-5-5"}));
        assert_eq!(store.status.state, HostState::Running);
        assert_eq!(read_status(&dir)["state"], "running");
        keep_one(&mut store, 13, "out", &json!({"type": "assistant", "uuid": "a-2", "message": {"id": "m2"}}));
        let (mid_snap, mid_meta) = store.chat_snapshot();
        assert_eq!(mid_meta["state"], "running");
        assert!(mid_snap.iter().any(|r| r.contains("\"a-2\"")));

        keep_one(&mut store, 14, "out", &json!({"type": "result", "subtype": "success", "result": "[quiet] done"}));
        assert_eq!(store.status.state, HostState::Idle);
        assert_eq!(store.status.turns, 2);
        assert_eq!(store.status.done_seq, 14);

        // Once Turn 2 flushes to the harness log, chat_snapshot prunes Turn 2 cleanly.
        append_log(&log, &json!({"type": "user", "uuid": "u-bg-2"}));
        append_log(&log, &json!({"type": "assistant", "uuid": "a-2"}));
        let (snap2, meta2) = store.chat_snapshot();
        assert!(snap2.is_empty());
        assert_eq!(meta2["logEnd"], log_size(Some(&log)));

        // Cold attach (from 0) must replay Turn 2 (NOT stale Turn 1 with task_started b1).
        let cold = replay_vec(&mut store, 0);
        let cold_seqs: Vec<u64> = cold.iter().filter_map(|v| v["seq"].as_u64()).collect();
        assert!(!cold_seqs.contains(&5), "stale Turn 1 task_started must not replay: {cold_seqs:?}");
        assert!(!cold_seqs.contains(&7), "stale Turn 1 assistant must not replay: {cold_seqs:?}");
        assert!(cold_seqs.contains(&13), "Turn 2 assistant must replay: {cold_seqs:?}");
        assert_eq!(cold_seqs.last(), Some(&14), "Turn 2 result must be the last replayed record: {cold_seqs:?}");

        // Reconnect from seq 9 replays the completion notices and Turn 2 without gap.
        let reconnect_seqs: Vec<u64> = replay_vec(&mut store, 9).iter().filter_map(|v| v["seq"].as_u64()).collect();
        assert_eq!(reconnect_seqs, vec![9, 10, 12, 13, 14]);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn claude_idle_task_completion_before_next_turn_is_preserved_on_cold_attach() {
        let dir = temp_dir("claude-idle-task-end");
        let log = dir.join("claude.jsonl");
        let mut store = RingStore::open(&dir, Some(log.clone()), 0, "claude".into(), "run-1".into()).unwrap();

        keep_one(&mut store, 1, "note", &json!({"type": "run", "harness": "claude"}));
        keep_one(&mut store, 2, "in", &json!({"type": "user", "uuid": "u-1"}));
        keep_one(&mut store, 3, "out", &json!({"type": "system", "subtype": "init", "session_id": "s1"}));
        keep_one(&mut store, 4, "out", &json!({"type": "system", "subtype": "task_started", "task_id": "b1", "tool_use_id": "t1", "task_type": "local_bash", "is_backgrounded": true}));
        keep_one(&mut store, 5, "out", &json!({"type": "assistant", "uuid": "a-1"}));
        keep_one(&mut store, 6, "out", &json!({"type": "result", "subtype": "success"}));
        append_log(&log, &json!({"type": "user", "uuid": "u-1"}));
        append_log(&log, &json!({"type": "assistant", "uuid": "a-1"}));
        let _ = store.chat_snapshot();

        // Task ends while idle with no follow-up turn yet (e.g., killed or restart mid-gap).
        keep_one(&mut store, 7, "out", &json!({"type": "system", "subtype": "task_updated", "task_id": "b1", "patch": {"status": "completed", "end_time": 1}}));
        keep_one(&mut store, 8, "out", &json!({"type": "system", "subtype": "task_notification", "task_id": "b1", "tool_use_id": "t1", "status": "completed"}));
        assert_eq!(store.status.state, HostState::Idle);

        let cold_seqs: Vec<u64> = replay_vec(&mut store, 0).iter().filter_map(|v| v["seq"].as_u64()).collect();
        assert!(cold_seqs.contains(&4), "Turn 1 task_started present: {cold_seqs:?}");
        assert!(cold_seqs.contains(&7) && cold_seqs.contains(&8), "idle task completion notices must replay with Turn 1: {cold_seqs:?}");

        let rec_seqs: Vec<u64> = replay_vec(&mut store, 7).iter().filter_map(|v| v["seq"].as_u64()).collect();
        assert_eq!(rec_seqs, vec![7, 8]);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn claude_unsolicited_turn_followed_by_active_turn_does_not_resurrect_earlier_task() {
        let dir = temp_dir("claude-unsolicited-then-active");
        let log = dir.join("claude.jsonl");
        let mut store = RingStore::open(&dir, Some(log.clone()), 0, "claude".into(), "run-1".into()).unwrap();

        keep_one(&mut store, 1, "note", &json!({"type": "run", "harness": "claude"}));
        keep_one(&mut store, 2, "in", &json!({"type": "user", "uuid": "u-14"}));
        keep_one(&mut store, 3, "out", &json!({"type": "system", "subtype": "init", "session_id": "s1"}));
        keep_one(&mut store, 4, "out", &json!({"type": "system", "subtype": "task_started", "task_id": "b14", "tool_use_id": "t14", "is_backgrounded": true}));
        keep_one(&mut store, 5, "out", &json!({"type": "assistant", "uuid": "a-14"}));
        keep_one(&mut store, 6, "out", &json!({"type": "result", "subtype": "success"}));
        append_log(&log, &json!({"type": "user", "uuid": "u-14"}));
        append_log(&log, &json!({"type": "assistant", "uuid": "a-14"}));

        // Unsolicited turn completes b14.
        keep_one(&mut store, 7, "out", &json!({"type": "system", "subtype": "task_updated", "task_id": "b14", "patch": {"status": "completed", "end_time": 1}}));
        keep_one(&mut store, 8, "out", &json!({"type": "system", "subtype": "task_notification", "task_id": "b14", "tool_use_id": "t14", "status": "completed"}));
        keep_one(&mut store, 9, "out", &json!({"type": "system", "subtype": "init", "session_id": "s1"}));
        keep_one(&mut store, 10, "out", &json!({"type": "assistant", "uuid": "a-14b"}));
        keep_one(&mut store, 11, "out", &json!({"type": "result", "subtype": "success"}));
        append_log(&log, &json!({"type": "user", "uuid": "u-14b"}));
        append_log(&log, &json!({"type": "assistant", "uuid": "a-14b"}));

        // Next user turn starts and is still running when Romacs restarts (cold attach).
        keep_one(&mut store, 12, "in", &json!({"type": "user", "uuid": "u-17"}));
        keep_one(&mut store, 13, "out", &json!({"type": "assistant", "uuid": "a-17"}));

        let cold_seqs: Vec<u64> = replay_vec(&mut store, 0).iter().filter_map(|v| v["seq"].as_u64()).collect();
        assert!(!cold_seqs.contains(&4), "Turn 14 task_started must not be resurrected: {cold_seqs:?}");
        assert!(cold_seqs.contains(&11), "Turn 14b result must be last_finished: {cold_seqs:?}");
        assert!(cold_seqs.contains(&12) && cold_seqs.contains(&13), "active Turn 17 must replay: {cold_seqs:?}");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn claude_resumed_session_keeps_initial_init_in_handshake_and_tracks_later_unsolicited_turn() {
        let dir = temp_dir("claude-resumed-init");
        // Prior run completed 2 turns before this host started.
        std::fs::write(dir.join("status.json"), json!({"seq": 50, "seqReserved": 4096, "doneSeq": 50, "turns": 2}).to_string()).unwrap();
        let mut store = RingStore::open(&dir, None, 0, "claude".into(), "run-2".into()).unwrap();
        assert_eq!(store.status.turns, 2);

        // First system/init of the resumed run belongs in handshake and transitions Starting -> Idle.
        keep_one(&mut store, 4097, "out", &json!({"type": "system", "subtype": "init", "session_id": "s1", "model": "claude-opus-5-5"}));
        assert_eq!(store.status.state, HostState::Idle);
        let hs_seqs: Vec<u64> = replay_vec(&mut store, 0).iter().filter_map(|v| v["seq"].as_u64()).collect();
        assert_eq!(hs_seqs, vec![4097]);

        // Later unsolicited system/init starts a turn and does not duplicate handshake.
        keep_one(&mut store, 4098, "out", &json!({"type": "system", "subtype": "init", "session_id": "s1", "model": "claude-opus-5-5"}));
        assert_eq!(store.status.state, HostState::Running);
        keep_one(&mut store, 4099, "out", &json!({"type": "result", "subtype": "success"}));
        assert_eq!(store.status.state, HostState::Idle);
        assert_eq!(store.status.turns, 3);
        let after_seqs: Vec<u64> = replay_vec(&mut store, 0).iter().filter_map(|v| v["seq"].as_u64()).collect();
        assert_eq!(after_seqs, vec![4097, 4098, 4099]);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_run_s_policy_note_outlives_the_turn_it_was_held_in() {
        // A run launched under `allow`; an editor that asks holds it in
        // turn 1, once.  Turns 1 and 2 are pruned; a cold attach in turn 3
        // still folds the hold before turn 3's request, and a warm one past
        // it does not fold it again.
        let dir = temp_dir("ring-policy");
        let mut ring = RingStore::open(&dir, None, 0, "agy".into(), "run-p".into()).unwrap();
        let prompt = |n: u64| json!({"id": format!("session/prompt:{n}"), "method": "session/prompt"});
        let ended = |n: u64| json!({"id": format!("session/prompt:{n}"), "result": {"stopReason": "end_turn"}});
        keep_one(&mut ring, 1, "note", &json!({"type": "run", "approval": "allow"}));
        keep_one(&mut ring, 2, "in", &prompt(1));
        keep_one(&mut ring, 3, "note", &json!({"type": "policy", "approval": "ask"}));
        keep_one(&mut ring, 4, "out", &ended(1));
        keep_one(&mut ring, 5, "in", &prompt(2));
        keep_one(&mut ring, 6, "out", &ended(2));
        keep_one(&mut ring, 7, "in", &prompt(3));
        let cold: Vec<u64> = replay_vec(&mut ring, 0).iter().filter_map(|v| v["seq"].as_u64()).collect();
        assert!(!cold.contains(&2), "turn 1 is pruned: {cold:?}");
        assert_eq!(cold.first(), Some(&1));
        assert!(cold.contains(&3), "the hold is folded: {cold:?}");
        assert!(cold.iter().position(|s| *s == 3) < cold.iter().position(|s| *s == 7));
        let warm: Vec<u64> = replay_vec(&mut ring, 5).iter().filter_map(|v| v["seq"].as_u64()).collect();
        assert!(!warm.contains(&3), "{warm:?}");
        std::fs::remove_dir_all(dir).unwrap();
    }
}
