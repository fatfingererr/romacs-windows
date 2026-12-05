//! `SQLite` schema, WAL configuration, and XDG path resolution.

use crate::model::{MailConfig, MailError};
use rusqlite::{Connection, OpenFlags};
use std::path::{Path, PathBuf};
use std::time::Duration;

const WAL_SIZE_LIMIT: i64 = 64 << 20;

/// Schema DDL executed on writer startup.
pub const BASE_SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS config (
    key   TEXT PRIMARY KEY,
    value TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS messages (
    id             INTEGER PRIMARY KEY,
    message_id     TEXT NOT NULL UNIQUE,
    thread_id      INTEGER NOT NULL,
    date           INTEGER NOT NULL,
    from_addr      TEXT NOT NULL,
    from_name      TEXT NOT NULL,
    to_addr        TEXT NOT NULL,
    cc_addr        TEXT NOT NULL,
    subject        TEXT NOT NULL,
    in_reply_to    TEXT NOT NULL DEFAULT '',
    references_ids TEXT NOT NULL DEFAULT '',
    has_attach     INTEGER NOT NULL DEFAULT 0,
    encrypted      INTEGER NOT NULL DEFAULT 0,
    signed         INTEGER NOT NULL DEFAULT 0,
    size           INTEGER NOT NULL DEFAULT 0,
    excluded_mask  INTEGER NOT NULL DEFAULT 0
);

CREATE TABLE IF NOT EXISTS files (
    path       TEXT PRIMARY KEY,
    message_id INTEGER NOT NULL,
    folder     TEXT NOT NULL,
    mtime      INTEGER NOT NULL,
    size       INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS dirs (
    path       TEXT PRIMARY KEY,
    mtime_sec  INTEGER NOT NULL,
    mtime_nsec INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS tags (
    message_id INTEGER NOT NULL,
    tag        TEXT NOT NULL,
    PRIMARY KEY (message_id, tag)
) WITHOUT ROWID;

CREATE TABLE IF NOT EXISTS message_refs (
    ref_mid    TEXT NOT NULL,
    message_id INTEGER NOT NULL,
    PRIMARY KEY (ref_mid, message_id)
) WITHOUT ROWID;

CREATE TABLE IF NOT EXISTS threads (
    id      INTEGER PRIMARY KEY,
    newest  INTEGER NOT NULL,
    subject TEXT NOT NULL,
    authors TEXT NOT NULL,
    total   INTEGER NOT NULL,
    unread  INTEGER NOT NULL,
    tags    TEXT NOT NULL,
    attach  INTEGER NOT NULL,
    visible INTEGER NOT NULL DEFAULT 1
);

CREATE TABLE IF NOT EXISTS thread_tags (
    tag       TEXT NOT NULL,
    visible   INTEGER NOT NULL,
    newest    INTEGER NOT NULL,
    thread_id INTEGER NOT NULL,
    PRIMARY KEY (tag, visible, newest DESC, thread_id ASC)
) WITHOUT ROWID;

CREATE VIEW IF NOT EXISTS thread_tag_rows AS
SELECT t.id AS id, tt.newest AS newest, t.subject AS subject, t.authors AS authors,
       t.total AS total, t.unread AS unread, t.tags AS tags, t.attach AS attach,
       tt.tag AS _tag, tt.visible AS _visible
FROM thread_tags tt
JOIN threads t ON t.id = tt.thread_id;

CREATE TABLE IF NOT EXISTS search_results (
    search_id INTEGER NOT NULL,
    newest    INTEGER NOT NULL,
    id        INTEGER NOT NULL,
    PRIMARY KEY (search_id, newest DESC, id ASC)
) WITHOUT ROWID;

CREATE VIEW IF NOT EXISTS search_result_rows AS
SELECT t.id AS id, sr.newest AS newest, t.subject AS subject, t.authors AS authors,
       t.total AS total, t.unread AS unread, t.tags AS tags, t.attach AS attach,
       sr.search_id AS _search_id
FROM search_results sr
JOIN threads t ON t.id = sr.id;

CREATE VIRTUAL TABLE IF NOT EXISTS fts USING fts5(
    subject,
    from_addr,
    to_addr,
    body,
    content='',
    contentless_delete=1,
    tokenize='unicode61 remove_diacritics 2'
);
";

/// Secondary indexes created after bulk load (and ensured on every open).
pub const SECONDARY_INDEXES: &str = "
CREATE INDEX IF NOT EXISTS idx_messages_thread ON messages (thread_id, date ASC, id ASC);
CREATE INDEX IF NOT EXISTS idx_messages_date ON messages (date DESC, id ASC);
CREATE INDEX IF NOT EXISTS idx_files_message ON files (message_id);
CREATE INDEX IF NOT EXISTS idx_files_folder ON files (folder, message_id);
CREATE INDEX IF NOT EXISTS idx_tags_tag_msg ON tags (tag, message_id);
CREATE INDEX IF NOT EXISTS idx_message_refs_msg ON message_refs (message_id);
CREATE INDEX IF NOT EXISTS idx_threads_newest ON threads (newest DESC, id ASC);
CREATE INDEX IF NOT EXISTS idx_threads_visible_newest ON threads (visible, newest DESC, id ASC);
CREATE INDEX IF NOT EXISTS idx_thread_tags_thread ON thread_tags (thread_id, tag);
CREATE INDEX IF NOT EXISTS idx_search_results_id ON search_results (search_id, id);
";

/// Open or create the `SQLite` index for writing in WAL mode and ensure the schema exists.
///
/// # Errors
/// Returns `MailError::Io` or `MailError::Db` if opening or schema setup fails.
pub fn open_writer(path: &Path) -> Result<Connection, MailError> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let mut conn = Connection::open(path)?;
    configure_connection(&conn, true)?;
    conn.execute_batch(BASE_SCHEMA)?;
    conn.execute_batch(SECONDARY_INDEXES)?;
    conn.execute_batch(crate::sync::store::SYNC_SCHEMA)?;
    conn.execute_batch(crate::spam::SPAM_SCHEMA)?;
    crate::db::migrate::upgrade(&mut conn)?;
    Ok(conn)
}

/// Open the `SQLite` index read-only for concurrent query serving.
///
/// # Errors
/// Returns `MailError::Db` if opening fails.
pub fn open_reader(path: &Path) -> Result<Connection, MailError> {
    let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let conn = Connection::open_with_flags(path, flags)?;
    configure_connection(&conn, false)?;
    Ok(conn)
}

fn configure_connection(conn: &Connection, writable: bool) -> Result<(), MailError> {
    conn.busy_timeout(Duration::from_secs(5))?;
    conn.pragma_update(None, "temp_store", "MEMORY")?;
    conn.pragma_update(None, "cache_size", -65_536)?;
    if writable {
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        conn.pragma_update(None, "journal_size_limit", WAL_SIZE_LIMIT)?;
    } else {
        conn.pragma_update(None, "query_only", true)?;
    }
    Ok(())
}

/// Load persisted `MailConfig` from the `config` table, if present.
///
/// # Errors
/// Returns `MailError::Db` or `MailError::Json` on failure.
pub fn load_config(conn: &Connection) -> Result<Option<MailConfig>, MailError> {
    let mut stmt = conn.prepare("SELECT value FROM config WHERE key = 'mail_config'")?;
    let mut rows = stmt.query([])?;
    if let Some(row) = rows.next()? {
        let json: String = row.get(0)?;
        let cfg: MailConfig = serde_json::from_str(&json)?;
        return Ok(Some(cfg));
    }
    Ok(None)
}

/// Persist `MailConfig` into the `config` table.
///
/// # Errors
/// Returns `MailError::Db` or `MailError::Json` on failure.
pub fn save_config(conn: &Connection, cfg: &MailConfig) -> Result<(), MailError> {
    let json = serde_json::to_string(cfg)?;
    conn.execute(
        "INSERT INTO config (key, value) VALUES ('mail_config', ?1)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        [json],
    )?;
    Ok(())
}

/// Expand leading `~/` against `HOME`.
#[must_use]
pub fn expand_tilde(path: &str) -> PathBuf {
    if let Some(rest) = path.strip_prefix("~/")
        && let Ok(home) = std::env::var("HOME") {
            return PathBuf::from(home).join(rest);
        }
    PathBuf::from(path)
}

/// Default index database path: `$XDG_DATA_HOME/romacs/mail/index.sqlite`.
#[must_use]
pub fn default_index_path() -> PathBuf {
    let base = std::env::var_os("XDG_DATA_HOME")
        .filter(|v| !v.is_empty()).map_or_else(|| home_dir().join(".local/share"), PathBuf::from);
    base.join("romacs/mail/index.sqlite")
}

/// Default Unix socket path: `$XDG_RUNTIME_DIR/romacs/services/mail.sock`.
#[must_use]
pub fn default_socket_path() -> PathBuf {
    runtime_dir().join("romacs/services/mail.sock")
}

/// Default temp directory for large bodies and extracted parts: `$XDG_RUNTIME_DIR/romacs/mail/tmp`.
#[must_use]
pub fn default_tmp_dir() -> PathBuf {
    runtime_dir().join("romacs/mail/tmp")
}

fn runtime_dir() -> PathBuf {
    std::env::var_os("XDG_RUNTIME_DIR")
        .filter(|v| !v.is_empty()).map_or_else(|| std::env::temp_dir().join("romacs-runtime"), PathBuf::from)
}

fn home_dir() -> PathBuf {
    std::env::var_os("HOME")
        .filter(|v| !v.is_empty()).map_or_else(|| PathBuf::from("."), PathBuf::from)
}
