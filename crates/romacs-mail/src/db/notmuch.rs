//! One-time `notmuch dump` tag importer (drops `jev-*` and `new`).

use crate::db::threads::rebuild_thread_rollups;
use crate::model::{MailError, excluded_mask_for_tags};
use rusqlite::{Connection, params};
use rustc_hash::FxHashMap;
use std::io::{BufRead, BufReader};
use std::process::{Command, Stdio};

/// Summary of a `notmuch dump` import.
#[derive(Debug, Clone, Default)]
pub struct ImportStats {
    /// Dump lines parsed.
    pub lines_read: u64,
    /// Messages in the index whose tags were updated.
    pub messages_matched: u64,
    /// Total tag rows written.
    pub tags_written: u64,
}

/// Run `notmuch dump --include=tags` and apply tags to `conn`.
///
/// # Errors
/// Returns `MailError::Io`, `MailError::Db`, or `MailError::Internal` if `notmuch` fails.
pub fn import_from_notmuch_cmd(conn: &mut Connection) -> Result<ImportStats, MailError> {
    let mut child = Command::new("notmuch")
        .args(["dump", "--include=tags"])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| MailError::Internal("failed to capture notmuch stdout".into()))?;
    let stats = import_notmuch_dump(conn, BufReader::new(stdout))?;
    let exit_status = child.wait()?;
    if !exit_status.success() {
        return Err(MailError::Internal(format!(
            "notmuch dump exited with status {exit_status}"
        )));
    }
    Ok(stats)
}

/// Parse a `notmuch dump` stream and apply tags (dropping `jev-*` and `new`) to `conn`.
///
/// # Errors
/// Returns `MailError::Io` or `MailError::Db` on failure.
pub fn import_notmuch_dump<R: BufRead>(
    conn: &mut Connection,
    reader: R,
) -> Result<ImportStats, MailError> {
    let mid_map = load_message_id_map(conn)?;
    let mut stats = ImportStats::default();

    let tx = conn.transaction()?;
    {
        let mut del_tags = tx.prepare_cached("DELETE FROM tags WHERE message_id = ?1")?;
        let mut ins_tag = tx.prepare_cached(
            "INSERT OR IGNORE INTO tags (message_id, tag) VALUES (?1, ?2)",
        )?;
        let mut upd_excl =
            tx.prepare_cached("UPDATE messages SET excluded_mask = ?1 WHERE id = ?2")?;
        for line_res in reader.lines() {
            let line = line_res?;
            let Some((msg_id_str, tags)) = parse_notmuch_dump_line(&line) else {
                continue;
            };
            stats.lines_read += 1;
            let Some(&db_id) = mid_map.get(msg_id_str.as_str()) else {
                continue;
            };
            stats.messages_matched += 1;
            del_tags.execute([db_id])?;
            let excl = i64::from(excluded_mask_for_tags(&tags));
            upd_excl.execute(params![excl, db_id])?;
            for tag in tags {
                ins_tag.execute(params![db_id, tag])?;
                stats.tags_written += 1;
            }
        }
    }
    tx.commit()?;
    rebuild_thread_rollups(conn)?;
    Ok(stats)
}

/// Parse one batch-tag `notmuch dump` line: `+tag1 +tag2 -- id:MSGID`, or ` -- id:MSGID`
/// for a message with no tags.
/// Drops tags starting with `jev-` and the tag `new`.
#[must_use]
pub fn parse_notmuch_dump_line(line: &str) -> Option<(String, Vec<String>)> {
    let trimmed = line.trim();
    if trimmed.is_empty() || trimmed.starts_with('#') {
        return None;
    }
    let (tags_part, query_part) = match trimmed.strip_prefix("-- ") {
        Some(query) => ("", query),
        None => trimmed.split_once(" -- ")?,
    };
    let raw_id = query_part.trim().strip_prefix("id:")?;
    let msg_id = decode_notmuch_token(raw_id);
    if msg_id.is_empty() {
        return None;
    }
    let mut tags = Vec::new();
    for tok in tags_part.split_whitespace() {
        if let Some(raw_tag) = tok.strip_prefix('+') {
            let tag = decode_notmuch_token(raw_tag);
            if !tag.is_empty() && tag != "new" && !tag.starts_with("jev-") {
                tags.push(tag);
            }
        }
    }
    Some((msg_id, tags))
}

fn decode_notmuch_token(tok: &str) -> String {
    let bytes = percent_decode(tok);
    String::from_utf8_lossy(&bytes).into_owned()
}

fn percent_decode(input: &str) -> Vec<u8> {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(hi), Some(lo)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2]))
        {
            out.push((hi << 4) | lo);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    out
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn load_message_id_map(conn: &Connection) -> Result<FxHashMap<String, i64>, MailError> {
    let mut map = FxHashMap::default();
    let mut stmt = conn.prepare("SELECT message_id, id FROM messages")?;
    let mut rows = stmt.query([])?;
    while let Some(row) = rows.next()? {
        map.insert(row.get(0)?, row.get(1)?);
    }
    Ok(map)
}
