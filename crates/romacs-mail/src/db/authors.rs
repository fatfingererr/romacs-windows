//! Thread ids that are authors' addresses.
//!
//! Mailers write a parent's author into `References` and `In-Reply-To` as a
//! bare `<user@host>` (VM: `<addr> Weekday, date`), and `mime::msgid` takes
//! it as an id unless it is this message's own From, To or Cc.  As an id it
//! joins every thread that cites that author.  The rule: a token that is
//! some indexed message's sender address and no indexed message's id names
//! an author, not a parent.

use rusqlite::{Connection, OptionalExtension, params};
use rustc_hash::FxHashSet;

use crate::mime::ParsedForIndex;
use crate::model::MailError;

/// Drop the author tokens of `parsed`'s thread ids before it is stored.
/// One sender lookup per token that is no indexed id (`is_sender`).
///
/// # Errors
/// Returns `MailError::Db` on `SQLite` failure.
pub fn drop_authors(conn: &Connection, parsed: &mut ParsedForIndex) -> Result<(), MailError> {
    parsed.in_reply_to = keep_links(conn, std::mem::take(&mut parsed.in_reply_to))?;
    parsed.references = keep_links(conn, std::mem::take(&mut parsed.references))?;
    Ok(())
}

fn keep_links(conn: &Connection, ids: Vec<String>) -> Result<Vec<String>, MailError> {
    let mut out = Vec::with_capacity(ids.len());
    for id in ids {
        if is_message(conn, &id)? || !is_sender(conn, &id)? {
            out.push(id);
        }
    }
    Ok(out)
}

/// Whether `token` is the address of some indexed message's sender.  The
/// `fts` from column finds candidates by the address's words; the stored
/// `from_addr` decides, in SQL before the limit, so look-alikes (the same
/// words in another address) cannot crowd the sender out.
///
/// # Errors
/// Returns `MailError::Db` on `SQLite` failure.
pub fn is_sender(conn: &Connection, token: &str) -> Result<bool, MailError> {
    let words: Vec<&str> = token.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).collect();
    if words.is_empty() || !token.contains('@') {
        return Ok(false);
    }
    let query = format!("from_addr:\"{}\"", words.join(" "));
    let mut stmt = conn.prepare_cached(
        "SELECT m.from_addr FROM fts JOIN messages m ON m.id = fts.rowid
         WHERE fts MATCH ?1
           AND (lower(m.from_addr) = ?2 OR instr(lower(m.from_addr), '<' || ?2 || '>') > 0)
         LIMIT 64",
    )?;
    let token = token.to_ascii_lowercase();
    let mut rows = stmt.query(params![query, token])?;
    while let Some(row) = rows.next()? {
        if address_of(&row.get::<_, String>(0)?).is_some_and(|a| a == token) {
            return Ok(true);
        }
    }
    Ok(false)
}

fn is_message(conn: &Connection, token: &str) -> Result<bool, MailError> {
    let mut stmt = conn.prepare_cached("SELECT 1 FROM messages WHERE message_id = ?1")?;
    Ok(stmt.query_row([token], |_| Ok(())).optional()?.is_some())
}

/// Drop author tokens from every stored message, for a whole index at once
/// (after a bulk load, or an upgrade): one pass over the rows against the
/// set of all senders.  Returns how many messages changed.
///
/// # Errors
/// Returns `MailError::Db` on `SQLite` failure.
pub fn drop_stored_authors(conn: &Connection) -> Result<usize, MailError> {
    let senders = sender_addresses(conn)?;
    let mut hits = Vec::new();
    {
        let mut stmt = conn.prepare("SELECT id, in_reply_to, references_ids FROM messages")?;
        let rows = stmt.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?)))?;
        for row in rows {
            let (id, irt, refs) = row?;
            let named = |s: &str| s.split_whitespace().any(|t| senders.contains(&t.to_ascii_lowercase()));
            if named(&irt) || named(&refs) {
                hits.push((id, irt, refs));
            }
        }
    }
    let mut upd = conn.prepare_cached("UPDATE messages SET in_reply_to = ?1, references_ids = ?2 WHERE id = ?3")?;
    let mut changed = 0;
    for (id, irt, refs) in hits {
        let keep = |s: &str| -> Result<String, MailError> {
            let mut out = Vec::new();
            for t in s.split_whitespace() {
                if !senders.contains(&t.to_ascii_lowercase()) || is_message(conn, t)? {
                    out.push(t);
                }
            }
            Ok(out.join(" "))
        };
        let (new_irt, new_refs) = (keep(&irt)?, keep(&refs)?);
        if new_irt != irt || new_refs != refs {
            upd.execute(params![new_irt, new_refs, id])?;
            changed += 1;
        }
    }
    Ok(changed)
}

