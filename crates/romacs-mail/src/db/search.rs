//! Search compilation execution, result materialization, thread count, and page reads.

use crate::db::fast_index::FastIndex;
use crate::model::{MailError, SearchReply, ThreadRow};
use crate::query::compiler::{CompiledSearch, SqlParam, compile_search};
use rusqlite::{Connection, types::Value};

/// Clear all materialized `search_results` rows (called on daemon startup).
///
/// # Errors
/// Returns `MailError::Db` on `SQLite` failure.
pub fn clear_search_results(conn: &Connection) -> Result<(), MailError> {
    conn.execute("DELETE FROM search_results", [])?;
    Ok(())
}

/// Drop one materialized `search_results` slot.
///
/// # Errors
/// Returns `MailError::Db` on `SQLite` failure.
pub fn drop_search_result(conn: &Connection, search_id: i64) -> Result<(), MailError> {
    conn.execute("DELETE FROM search_results WHERE search_id = ?1", [search_id])?;
    Ok(())
}

/// Convert `SqlParam` slice into owned `rusqlite::types::Value` vec.
#[must_use]
pub fn params_to_values(params: &[SqlParam]) -> Vec<Value> {
    params
        .iter()
        .map(|p| match p {
            SqlParam::Int(n) => Value::Integer(*n),
            SqlParam::Text(s) => Value::Text(s.clone()),
        })
        .collect()
}

/// Convert JSON argument array from `SearchReply` into `rusqlite::types::Value` vec.
#[must_use]
pub fn json_args_to_values(args: &[serde_json::Value]) -> Vec<Value> {
    args.iter()
        .map(|v| match v {
            serde_json::Value::Number(n) => {
                n.as_i64().map_or_else(|| Value::Text(n.to_string()), Value::Integer)
            }
            serde_json::Value::String(s) => Value::Text(s.clone()),
            serde_json::Value::Bool(b) => Value::Integer(i64::from(*b)),
            serde_json::Value::Null => Value::Null,
            other => Value::Text(other.to_string()),
        })
        .collect()
}

/// Compile `query`, materializing into `search_results` when needed, and return `{from, where, args}`.
///
/// # Errors
/// Returns `MailError::Query` or `MailError::Db` on failure.
pub fn execute_search(
    conn: &mut Connection,
    fast: Option<&FastIndex>,
    query: &str,
    now_unix: i64,
    utc_offset: i64,
    search_id: i64,
) -> Result<SearchReply, MailError> {
    match compile_search(query, now_unix, utc_offset)? {
        CompiledSearch::Direct(reply) => Ok(reply),
        CompiledSearch::FtsFast {
            fts_match,
            excl_mask,
        } => {
            if let Some(fi) = fast {
                fi.materialize_fts(conn, search_id, &fts_match, excl_mask)?;
            } else {
                materialize_fts_sql(conn, search_id, &fts_match, excl_mask)?;
            }
            Ok(SearchReply {
                from: "search_result_rows".into(),
                where_clause: "_search_id = ?".into(),
                args: vec![serde_json::Value::from(search_id)],
                search: Some(search_id),
            })
        }
        CompiledSearch::Materialize { msg_where, args } => {
            materialize_search(conn, search_id, &msg_where, &args)?;
            Ok(SearchReply {
                from: "search_result_rows".into(),
                where_clause: "_search_id = ?".into(),
                args: vec![serde_json::Value::from(search_id)],
                search: Some(search_id),
            })
        }
    }
}

fn materialize_fts_sql(
    conn: &mut Connection,
    search_id: i64,
    fts_match: &str,
    excl_mask: u8,
) -> Result<(), MailError> {
    let tx = conn.transaction()?;
    tx.execute("DELETE FROM search_results WHERE search_id = ?1", [search_id])?;
    let sql = "INSERT INTO search_results (search_id, newest, id)
               SELECT ?1, t.newest, t.id
               FROM (SELECT DISTINCT m.thread_id
                     FROM fts JOIN messages m ON m.id = fts.rowid
                     WHERE fts MATCH ?2 AND (m.excluded_mask & ?3) = 0) matched
               JOIN threads t ON t.id = matched.thread_id
               ORDER BY t.newest DESC, t.id ASC";
    tx.execute(sql, rusqlite::params![search_id, fts_match, i64::from(excl_mask)])?;
    tx.commit()?;
    Ok(())
}

fn materialize_search(
    conn: &mut Connection,
    search_id: i64,
    msg_where: &str,
    args: &[SqlParam],
) -> Result<(), MailError> {
    let tx = conn.transaction()?;
    tx.execute("DELETE FROM search_results WHERE search_id = ?1", [search_id])?;

    let sql = format!(
        "INSERT INTO search_results (search_id, newest, id)
         SELECT ?, t.newest, t.id
         FROM (SELECT DISTINCT m.thread_id FROM messages m WHERE {msg_where}) matched
         JOIN threads t ON t.id = matched.thread_id
         ORDER BY t.newest DESC, t.id ASC"
    );
    let mut vals = Vec::with_capacity(args.len() + 1);
    vals.push(Value::Integer(search_id));
    vals.extend(params_to_values(args));
    tx.execute(&sql, rusqlite::params_from_iter(vals))?;
    tx.commit()?;
    Ok(())
}

