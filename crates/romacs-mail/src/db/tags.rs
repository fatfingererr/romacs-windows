//! Every tag with its thread count, and every folder (`tags`): what the
//! home shows and query completion offers.

use crate::db::eval::Clock;
use crate::db::fast_index::FastIndex;
use crate::db::search::execute_count;
use crate::model::{EXCLUDED_TAGS, MailError};
use rusqlite::Connection;
use serde::Serialize;

/// A tag and how many threads `tag:TAG` finds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TagCount {
    /// Tag name.
    pub tag: String,
    /// Threads `count {query: "tag:TAG"}` gives.
    pub threads: i64,
}

/// Every tag by name with its thread count.  A query naming `spam`,
/// `deleted` or `muted` drops only the other two, so those three are
/// counted as `count` counts them; the rest come from one pass over the
/// per-tag thread index, visible threads only.
///
/// # Errors
/// Returns `MailError::Db` on `SQLite` failure.
pub fn tag_counts(
    conn: &Connection,
    fast: Option<&FastIndex>,
    now_unix: i64,
    utc_offset: i64,
) -> Result<Vec<TagCount>, MailError> {
    let mut stmt = conn.prepare_cached(
        "SELECT tag, SUM(visible) FROM thread_tags GROUP BY tag ORDER BY tag",
    )?;
    let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))?;
    let mut out = Vec::new();
    for row in rows {
        let (tag, visible) = row?;
        let threads = if EXCLUDED_TAGS.contains(&tag.as_str()) {
            execute_count(conn, fast, &format!("tag:{tag}"), Clock { now: now_unix, utc_offset })?
        } else {
            visible
        };
        out.push(TagCount { tag, threads });
    }
    Ok(out)
}

/// Every folder a message file is in, by name.
///
/// # Errors
/// Returns `MailError::Db` on `SQLite` failure.
pub fn folders(conn: &Connection) -> Result<Vec<String>, MailError> {
    let mut stmt = conn.prepare_cached("SELECT DISTINCT folder FROM files ORDER BY folder")?;
    let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
    Ok(rows.collect::<Result<_, _>>()?)
}
