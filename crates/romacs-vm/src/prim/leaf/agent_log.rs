//! The harness logs a VM pages (`prims/agent_log.rs`): each transcript the
//! `romacs_agent_log` crate opened, under a fixnum handle that is also its
//! hole's token. The crate reads the files itself, a page at a time, never
//! past a fill's cap; a page's lines become Lisp strings only as it gives
//! them.
use super::*;
use romacs_agent_log::rows::{self, SessionRow, SincePlace};
use romacs_agent_log::transcripts::{self, ScannedTranscript, TranscriptHarness, TranscriptPlace};
use romacs_agent_log::{Budget, Direction, Error, Item, Log, Page, SeamKind, Transcript};
use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::os::unix::ffi::OsStringExt;
use std::path::PathBuf;

type Out = super::super::Out;
type Result<T> = std::result::Result<T, Fault>;

/// The transcripts open in a VM, by handle: this process's files, which an
/// image never holds. A restored or copied VM has none open, and a handle
/// its Lisp kept names none: its handles begin at the clock's microseconds
/// when it first opens one, past any an earlier VM gave.
#[derive(Default)]
pub(crate) struct AgentLogs {
    /// The last handle given, 0 before the first.
    last: i64,
    open: HashMap<i64, Transcript>,
}

/// The crate's ERROR as Lisp's `error`.
fn fault(error: &Error) -> Fault {
    match error {
        Error::NoHole(handle) => Fault::Error(format!("Agent log {handle} has nothing unread")),
        Error::Io(_, text) => Fault::Error(format!("Agent log: {text}")),
    }
}

/// Reading harness logs is an effect a world build does not perform.
fn gated() -> Result<()> {
    crate::host::agent_log_gate().map_err(|error| Fault::Error(format!("Agent log: {error}")))
}

