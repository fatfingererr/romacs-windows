//! A line of Claude Code's project transcript (`CONFIG/projects/SLUG/ID.jsonl`),
//! read for what a page needs of it: whether the chat shows it, the tool
//! calls it makes or answers, whether it begins a turn, and its
//! `uuid`/`parentUuid` link, which tells a seam.  What it says is the Lisp
//! adapter's to read (`romacs-agent-claude-history--events`).

use serde::Deserialize;
use serde_json::Value;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    User,
    Assistant,
    /// A tool's or hook's progress: never a link in the conversation (the
    /// installed CLI's `isChainParticipant` is `type !== "progress"`).
    Progress,
    /// A compaction's boundary (`system`, `compact_boundary`): what is
    /// above it was summarized.
    Boundary,
    /// Anything else: other system lines, attachments, snapshots.
    Other,
}

/// What a page needs of one transcript line.
#[derive(Debug)]
pub(crate) struct Record {
    pub kind: Kind,
    pub uuid: Option<String>,
    /// The line before it in its conversation, by `parentUuid`.
    pub parent: Option<String>,
    pub sidechain: bool,
    pub meta: bool,
    /// The ids of the tool calls an assistant line makes.
    pub calls: Vec<String>,
    /// The ids of the calls a user line returns the results of.
    pub results: Vec<String>,
    /// Whether it begins a turn: a prompt typed, or what came from
    /// elsewhere (`romacs-agent-claude-history--turn-start`).  Only where
    /// a page may end depends on it.
    pub prompt: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Raw {
    #[serde(rename = "type")]
    kind: Option<String>,
    subtype: Option<String>,
    uuid: Option<String>,
    parent_uuid: Option<String>,
    is_sidechain: Option<bool>,
    is_meta: Option<bool>,
    is_compact_summary: Option<bool>,
    message: Option<RawMessage>,
}

#[derive(Deserialize)]
struct RawMessage {
    content: Option<Value>,
}

impl Record {
    /// The record of a transcript line's BYTES, or None for what is not a
    /// JSON object.
    pub fn parse(bytes: &[u8]) -> Option<Record> {
        let raw: Raw = serde_json::from_slice(bytes).ok()?;
        let kind = match (raw.kind.as_deref(), raw.subtype.as_deref()) {
            (Some("user"), _) => Kind::User,
            (Some("assistant"), _) => Kind::Assistant,
            (Some("progress"), _) => Kind::Progress,
            (Some("system"), Some("compact_boundary")) => Kind::Boundary,
            _ => Kind::Other,
        };
        let content = raw.message.and_then(|m| m.content);
        let blocks = content.as_ref().and_then(Value::as_array).map_or(&[][..], Vec::as_slice);
        let ids = |kind: &str, key: &str| -> Vec<String> {
            blocks
                .iter()
                .filter(|b| b.get("type").and_then(Value::as_str) == Some(kind))
                .filter_map(|b| b.get(key).and_then(Value::as_str).map(str::to_owned))
                .collect()
        };
        let calls = if kind == Kind::Assistant { ids("tool_use", "id") } else { Vec::new() };
        let results = if kind == Kind::User { ids("tool_result", "tool_use_id") } else { Vec::new() };
        let sidechain = raw.is_sidechain.unwrap_or(false);
        let meta = raw.is_meta.unwrap_or(false);
        let prompt = kind == Kind::User
            && !sidechain
            && !meta
            && !raw.is_compact_summary.unwrap_or(false)
            && content.as_ref().is_some_and(begins_turn);
        Some(Record { kind, uuid: raw.uuid, parent: raw.parent_uuid, sidechain, meta, calls, results, prompt })
    }

    /// Whether the line is one the chat shows: a message of the session's
    /// own conversation.
    pub fn shown(&self) -> bool {
        matches!(self.kind, Kind::User | Kind::Assistant) && !self.meta && !self.sidechain
    }

