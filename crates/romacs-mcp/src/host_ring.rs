//! Memory-only live ring and atomic `status.json` for `romacs-agent-host --ring`.
//!
//! Keeps only what the harness log may lack yet: the run's handshake, the
//! previous completed turn (covering a late log flush), the current turn since
//! `turnLog`, and unanswered asks. On overflow past `cap`, the ring drops the
//! current turn and marks one gap so an opening chat re-reads `[turnLog, EOF)`
//! from the harness log. Nothing of the ring is written to disk; only
//! `status.json` is written atomically on state/turn transitions and
//! sequence-reservation advances.

use serde_json::{Value as Json, json};
use std::collections::BTreeMap;
use std::fs::File;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};

/// Default memory cap for the current turn's buffered records (64 MiB).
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

pub struct RingStore {
    dir: PathBuf,
    log_path: Option<PathBuf>,
    cap: usize,
    state: HostState,
    seq: u64,
    seq_reserved: u64,
    turn_seq: Option<u64>,
    turn_log: Option<u64>,
    done_seq: u64,
    failed: Option<String>,
    exit_code: Option<i32>,
    handshake: Vec<RingEntry>,
    prev_turn: Vec<RingEntry>,
    turn: Vec<RingEntry>,
    turn_bytes: usize,
    turn_gap: bool,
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
        let store = Self {
            dir: dir.to_path_buf(),
            log_path,
            cap: cap.max(1),
            state: HostState::Starting,
            seq: base,
            seq_reserved: base.saturating_add(SEQ_RESERVE),
            turn_seq: None,
            turn_log: None,
            done_seq: 0,
            failed: None,
            exit_code: None,
            handshake: Vec::new(),
            prev_turn: Vec::new(),
            turn: Vec::new(),
            turn_bytes: 0,
            turn_gap: false,
            asks: Vec::new(),
        };
        store.write_status()?;
        Ok(store)
    }

    pub const fn last_numbered(&self) -> u64 {
        self.seq
    }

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
            self.write_status()?;
        }
        Ok(())
    }

    pub fn ack_json(&self, id: u64, harness: bool) -> Json {
        let mut ack = json!({
            "attached": id,
            "ring": true,
            "state": self.state.as_str(),
            "seq": self.seq,
            "turnSeq": self.turn_seq,
            "turnLog": self.turn_log,
            "doneSeq": self.done_seq,
            "gap": self.turn_gap,
        });
        if !harness {
            ack["notesOnly"] = json!(true);
        }
        ack
    }

    pub fn chat_snapshot(&self) -> (Vec<String>, Json) {
        let mut merged = BTreeMap::new();
        for entry in &self.prev_turn {
            merged.insert(entry.seq, entry.text.clone());
        }
        for entry in &self.turn {
            merged.insert(entry.seq, entry.text.clone());
        }
        for (_, entry) in &self.asks {
            merged.entry(entry.seq).or_insert_with(|| entry.text.clone());
        }
        let meta = json!({
            "ring": true,
            "state": self.state.as_str(),
            "seq": self.seq,
            "turnSeq": self.turn_seq,
            "turnLog": self.turn_log,
            "doneSeq": self.done_seq,
            "gap": self.turn_gap,
        });
        (merged.into_values().collect(), meta)
    }

    pub fn replay(&self, from: u64, mut each: impl FnMut(&str) -> bool) -> bool {
        let gap = self.needs_gap(from);
        if gap {
            let line = json!({
                "gap": self.turn_seq.unwrap_or(self.seq),
                "turnLog": self.turn_log,
            })
            .to_string();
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
        if !self.turn_gap {
            for entry in &self.turn {
                if from == 0 || entry.seq >= from {
                    merged.insert(entry.seq, entry.text.as_str());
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
        if from == 0 {
            return self.turn_gap;
        }
        if from >= self.seq {
            return false;
        }
        if self.turn_gap {
            return true;
        }
        self.done_seq > from
    }

    fn apply(&mut self, rec: &RingRecord<'_>) -> bool {
        match rec.kind {
            "note" => self.apply_note(rec),
            "in" => self.apply_in(rec),
            "written" => {
                if self.turn_seq.is_some() {
                    self.push_turn(rec);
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
                self.log_path = Some(PathBuf::from(path));
                return false;
            }
        }
        if self.turn_seq.is_some() {
            self.push_turn(rec);
        }
        false
    }

    fn apply_in(&mut self, rec: &RingRecord<'_>) -> bool {
        let mut dirty = false;
        if let Some(payload) = parse_field(rec.text, "in") {
            if let Some(id) = answer_id(&payload) {
                dirty |= self.resolve_ask(&id);
            }
            if self.turn_seq.is_none() && is_input_turn_start(&payload) {
                self.begin_turn(rec.seq);
                dirty = true;
            }
        }
        if self.turn_seq.is_some() {
            self.push_turn(rec);
        } else {
            self.push_handshake(rec);
        }
        dirty
    }

    fn apply_out(&mut self, rec: &RingRecord<'_>) -> bool {
        if !out_needs_parse(rec.text, self.turn_seq.is_none()) {
            if self.turn_seq.is_some() {
                self.push_turn(rec);
            }
            return false;
        }
        let Some(payload) = parse_field(rec.text, "out") else {
            if self.turn_seq.is_some() {
                self.push_turn(rec);
            }
            return false;
        };
        self.apply_out_payload(rec, &payload)
    }

    fn apply_out_payload(&mut self, rec: &RingRecord<'_>, payload: &Json) -> bool {
        let mut dirty = false;
        let kind = payload.get("type").and_then(Json::as_str);
        let method = payload.get("method").and_then(Json::as_str);
        if is_turn_end(kind, method, payload, self.turn_seq.is_some()) {
            self.finish_turn(rec, payload);
            return true;
        }
        if method == Some("turn/started") && self.turn_seq.is_none() {
            self.begin_turn(rec.seq);
            dirty = true;
        }
        if let Some(id) = ask_id(kind, payload) {
            self.record_ask(id, rec);
            dirty = true;
        }
        if is_handshake_out(kind, method, payload, self.turn_seq.is_none()) {
            self.push_handshake(rec);
            if self.state == HostState::Starting {
                self.state = HostState::Idle;
                dirty = true;
            }
            return dirty;
        }
        if self.turn_seq.is_some() {
            self.push_turn(rec);
        }
        dirty
    }

    fn apply_exit(&mut self, rec: &RingRecord<'_>) -> bool {
        let code = parse_field(rec.text, "exit")
            .and_then(|v| v.as_i64())
            .and_then(|c| i32::try_from(c).ok());
        self.exit_code = code;
        self.state = HostState::Exited;
        self.prev_turn.clear();
        self.clear_turn();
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
        self.clear_turn();
        self.turn_seq = Some(seq);
        self.turn_log = Some(log_size(self.log_path.as_deref()));
        self.failed = None;
        self.state = if self.asks.is_empty() { HostState::Running } else { HostState::Ask };
    }

    fn finish_turn(&mut self, rec: &RingRecord<'_>, payload: &Json) {
        self.done_seq = rec.seq;
        if let Some(reason) = result_error(payload) {
            self.failed = Some(reason);
        }
        self.push_turn(rec);
        self.prev_turn = if self.turn_gap { Vec::new() } else { std::mem::take(&mut self.turn) };
        self.clear_turn();
        self.state = if self.asks.is_empty() { HostState::Idle } else { HostState::Ask };
    }

    fn clear_turn(&mut self) {
        self.turn.clear();
        self.turn_bytes = 0;
        self.turn_gap = false;
        self.turn_seq = None;
        self.turn_log = None;
    }

    fn push_handshake(&mut self, rec: &RingRecord<'_>) {
        if self.handshake.len() < HANDSHAKE_CAP {
            self.handshake.push(RingEntry { seq: rec.seq, text: rec.text.to_owned() });
        }
    }

    fn push_turn(&mut self, rec: &RingRecord<'_>) {
        if self.turn_gap {
            return;
        }
        let len = rec.text.len();
        if self.turn_bytes.saturating_add(len) > self.cap {
            self.turn.clear();
            self.turn_bytes = 0;
            self.turn_gap = true;
            return;
        }
        self.turn_bytes += len;
        self.turn.push(RingEntry { seq: rec.seq, text: rec.text.to_owned() });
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
            self.state = if self.turn_seq.is_some() { HostState::Running } else { HostState::Idle };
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
            "turnSeq": self.turn_seq,
            "turnLog": self.turn_log,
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

fn initial_seq(dir: &Path, floor: u64) -> u64 {
    let status = read_status_seq(&dir.join("status.json"));
    let romacs = last_seq_file(&dir.join("romacs.jsonl"));
    let journal = last_seq_file(&dir.join("journal.jsonl"));
    floor.max(status).max(romacs).max(journal)
}

fn read_status_seq(path: &Path) -> u64 {
    let Ok(text) = std::fs::read_to_string(path) else { return 0 };
    let Ok(val) = serde_json::from_str::<Json>(&text) else { return 0 };
    let seq = val.get("seq").and_then(Json::as_u64).unwrap_or(0);
    let reserved = val.get("seqReserved").and_then(Json::as_u64).unwrap_or(0);
    seq.max(reserved)
}

fn last_seq_file(path: &Path) -> u64 {
    let Ok(file) = File::open(path) else { return 0 };
    BufReader::new(file)
        .lines()
        .map_while(Result::ok)
        .filter_map(|line| serde_json::from_str::<Json>(&line).ok()?.get("seq")?.as_u64())
        .last()
        .unwrap_or(0)
}

fn parse_field(text: &str, field: &str) -> Option<Json> {
    let mut record = serde_json::from_str::<Json>(text).ok()?;
    record.as_object_mut()?.remove(field)
}

fn out_needs_parse(text: &str, idle: bool) -> bool {
    text.contains("\"type\":\"system\"")
        || text.contains("\"type\":\"control_request\"")
        || text.contains("\"type\":\"control_response\"")
        || text.contains("\"type\":\"result\"")
        || text.contains("\"method\":\"turn/")
        || text.contains("\"method\":\"thread/")
        || text.contains("\"stopReason\"")
        || text.contains("\"requestPermission\"")
        || text.contains("\"approval\"")
        || (idle && text.contains("\"id\":"))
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
    if !idle {
        return false;
    }
    kind == Some("control_response")
        || method == Some("thread/started")
        || (payload.get("id").is_some() && (payload.get("result").is_some() || payload.get("error").is_some()))
}

fn ask_id(kind: Option<&str>, payload: &Json) -> Option<String> {
    if kind == Some("control_request") {
        return payload.get("request_id").and_then(Json::as_str).map(ToOwned::to_owned);
    }
    if payload.get("method").is_some() {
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

    fn replay_vec(store: &RingStore, from: u64) -> Vec<Json> {
        let mut out = Vec::new();
        assert!(store.replay(from, |line| {
            out.push(serde_json::from_str(line).unwrap());
            true
        }));
        out
    }

    #[test]
    fn ring_tracks_handshake_turn_asks_and_clears_on_turn_end() {
        let dir = temp_dir("lifecycle");
        let log = dir.join("claude.jsonl");
        std::fs::write(&log, "0123456789\n").unwrap();
        let mut store = RingStore::open(&dir, Some(log.clone()), DEFAULT_RING_CAP, 0).unwrap();

        keep_one(&mut store, 1, "note", &json!({"type": "run", "harness": "claude"}));
        keep_one(&mut store, 2, "out", &json!({"type": "system", "subtype": "init", "session_id": "s1"}));
        assert_eq!(store.state, HostState::Idle);
        assert_eq!(store.handshake.len(), 2);

        keep_one(&mut store, 3, "in", &json!({"type": "user", "message": {"role": "user", "content": "hi"}}));
        assert_eq!(store.state, HostState::Running);
        assert_eq!(store.turn_seq, Some(3));
        assert_eq!(store.turn_log, Some(11));

        keep_one(&mut store, 4, "out", &json!({"type": "stream_event", "event": {"type": "content_block_delta"}}));
        keep_one(&mut store, 5, "out", &json!({"type": "control_request", "request_id": "r1", "request": {"subtype": "can_use_tool"}}));
        assert_eq!(store.state, HostState::Ask);
        assert_eq!(store.asks.len(), 1);

        let (snap, meta) = store.chat_snapshot();
        assert_eq!(snap.len(), 3);
        assert_eq!(meta["state"], "ask");
        assert_eq!(meta["turnSeq"], 3);
        assert_eq!(meta["turnLog"], 11);
        assert_eq!(meta["gap"], false);

        let status_ask: Json = serde_json::from_str(&std::fs::read_to_string(dir.join("status.json")).unwrap()).unwrap();
        assert_eq!(status_ask["attention"], 1);
        assert!(status_ask["asksBytes"].as_u64().unwrap() > 0);

        // Answering the ask restores Running state.
        keep_one(&mut store, 6, "in", &json!({"type": "control_response", "response": {"request_id": "r1", "subtype": "success"}}));
        assert_eq!(store.state, HostState::Running);
        assert!(store.asks.is_empty());

        // Turn end moves the completed turn into prev_turn so a late log flush is still covered.
        keep_one(&mut store, 7, "out", &json!({"type": "result", "subtype": "success"}));
        assert_eq!(store.state, HostState::Idle);
        assert_eq!(store.done_seq, 7);
        assert!(store.turn.is_empty());
        assert_eq!(store.prev_turn.len(), 5);
        assert_eq!(store.turn_seq, None);
        assert_eq!(store.turn_log, None);
        let (idle_snap, _) = store.chat_snapshot();
        assert_eq!(idle_snap.len(), 5);

        // Starting a second turn keeps prev_turn in chat_snapshot until the second turn finishes.
        keep_one(&mut store, 8, "in", &json!({"type": "user", "message": {"role": "user", "content": "second"}}));
        let (both_snap, _) = store.chat_snapshot();
        assert_eq!(both_snap.len(), 6);
        keep_one(&mut store, 9, "out", &json!({"type": "result", "subtype": "success"}));
        assert_eq!(store.prev_turn.len(), 2);

        // Cold attach gets handshake only when idle.
        let cold = replay_vec(&store, 0);
        assert_eq!(cold.len(), 2);
        assert_eq!(cold[0]["seq"], 1);
        assert_eq!(cold[1]["seq"], 2);

        // Reconnect from mid-completed-turn gets a gap.
        let reconnect = replay_vec(&store, 4);
        assert_eq!(reconnect.len(), 1);
        assert_eq!(reconnect[0]["gap"], 9);

        // Zero journal.jsonl written to disk.
        assert!(!dir.join("journal.jsonl").exists());
        let status: Json = serde_json::from_str(&std::fs::read_to_string(dir.join("status.json")).unwrap()).unwrap();
        assert_eq!(status["state"], "idle");
        assert_eq!(status["doneSeq"], 9);
        assert_eq!(status["asksBytes"], 0);
        assert_eq!(status["seqReserved"], SEQ_RESERVE);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn overflow_drops_turn_marks_one_gap_and_keeps_handshake_and_asks() {
        let dir = temp_dir("overflow");
        let log = dir.join("claude.jsonl");
        std::fs::write(&log, "abcdef").unwrap();
        let mut store = RingStore::open(&dir, Some(log), 256, 0).unwrap();

        keep_one(&mut store, 1, "note", &json!({"type": "run"}));
        keep_one(&mut store, 2, "out", &json!({"type": "system", "subtype": "init"}));
        keep_one(&mut store, 3, "in", &json!({"type": "user", "message": {"role": "user", "content": "go"}}));
        keep_one(&mut store, 4, "out", &json!({"type": "control_request", "request_id": "ask-1"}));
        // Push a record exceeding the 256-byte cap.
        keep_one(&mut store, 5, "out", &json!({"type": "assistant", "text": "x".repeat(400)}));

        assert!(store.turn_gap);
        assert!(store.turn.is_empty());
        assert_eq!(store.handshake.len(), 2);
        assert_eq!(store.asks.len(), 1);

        let (snap, meta) = store.chat_snapshot();
        assert_eq!(meta["gap"], true);
        assert_eq!(meta["turnLog"], 6);
        // Unanswered ask survives overflow.
        assert_eq!(snap.len(), 1);
        assert_eq!(serde_json::from_str::<Json>(&snap[0]).unwrap()["seq"], 4);

        let replayed = replay_vec(&store, 0);
        // Gap + handshake(1, 2) + unanswered ask(4).
        assert_eq!(replayed[0]["gap"], 3);
        assert_eq!(replayed[0]["turnLog"], 6);
        let seqs: Vec<u64> = replayed[1..].iter().filter_map(|v| v["seq"].as_u64()).collect();
        assert_eq!(seqs, vec![1, 2, 4]);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn seq_reserved_advances_and_prevents_reuse_across_runs() {
        let dir = temp_dir("seq-reserve");
        let mut store = RingStore::open(&dir, None, DEFAULT_RING_CAP, 0).unwrap();
        assert_eq!(store.last_numbered(), 0);
        keep_one(&mut store, 5, "out", &json!({"type": "assistant"}));
        drop(store);

        // Next host starts at seqReserved (4096), never below 5.
        let mut next = RingStore::open(&dir, None, DEFAULT_RING_CAP, 0).unwrap();
        assert_eq!(next.last_numbered(), SEQ_RESERVE);
        // Crossing seqReserved advances it by another SEQ_RESERVE.
        keep_one(&mut next, SEQ_RESERVE * 2, "out", &json!({"type": "assistant"}));
        let status: Json = serde_json::from_str(&std::fs::read_to_string(dir.join("status.json")).unwrap()).unwrap();
        assert_eq!(status["seqReserved"], SEQ_RESERVE * 3);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn steer_mid_turn_keeps_turn_log_and_exact_reconnect_has_no_gap() {
        let dir = temp_dir("steer-reconnect");
        let log = dir.join("claude.jsonl");
        std::fs::write(&log, "0123456789").unwrap();
        let mut store = RingStore::open(&dir, None, DEFAULT_RING_CAP, 100).unwrap();
        assert_eq!(store.last_numbered(), 100);
        // Log path supplied later via note.
        keep_one(&mut store, 101, "note", &json!({"type": "log", "path": log.to_str().unwrap()}));
        keep_one(&mut store, 102, "in", &json!({"type": "user", "message": {"role": "user", "content": "first"}}));
        assert_eq!(store.turn_seq, Some(102));
        assert_eq!(store.turn_log, Some(10));
        // Grow log file mid-turn; a steer must not advance turnLog or turnSeq.
        std::fs::write(&log, "0123456789abcdef").unwrap();
        keep_one(&mut store, 103, "in", &json!({"type": "user", "message": {"role": "user", "content": "steer"}}));
        assert_eq!(store.turn_seq, Some(102));
        assert_eq!(store.turn_log, Some(10));
        // Reconnect from seq 103 gets seq 103 with no gap.
        let r = replay_vec(&store, 103);
        assert_eq!(r.len(), 1);
        assert_eq!(r[0]["seq"], 103);
        // After turn ends at 104, reconnect from 104 has no gap.
        keep_one(&mut store, 104, "out", &json!({"type": "result", "subtype": "success"}));
        assert!(replay_vec(&store, 104).is_empty());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn codex_and_agy_turn_boundaries_update_state() {
        let dir = temp_dir("multi-harness");
        let mut store = RingStore::open(&dir, None, DEFAULT_RING_CAP, 0).unwrap();
        keep_one(&mut store, 1, "out", &json!({"method": "turn/started"}));
        assert_eq!(store.state, HostState::Running);
        assert_eq!(store.turn_seq, Some(1));
        keep_one(&mut store, 2, "out", &json!({"method": "turn/completed"}));
        assert_eq!(store.state, HostState::Idle);
        assert_eq!(store.done_seq, 2);

        keep_one(&mut store, 3, "in", &json!({"jsonrpc": "2.0", "id": 1, "method": "session/prompt"}));
        assert_eq!(store.state, HostState::Running);
        assert_eq!(store.turn_seq, Some(3));
        keep_one(&mut store, 4, "out", &json!({"jsonrpc": "2.0", "id": 1, "result": {"stopReason": "end_turn"}}));
        assert_eq!(store.state, HostState::Idle);
        assert_eq!(store.done_seq, 4);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
