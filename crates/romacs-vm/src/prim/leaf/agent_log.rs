//! The harness logs a VM pages (`prims/agent_log.rs`): each transcript the
//! `romacs_agent_log` crate opened, under a fixnum handle that is also its
//! hole's token. The crate reads the files itself, a page at a time, never
//! past a fill's cap; a page's lines become Lisp strings only as it gives
//! them.
use super::*;
use romacs_agent_log::{Budget, Direction, Error, Item, Log, Page, SeamKind, Transcript};
use std::collections::HashMap;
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
}

/// B as Lisp's boolean.
fn flag(b: bool) -> Value {
    if b { Value::TRUE } else { Value::NIL }
}

/// N as a fixnum.
fn number(n: u64) -> Out {
    i64::try_from(n).map_err(|_| Fault::Error("Agent log offset past a fixnum".into())).and_then(|n| Value::integer(n).map_err(Fault::Error))
}
