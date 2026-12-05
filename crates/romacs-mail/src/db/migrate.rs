//! Index upgrades keyed on `PRAGMA user_version`, run when the writer opens.

use crate::db::threads::rebuild_all_threads_in;
use crate::mime::{msgid, parse_thread_ids};
use crate::model::MailError;
use rusqlite::{Connection, TransactionBehavior, params};
use rustc_hash::FxHashSet;

/// Version 1: thread ids come from `<...>` ids only (`mime::msgid`).
const THREAD_IDS_VERSION: i64 = 1;

/// Bring an index written by an older daemon up to date.  Files are read
/// first; the rows, the threads and the version then change in one
/// immediate transaction, which a second writer waits for and then finds
/// done.  A file that could not be read leaves its row as it was and the
/// version unset, so the next writer tries again.
///
/// # Errors
/// Returns `MailError::Db` on `SQLite` failure.
pub fn upgrade(conn: &mut Connection) -> Result<(), MailError> {
    if version(conn)? >= THREAD_IDS_VERSION {
        return Ok(());
    }
    let started = std::time::Instant::now();
    let senders = sender_addresses(conn)?;
    let shared = shared_dangling(conn)?;
    let mut failed = 0usize;
    let reread: Vec<(i64, Vec<String>, Vec<String>)> = load_suspects(conn, &senders, &shared.messages)?
        .into_iter()
        .filter_map(|s| {
            if s.path.is_empty() {
                // No file left to read: what can be kept, kept.
                return Some((s.id, plausible_only(&s.in_reply_to), plausible_only(&s.references)));
            }
            match std::fs::read(&s.path) {
                Ok(raw) => {
                    let (irt, refs) = parse_thread_ids(&raw);
                    Some((s.id, irt, refs))
                }
                Err(_) => {
                    failed += 1;
                    None
                }
            }
        })
        .collect();
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    if version(&tx)? >= THREAD_IDS_VERSION {
        return Ok(());
    }
    let empty: bool = tx.query_row("SELECT NOT EXISTS (SELECT 1 FROM messages)", [], |r| r.get(0))?;
    if !empty {
        {
            let mut upd =
                tx.prepare_cached("UPDATE messages SET in_reply_to = ?1, references_ids = ?2 WHERE id = ?3")?;
            let mut known = tx.prepare_cached("SELECT EXISTS (SELECT 1 FROM messages WHERE message_id = ?1)")?;
            // A sender's address that is no message's id names an author.
            let mut link = |t: &String| -> Result<bool, MailError> {
                Ok(!senders.contains(&t.to_ascii_lowercase()) || known.query_row([t], |r| r.get(0))?)
            };
            for (id, irt, refs) in &reread {
                let irt = keep(irt, &mut link)?;
                let refs = keep(refs, &mut link)?;
                upd.execute(params![irt.join(" "), refs.join(" "), id])?;
            }
        }
        rebuild_all_threads_in(&tx)?;
    }
    if failed == 0 {
        tx.pragma_update(None, "user_version", THREAD_IDS_VERSION)?;
    }
    tx.commit()?;
    if !empty {
        eprintln!(
            "romacs-mail: rethreaded index ({} messages re-read, {} shared dangling ids, {} files unreadable{}) in {} ms",
            reread.len(),
            shared.tokens,
            failed,
            if failed > 0 { ", tried again next start" } else { "" },
            started.elapsed().as_millis()
        );
    }
    Ok(())
}

fn keep<'a>(
    ids: &'a [String],
    link: &mut impl FnMut(&String) -> Result<bool, MailError>,
) -> Result<Vec<&'a str>, MailError> {
    let mut out = Vec::new();
    for id in ids {
        if link(id)? {
            out.push(id.as_str());
        }
    }
    Ok(out)
}

fn version(conn: &Connection) -> Result<i64, MailError> {
    Ok(conn.query_row("PRAGMA user_version", [], |r| r.get(0))?)
}

struct Suspect {
    id: i64,
    in_reply_to: String,
    references: String,
    path: String,
}

/// Ids no indexed message has that two or more messages refer to, and
/// those messages.  Older parsing took such tokens from prose (an alias, a
/// list address); one shared joins replies that have nothing else in
/// common.  A real parent missing from the index is one too: re-reading
/// its replies finds the same ids again.
struct SharedDangling {
    tokens: usize,
    messages: FxHashSet<i64>,
}

