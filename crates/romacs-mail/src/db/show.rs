//! Thread display (`show`) and MIME attachment extraction (`part`).

use crate::mime::{extract_part, parse_for_show};
use crate::model::{MAX_INLINE_BODY_BYTES, MAX_LINE_BYTES, MailError, ShowMessage};
use rusqlite::Connection;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

/// Reserve headroom for the JSON-RPC envelope around `{"messages":[...]}`.
const SHOW_REPLY_BUDGET: usize = MAX_LINE_BYTES - 512;

static TMP_SEQ: AtomicU64 = AtomicU64::new(1);

struct DbMsgRow {
    id: i64,
    message_id: String,
    date: i64,
    from_addr: String,
    to_addr: String,
    cc_addr: String,
    subject: String,
    encrypted: bool,
    signed: bool,
}

/// Return all messages in `thread_id` (oldest first), spilling bodies > 256 KiB into `tmp_dir`.
///
/// # Errors
/// Returns `MailError::NotFound`, `MailError::Db`, or `MailError::Io`.
pub fn show_thread(
    conn: &Connection,
    thread_id: i64,
    tmp_dir: &Path,
) -> Result<Vec<ShowMessage>, MailError> {
    let db_rows = load_messages(conn, "thread_id", thread_id)?;
    if db_rows.is_empty() {
        return Err(MailError::NotFound(format!("thread {thread_id} not found")));
    }
    show_rows(conn, db_rows, tmp_dir)
}

/// Return the one message `msg_id`, as `show_thread` returns each.
///
/// # Errors
/// Returns `MailError::NotFound`, `MailError::Db`, or `MailError::Io`.
pub fn show_message(conn: &Connection, msg_id: i64, tmp_dir: &Path) -> Result<Vec<ShowMessage>, MailError> {
    let db_rows = load_messages(conn, "id", msg_id)?;
    if db_rows.is_empty() {
        return Err(MailError::NotFound(format!("message {msg_id} not found")));
    }
    show_rows(conn, db_rows, tmp_dir)
}

fn show_rows(conn: &Connection, db_rows: Vec<DbMsgRow>, tmp_dir: &Path) -> Result<Vec<ShowMessage>, MailError> {
    let mut out = Vec::with_capacity(db_rows.len());
    for row in db_rows {
        let tags = load_message_tags(conn, row.id)?;
        let path = find_message_file(conn, row.id)?;
        let parsed = std::fs::read(&path).ok().map(|b| parse_for_show(&b));
        let (body, body_file, encrypted, signed, attachments) = match parsed {
            Some(p) => {
                let (b, bf) = spill_body_if_large(row.id, p.body, tmp_dir)?;
                (b, bf, row.encrypted || p.encrypted, row.signed || p.signed, p.attachments)
            }
            None => (Some(String::new()), None, row.encrypted, row.signed, Vec::new()),
        };
        out.push(ShowMessage {
            id: row.id,
            message_id: row.message_id,
            date: row.date,
            from: row.from_addr,
            to: row.to_addr,
            cc: row.cc_addr,
            subject: row.subject,
            tags,
            path,
            body,
            body_file,
            encrypted,
            signed,
            attachments,
        });
    }
    enforce_show_line_budget(&mut out, tmp_dir)?;
    Ok(out)
}

/// Ensure the serialized `show` reply fits under `MAX_LINE_BYTES` by spilling the largest
/// remaining inline bodies to `body_file` until within budget.
fn enforce_show_line_budget(msgs: &mut [ShowMessage], tmp_dir: &Path) -> Result<(), MailError> {
    loop {
        let payload = serde_json::json!({ "messages": msgs }).to_string();
        if payload.len() <= SHOW_REPLY_BUDGET {
            return Ok(());
        }
        let largest = msgs
            .iter()
            .enumerate()
            .filter_map(|(i, m)| m.body.as_ref().map(|b| (i, b.len())))
            .filter(|(_, len)| *len > 0)
            .max_by_key(|(_, len)| *len)
            .map(|(i, _)| i);
        let Some(idx) = largest else {
            return Ok(());
        };
        if let Some(body) = msgs[idx].body.take() {
            let file_path = write_body_tmp(msgs[idx].id, &body, tmp_dir)?;
            msgs[idx].body_file = Some(file_path);
        }
    }
}

