//! Core domain types, configuration, protocol payloads, and errors.

use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Maximum NDJSON line size on the Unix socket (1 MiB).
pub const MAX_LINE_BYTES: usize = 1024 * 1024;

/// Bodies larger than this threshold are written to a temp file for `show`.
pub const MAX_INLINE_BODY_BYTES: usize = 256 * 1024;

/// Maximum decoded body text stored in FTS5 per message (256 KiB).
pub const MAX_FTS_BODY_BYTES: usize = 256 * 1024;

/// Default excluded tags unless named in a query.
pub const EXCLUDED_TAGS: [&str; 3] = ["spam", "deleted", "muted"];

/// Bitmask bit for an excluded tag (`spam` = 1, `deleted` = 2, `muted` = 4, other = 0).
#[must_use]
pub fn excluded_tag_bit(tag: &str) -> u8 {
    match tag {
        "spam" => 1,
        "deleted" => 2,
        "muted" => 4,
        _ => 0,
    }
}

/// Compute the combined `excluded_mask` bitmask for a slice of tags.
#[must_use]
pub fn excluded_mask_for_tags<S: AsRef<str>>(tags: &[S]) -> u8 {
    tags.iter()
        .fold(0u8, |acc, t| acc | excluded_tag_bit(t.as_ref()))
}

/// Error type with a stable protocol `kind`.
#[derive(Debug, Error)]
pub enum MailError {
    /// Query parse or compile error (`kind: "query"`).
    #[error("{0}")]
    Query(String),
    /// Requested resource (thread, message, part) does not exist (`kind: "not_found"`).
    #[error("{0}")]
    NotFound(String),
    /// Invalid request arguments (`kind: "invalid"`).
    #[error("{0}")]
    Invalid(String),
    /// Unsupported RPC method (`kind: "unsupported"`).
    #[error("{0}")]
    Unsupported(String),
    /// Recipient blocked by `ROMACS_MAIL_ALLOW_RCPT` (`kind: "refused"`).
    #[error("{0}")]
    Refused(String),
    /// Filesystem I/O failure (`kind: "io"`).
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    /// `SQLite` failure (`kind: "db"`).
    #[error("database error: {0}")]
    Db(#[from] rusqlite::Error),
    /// JSON serialization/deserialization failure (`kind: "invalid"`).
    #[error("JSON error: {0}")]
    Json(#[from] serde_json::Error),
    /// Generic internal failure (`kind: "internal"`).
    #[error("{0}")]
    Internal(String),
}

impl MailError {
    /// Stable protocol error kind string.
    #[must_use]
    pub const fn kind(&self) -> &'static str {
        match self {
            Self::Query(_) => "query",
            Self::NotFound(_) => "not_found",
            Self::Invalid(_) | Self::Json(_) => "invalid",
            Self::Unsupported(_) => "unsupported",
            Self::Refused(_) => "refused",
            Self::Io(_) => "io",
            Self::Db(_) => "db",
            Self::Internal(_) => "internal",
        }
    }

    /// JSON-RPC numeric error code.
    #[must_use]
    pub const fn rpc_code(&self) -> i32 {
        match self {
            Self::Invalid(_) | Self::Json(_) | Self::Query(_) => -32602,
            Self::Unsupported(_) => -32601,
            Self::NotFound(_) => -32004,
            Self::Refused(_) => -32003,
            Self::Io(_) | Self::Db(_) | Self::Internal(_) => -32000,
        }
    }
}

/// Daemon configuration persisted in the `SQLite` `config` table.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct MailConfig {
    /// Maildir root directory (may begin with `~/`).
    #[serde(default)]
    pub root: String,
    /// Directory/file ignore patterns under `root`.
    #[serde(default)]
    pub ignore: Vec<String>,
    /// When true, never create, rename, or delete files under `root`.
    #[serde(default)]
    pub readonly: bool,
    /// Configured mail accounts.
    #[serde(default)]
    pub accounts: Vec<AccountConfig>,
}

/// Per-account configuration.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct AccountConfig {
    /// Short account name.
    pub name: String,
    /// Primary email address for the account.
    #[serde(default)]
    pub address: String,
    /// Subdirectory under `root` for this account's Maildirs.
    #[serde(default)]
    pub maildir: String,
    /// Optional SMTP configuration.
    #[serde(default)]
    pub smtp: Option<SmtpConfig>,
    /// Optional IMAP configuration.
    #[serde(default)]
    pub imap: Option<ImapConfig>,
    /// Sent folder relative to `root`.
    #[serde(default)]
    pub sent: Option<String>,
    /// Whether to IMAP APPEND sent copies to the server's Sent folder.
    #[serde(default)]
    pub append_sent: bool,
}

