//! Tag mutation in `SQLite` and Maildir flag mirroring (honoring `readonly`).

use crate::db::index::update_message_excluded_mask;
use crate::db::search::params_to_values;
use crate::db::threads::refresh_one_thread;
use crate::maildir::{apply_flag_rename, is_archive_export_folder, plan_flag_rename};
use crate::model::MailError;
use crate::query::compiler::compile_message_where;
use rusqlite::{Connection, params};
use rustc_hash::FxHashSet;
use std::path::Path;

const SYNCED_FLAG_TAGS: [&str; 4] = ["unread", "flagged", "replied", "deleted"];

/// Outcome of a `tag` operation.
#[derive(Debug, Clone)]
pub struct TagResult {
    /// Number of messages whose tags changed.
    pub messages_changed: u64,
    /// Sorted list of thread ids whose rollup rows were updated.
    pub changed_threads: Vec<i64>,
}

/// Apply `add` and `remove` tags to messages matching `query` (no default spam/deleted/muted exclusion).
///
/// When `readonly` is false and any of `unread`, `flagged`, `replied`, `deleted` is changed,
/// the message's Maildir files are renamed on disk and updated in `files`.
///
/// # Errors
/// Returns `MailError::Query`, `MailError::Db`, or `MailError::Io`.
pub fn apply_tags(
    conn: &mut Connection,
    query: &str,
    add: &[String],
    remove: &[String],
    now_unix: i64,
    utc_offset: i64,
    readonly: bool,
) -> Result<TagResult, MailError> {
    apply_tags_shown(conn, query, false, add, remove, now_unix, utc_offset, readonly)
}

/// [`apply_tags`], but with `shown` the messages a view shows: those
/// `query` matches less the default spam/deleted/muted exclusions it
/// does not name, as a search applies them.
///
/// # Errors
/// Returns `MailError::Query`, `MailError::Db`, or `MailError::Io`.
#[allow(clippy::too_many_arguments)]
pub fn apply_tags_shown(
    conn: &mut Connection,
    query: &str,
    shown: bool,
    add: &[String],
    remove: &[String],
    now_unix: i64,
    utc_offset: i64,
    readonly: bool,
) -> Result<TagResult, MailError> {
    let (msg_where, args) = compile_message_where(query, now_unix, utc_offset, shown)?;
    let targets = find_matching_messages(conn, &msg_where, &args)?;
    apply_tags_to(conn, targets, add, remove, readonly)
}

/// Apply `add` and `remove` tags to the given `(message, thread)` ids, mirroring
/// Maildir flags as [`apply_tags`] does.
///
/// # Errors
/// Returns `MailError::Db` or `MailError::Io`.
pub fn apply_tags_to(
    conn: &mut Connection,
    targets: Vec<(i64, i64)>,
    add: &[String],
    remove: &[String],
    readonly: bool,
) -> Result<TagResult, MailError> {
    if targets.is_empty() || (add.is_empty() && remove.is_empty()) {
        return Ok(TagResult {
            messages_changed: 0,
            changed_threads: Vec::new(),
        });
    }

    let touches_maildir_flags = !readonly
        && add
            .iter()
            .chain(remove.iter())
            .any(|t| SYNCED_FLAG_TAGS.contains(&t.as_str()));

    let spam_target = spam_retrain_target(add, remove);
    let mut changed_msgs = Vec::new();
    let mut spam_retrain_msgs = Vec::new();
    let mut changed_threads = FxHashSet::default();
    let tx = conn.transaction()?;
    for (msg_id, thread_id) in targets {
        let (any_changed, spam_changed) = mutate_message_tags(&tx, msg_id, add, remove)?;
        if any_changed {
            update_message_excluded_mask(&tx, msg_id)?;
            changed_msgs.push(msg_id);
            changed_threads.insert(thread_id);
        }
        if spam_changed {
            spam_retrain_msgs.push(msg_id);
        }
    }
    if touches_maildir_flags {
        for &msg_id in &changed_msgs {
            mirror_maildir_flags(&tx, msg_id)?;
        }
    }
    let mut thread_list: Vec<i64> = changed_threads.into_iter().collect();
    thread_list.sort_unstable();
    for &tid in &thread_list {
        refresh_one_thread(&tx, tid)?;
    }
    tx.commit()?;

    if let Some(target) = spam_target
        && !spam_retrain_msgs.is_empty()
    {
        crate::spam::retrain_messages(conn, &spam_retrain_msgs, target)?;
    }

    Ok(TagResult {
        messages_changed: u64::try_from(changed_msgs.len()).unwrap_or(0),
        changed_threads: thread_list,
    })
}

