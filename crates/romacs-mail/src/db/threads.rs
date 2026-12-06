//! Thread union-find construction and maintained `threads` / `thread_tags` rollups.

use crate::model::{EXCLUDED_TAGS, MailError};
use rusqlite::{Connection, params};
use rustc_hash::{FxHashMap, FxHashSet};

/// Union-Find over integer node indices for linking messages into threads.
struct DisjointSet {
    parent: Vec<usize>,
}

impl DisjointSet {
    fn new(len: usize) -> Self {
        Self {
            parent: (0..len).collect(),
        }
    }

    fn push(&mut self) -> usize {
        let id = self.parent.len();
        self.parent.push(id);
        id
    }

    fn find(&mut self, mut x: usize) -> usize {
        while self.parent[x] != x {
            self.parent[x] = self.parent[self.parent[x]];
            x = self.parent[x];
        }
        x
    }

    fn union(&mut self, a: usize, b: usize) {
        let ra = self.find(a);
        let rb = self.find(b);
        if ra != rb {
            if ra < rb {
                self.parent[rb] = ra;
            } else {
                self.parent[ra] = rb;
            }
        }
    }
}

/// Recompute `messages.thread_id` for all messages via union-find over
/// `message_id`, `in_reply_to`, and `references_ids`, then rebuild `threads` and `thread_tags`.
///
/// # Errors
/// Returns `MailError::Db` on `SQLite` failure.
pub fn rebuild_all_threads(conn: &mut Connection) -> Result<(), MailError> {
    let tx = conn.transaction()?;
    rebuild_all_threads_in(&tx)?;
    tx.commit()?;
    Ok(())
}

/// `rebuild_all_threads` inside the caller's open transaction.
///
/// # Errors
/// Returns `MailError::Db` on `SQLite` failure.
pub fn rebuild_all_threads_in(tx: &Connection) -> Result<(), MailError> {
    let rows = load_thread_edges(tx)?;
    let built = compute_thread_assignments(&rows);
    apply_thread_assignments(tx, &built.updates)?;
    save_dangling_refs(tx, &built.dangling)?;
    rebuild_thread_rollups_in(tx)
}

struct EdgeRow {
    id: i64,
    message_id: String,
    in_reply_to: String,
    references_ids: String,
}

fn load_thread_edges(conn: &Connection) -> Result<Vec<EdgeRow>, MailError> {
    let mut stmt = conn.prepare(
        "SELECT id, message_id, in_reply_to, references_ids FROM messages ORDER BY id ASC",
    )?;
    let iter = stmt.query_map([], |row| {
        Ok(EdgeRow {
            id: row.get(0)?,
            message_id: row.get(1)?,
            in_reply_to: row.get(2)?,
            references_ids: row.get(3)?,
        })
    })?;
    let mut out = Vec::new();
    for item in iter {
        out.push(item?);
    }
    Ok(out)
}

struct ThreadBuild {
    updates: Vec<(i64, i64)>,
    dangling: Vec<(String, i64)>,
}

fn compute_thread_assignments(rows: &[EdgeRow]) -> ThreadBuild {
    let mut dsu = DisjointSet::new(rows.len());
    let mut id_to_node: FxHashMap<&str, usize> = FxHashMap::default();
    id_to_node.reserve(rows.len() * 2);

    for (idx, row) in rows.iter().enumerate() {
        if let Some(&existing) = id_to_node.get(row.message_id.as_str()) {
            dsu.union(existing, idx);
        } else {
            id_to_node.insert(&row.message_id, idx);
        }
    }
    let dangling = link_references(rows, &mut dsu, &mut id_to_node);
    let updates = resolve_min_thread_ids(rows, &mut dsu);
    ThreadBuild { updates, dangling }
}

fn link_references<'a>(
    rows: &'a [EdgeRow],
    dsu: &mut DisjointSet,
    id_to_node: &mut FxHashMap<&'a str, usize>,
) -> Vec<(String, i64)> {
    let present_count = rows.len();
    let mut dangling: FxHashMap<&str, i64> = FxHashMap::default();
    for (idx, row) in rows.iter().enumerate() {
        for linked in row
            .in_reply_to
            .split_whitespace()
            .chain(row.references_ids.split_whitespace())
        {
            if linked.is_empty() {
                continue;
            }
            let target = *id_to_node.entry(linked).or_insert_with(|| dsu.push());
            dsu.union(idx, target);
            if target >= present_count {
                dangling.entry(linked).or_insert(row.id);
            }
        }
    }
    let mut out: Vec<(String, i64)> = dangling
        .into_iter()
        .map(|(mid, msg_id)| (mid.to_owned(), msg_id))
        .collect();
    out.sort_unstable_by(|a, b| a.0.cmp(&b.0));
    out
}

