//! A line of Claude Code's project transcript (`CONFIG/projects/SLUG/ID.jsonl`),
//! read for what a page needs of it: whether the chat shows it, the tool
//! calls it makes or answers, whether it begins a turn, and its
//! `uuid`/`parentUuid` link, which tells a rewind.  What it says is the Lisp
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
    /// Anything else: system lines (a compaction's boundary, a command's
    /// output), attachments, snapshots.
    Other,
}

/// What a page needs of one transcript line.
#[derive(Debug)]
pub(crate) struct Record {
    pub kind: Kind,
    pub uuid: Option<String>,
    /// The line before it in its conversation: `parentUuid`, or across a
    /// compaction's boundary its `logicalParentUuid`.
    pub parent: Option<String>,
    pub sidechain: bool,
    pub meta: bool,
    /// The ids of the tool calls an assistant line makes.
    pub calls: Vec<String>,
    /// The ids of the calls a user line returns the results of.
    pub results: Vec<String>,
    /// Whether it begins a turn: a prompt typed, or what came from
    /// elsewhere (`romacs-agent-claude-history--turn-start`).
    pub prompt: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Raw {
    #[serde(rename = "type")]
    kind: Option<String>,
    uuid: Option<String>,
    parent_uuid: Option<String>,
    logical_parent_uuid: Option<String>,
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
        let kind = match raw.kind.as_deref() {
            Some("user") => Kind::User,
            Some("assistant") => Kind::Assistant,
            Some("progress") => Kind::Progress,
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
        Some(Record {
            kind,
            uuid: raw.uuid,
            parent: raw.parent_uuid.or(raw.logical_parent_uuid),
            sidechain,
            meta,
            calls,
            results,
            prompt,
        })
    }

    /// Whether the line is one the chat shows: a message of the session's
    /// own conversation.
    pub fn shown(&self) -> bool {
        matches!(self.kind, Kind::User | Kind::Assistant) && !self.meta && !self.sidechain
    }

    /// The line's uuid when it is a link of the session's own conversation:
    /// what the next line's `parentUuid` names when nothing was rewound.
    pub fn link(&self) -> Option<&str> {
        self.uuid.as_deref().filter(|_| !self.sidechain && self.kind != Kind::Progress)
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
    fn calls_results_and_links() {
        let reply = Record::parse(
            json!({"type": "assistant", "uuid": "a", "parentUuid": "p",
                   "message": {"id": "msg_1", "content": [{"type": "tool_use", "id": "t1", "name": "Bash", "input": {}}]}})
            .to_string()
            .as_bytes(),
        )
        .unwrap();
        assert_eq!((reply.kind, reply.calls.as_slice()), (Kind::Assistant, &["t1".to_owned()][..]));
        assert_eq!((reply.parent.as_deref(), reply.link()), (Some("p"), Some("a")));
        let progress = Record::parse(br#"{"type":"progress","uuid":"g","parentUuid":"a"}"#).unwrap();
        assert_eq!((progress.kind, progress.link(), progress.shown()), (Kind::Progress, None, false));
        let side = Record::parse(br#"{"type":"user","uuid":"s","isSidechain":true,"message":{"content":"x"}}"#).unwrap();
        assert_eq!(side.link(), None);
        let boundary = Record::parse(
            br#"{"type":"system","subtype":"compact_boundary","uuid":"b","parentUuid":null,"logicalParentUuid":"old"}"#,
        )
        .unwrap();
        assert_eq!((boundary.kind, boundary.parent.as_deref(), boundary.shown()), (Kind::Other, Some("old"), false));
        assert_eq!(boundary.link(), Some("b"));
        assert!(Record::parse(b"not json").is_none());
        assert!(Record::parse(b"[1]").is_none());
    }
}