/// Every sender's address, lower-cased.
///
/// # Errors
/// Returns `MailError::Db` on `SQLite` failure.
pub fn sender_addresses(conn: &Connection) -> Result<FxHashSet<String>, MailError> {
    let mut stmt = conn.prepare("SELECT DISTINCT from_addr FROM messages")?;
    let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
    let mut out = FxHashSet::default();
    for row in rows {
        if let Some(addr) = address_of(&row?) {
            out.insert(addr);
        }
    }
    Ok(out)
}

/// The address in a stored `Name <addr>` or bare `addr`, lower-cased.
fn address_of(from: &str) -> Option<String> {
    let addr = match (from.rfind('<'), from.rfind('>')) {
        (Some(open), Some(close)) if open < close => &from[open + 1..close],
        _ => from.trim(),
    };
    addr.contains('@').then(|| addr.to_ascii_lowercase())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::schema::open_writer;

    fn index_with(rows: &[(i64, &str, &str, &str)]) -> (tempfile::TempDir, Connection) {
        let dir = tempfile::tempdir().expect("tempdir");
        let conn = open_writer(&dir.path().join("index.sqlite")).expect("open");
        for &(id, mid, from, refs) in rows {
            conn.execute(
                "INSERT INTO messages (id, message_id, thread_id, date, from_addr, from_name, to_addr, cc_addr, subject, references_ids)
                 VALUES (?1, ?2, ?1, 0, ?3, '', '', '', '', ?4)",
                params![id, mid, from, refs],
            )
            .expect("insert");
            conn.execute("INSERT INTO fts (rowid, subject, from_addr, to_addr, body) VALUES (?1, '', ?2, '', '')", params![id, from])
                .expect("fts");
        }
        (dir, conn)
    }

    #[test]
    fn senders_found_by_exact_address() {
        let (_d, conn) = index_with(&[(1, "a@x.example.org", "Ann Example <Ann@Example.org>", "")]);
        assert!(is_sender(&conn, "ann@example.org").unwrap());
        assert!(is_sender(&conn, "ANN@example.org").unwrap());
        assert!(!is_sender(&conn, "ann.x@example.org").unwrap());
        assert!(!is_sender(&conn, "a@x.example.org").unwrap());
        assert!(!is_sender(&conn, "no-at-sign").unwrap());
        assert!(!is_sender(&conn, "\"@").unwrap());
    }

    #[test]
    fn sender_found_behind_many_look_alikes() {
        let look_alikes: Vec<(i64, String, String)> = (1..=80)
            .map(|i| (i, format!("m{i}@x.example.org"), format!("Ann <ann@example.org.alias{i}>")))
            .collect();
        let mut rows: Vec<(i64, &str, &str, &str)> =
            look_alikes.iter().map(|(i, mid, from)| (*i, mid.as_str(), from.as_str(), "")).collect();
        rows.push((81, "a@x.example.org", "Ann Example <ann@example.org>", ""));
        let (_d, conn) = index_with(&rows);
        assert!(is_sender(&conn, "ann@example.org").unwrap());
    }

    #[test]
    fn arriving_message_keeps_ids_and_drops_authors() {
        let (_d, conn) = index_with(&[
            (1, "a@x.example.org", "Ann Example <ann@example.org>", ""),
            (2, "bob@example.org", "Bob <bob@example.org>", ""),
        ]);
        let mut parsed = ParsedForIndex {
            in_reply_to: vec!["ann@example.org".into()],
            references: vec!["a@x.example.org".into(), "ann@example.org".into(), "gone@y.example.org".into(), "bob@example.org".into()],
            ..ParsedForIndex::default()
        };
        drop_authors(&conn, &mut parsed).unwrap();
        assert!(parsed.in_reply_to.is_empty());
        assert_eq!(parsed.references, ["a@x.example.org", "gone@y.example.org", "bob@example.org"]);
    }

    #[test]
    fn stored_authors_dropped_in_one_pass() {
        let (_d, conn) = index_with(&[
            (1, "a@x.example.org", "Ann Example <ann@example.org>", ""),
            (2, "b@x.example.org", "Cy <cy@example.org>", "a@x.example.org Ann@example.org"),
            (3, "c@x.example.org", "Cy <cy@example.org>", "a@x.example.org"),
        ]);
        assert_eq!(drop_stored_authors(&conn).unwrap(), 1);
        let refs: String = conn.query_row("SELECT references_ids FROM messages WHERE id = 2", [], |r| r.get(0)).unwrap();
        assert_eq!(refs, "a@x.example.org");
    }

    #[test]
    fn sender_addresses_from_stored_from() {
        assert_eq!(address_of("Ann Example <Ann@Example.org>").as_deref(), Some("ann@example.org"));
        assert_eq!(address_of("ann@example.org").as_deref(), Some("ann@example.org"));
        assert_eq!(address_of("Unknown"), None);
    }
}