fn resolve_min_thread_ids(rows: &[EdgeRow], dsu: &mut DisjointSet) -> Vec<(i64, i64)> {
    let mut root_min_id: FxHashMap<usize, i64> = FxHashMap::default();
    let mut roots = Vec::with_capacity(rows.len());
    for (idx, row) in rows.iter().enumerate() {
        let root = dsu.find(idx);
        roots.push(root);
        root_min_id
            .entry(root)
            .and_modify(|min_id| *min_id = (*min_id).min(row.id))
            .or_insert(row.id);
    }
    rows.iter()
        .zip(roots)
        .map(|(row, root)| (row.id, root_min_id[&root]))
        .collect()
}

fn save_dangling_refs(tx: &Connection, dangling: &[(String, i64)]) -> Result<(), MailError> {
    tx.execute("DELETE FROM message_refs", [])?;
    {
        let mut stmt = tx.prepare_cached(
            "INSERT OR IGNORE INTO message_refs (ref_mid, message_id) VALUES (?1, ?2)",
        )?;
        for (ref_mid, msg_id) in dangling {
            stmt.execute(params![ref_mid, msg_id])?;
        }
    }
    Ok(())
}

fn apply_thread_assignments(tx: &Connection, updates: &[(i64, i64)]) -> Result<(), MailError> {
    let mut stmt = tx.prepare_cached("UPDATE messages SET thread_id = ?1 WHERE id = ?2 AND thread_id IS NOT ?1")?;
    for &(msg_id, thread_id) in updates {
        stmt.execute(params![thread_id, msg_id])?;
    }
    Ok(())
}

struct MsgSummary {
    id: i64,
    thread_id: i64,
    date: i64,
    from_name: String,
    subject: String,
    has_attach: i64,
}

/// Rebuild the entire `threads` and `thread_tags` tables from `messages` and `tags`.
///
/// # Errors
/// Returns `MailError::Db` on `SQLite` failure.
pub fn rebuild_thread_rollups(conn: &mut Connection) -> Result<(), MailError> {
    let tx = conn.transaction()?;
    rebuild_thread_rollups_in(&tx)?;
    tx.commit()?;
    Ok(())
}

fn rebuild_thread_rollups_in(tx: &Connection) -> Result<(), MailError> {
    let tags_by_msg = load_all_tags(tx)?;
    let msgs = load_all_summaries(tx)?;
    tx.execute("DELETE FROM threads", [])?;
    tx.execute("DELETE FROM thread_tags", [])?;
    {
        let mut ins_thread = tx.prepare_cached(
            "INSERT INTO threads (id, newest, subject, authors, total, unread, tags, attach, visible)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
        )?;
        let mut ins_tt = tx.prepare_cached(
            "INSERT INTO thread_tags (tag, visible, newest, thread_id) VALUES (?1, ?2, ?3, ?4)",
        )?;

        let mut start = 0;
        while start < msgs.len() {
            let tid = msgs[start].thread_id;
            let mut end = start + 1;
            while end < msgs.len() && msgs[end].thread_id == tid {
                end += 1;
            }
            write_thread_rollup(&msgs[start..end], &tags_by_msg, &mut ins_thread, &mut ins_tt)?;
            start = end;
        }
    }
    Ok(())
}

/// Refresh `threads` and `thread_tags` for a specific set of thread ids.
///
/// # Errors
/// Returns `MailError::Db` on `SQLite` failure.
pub fn refresh_threads(conn: &mut Connection, thread_ids: &[i64]) -> Result<(), MailError> {
    if thread_ids.is_empty() {
        return Ok(());
    }
    let mut unique: Vec<i64> = thread_ids.to_vec();
    unique.sort_unstable();
    unique.dedup();

    let tx = conn.transaction()?;
    for tid in unique {
        refresh_one_thread(&tx, tid)?;
    }
    tx.commit()?;
    Ok(())
}