impl Leaf<'_> {
    /// LOGS, a list of a file name or (FILE . END), as the crate's logs.
    fn agent_log_logs(&self, logs: Value) -> Result<Vec<Log>> {
        let entries = self.vm.list_values(logs).map_err(|_| Fault::Wrong("listp", logs))?;
        entries.into_iter().map(|entry| {
            let (file, end) = self.pair(entry).unwrap_or((entry, Value::NIL));
            let end = if end == Value::NIL { None } else {
                Some(end.as_integer().ok().and_then(|end| u64::try_from(end).ok()).ok_or(Fault::Wrong("natnump", end))?)
            };
            Ok(Log { path: PathBuf::from(OsString::from_vec(self.file_name_bytes(file)?)), end })
        }).collect()
    }

    /// Open LOGS: its handle, or nil when they hold no byte.
    pub(crate) fn agent_log_open(&mut self, logs: Value) -> Out {
        gated()?;
        let logs = self.agent_log_logs(logs)?;
        let handle = match self.vm.agent_logs.last {
            0 => crate::host::clock().duration_since(std::time::UNIX_EPOCH).map_or(0, |since| {
                i64::try_from(since.as_micros()).unwrap_or(0)
            }),
            last => last,
        } + 1;
        let value = Value::integer(handle).map_err(Fault::Error)?;
        let token = u64::try_from(handle).map_err(|_| Fault::Error("Agent log handles are spent".into()))?;
        match Transcript::open(&logs, token) {
            Ok((transcript, Some(_))) => {
                self.vm.agent_logs.last = handle;
                self.vm.agent_logs.open.insert(handle, transcript);
                Ok(value)
            }
            Ok((_, None)) => Ok(Value::NIL),
            Err(error) => Err(fault(&error)),
        }
    }

    /// Fill HANDLE's hole from DIRECTION by BUDGET, (LINES BYTES SCAN).
    pub(crate) fn agent_log_fill(&mut self, handle: i64, direction: Value, budget: [i64; 3]) -> Out {
        gated()?;
        let direction = match self.symbol_name_ref(direction)? {
            "up" => Direction::Up,
            "down" => Direction::Down,
            _ => return Err(Fault::Wrong("romacs-agent-log-direction-p", direction)),
        };
        let [lines, bytes, scan] = budget.map(|n| u64::try_from(n).unwrap_or(0));
        let budget = Budget { lines: usize::try_from(lines).unwrap_or(usize::MAX), bytes, scan };
        let token = u64::try_from(handle).unwrap_or(u64::MAX);
        let transcript = self.vm.agent_logs.open.get_mut(&handle).ok_or_else(|| fault(&Error::NoHole(token)))?;
        let page = transcript.fill(token, direction, budget).map_err(|error| fault(&error))?;
        self.agent_log_page(page)
    }

    /// Close HANDLE's transcript.
    pub(crate) fn agent_log_close(&mut self, handle: i64) {
        self.vm.agent_logs.open.remove(&handle);
    }

    /// PAGE as `romacs--harness-log-fill` gives it.
    fn agent_log_page(&mut self, page: Page) -> Out {
        let mut items = Vec::with_capacity(page.items.len());
        let mut more = false;
        for item in page.items {
            let (kind, segment, offset, last) = match item {
                Item::Hole(_) => {
                    more = true;
                    continue;
                }
                Item::Line(line) => ("line", line.segment, line.offset, self.string(&line.text)),
                Item::Seam(seam) => {
                    let kind = self.intern(if seam.kind == SeamKind::Earlier { "earlier" } else { "summarized" });
                    ("seam", seam.segment, seam.offset, kind)
                }
                Item::Large(large) => ("large", large.segment, large.offset, number(large.len)?),
            };
            let kind = self.intern(kind);
            items.push(self.vm.list_value(&[kind, number(segment as u64)?, number(offset)?, last]));
        }
        let items = self.vm.list_value(&items);
        let fields = [
            (":items", items),
            (":hole", flag(more)),
            (":writing", flag(page.writing)),
            (":scanned", number(page.scanned)?),
            (":unpaired", number(page.unpaired as u64)?),
            (":torn", number(page.torn as u64)?),
        ];
        let mut plist = Vec::with_capacity(fields.len() * 2);
        for (key, value) in fields {
            plist.push(self.intern(key));
            plist.push(value);
        }
        Ok(self.vm.list_value(&plist))
    }

    /// Parse ROOT as a filesystem path.
    fn agent_rows_root(&self, root: Value) -> Result<PathBuf> {
        Ok(PathBuf::from(OsString::from_vec(self.file_name_bytes(root)?)))
    }

    /// Parse an optional Lisp string.
    fn agent_rows_opt_str(&self, value: Value) -> Result<Option<String>> {
        if value == Value::NIL {
            return Ok(None);
        }
        Ok(Some(self.string_text(value)?))
    }

    /// Parse a Lisp list of ID strings into a `HashSet`.
    fn agent_rows_exclude(&self, value: Value) -> Result<HashSet<String>> {
        if value == Value::NIL {
            return Ok(HashSet::new());
        }
        let items = self.vm.list_values(value).map_err(|_| Fault::Wrong("listp", value))?;
        let mut set = HashSet::with_capacity(items.len());
        for item in items {
            set.insert(self.string_text(item)?);
        }
        Ok(set)
    }

    /// Encode one `SessionRow` as the 23-element list `romacs-agent-store--row-columns` expects.
    fn agent_row_value(&mut self, row: &SessionRow) -> Out {
        let opt_s = |s: &Option<String>, cx: &mut Self| s.as_deref().map_or(Value::NIL, |t| cx.string(t));
        let opt_f = |f: Option<f64>, cx: &mut Self| f.map_or(Value::NIL, |v| cx.float(v));
        let opt_i = |n: Option<i64>| -> Result<Value> {
            match n {
                Some(v) => Value::integer(v).map_err(Fault::Error),
                None => Ok(Value::NIL),
            }
        };
        let fields = [
            self.string(&row.id),
            self.string(&row.dir),
            self.string(&row.harness),
            self.string(&row.provider),
            opt_s(&row.model, self),
            opt_s(&row.title, self),
            opt_s(&row.cwd, self),
            opt_s(&row.parent, self),
            self.string(&row.state),
            opt_f(row.last_time, self),
            opt_f(row.cost, self),
            opt_i(row.input_seq)?,
            Value::integer(row.done_seq).map_err(Fault::Error)?,
            opt_i(row.seen_seq)?,
            opt_i(row.settled_seq)?,
            opt_s(&row.effort, self),
            Value::integer(i64::from(row.plan)).map_err(Fault::Error)?,
            opt_s(&row.permission_mode, self),
            opt_i(row.context_used)?,
            opt_i(row.context_window)?,
            opt_f(row.resume_time, self),
            Value::integer(i64::from(row.failed)).map_err(Fault::Error)?,
            opt_i(row.plan_offer)?,
        ];
        Ok(self.vm.list_value(&fields))
    }

    /// Encode a slice of `SessionRow` into a Lisp list.
    fn agent_rows_list(&mut self, rows: &[SessionRow]) -> Out {
        let mut out = Vec::with_capacity(rows.len());
        for row in rows {
            out.push(self.agent_row_value(row)?);
        }
        Ok(self.vm.list_value(&out))
    }

    /// Select filtered candidate IDs under ROOT (`offset`..`offset + limit`).
    pub(crate) fn agent_rows_candidates(
        &mut self,
        root: Value,
        exclude: Value,
        offset: i64,
        limit: i64,
        include_children: bool,
        include_settled: bool,
    ) -> Out {
        gated()?;
        let root = self.agent_rows_root(root)?;
        let exclude = self.agent_rows_exclude(exclude)?;
        let offset = usize::try_from(offset.max(0)).unwrap_or(0);
        let limit = usize::try_from(limit.max(0)).unwrap_or(0);
        let res = rows::read_candidates(&root, &exclude, offset, limit, include_children, include_settled)
            .map_err(|e| Fault::Error(format!("Agent rows: {e}")))?;
        let attn_vals: Vec<Value> = res.attention.iter().map(|s| self.string(s)).collect();
        let attn = self.vm.list_value(&attn_vals);
        let mut recent_vals = Vec::with_capacity(res.recent.len());
        for (id, mtime) in &res.recent {
            let id_v = self.string(id);
            let mt_v = self.float(*mtime);
            recent_vals.push(self.cons(id_v, mt_v));
        }
        let recent = self.vm.list_value(&recent_vals);
        let fields = [
            (":attention", attn),
            (":recent", recent),
            (":more", number(res.more as u64)?),
            (":total", number(res.total as u64)?),
        ];
        let mut plist = Vec::with_capacity(fields.len() * 2);
        for (key, value) in fields {
            plist.push(self.intern(key));
            plist.push(value);
        }
        Ok(self.vm.list_value(&plist))
    }

    /// Read every non-excluded session row under ROOT (optionally matching PARENT).
    pub(crate) fn agent_rows_all(&mut self, root: Value, parent: Value, exclude: Value) -> Out {
        gated()?;
        let root = self.agent_rows_root(root)?;
        let parent = self.agent_rows_opt_str(parent)?;
        let exclude = self.agent_rows_exclude(exclude)?;
        let rows = rows::read_all(&root, parent.as_deref(), &exclude)
            .map_err(|e| Fault::Error(format!("Agent rows: {e}")))?;
        self.agent_rows_list(&rows)
    }

    /// Read one session row by ID under ROOT.
    pub(crate) fn agent_rows_one(&mut self, root: Value, id: Value) -> Out {
        gated()?;
        let root = self.agent_rows_root(root)?;
        let id = self.string_text(id)?;
        match rows::read_one(&root, &id).map_err(|e| Fault::Error(format!("Agent rows: {e}")))? {
            Some(row) => self.agent_row_value(&row),
            None => Ok(Value::NIL),
        }
    }

    /// List session IDs under ROOT matching optional PREFIX.
    pub(crate) fn agent_rows_ids(&mut self, root: Value, prefix: Value) -> Out {
        gated()?;
        let root = self.agent_rows_root(root)?;
        let prefix = self.agent_rows_opt_str(prefix)?;
        let ids = rows::list_ids(&root, prefix.as_deref())
            .map_err(|e| Fault::Error(format!("Agent rows: {e}")))?;
        let vals: Vec<Value> = ids.iter().map(|s| self.string(s)).collect();
        Ok(self.vm.list_value(&vals))
    }

    fn decode_since_place(&mut self, place: Value) -> Result<Option<SincePlace>> {
        if place == Value::NIL {
            return Ok(None);
        }
        let (sec_v, rest) = self.pair(place).ok_or(Fault::Wrong("consp", place))?;
        let sec = sec_v.as_integer().map_err(|_| Fault::Wrong("integerp", sec_v))?;
        if let Some((nsec_v, mut cursor)) = self.pair(rest) {
            let nsec = nsec_v.as_integer().map_err(|_| Fault::Wrong("integerp", nsec_v))?;
            let mut at_floor = Vec::new();
            while let Some((head, tail)) = self.pair(cursor) {
                at_floor.push(self.string_text(head)?);
                cursor = tail;
            }
            Ok(Some(SincePlace { stamp: (sec, nsec), at_floor }))
        } else {
            let nsec = rest.as_integer().map_err(|_| Fault::Wrong("integerp", rest))?;
            Ok(Some(SincePlace { stamp: (sec, nsec), at_floor: Vec::new() }))
        }
    }

    /// Return `(IDS . NEXT-PLACE)` for sessions changed since PLACE.
    pub(crate) fn agent_rows_since(&mut self, root: Value, place: Value) -> Out {
        gated()?;
        let root = self.agent_rows_root(root)?;
        let since = self.decode_since_place(place)?;
        let (ids, next) = rows::rows_since(&root, since.as_ref())
            .map_err(|e| Fault::Error(format!("Agent rows: {e}")))?;
        let id_vals: Vec<Value> = ids.iter().map(|s| self.string(s)).collect();
        let ids_list = self.vm.list_value(&id_vals);
        let sec = Value::integer(next.stamp.0).map_err(Fault::Error)?;
        let nsec = Value::integer(next.stamp.1).map_err(Fault::Error)?;
        let next_place = if next.at_floor.is_empty() {
            self.cons(sec, nsec)
        } else {
            let floor_vals: Vec<Value> = next.at_floor.iter().map(|s| self.string(s)).collect();
            let floor_list = self.vm.list_value(&floor_vals);
            let tail = self.cons(nsec, floor_list);
            self.cons(sec, tail)
        };
        Ok(self.cons(ids_list, next_place))
    }

    /// Return the newest session ID matching PARENT and REQUEST under ROOT.
    pub(crate) fn agent_rows_requested(&mut self, root: Value, parent: Value, request: Value, exclude: Value) -> Out {
        gated()?;
        let root = self.agent_rows_root(root)?;
        let parent = self.agent_rows_opt_str(parent)?;
        let request = self.string_text(request)?;
        let exclude = self.agent_rows_exclude(exclude)?;
        match rows::find_requested(&root, parent.as_deref(), &request, &exclude)
            .map_err(|e| Fault::Error(format!("Agent rows: {e}")))?
        {
            Some(id) => Ok(self.string(&id)),
            None => Ok(Value::NIL),
        }
    }

    /// Return `(IMPORTED-PATHS . NATIVE-KEYS)` for unloaded sessions under ROOT.
    pub(crate) fn agent_rows_known_native(&mut self, root: Value, exclude: Value) -> Out {
        gated()?;
        let root = self.agent_rows_root(root)?;
        let exclude = self.agent_rows_exclude(exclude)?;
        let known = rows::read_known_native(&root, &exclude)
            .map_err(|e| Fault::Error(format!("Agent rows: {e}")))?;
        let paths: Vec<Value> = known.imported_paths.iter().map(|p| self.string(p)).collect();
        let mut keys = Vec::with_capacity(known.native_keys.len());
        for (harness, config_dir, native) in &known.native_keys {
            let h = self.intern(harness);
            let cd = config_dir.as_deref().map_or(Value::NIL, |s| self.string(s));
            let n = self.string(native);
            keys.push(self.vm.list_value(&[h, cd, n]));
        }
        let paths_v = self.vm.list_value(&paths);
        let keys_v = self.vm.list_value(&keys);
        Ok(self.cons(paths_v, keys_v))
    }

    fn decode_transcript_places(&self, places: Value) -> Result<Vec<TranscriptPlace>> {
        let items = self.vm.list_values(places).map_err(|_| Fault::Wrong("listp", places))?;
        let mut out = Vec::with_capacity(items.len());
        for entry in items {
            let parts = self.vm.list_values(entry).map_err(|_| Fault::Wrong("listp", entry))?;
            if parts.len() < 4 {
                return Err(Fault::Error("Transcript place must be (DIR HARNESS PROVIDER CONFIG-DIR)".into()));
            }
            let dir = self.agent_rows_root(parts[0])?;
            let harness = match self.symbol_name_ref(parts[1])? {
                "claude" => TranscriptHarness::Claude,
                "codex" => TranscriptHarness::Codex,
                other => return Err(Fault::Error(format!("Unsupported native transcript harness: {other}"))),
            };
            let provider = self.string_text(parts[2])?;
            let config_dir = self.agent_rows_opt_str(parts[3])?;
            out.push(TranscriptPlace { dir, harness, provider, config_dir });
        }
        Ok(out)
    }

    fn decode_transcript_cache(&self, cache: Value) -> Result<HashMap<String, (u64, f64)>> {
        if cache == Value::NIL {
            return Ok(HashMap::new());
        }
        let items = self.vm.list_values(cache).map_err(|_| Fault::Wrong("listp", cache))?;
        let mut out = HashMap::with_capacity(items.len());
        for entry in items {
            let parts = self.vm.list_values(entry).map_err(|_| Fault::Wrong("listp", entry))?;
            if parts.len() < 3 {
                continue;
            }
            let path = self.string_text(parts[0])?;
            let Some(size) = parts[1].as_integer().ok().and_then(|n| u64::try_from(n).ok()) else {
                continue;
            };
            let Some(mtime) = self.number_value(parts[2]) else {
                continue;
            };
            out.insert(path, (size, mtime));
        }
        Ok(out)
    }

    fn encode_scanned_transcript(&mut self, item: &ScannedTranscript) -> Out {
        let opt_s = |s: &Option<String>, cx: &mut Self| s.as_deref().map_or(Value::NIL, |t| cx.string(t));
        let fields = [
            (":cached", flag(item.cached)),
            (":path", self.string(&item.path)),
            (":size", number(item.size)?),
            (":mtime", self.float(item.mtime)),
            (":harness", self.intern(item.harness.as_str())),
            (":provider", self.string(&item.provider)),
            (":config-dir", opt_s(&item.config_dir, self)),
            (":id", opt_s(&item.id, self)),
            (":cwd", opt_s(&item.cwd, self)),
            (":prompt", opt_s(&item.prompt, self)),
        ];
        let mut plist = Vec::with_capacity(fields.len() * 2);
        for (k, v) in fields {
            plist.push(self.intern(k));
            plist.push(v);
        }
        Ok(self.vm.list_value(&plist))
    }

    /// Scan configured Claude/Codex transcript places up to LIMIT newest per place.
    pub(crate) fn agent_transcripts_scan(&mut self, places: Value, limit: i64, cache: Value) -> Out {
        gated()?;
        let places = self.decode_transcript_places(places)?;
        let limit = usize::try_from(limit.max(0)).unwrap_or(0);
        let cache = self.decode_transcript_cache(cache)?;
        let items = transcripts::scan_transcripts(&places, limit, &cache);
        let mut out = Vec::with_capacity(items.len());
        for item in &items {
            out.push(self.encode_scanned_transcript(item)?);
        }
        Ok(self.vm.list_value(&out))
    }
}

/// B as Lisp's boolean.
fn flag(b: bool) -> Value {
    if b { Value::TRUE } else { Value::NIL }
}

/// N as a fixnum.
fn number(n: u64) -> Out {
    i64::try_from(n).map_err(|_| Fault::Error("Agent log offset past a fixnum".into())).and_then(|n| Value::integer(n).map_err(Fault::Error))
}