/// Count threads matching `query` (read-only).
///
/// # Errors
/// Returns `MailError::Query` or `MailError::Db` on failure.
pub fn execute_count(
    conn: &Connection,
    fast: Option<&FastIndex>,
    query: &str,
    now_unix: i64,
    utc_offset: i64,
) -> Result<i64, MailError> {
    match compile_search(query, now_unix, utc_offset)? {
        CompiledSearch::Direct(reply) => count_direct(conn, &reply),
        CompiledSearch::FtsFast {
            fts_match,
            excl_mask,
        } => {
            if let Some(fi) = fast {
                return fi.count_fts(conn, &fts_match, excl_mask);
            }
            let count: i64 = conn.query_row(
                "SELECT COUNT(DISTINCT m.thread_id)
                 FROM fts JOIN messages m ON m.id = fts.rowid
                 WHERE fts MATCH ?1 AND (m.excluded_mask & ?2) = 0",
                rusqlite::params![fts_match, i64::from(excl_mask)],
                |r| r.get(0),
            )?;
            Ok(count)
        }
        CompiledSearch::Materialize { msg_where, args } => {
            let sql = format!(
                "SELECT COUNT(DISTINCT m.thread_id) FROM messages m WHERE {msg_where}"
            );
            let vals = params_to_values(&args);
            let count: i64 =
                conn.query_row(&sql, rusqlite::params_from_iter(vals), |r| r.get(0))?;
            Ok(count)
        }
    }
}

fn count_direct(conn: &Connection, reply: &SearchReply) -> Result<i64, MailError> {
    if reply.from == "thread_tag_rows" && reply.where_clause == "_tag = ? AND _visible = 1" {
        let vals = json_args_to_values(&reply.args);
        let count: i64 = conn.query_row(
            "SELECT COUNT(*) FROM thread_tags WHERE tag = ? AND visible = 1",
            rusqlite::params_from_iter(vals),
            |r| r.get(0),
        )?;
        return Ok(count);
    }
    let sql = if reply.where_clause.is_empty() {
        format!("SELECT COUNT(*) FROM {}", reply.from)
    } else {
        format!("SELECT COUNT(*) FROM {} WHERE {}", reply.from, reply.where_clause)
    };
    let vals = json_args_to_values(&reply.args);
    let count: i64 = conn.query_row(&sql, rusqlite::params_from_iter(vals), |r| r.get(0))?;
    Ok(count)
}

/// Read up to `limit` `ThreadRow`s from a `SearchReply` (ordered by `newest DESC, id ASC`).
///
/// # Errors
/// Returns `MailError::Db` on `SQLite` failure.
pub fn read_thread_page(
    conn: &Connection,
    reply: &SearchReply,
    limit: usize,
) -> Result<Vec<ThreadRow>, MailError> {
    let where_part = if reply.where_clause.is_empty() {
        String::new()
    } else {
        format!(" WHERE ({})", reply.where_clause)
    };
    let sql = format!(
        "SELECT id, newest, subject, authors, total, unread, tags, attach
         FROM {}{where_part}
         ORDER BY newest DESC, id ASC
         LIMIT {limit}",
        reply.from
    );
    let vals = json_args_to_values(&reply.args);
    let mut rows = Vec::with_capacity(limit);
    collect_rows(conn, &sql, vals, &mut rows)?;
    Ok(rows)
}

/// Read a subsequent keyset page past `(last_newest, last_id)` as `romacs-rows-sql` does.
///
/// # Errors
/// Returns `MailError::Db` on `SQLite` failure.
pub fn read_thread_page_after(
    conn: &Connection,
    reply: &SearchReply,
    last_newest: i64,
    last_id: i64,
    limit: usize,
) -> Result<Vec<ThreadRow>, MailError> {
    let base_where = if reply.where_clause.is_empty() {
        "1 = 1"
    } else {
        reply.where_clause.as_str()
    };
    let mut rows = Vec::with_capacity(limit);
    let arm1 = format!(
        "SELECT id, newest, subject, authors, total, unread, tags, attach
         FROM {} WHERE ({base_where}) AND (newest = ?) AND (id > ?)
         ORDER BY newest DESC, id ASC LIMIT {limit}",
        reply.from
    );
    let mut vals1 = json_args_to_values(&reply.args);
    vals1.push(Value::Integer(last_newest));
    vals1.push(Value::Integer(last_id));
    collect_rows(conn, &arm1, vals1, &mut rows)?;

    if rows.len() < limit {
        let rem = limit - rows.len();
        let arm2 = format!(
            "SELECT id, newest, subject, authors, total, unread, tags, attach
             FROM {} WHERE ({base_where}) AND (newest < ?)
             ORDER BY newest DESC, id ASC LIMIT {rem}",
            reply.from
        );
        let mut vals2 = json_args_to_values(&reply.args);
        vals2.push(Value::Integer(last_newest));
        collect_rows(conn, &arm2, vals2, &mut rows)?;
    }
    Ok(rows)
}

fn collect_rows(
    conn: &Connection,
    sql: &str,
    vals: Vec<Value>,
    out: &mut Vec<ThreadRow>,
) -> Result<(), MailError> {
    let mut stmt = conn.prepare(sql)?;
    let iter = stmt.query_map(rusqlite::params_from_iter(vals), |row| {
        Ok(ThreadRow {
            id: row.get(0)?,
            newest: row.get(1)?,
            subject: row.get(2)?,
            authors: row.get(3)?,
            total: row.get(4)?,
            unread: row.get(5)?,
            tags: row.get(6)?,
            attach: row.get(7)?,
        })
    })?;
    for r in iter {
        out.push(r?);
    }
    Ok(())
}