/// Refresh a single thread inside an open transaction.
///
/// # Errors
/// Returns `MailError::Db` on `SQLite` failure.
pub fn refresh_one_thread(tx: &Connection, thread_id: i64) -> Result<(), MailError> {
    tx.execute("DELETE FROM threads WHERE id = ?1", [thread_id])?;
    tx.execute("DELETE FROM thread_tags WHERE thread_id = ?1", [thread_id])?;

    let msgs = load_thread_summaries(tx, thread_id)?;
    if msgs.is_empty() {
        return Ok(());
    }
    let mut tags_by_msg: FxHashMap<i64, Vec<String>> = FxHashMap::default();
    let mut tag_stmt = tx.prepare_cached("SELECT tag FROM tags WHERE message_id = ?1")?;
    for msg in &msgs {
        let mut tags = Vec::new();
        let rows = tag_stmt.query_map([msg.id], |r| r.get::<_, String>(0))?;
        for tag in rows {
            tags.push(tag?);
        }
        tags_by_msg.insert(msg.id, tags);
    }

    let mut ins_thread = tx.prepare_cached(
        "INSERT INTO threads (id, newest, subject, authors, total, unread, tags, attach, visible)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
    )?;
    let mut ins_tt = tx.prepare_cached(
        "INSERT INTO thread_tags (tag, visible, newest, thread_id) VALUES (?1, ?2, ?3, ?4)",
    )?;
    write_thread_rollup(&msgs, &tags_by_msg, &mut ins_thread, &mut ins_tt)
}

fn load_all_tags(conn: &Connection) -> Result<FxHashMap<i64, Vec<String>>, MailError> {
    let mut map: FxHashMap<i64, Vec<String>> = FxHashMap::default();
    let mut stmt = conn.prepare("SELECT message_id, tag FROM tags")?;
    let mut rows = stmt.query([])?;
    while let Some(row) = rows.next()? {
        let msg_id: i64 = row.get(0)?;
        let tag: String = row.get(1)?;
        map.entry(msg_id).or_default().push(tag);
    }
    Ok(map)
}

fn load_all_summaries(conn: &Connection) -> Result<Vec<MsgSummary>, MailError> {
    let mut stmt = conn.prepare(
        "SELECT id, thread_id, date, from_name, subject, has_attach
         FROM messages ORDER BY thread_id ASC, date ASC, id ASC",
    )?;
    let rows = stmt.query_map([], map_summary)?;
    let mut out = Vec::new();
    for r in rows {
        out.push(r?);
    }
    Ok(out)
}

fn load_thread_summaries(conn: &Connection, thread_id: i64) -> Result<Vec<MsgSummary>, MailError> {
    let mut stmt = conn.prepare_cached(
        "SELECT id, thread_id, date, from_name, subject, has_attach
         FROM messages WHERE thread_id = ?1 ORDER BY date ASC, id ASC",
    )?;
    let rows = stmt.query_map([thread_id], map_summary)?;
    let mut out = Vec::new();
    for r in rows {
        out.push(r?);
    }
    Ok(out)
}

fn map_summary(row: &rusqlite::Row<'_>) -> rusqlite::Result<MsgSummary> {
    Ok(MsgSummary {
        id: row.get(0)?,
        thread_id: row.get(1)?,
        date: row.get(2)?,
        from_name: row.get(3)?,
        subject: row.get(4)?,
        has_attach: row.get(5)?,
    })
}

struct ThreadRollup<'a> {
    thread_id: i64,
    newest: i64,
    subject: &'a str,
    authors: String,
    total: i64,
    unread: i64,
    tags: String,
    attach: i64,
    visible: i64,
    tag_visibility: FxHashMap<&'a str, bool>,
}