fn shared_dangling(conn: &Connection) -> Result<SharedDangling, MailError> {
    let mut known = FxHashSet::default();
    {
        let mut stmt = conn.prepare("SELECT message_id FROM messages")?;
        for row in stmt.query_map([], |r| r.get::<_, String>(0))? {
            known.insert(row?);
        }
    }
    let mut by_token: rustc_hash::FxHashMap<String, Vec<i64>> = rustc_hash::FxHashMap::default();
    let mut stmt = conn.prepare("SELECT id, in_reply_to, references_ids FROM messages")?;
    let rows = stmt.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?)))?;
    for row in rows {
        let (id, irt, refs) = row?;
        let mut seen = FxHashSet::default();
        for token in irt.split_whitespace().chain(refs.split_whitespace()) {
            if !known.contains(token) && seen.insert(token) {
                by_token.entry(token.to_owned()).or_default().push(id);
            }
        }
    }
    let mut out = SharedDangling { tokens: 0, messages: FxHashSet::default() };
    for ids in by_token.into_values().filter(|ids| ids.len() >= 2) {
        out.tokens += 1;
        out.messages.extend(ids);
    }
    Ok(out)
}

/// Messages whose stored ids older parsing got wrong, or that share a
/// dangling id, with a file to re-read.
fn load_suspects(
    conn: &Connection,
    senders: &FxHashSet<String>,
    shared: &FxHashSet<i64>,
) -> Result<Vec<Suspect>, MailError> {
    let mut found = Vec::new();
    {
        let mut stmt = conn.prepare("SELECT id, in_reply_to, references_ids FROM messages")?;
        let rows = stmt.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?)))?;
        for row in rows {
            let (id, irt, refs) = row?;
            if suspect(&irt, &refs, senders) || shared.contains(&id) {
                found.push((id, irt, refs));
            }
        }
    }
    let mut path = conn.prepare("SELECT path FROM files WHERE message_id = ?1 LIMIT 1")?;
    found
        .into_iter()
        .map(|(id, in_reply_to, references)| {
            let path: String = path.query_row([id], |r| r.get(0)).unwrap_or_default();
            Ok(Suspect { id, in_reply_to, references, path })
        })
        .collect()
}

/// Every sender's address, lower-cased: older parsing took these from
/// comments as ids, and as ids they merge unrelated threads.
fn sender_addresses(conn: &Connection) -> Result<FxHashSet<String>, MailError> {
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

/// Whether stored ids look wrong: a token that is no id, several
/// `In-Reply-To` tokens (a comment that held an address), or a token that is
/// some sender's address.
fn suspect(in_reply_to: &str, references: &str, senders: &FxHashSet<String>) -> bool {
    in_reply_to.split_whitespace().count() > 1
        || in_reply_to
            .split_whitespace()
            .chain(references.split_whitespace())
            .any(|t| !msgid::plausible(t) || senders.contains(&t.to_ascii_lowercase()))
}

fn plausible_only(stored: &str) -> Vec<String> {
    stored.split_whitespace().filter(|t| msgid::plausible(t)).map(str::to_owned).collect()
}

#[cfg(test)]
mod tests {
    use super::{address_of, suspect};
    use rustc_hash::FxHashSet;

    #[test]
    fn suspects_are_split_free_text_or_senders() {
        let senders: FxHashSet<String> = ["ann@example.org".to_owned()].into_iter().collect();
        assert!(!suspect("a@x.example.org", "b@x.example.org c@x.example.org", &senders));
        assert!(suspect("Ann Example's message of \"Wed,", "", &senders));
        assert!(suspect("", "a@x.example.org message from Ann Example ann@example.org", &senders));
        assert!(suspect("a@x.example.org ann@example.org", "", &senders));
        assert!(suspect("", "a@x.example.org Ann@Example.org", &senders));
        assert!(suspect("ann@example.org", "", &senders));
    }

    #[test]
    fn sender_addresses_from_stored_from() {
        assert_eq!(address_of("Ann Example <Ann@Example.org>").as_deref(), Some("ann@example.org"));
        assert_eq!(address_of("ann@example.org").as_deref(), Some("ann@example.org"));
        assert_eq!(address_of("Unknown"), None);
    }
}