    /// Whether it returns a tool's result: results name the line that made
    /// their call, whatever was written between.
    fn result(&self) -> bool {
        !self.results.is_empty()
    }

    /// The line's uuid when it is a link of the session's own conversation,
    /// and whether it is a tool's result.
    pub fn link(&self) -> Option<(&str, bool)> {
        let uuid = self.uuid.as_deref().filter(|_| !self.sidechain && self.kind != Kind::Progress)?;
        Some((uuid, self.result()))
    }

    /// The parent a seam is told by: that of a line of the session's own
    /// conversation that is no tool's result.
    pub fn checked_parent(&self) -> Option<&str> {
        let own = !self.sidechain && self.kind != Kind::Progress && !self.result();
        self.parent.as_deref().filter(|_| own)
    }

    /// A progress line's uuid and parent: older logs name it as a line's
    /// parent, for the line it hangs from.
    pub fn alias(&self) -> Option<(&str, Option<&str>)> {
        let uuid = self.uuid.as_deref().filter(|_| self.kind == Kind::Progress && !self.sidechain)?;
        Some((uuid, self.parent.as_deref()))
    }
}

/// Whether a user message's CONTENT begins a turn: text, no tool's result,
/// that is a prompt's title or what came from elsewhere.
fn begins_turn(content: &Value) -> bool {
    let text = match content {
        Value::String(text) => text.clone(),
        Value::Array(blocks) => {
            if blocks.iter().any(|b| b.get("type").and_then(Value::as_str) == Some("tool_result")) {
                return false;
            }
            blocks.iter().filter_map(|b| b.get("text").and_then(Value::as_str)).collect()
        }
        _ => return false,
    };
    let text = text.trim_start();
    let incoming = text.starts_with("<task-notification>")
        || text.strip_prefix("<romacs-message").is_some_and(|rest| rest.starts_with([' ', '>']));
    incoming || (!text.is_empty() && !text.starts_with('<') && !text.starts_with("# AGENTS.md instructions"))
}

/// Whether a record too long to read, by its first bytes HEAD, is one the
/// chat would show: its top-level `isSidechain`, `isMeta` and `type` as far
/// as HEAD has them, else the key HEAD ends in (an assistant line writes
/// `message` before `type`, an attachment line `attachment`).  What HEAD
/// does not tell is shown.
pub(crate) fn sniff_shown(head: &[u8]) -> bool {
    let mut keys = Keys { text: head, at: 0, started: false };
    let mut kind = None;
    let cut = loop {
        match keys.next() {
            Some(Ok((key, value))) => match (key.as_str(), value) {
                ("isSidechain" | "isMeta", Scalar::True) => return false,
                ("type", Scalar::Text(text)) => kind = Some(text),
                _ => {}
            },
            Some(Err(key)) => break key,
            None => break None,
        }
    };
    match (kind.as_deref(), cut.as_deref()) {
        (Some(kind), _) => matches!(kind, "user" | "assistant"),
        (None, Some("attachment")) => false,
        _ => true,
    }
}

/// A value as far as a sniff needs it.
enum Scalar {
    True,
    Text(String),
    Other,
}

/// A JSON object's top-level keys and values, read from a prefix of it.
struct Keys<'t> {
    text: &'t [u8],
    at: usize,
    /// Whether the object's `{` was read.
    started: bool,
}