fn summarize_thread<'a>(
    msgs: &'a [MsgSummary],
    tags_by_msg: &'a FxHashMap<i64, Vec<String>>,
) -> ThreadRollup<'a> {
    let mut newest = msgs[0].date;
    let mut authors = Vec::new();
    let mut seen_authors: FxHashSet<&str> = FxHashSet::default();
    let mut unread = 0i64;
    let mut attach = 0i64;
    let mut visible = 0i64;
    let mut tag_visibility: FxHashMap<&str, bool> = FxHashMap::default();

    for msg in msgs {
        newest = newest.max(msg.date);
        attach |= i64::from(msg.has_attach != 0);
        if !msg.from_name.is_empty() && seen_authors.insert(&msg.from_name) {
            authors.push(msg.from_name.as_str());
        }
        let mtags = tags_by_msg.get(&msg.id).map_or(&[][..], Vec::as_slice);
        let excluded = mtags.iter().any(|t| EXCLUDED_TAGS.contains(&t.as_str()));
        visible |= i64::from(!excluded);
        unread += i64::from(mtags.iter().any(|t| t == "unread"));
        for t in mtags {
            tag_visibility
                .entry(t.as_str())
                .and_modify(|v| *v |= !excluded)
                .or_insert(!excluded);
        }
    }
    let mut sorted_tags: Vec<&str> = tag_visibility.keys().copied().collect();
    sorted_tags.sort_unstable();
    ThreadRollup {
        thread_id: msgs[0].thread_id,
        newest,
        subject: &msgs[0].subject,
        authors: authors.join(", "),
        total: i64::try_from(msgs.len()).unwrap_or(0),
        unread,
        tags: sorted_tags.join(" "),
        attach,
        visible,
        tag_visibility,
    }
}

fn write_thread_rollup(
    msgs: &[MsgSummary],
    tags_by_msg: &FxHashMap<i64, Vec<String>>,
    ins_thread: &mut rusqlite::CachedStatement<'_>,
    ins_tt: &mut rusqlite::CachedStatement<'_>,
) -> Result<(), MailError> {
    let r = summarize_thread(msgs, tags_by_msg);
    ins_thread.execute(params![
        r.thread_id,
        r.newest,
        r.subject,
        r.authors,
        r.total,
        r.unread,
        r.tags,
        r.attach,
        r.visible
    ])?;
    for (tag, vis) in r.tag_visibility {
        ins_tt.execute(params![tag, i64::from(vis), r.newest, r.thread_id])?;
    }
    Ok(())
}

/// Resolve thread id for a newly inserted message in incremental mode, merging threads if needed.
/// Returns `(assigned_thread_id, merged_old_thread_ids)`.
///
/// # Errors
/// Returns `MailError::Db` on `SQLite` failure.
pub fn resolve_incremental_thread(
    tx: &Connection,
    msg_db_id: i64,
    message_id: &str,
    in_reply_to: &[String],
    references: &[String],
) -> Result<(i64, Vec<i64>), MailError> {
    let mut linked_threads = Vec::new();
    let mut by_mid = tx.prepare_cached("SELECT thread_id FROM messages WHERE message_id = ?1")?;
    let mut by_ref = tx.prepare_cached(
        "SELECT DISTINCT m.thread_id
         FROM message_refs r
         JOIN messages m ON m.id = r.message_id
         WHERE r.ref_mid = ?1 AND m.id != ?2",
    )?;
    let mut ins_ref = tx.prepare_cached(
        "INSERT OR IGNORE INTO message_refs (ref_mid, message_id) VALUES (?1, ?2)",
    )?;
    for target in in_reply_to.iter().chain(references.iter()) {
        if target.is_empty() {
            continue;
        }
        if let Ok(tid) = by_mid.query_row([target], |r| r.get::<_, i64>(0)) {
            linked_threads.push(tid);
        } else {
            let siblings = by_ref.query_map(params![target, msg_db_id], |r| r.get::<_, i64>(0))?;
            for tid in siblings {
                linked_threads.push(tid?);
            }
            ins_ref.execute(params![target, msg_db_id])?;
        }
    }
    let children = by_ref.query_map(params![message_id, msg_db_id], |r| r.get::<_, i64>(0))?;
    for tid in children {
        linked_threads.push(tid?);
    }
    tx.execute("DELETE FROM message_refs WHERE ref_mid = ?1", [message_id])?;

    linked_threads.sort_unstable();
    linked_threads.dedup();
    let Some(&winner) = linked_threads.first() else {
        return Ok((msg_db_id, Vec::new()));
    };
    let merged: Vec<i64> = linked_threads.into_iter().skip(1).collect();
    if !merged.is_empty() {
        let mut upd = tx.prepare_cached("UPDATE messages SET thread_id = ?1 WHERE thread_id = ?2")?;
        for &old_tid in &merged {
            upd.execute(params![winner, old_tid])?;
        }
    }
    tx.execute(
        "UPDATE messages SET thread_id = ?1 WHERE id = ?2",
        params![winner, msg_db_id],
    )?;
    Ok((winner, merged))
}