/// SMTP server settings.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct SmtpConfig {
    /// SMTP hostname.
    pub host: String,
    /// SMTP port.
    pub port: u16,
    /// `"tls"` or `"starttls"`.
    #[serde(default)]
    pub tls: String,
    /// Login username.
    #[serde(default)]
    pub user: String,
    /// Shell command whose first line is the password.
    #[serde(default)]
    pub pass_cmd: String,
}

/// IMAP server settings.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct ImapConfig {
    /// IMAP hostname.
    pub host: String,
    /// IMAP port.
    pub port: u16,
    /// Login username.
    #[serde(default)]
    pub user: String,
    /// Shell command whose first line is the password.
    #[serde(default)]
    pub pass_cmd: String,
    /// `"pull"` or `"two-way"`.
    #[serde(default)]
    pub mode: String,
    /// Folder patterns to sync.
    #[serde(default)]
    pub folders: Vec<String>,
    /// Folder to IDLE on.
    #[serde(default)]
    pub idle: Option<String>,
}

/// Search SQL result returned to Lisp for `romacs-rows-sql`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SearchReply {
    /// `SQLite` table or view name.
    pub from: String,
    /// `SQLite` `WHERE` clause (without leading `WHERE`), or empty string.
    #[serde(rename = "where")]
    pub where_clause: String,
    /// Positional `?` arguments for `where`.
    pub args: Vec<serde_json::Value>,
}

/// One row from the threads relation.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ThreadRow {
    /// Thread id.
    pub id: i64,
    /// Newest message date in Unix seconds.
    pub newest: i64,
    /// Subject of the thread's first message.
    pub subject: String,
    /// Senders' display names, oldest first, `", "` between.
    pub authors: String,
    /// Number of messages in the thread.
    pub total: i64,
    /// Number of messages tagged `unread`.
    pub unread: i64,
    /// Sorted space-separated union of the thread's tags.
    pub tags: String,
    /// `1` when any message in the thread has an attachment, else `0`.
    pub attach: i64,
}

/// Attachment metadata in a `show` reply.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AttachmentMeta {
    /// 1-based MIME part number for `part {message, part}`.
    pub part: usize,
    /// Filename if declared, or fallback name.
    pub name: String,
    /// MIME media type (lowercase `type/subtype`).
    #[serde(rename = "type")]
    pub mime_type: String,
    /// Decoded byte size.
    pub size: usize,
}

/// Message payload in a `show` reply.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ShowMessage {
    /// Database message id.
    pub id: i64,
    /// Normalized `Message-ID` (without angle brackets).
    pub message_id: String,
    /// Unix timestamp in seconds.
    pub date: i64,
    /// Decoded `From` header.
    pub from: String,
    /// Decoded `To` header.
    pub to: String,
    /// Decoded `Cc` header.
    pub cc: String,
    /// Decoded `Subject` header.
    pub subject: String,
    /// Sorted tags on this message.
    pub tags: Vec<String>,
    /// Filesystem path to one Maildir file for this message.
    pub path: String,
    /// Inline body text, or `None` when written to `body_file`.
    pub body: Option<String>,
    /// Temp file path holding body when larger than 256 KiB.
    pub body_file: Option<String>,
    /// True if message is `multipart/encrypted` or PGP-armored encrypted.
    pub encrypted: bool,
    /// True if message is `multipart/signed` or PGP clearsigned.
    pub signed: bool,
    /// Attachment list.
    pub attachments: Vec<AttachmentMeta>,
}

/// Progress snapshot while indexing.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct IndexingProgress {
    /// Files processed so far.
    pub done: u64,
    /// Total files discovered.
    pub total: u64,
}

/// Index summary in `status`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct IndexStatus {
    /// Total indexed messages.
    pub messages: i64,
    /// Total threads.
    pub threads: i64,
    /// Active indexing progress, or `None` when idle.
    pub indexing: Option<IndexingProgress>,
}

/// Per-account sync state in `status`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AccountStatus {
    /// Account name.
    pub name: String,
    /// `"idle"`, `"syncing"`, or `"failed"`.
    pub state: String,
    /// Last error message if failed.
    pub error: Option<String>,
    /// Last sync Unix timestamp, if any.
    pub last: Option<i64>,
}

/// Payload of the `status` request and `status` event.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct StatusPayload {
    /// Per-account status entries.
    pub accounts: Vec<AccountStatus>,
    /// Index statistics and active progress.
    pub index: IndexStatus,
}