fn spam_retrain_target(add: &[String], remove: &[String]) -> Option<crate::spam::SpamClass> {
    let adds_spam = add.iter().any(|t| t == "spam");
    let removes_spam = remove.iter().any(|t| t == "spam");
    match (adds_spam, removes_spam) {
        (true, false) => Some(crate::spam::SpamClass::Spam),
        (false, true) => Some(crate::spam::SpamClass::Ham),
        _ => None,
    }
}

fn find_matching_messages(
    conn: &Connection,
    msg_where: &str,
    args: &[crate::query::compiler::SqlParam],
) -> Result<Vec<(i64, i64)>, MailError> {
    let sql = format!("SELECT m.id, m.thread_id FROM messages m WHERE {msg_where}");
    let vals = params_to_values(args);
    let mut stmt = conn.prepare(&sql)?;
    let iter = stmt.query_map(rusqlite::params_from_iter(vals), |r| {
        Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?))
    })?;
    let mut out = Vec::new();
    for item in iter {
        out.push(item?);
    }
    Ok(out)
}

fn mutate_message_tags(
    tx: &Connection,
    msg_id: i64,
    add: &[String],
    remove: &[String],
) -> Result<(bool, bool), MailError> {
    let mut changed = false;
    let mut spam_changed = false;
    let mut ins = tx.prepare_cached("INSERT OR IGNORE INTO tags (message_id, tag) VALUES (?1, ?2)")?;
    for tag in add {
        if !tag.is_empty() && ins.execute(params![msg_id, tag])? > 0 {
            changed = true;
            if tag == "spam" {
                spam_changed = true;
            }
        }
    }
    let mut del = tx.prepare_cached("DELETE FROM tags WHERE message_id = ?1 AND tag = ?2")?;
    for tag in remove {
        if !tag.is_empty() && del.execute(params![msg_id, tag])? > 0 {
            changed = true;
            if tag == "spam" {
                spam_changed = true;
            }
        }
    }
    Ok((changed, spam_changed))
}

fn mirror_maildir_flags(tx: &Connection, msg_id: i64) -> Result<(), MailError> {
    let tags = {
        let mut stmt = tx.prepare_cached("SELECT tag FROM tags WHERE message_id = ?1")?;
        let iter = stmt.query_map([msg_id], |r| r.get::<_, String>(0))?;
        let mut out = Vec::new();
        for t in iter {
            out.push(t?);
        }
        out
    };
    let paths = {
        let mut stmt = tx.prepare_cached("SELECT folder, path FROM files WHERE message_id = ?1")?;
        let iter = stmt.query_map([msg_id], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
        let mut out = Vec::new();
        for p in iter {
            out.push(p?);
        }
        out
    };
    for (folder, old_str) in paths {
        if is_archive_export_folder(&folder) {
            continue;
        }
        let old_path = Path::new(&old_str);
        if !old_path.is_file() {
            continue;
        }
        if let Some(new_path) = plan_flag_rename(old_path, &tags) {
            apply_flag_rename(old_path, &new_path)?;
            let new_str = new_path.to_string_lossy();
            tx.execute(
                "UPDATE files SET path = ?1 WHERE path = ?2",
                params![new_str.as_ref(), old_str],
            )?;
        }
    }
    Ok(())
}
