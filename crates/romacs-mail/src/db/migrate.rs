//! Index upgrades keyed on `PRAGMA user_version`, run when the writer opens.

use crate::db::threads::rebuild_all_threads;
use crate::mime::{msgid, parse_thread_ids};
use crate::model::MailError;
use rusqlite::{Connection, params};

/// Version 1: thread ids come from `<...>` ids only (`mime::msgid`).
const THREAD_IDS_VERSION: i64 = 1;

/// Bring an index written by an older daemon up to date.
///
/// # Errors
/// Returns `MailError::Db` on `SQLite` failure.
pub fn upgrade(conn: &mut Connection) -> Result<(), MailError> {
    let version: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    if version < THREAD_IDS_VERSION {
        let empty: bool = conn.query_row("SELECT NOT EXISTS (SELECT 1 FROM messages)", [], |r| r.get(0))?;
        if !empty {
            let started = std::time::Instant::now();
            let reread = reread_thread_ids(conn)?;
            rebuild_all_threads(conn)?;
            eprintln!(
                "romacs-mail: rethreaded index ({reread} messages re-read) in {} ms",
                started.elapsed().as_millis()
            );
        }
        conn.pragma_update(None, "user_version", THREAD_IDS_VERSION)?;
    }
    Ok(())
}

/// Re-read `In-Reply-To` / `References` of every message whose stored ids
/// hold free text, which older parsing split into word "ids".
fn reread_thread_ids(conn: &mut Connection) -> Result<usize, MailError> {
    let suspects = load_suspects(conn)?;
    let count = suspects.len();
    let tx = conn.transaction()?;
    {
        let mut upd = tx.prepare_cached("UPDATE messages SET in_reply_to = ?1, references_ids = ?2 WHERE id = ?3")?;
        for s in suspects {
            let (irt, refs) = std::fs::read(&s.path)
                .map(|raw| parse_thread_ids(&raw))
                .unwrap_or_else(|_| (plausible_only(&s.in_reply_to), plausible_only(&s.references)));
            upd.execute(params![irt.join(" "), refs.join(" "), s.id])?;
        }
    }
    tx.commit()?;
    Ok(count)
}

struct Suspect {
    id: i64,
    in_reply_to: String,
    references: String,
    path: String,
}

fn load_suspects(conn: &Connection) -> Result<Vec<Suspect>, MailError> {
    let mut stmt = conn.prepare(
        "SELECT m.id, m.in_reply_to, m.references_ids,
                COALESCE((SELECT f.path FROM files f WHERE f.message_id = m.id LIMIT 1), '')
         FROM messages m",
    )?;
    let rows = stmt.query_map([], |r| {
        Ok(Suspect { id: r.get(0)?, in_reply_to: r.get(1)?, references: r.get(2)?, path: r.get(3)? })
    })?;
    let mut out = Vec::new();
    for row in rows {
        let row = row?;
        if suspect(&row.in_reply_to, &row.references) {
            out.push(row);
        }
    }
    Ok(out)
}

/// Whether stored ids look like split free text: a token that is no id, or
/// several `In-Reply-To` tokens (a comment that held an address).
fn suspect(in_reply_to: &str, references: &str) -> bool {
    in_reply_to.split_whitespace().count() > 1
        || in_reply_to.split_whitespace().chain(references.split_whitespace()).any(|t| !msgid::plausible(t))
}

fn plausible_only(stored: &str) -> Vec<String> {
    stored.split_whitespace().filter(|t| msgid::plausible(t)).map(str::to_owned).collect()
}

#[cfg(test)]
mod tests {
    use super::suspect;

    #[test]
    fn suspects_are_split_free_text() {
        assert!(!suspect("a@x.example.org", "b@x.example.org c@x.example.org"));
        assert!(suspect("Ann Example's message of \"Wed,", ""));
        assert!(suspect("", "a@x.example.org message from Ann Example ann@example.org"));
        assert!(suspect("a@x.example.org ann@example.org", ""));
    }
}