fn write_body_tmp(msg_id: i64, body: &str, tmp_dir: &Path) -> Result<String, MailError> {
    std::fs::create_dir_all(tmp_dir)?;
    let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let file_path = tmp_dir.join(format!("body-{msg_id}-{seq}.txt"));
    std::fs::write(&file_path, body.as_bytes())?;
    Ok(file_path.to_string_lossy().into_owned())
}

/// Extract 1-based MIME attachment `part_no` from `message_id` into `tmp_dir` and return its path.
///
/// # Errors
/// Returns `MailError::NotFound`, `MailError::Db`, or `MailError::Io`.
pub fn extract_message_part(
    conn: &Connection,
    message_id: i64,
    part_no: usize,
    tmp_dir: &Path,
) -> Result<PathBuf, MailError> {
    let path = find_message_file(conn, message_id)?;
    if path.is_empty() {
        return Err(MailError::NotFound(format!("message {message_id} not found")));
    }
    let bytes = std::fs::read(&path)?;
    let extracted = extract_part(&bytes, part_no).ok_or_else(|| {
        MailError::NotFound(format!("part {part_no} not found in message {message_id}"))
    })?;
    std::fs::create_dir_all(tmp_dir)?;
    let safe_name = sanitize_filename(&extracted.name);
    let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let out_path = tmp_dir.join(format!("part-{message_id}-{part_no}-{seq}-{safe_name}"));
    std::fs::write(&out_path, &extracted.data)?;
    Ok(out_path)
}

fn spill_body_if_large(
    msg_id: i64,
    body: String,
    tmp_dir: &Path,
) -> Result<(Option<String>, Option<String>), MailError> {
    if body.len() <= MAX_INLINE_BODY_BYTES {
        return Ok((Some(body), None));
    }
    Ok((None, Some(write_body_tmp(msg_id, &body, tmp_dir)?)))
}

/// Messages whose `column` (`thread_id` or `id`) is `value`, oldest first.
fn load_messages(conn: &Connection, column: &str, value: i64) -> Result<Vec<DbMsgRow>, MailError> {
    let mut stmt = conn.prepare_cached(&format!(
        "SELECT id, message_id, date, from_addr, to_addr, cc_addr, subject, encrypted, signed
         FROM messages WHERE {column} = ?1 ORDER BY date ASC, id ASC"
    ))?;
    let iter = stmt.query_map([value], |r| {
        Ok(DbMsgRow {
            id: r.get(0)?,
            message_id: r.get(1)?,
            date: r.get(2)?,
            from_addr: r.get(3)?,
            to_addr: r.get(4)?,
            cc_addr: r.get(5)?,
            subject: r.get(6)?,
            encrypted: r.get::<_, i64>(7)? != 0,
            signed: r.get::<_, i64>(8)? != 0,
        })
    })?;
    let mut out = Vec::new();
    for item in iter {
        out.push(item?);
    }
    Ok(out)
}

fn load_message_tags(conn: &Connection, msg_id: i64) -> Result<Vec<String>, MailError> {
    let mut stmt =
        conn.prepare_cached("SELECT tag FROM tags WHERE message_id = ?1 ORDER BY tag ASC")?;
    let iter = stmt.query_map([msg_id], |r| r.get::<_, String>(0))?;
    let mut tags = Vec::new();
    for t in iter {
        tags.push(t?);
    }
    Ok(tags)
}

fn find_message_file(conn: &Connection, msg_id: i64) -> Result<String, MailError> {
    let mut stmt = conn.prepare_cached("SELECT path FROM files WHERE message_id = ?1")?;
    let iter = stmt.query_map([msg_id], |r| r.get::<_, String>(0))?;
    let mut first = None;
    for path_res in iter {
        let p = path_res?;
        if Path::new(&p).is_file() {
            return Ok(p);
        }
        if first.is_none() {
            first = Some(p);
        }
    }
    Ok(first.unwrap_or_default())
}

fn sanitize_filename(name: &str) -> String {
    let base = Path::new(name)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("attachment");
    let clean: String = base
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') {
                c
            } else {
                '_'
            }
        })
        .collect();
    if clean.is_empty() || clean == "." || clean == ".." {
        "attachment".into()
    } else {
        clean
    }
}