impl Keys<'_> {
    /// The next key and its value; `Err` with the key whose value the text
    /// ends inside (None when it ends in a key or is no object); None at the
    /// object's end.
    fn next(&mut self) -> Option<Result<(String, Scalar), Option<String>>> {
        self.space();
        let open = if self.started { b',' } else { b'{' };
        if self.started && self.text.get(self.at) == Some(&b'}') {
            return None;
        }
        if self.text.get(self.at) != Some(&open) {
            return Some(Err(None));
        }
        self.at += 1;
        self.started = true;
        self.space();
        let Some(key) = self.string() else { return Some(Err(None)) };
        self.space();
        if self.text.get(self.at) != Some(&b':') {
            return Some(Err(None));
        }
        self.at += 1;
        self.space();
        Some(self.value().ok_or(Some(key.clone())).map(|value| (key, value)))
    }

    fn space(&mut self) {
        while self.text.get(self.at).is_some_and(u8::is_ascii_whitespace) {
            self.at += 1;
        }
    }

    /// A string at the cursor, its escapes kept but for `\"`; None when it
    /// is cut.
    fn string(&mut self) -> Option<String> {
        if self.text.get(self.at) != Some(&b'"') {
            return None;
        }
        let mut out = Vec::new();
        let mut i = self.at + 1;
        loop {
            match *self.text.get(i)? {
                b'"' => break,
                b'\\' => {
                    out.push(*self.text.get(i + 1)?);
                    i += 2;
                }
                byte => {
                    out.push(byte);
                    i += 1;
                }
            }
        }
        self.at = i + 1;
        String::from_utf8(out).ok()
    }

    /// The value at the cursor, passed over; None when it is cut.
    fn value(&mut self) -> Option<Scalar> {
        match *self.text.get(self.at)? {
            b'"' => self.string().map(Scalar::Text),
            b'{' | b'[' => self.nested().then_some(Scalar::Other),
            _ => {
                let rest = &self.text[self.at..];
                let len = rest.iter().position(|b| matches!(b, b',' | b'}' | b' ' | b'\n' | b'\t' | b'\r'))?;
                self.at += len;
                Some(if &rest[..len] == b"true" { Scalar::True } else { Scalar::Other })
            }
        }
    }

    /// Pass over the object or array at the cursor: whether it ends.
    fn nested(&mut self) -> bool {
        let mut depth = 0usize;
        while let Some(&byte) = self.text.get(self.at) {
            match byte {
                b'"' => {
                    if self.string().is_none() {
                        return false;
                    }
                    continue;
                }
                b'{' | b'[' => depth += 1,
                b'}' | b']' => {
                    depth -= 1;
                    if depth == 0 {
                        self.at += 1;
                        return true;
                    }
                }
                _ => {}
            }
            self.at += 1;
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn user(content: &Value) -> Record {
        Record::parse(json!({"type": "user", "uuid": "u", "message": {"role": "user", "content": content}}).to_string().as_bytes())
            .unwrap()
    }

    #[test]
    fn turn_starts_match_the_lisp_reader() {
        assert!(user(&json!("fix the build")).prompt);
        assert!(user(&json!([{"type": "text", "text": "  look at this"}, {"type": "image"}])).prompt);
        assert!(user(&json!("Delegated task 3 finished")).prompt);
        assert!(user(&json!("<task-notification><status>done</status></task-notification>")).prompt);
        assert!(user(&json!("\n<romacs-message from=\"x\">hi</romacs-message>")).prompt);
        assert!(!user(&json!("<romacs-messages>")).prompt);
        assert!(!user(&json!("<command-name>/clear</command-name>")).prompt);
        assert!(!user(&json!("<local-command-stdout>ok</local-command-stdout>")).prompt);
        assert!(!user(&json!("# AGENTS.md instructions for /x")).prompt);
        assert!(!user(&json!("   ")).prompt);
        assert!(!user(&json!([{"type": "tool_result", "tool_use_id": "t", "content": "out"}])).prompt);
    }

    #[test]
    fn meta_sidechain_and_summaries_begin_no_turn() {
        let line = |extra: Value| {
            let mut object = json!({"type": "user", "uuid": "u", "message": {"content": "hello"}});
            object.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
            Record::parse(object.to_string().as_bytes()).unwrap()
        };
        assert!(line(json!({})).prompt);
        assert!(!line(json!({"isMeta": true})).prompt);
        assert!(!line(json!({"isSidechain": true})).prompt);
        let summary = line(json!({"isCompactSummary": true}));
        assert!(!summary.prompt && summary.shown());
    }

    #[test]
    fn calls_results_links_and_checks() {
        let reply = Record::parse(
            json!({"type": "assistant", "uuid": "a", "parentUuid": "p",
                   "message": {"id": "msg_1", "content": [{"type": "tool_use", "id": "t1", "name": "Bash", "input": {}}]}})
            .to_string()
            .as_bytes(),
        )
        .unwrap();
        assert_eq!((reply.kind, reply.calls.as_slice()), (Kind::Assistant, &["t1".to_owned()][..]));
        assert_eq!((reply.checked_parent(), reply.link()), (Some("p"), Some(("a", false))));
        let result = Record::parse(
            br#"{"type":"user","uuid":"r","parentUuid":"a","message":{"content":[{"type":"tool_result","tool_use_id":"t1"}]}}"#,
        )
        .unwrap();
        assert_eq!((result.checked_parent(), result.link()), (None, Some(("r", true))));
        let progress = Record::parse(br#"{"type":"progress","uuid":"g","parentUuid":"a"}"#).unwrap();
        assert_eq!((progress.link(), progress.checked_parent(), progress.shown()), (None, None, false));
        assert_eq!(progress.alias(), Some(("g", Some("a"))));
        let side = Record::parse(br#"{"type":"user","uuid":"s","parentUuid":"x","isSidechain":true,"message":{"content":"x"}}"#).unwrap();
        assert_eq!((side.link(), side.checked_parent()), (None, None));
        let boundary = Record::parse(
            br#"{"type":"system","subtype":"compact_boundary","uuid":"b","parentUuid":null,"logicalParentUuid":"old"}"#,
        )
        .unwrap();
        assert_eq!((boundary.kind, boundary.checked_parent(), boundary.shown()), (Kind::Boundary, None, false));
        assert_eq!(boundary.link(), Some(("b", false)));
        let orphan = Record::parse(br#"{"type":"assistant","parentUuid":"tip","message":{"content":"x"}}"#).unwrap();
        assert_eq!((orphan.link(), orphan.checked_parent()), (None, Some("tip")));
        assert!(Record::parse(b"not json").is_none());
        assert!(Record::parse(b"[1]").is_none());
    }

    #[test]
    fn a_sniff_reads_what_the_head_tells() {
        let cut = |text: &str| sniff_shown(&text.as_bytes()[..text.len() - 8]);
        assert!(cut(r#"{"parentUuid":"p","isSidechain":false,"promptId":"x","type":"user","message":{"content":"xxxxxxxxxxxx"}}"#));
        assert!(cut(r#"{"parentUuid":"p","isSidechain":false,"message":{"content":[{"type":"text","text":"xxxxxxxxxxxxx"}]}}"#));
        assert!(!cut(r#"{"parentUuid":"p","isSidechain":false,"attachment":{"type":"file","content":"xxxxxxxxxxxx"}}"#));
        assert!(!cut(r#"{"parentUuid":"p","isSidechain":true,"message":{"content":"xxxxxxxxxxxxxxxxxxxxxxx"}}"#));
        assert!(!cut(r#"{"type":"user","isMeta":true,"message":{"content":"xxxxxxxxxxxxxxxxxxxxxxxxxxxx"}}"#));
        assert!(!cut(r#"{"type":"progress","data":{"type":"hook_progress","output":"xxxxxxxxxxxxxxxxx"}}"#));
        assert!(cut(r#"{"type":"assistant","n":1.5,"ok":true,"x":[1,{"a":"}"}],"message":{"content":"xxxxxxxx"}}"#));
        assert!(sniff_shown(b"garbage"));
        assert!(sniff_shown(br#"{"parentUuid":"p","isSid"#));
        assert!(sniff_shown(br#"{"a":"\"}","type":"assistant"}"#));
    }
}
