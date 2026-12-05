//! `SQLite` storage, training, idempotent retraining, and arrival scoring for `spam`.

use super::bayes::{BayesParams, CorpusCounts, TokenCounts, score_token_counts};
use super::tokenize::{TokenInput, extract_addresses, tokenize};
use crate::mime::{ParsedForIndex, parse_for_index};
use crate::model::MailError;
use rayon::prelude::*;
use rusqlite::{Connection, OptionalExtension, params};
use rustc_hash::{FxHashMap, FxHashSet};
use serde::Serialize;
use std::path::PathBuf;
use std::time::Instant;

/// Maximum ham messages sampled for initial training (newest first).
pub const MAX_TRAIN_HAM: usize = 30_000;
/// Maximum spam messages sampled for initial training (newest first).
pub const MAX_TRAIN_SPAM: usize = 30_000;
/// Per-sender cap during initial training so no single bulk sender skews token counts.
const MAX_PER_SENDER: usize = 25;

/// `SQLite` DDL for the Bayes spam classifier tables.
pub const SPAM_SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS spam_tokens (
    token TEXT PRIMARY KEY,
    spam  INTEGER NOT NULL DEFAULT 0,
    ham   INTEGER NOT NULL DEFAULT 0
) WITHOUT ROWID;

CREATE TABLE IF NOT EXISTS spam_meta (
    id    INTEGER PRIMARY KEY CHECK (id = 1),
    nspam INTEGER NOT NULL DEFAULT 0,
    nham  INTEGER NOT NULL DEFAULT 0
);

CREATE TABLE IF NOT EXISTS spam_trained (
    message_id INTEGER PRIMARY KEY,
    trained_as TEXT NOT NULL CHECK (trained_as IN ('spam', 'ham'))
);

CREATE TABLE IF NOT EXISTS spam_known (
    addr TEXT PRIMARY KEY
) WITHOUT ROWID;
";

/// Training label for a message.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpamClass {
    Spam,
    Ham,
}

impl SpamClass {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Spam => "spam",
            Self::Ham => "ham",
        }
    }

    #[must_use]
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "spam" => Some(Self::Spam),
            "ham" => Some(Self::Ham),
            _ => None,
        }
    }
}

/// Summary returned by initial training.
#[derive(Debug, Clone, Default, Serialize)]
pub struct TrainStats {
    pub ham: u32,
    pub spam: u32,
    pub tokens: usize,
    pub known_correspondents: usize,
    pub elapsed_ms: u64,
}

struct Candidate {
    msg_id: i64,
    class: SpamClass,
    path: PathBuf,
}

struct RetrainItem {
    msg_id: i64,
    prev: Option<SpamClass>,
    tokens: FxHashSet<String>,
}

/// Return true if `spam_meta` has been initialized (prevents repeating auto-training).
///
/// # Errors
/// Returns `MailError::Db` on `SQLite` failure.
pub fn has_meta(conn: &Connection) -> Result<bool, MailError> {
    let exists: Option<i64> = conn
        .query_row("SELECT 1 FROM spam_meta WHERE id = 1", [], |r| r.get(0))
        .optional()?;
    Ok(exists.is_some())
}

/// Read global trained spam/ham counts from `spam_meta`.
///
/// # Errors
/// Returns `MailError::Db` on `SQLite` failure.
pub fn load_corpus_counts(conn: &Connection) -> Result<CorpusCounts, MailError> {
    let row: Option<(i64, i64)> = conn
        .query_row("SELECT nspam, nham FROM spam_meta WHERE id = 1", [], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })
        .optional()?;
    Ok(row.map_or(CorpusCounts::default(), |(s, h)| CorpusCounts {
        nspam: u32::try_from(s.max(0)).unwrap_or(u32::MAX),
        nham: u32::try_from(h.max(0)).unwrap_or(u32::MAX),
    }))
}

/// Return true if any address in `from_header` is in `spam_known`.
///
/// # Errors
/// Returns `MailError::Db` on `SQLite` failure.
pub fn is_known_correspondent(conn: &Connection, from_header: &str) -> Result<bool, MailError> {
    let addrs = extract_addresses(from_header);
    if addrs.is_empty() {
        return Ok(false);
    }
    let mut stmt = conn.prepare_cached("SELECT 1 FROM spam_known WHERE addr = ?1")?;
    for addr in addrs {
        if stmt.query_row([&addr], |_| Ok(())).optional()?.is_some() {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Record recipient addresses of a `sent` message as known correspondents.
///
/// # Errors
/// Returns `MailError::Db` on `SQLite` failure.
pub fn record_sent_recipients(
    tx: &Connection,
    to_addr: &str,
    cc_addr: &str,
) -> Result<(), MailError> {
    let mut stmt = tx.prepare_cached("INSERT OR IGNORE INTO spam_known (addr) VALUES (?1)")?;
    for addr in extract_addresses(to_addr)
        .into_iter()
        .chain(extract_addresses(cc_addr))
    {
        stmt.execute([addr])?;
    }
    Ok(())
}

/// Score a parsed incoming message against `spam_tokens` and `spam_meta`.
/// Returns `Ok(None)` when the classifier has not been trained on both classes yet.
///
/// # Errors
/// Returns `MailError::Db` on `SQLite` failure.
pub fn classify_parsed(
    conn: &Connection,
    parsed: &ParsedForIndex,
    params: BayesParams,
) -> Result<Option<f64>, MailError> {
    let corpus = load_corpus_counts(conn)?;
    if corpus.nspam == 0 || corpus.nham == 0 {
        return Ok(None);
    }
    let known = is_known_correspondent(conn, &parsed.from_addr)?;
    let tokens = tokenize(&TokenInput {
        subject: &parsed.subject,
        from: &parsed.from_addr,
        to: &parsed.to_addr,
        body: &parsed.body_text,
        auth_fail: parsed.auth_fail,
        known_correspondent: known,
    });
    let counts = lookup_token_counts(conn, &tokens)?;
    Ok(Some(score_token_counts(&counts, corpus, params)))
}

/// Train the classifier from scratch using the current index (`sent` + known correspondents
/// + read non-spam mail as ham; `tag:spam` + Spam/Junk folders as spam).
///
/// # Errors
/// Returns `MailError::Db` on `SQLite` failure.
pub fn train_initial(conn: &mut Connection) -> Result<TrainStats, MailError> {
    let started = Instant::now();
    let known = collect_known_correspondents(conn)?;
    let spam_ids = select_spam_ids(conn, MAX_TRAIN_SPAM)?;
    let spam_set: FxHashSet<i64> = spam_ids.iter().copied().collect();
    let ham_ids = select_ham_ids(conn, &known, &spam_set, MAX_TRAIN_HAM)?;

    let mut candidates = resolve_candidate_paths(conn, &spam_ids, SpamClass::Spam)?;
    candidates.extend(resolve_candidate_paths(conn, &ham_ids, SpamClass::Ham)?);
    let (counts, trained, nspam, nham) = count_candidates_parallel(&candidates, &known);
    write_trained_model(conn, &known, &counts, &trained, nspam, nham)?;

    let elapsed_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
    Ok(TrainStats {
        ham: nham,
        spam: nspam,
        tokens: counts.len(),
        known_correspondents: known.len(),
        elapsed_ms,
    })
}

/// Idempotently train or move `msg_ids` into `target` class (`Spam` or `Ham`).
/// Returns the number of messages whose training class changed.
///
/// # Errors
/// Returns `MailError::Db` on `SQLite` failure.
pub fn retrain_messages(
    conn: &mut Connection,
    msg_ids: &[i64],
    target: SpamClass,
) -> Result<usize, MailError> {
    if msg_ids.is_empty() {
        return Ok(0);
    }
    let items = prepare_retrain_items(conn, msg_ids, target)?;
    if items.is_empty() {
        return Ok(0);
    }
    apply_retrain_items(conn, &items, target)?;
    Ok(items.len())
}

fn lookup_token_counts(
    conn: &Connection,
    tokens: &FxHashSet<String>,
) -> Result<Vec<TokenCounts>, MailError> {
    let mut stmt = conn.prepare_cached("SELECT spam, ham FROM spam_tokens WHERE token = ?1")?;
    let mut out = Vec::with_capacity(tokens.len());
    for tok in tokens {
        if let Some((s, h)) = stmt
            .query_row([tok], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)))
            .optional()?
        {
            out.push(TokenCounts {
                spam: u32::try_from(s.max(0)).unwrap_or(u32::MAX),
                ham: u32::try_from(h.max(0)).unwrap_or(u32::MAX),
            });
        }
    }
    Ok(out)
}

fn collect_known_correspondents(conn: &Connection) -> Result<FxHashSet<String>, MailError> {
    let mut stmt = conn.prepare(
        "SELECT m.to_addr, m.cc_addr
         FROM tags t
         JOIN messages m ON m.id = t.message_id
         WHERE t.tag = 'sent'",
    )?;
    let mut known = FxHashSet::default();
    let mut rows = stmt.query([])?;
    while let Some(row) = rows.next()? {
        let to_addr: String = row.get(0)?;
        let cc_addr: String = row.get(1)?;
        known.extend(extract_addresses(&to_addr));
        known.extend(extract_addresses(&cc_addr));
    }
    Ok(known)
}

fn is_spam_folder(folder: &str) -> bool {
    let leaf = folder.rsplit('/').next().unwrap_or(folder);
    leaf.eq_ignore_ascii_case("spam") || leaf.eq_ignore_ascii_case("junk")
}

fn select_spam_ids(conn: &Connection, limit: usize) -> Result<Vec<i64>, MailError> {
    let mut by_id: FxHashMap<i64, (i64, String)> = FxHashMap::default();
    let mut tag_stmt = conn.prepare(
        "SELECT m.id, m.date, m.from_addr
         FROM tags t JOIN messages m ON m.id = t.message_id
         WHERE t.tag = 'spam'",
    )?;
    let mut rows = tag_stmt.query([])?;
    while let Some(row) = rows.next()? {
        by_id.insert(row.get(0)?, (row.get(1)?, row.get(2)?));
    }
    collect_spam_folder_ids(conn, &mut by_id)?;
    Ok(newest_capped_by_sender(by_id, limit, MAX_PER_SENDER))
}

fn collect_spam_folder_ids(
    conn: &Connection,
    by_id: &mut FxHashMap<i64, (i64, String)>,
) -> Result<(), MailError> {
    let mut folder_stmt = conn.prepare("SELECT DISTINCT folder FROM files")?;
    let spam_folders: Vec<String> = folder_stmt
        .query_map([], |r| r.get::<_, String>(0))?
        .filter_map(Result::ok)
        .filter(|f| is_spam_folder(f))
        .collect();
    let mut msg_stmt = conn.prepare(
        "SELECT f.message_id, m.date, m.from_addr
         FROM files f JOIN messages m ON m.id = f.message_id
         WHERE f.folder = ?1
           AND NOT EXISTS (SELECT 1 FROM tags t WHERE t.message_id = m.id AND t.tag = 'sent')",
    )?;
    for folder in spam_folders {
        let mut rows = msg_stmt.query([&folder])?;
        while let Some(row) = rows.next()? {
            by_id.entry(row.get(0)?).or_insert((row.get(1)?, row.get(2)?));
        }
    }
    Ok(())
}

fn select_ham_ids(
    conn: &Connection,
    known: &FxHashSet<String>,
    spam_ids: &FxHashSet<i64>,
    limit: usize,
) -> Result<Vec<i64>, MailError> {
    let mut out = collect_sent_ham(conn, spam_ids, limit)?;
    if out.len() < limit {
        collect_received_ham(conn, known, spam_ids, limit, &mut out)?;
    }
    Ok(out)
}

fn collect_sent_ham(
    conn: &Connection,
    spam_ids: &FxHashSet<i64>,
    limit: usize,
) -> Result<Vec<i64>, MailError> {
    let mut stmt = conn.prepare(
        "SELECT m.id
         FROM tags t JOIN messages m ON m.id = t.message_id
         WHERE t.tag = 'sent'
         ORDER BY m.date DESC, m.id DESC",
    )?;
    let mut out = Vec::new();
    let mut rows = stmt.query([])?;
    while out.len() < limit
        && let Some(row) = rows.next()?
    {
        let id: i64 = row.get(0)?;
        if !spam_ids.contains(&id) {
            out.push(id);
        }
    }
    Ok(out)
}

fn collect_received_ham(
    conn: &Connection,
    known: &FxHashSet<String>,
    spam_ids: &FxHashSet<i64>,
    limit: usize,
    out: &mut Vec<i64>,
) -> Result<(), MailError> {
    let unread = load_unread_ids(conn)?;
    let mut seen: FxHashSet<i64> = out.iter().copied().collect();
    let mut per_sender: FxHashMap<String, usize> = FxHashMap::default();
    let mut stmt = conn.prepare(
        "SELECT id, from_addr, excluded_mask FROM messages ORDER BY date DESC, id DESC",
    )?;
    let mut rows = stmt.query([])?;
    while out.len() < limit
        && let Some(row) = rows.next()?
    {
        let id: i64 = row.get(0)?;
        let excl: i64 = row.get(2)?;
        if excl != 0 || spam_ids.contains(&id) || seen.contains(&id) {
            continue;
        }
        let from_addr: String = row.get(1)?;
        let addrs = extract_addresses(&from_addr);
        if !addrs.iter().any(|a| known.contains(a)) && unread.contains(&id) {
            continue;
        }
        let sender_key = addrs.first().cloned().unwrap_or_default();
        let count = per_sender.entry(sender_key).or_insert(0);
        if *count >= MAX_PER_SENDER {
            continue;
        }
        *count += 1;
        seen.insert(id);
        out.push(id);
    }
    Ok(())
}

fn load_unread_ids(conn: &Connection) -> Result<FxHashSet<i64>, MailError> {
    let mut stmt = conn.prepare("SELECT message_id FROM tags WHERE tag = 'unread'")?;
    let rows = stmt.query_map([], |r| r.get::<_, i64>(0))?;
    let mut set = FxHashSet::default();
    for r in rows {
        set.insert(r?);
    }
    Ok(set)
}

fn newest_capped_by_sender(
    by_id: FxHashMap<i64, (i64, String)>,
    limit: usize,
    per_sender_cap: usize,
) -> Vec<i64> {
    let mut rows: Vec<(i64, i64, String)> = by_id
        .into_iter()
        .map(|(id, (date, from))| (id, date, from))
        .collect();
    rows.sort_unstable_by(|a, b| b.1.cmp(&a.1).then_with(|| b.0.cmp(&a.0)));
    let mut counts: FxHashMap<String, usize> = FxHashMap::default();
    let mut out = Vec::with_capacity(rows.len().min(limit));
    for (id, _, from) in rows {
        if out.len() >= limit {
            break;
        }
        let key = extract_addresses(&from).into_iter().next().unwrap_or_default();
        let c = counts.entry(key).or_insert(0);
        if *c >= per_sender_cap {
            continue;
        }
        *c += 1;
        out.push(id);
    }
    out
}

fn resolve_candidate_paths(
    conn: &Connection,
    ids: &[i64],
    class: SpamClass,
) -> Result<Vec<Candidate>, MailError> {
    let mut stmt = conn.prepare_cached("SELECT path FROM files WHERE message_id = ?1 LIMIT 1")?;
    let mut out = Vec::with_capacity(ids.len());
    for &msg_id in ids {
        if let Some(path) = stmt
            .query_row([msg_id], |r| r.get::<_, String>(0))
            .optional()?
        {
            out.push(Candidate {
                msg_id,
                class,
                path: PathBuf::from(path),
            });
        }
    }
    Ok(out)
}

type TokenMap = FxHashMap<String, (u32, u32)>;

fn count_candidates_parallel(
    candidates: &[Candidate],
    known: &FxHashSet<String>,
) -> (TokenMap, Vec<(i64, SpamClass)>, u32, u32) {
    let parsed: Vec<(i64, SpamClass, FxHashSet<String>)> = candidates
        .par_iter()
        .filter_map(|c| {
            let bytes = std::fs::read(&c.path).ok()?;
            let p = parse_for_index(&bytes);
            let is_known = extract_addresses(&p.from_addr)
                .iter()
                .any(|a| known.contains(a));
            let toks = tokenize(&TokenInput {
                subject: &p.subject,
                from: &p.from_addr,
                to: &p.to_addr,
                body: &p.body_text,
                auth_fail: p.auth_fail,
                known_correspondent: is_known,
            });
            Some((c.msg_id, c.class, toks))
        })
        .collect();

    let mut counts: TokenMap = FxHashMap::default();
    let mut trained = Vec::with_capacity(parsed.len());
    let mut nspam = 0u32;
    let mut nham = 0u32;
    for (msg_id, class, toks) in parsed {
        trained.push((msg_id, class));
        match class {
            SpamClass::Spam => nspam = nspam.saturating_add(1),
            SpamClass::Ham => nham = nham.saturating_add(1),
        }
        for tok in toks {
            let entry = counts.entry(tok).or_insert((0, 0));
            match class {
                SpamClass::Spam => entry.0 = entry.0.saturating_add(1),
                SpamClass::Ham => entry.1 = entry.1.saturating_add(1),
            }
        }
    }
    (counts, trained, nspam, nham)
}

fn write_trained_model(
    conn: &mut Connection,
    known: &FxHashSet<String>,
    counts: &TokenMap,
    trained: &[(i64, SpamClass)],
    nspam: u32,
    nham: u32,
) -> Result<(), MailError> {
    let tx = conn.transaction()?;
    tx.execute_batch(
        "DELETE FROM spam_tokens;
         DELETE FROM spam_meta;
         DELETE FROM spam_trained;
         DELETE FROM spam_known;",
    )?;
    {
        let mut ins_known = tx.prepare_cached("INSERT INTO spam_known (addr) VALUES (?1)")?;
        for addr in known {
            ins_known.execute([addr])?;
        }
        let mut ins_tok = tx.prepare_cached(
            "INSERT INTO spam_tokens (token, spam, ham) VALUES (?1, ?2, ?3)",
        )?;
        for (tok, &(s, h)) in counts {
            ins_tok.execute(params![tok, i64::from(s), i64::from(h)])?;
        }
        let mut ins_tr = tx.prepare_cached(
            "INSERT INTO spam_trained (message_id, trained_as) VALUES (?1, ?2)",
        )?;
        for &(msg_id, class) in trained {
            ins_tr.execute(params![msg_id, class.as_str()])?;
        }
        tx.execute(
            "INSERT INTO spam_meta (id, nspam, nham) VALUES (1, ?1, ?2)",
            params![i64::from(nspam), i64::from(nham)],
        )?;
    }
    tx.commit()?;
    Ok(())
}

fn prepare_retrain_items(
    conn: &Connection,
    msg_ids: &[i64],
    target: SpamClass,
) -> Result<Vec<RetrainItem>, MailError> {
    let mut seen = FxHashSet::default();
    let mut items = Vec::new();
    let mut tr_stmt =
        conn.prepare_cached("SELECT trained_as FROM spam_trained WHERE message_id = ?1")?;
    for &msg_id in msg_ids {
        if !seen.insert(msg_id) {
            continue;
        }
        let prev = tr_stmt
            .query_row([msg_id], |r| r.get::<_, String>(0))
            .optional()?
            .and_then(|s| SpamClass::parse(&s));
        if prev == Some(target) {
            continue;
        }
        if let Some(tokens) = tokenize_message_from_db(conn, msg_id)? {
            items.push(RetrainItem {
                msg_id,
                prev,
                tokens,
            });
        }
    }
    Ok(items)
}

fn tokenize_message_from_db(
    conn: &Connection,
    msg_id: i64,
) -> Result<Option<FxHashSet<String>>, MailError> {
    let path: Option<String> = conn
        .query_row(
            "SELECT path FROM files WHERE message_id = ?1 LIMIT 1",
            [msg_id],
            |r| r.get(0),
        )
        .optional()?;
    if let Some(p) = path
        && let Ok(bytes) = std::fs::read(&p)
    {
        let parsed = parse_for_index(&bytes);
        let known = is_known_correspondent(conn, &parsed.from_addr)?;
        return Ok(Some(tokenize(&TokenInput {
            subject: &parsed.subject,
            from: &parsed.from_addr,
            to: &parsed.to_addr,
            body: &parsed.body_text,
            auth_fail: parsed.auth_fail,
            known_correspondent: known,
        })));
    }
    let meta: Option<(String, String, String)> = conn
        .query_row(
            "SELECT subject, from_addr, to_addr FROM messages WHERE id = ?1",
            [msg_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?;
    let Some((subject, from, to)) = meta else {
        return Ok(None);
    };
    let known = is_known_correspondent(conn, &from)?;
    Ok(Some(tokenize(&TokenInput {
        subject: &subject,
        from: &from,
        to: &to,
        body: "",
        auth_fail: 0,
        known_correspondent: known,
    })))
}

fn apply_retrain_items(
    conn: &mut Connection,
    items: &[RetrainItem],
    target: SpamClass,
) -> Result<(), MailError> {
    let tx = conn.transaction()?;
    tx.execute(
        "INSERT OR IGNORE INTO spam_meta (id, nspam, nham) VALUES (1, 0, 0)",
        [],
    )?;
    for item in items {
        let (d_spam, d_ham) = class_delta(item.prev, target);
        tx.execute(
            "UPDATE spam_meta
             SET nspam = MAX(0, nspam + ?1), nham = MAX(0, nham + ?2)
             WHERE id = 1",
            params![d_spam, d_ham],
        )?;
        apply_token_deltas(&tx, &item.tokens, d_spam, d_ham)?;
        tx.execute(
            "INSERT OR REPLACE INTO spam_trained (message_id, trained_as) VALUES (?1, ?2)",
            params![item.msg_id, target.as_str()],
        )?;
    }
    tx.commit()?;
    Ok(())
}

const fn class_delta(prev: Option<SpamClass>, target: SpamClass) -> (i64, i64) {
    match (prev, target) {
        (None, SpamClass::Spam) => (1, 0),
        (None, SpamClass::Ham) => (0, 1),
        (Some(SpamClass::Ham), SpamClass::Spam) => (1, -1),
        (Some(SpamClass::Spam), SpamClass::Ham) => (-1, 1),
        (Some(SpamClass::Spam), SpamClass::Spam) | (Some(SpamClass::Ham), SpamClass::Ham) => (0, 0),
    }
}

fn apply_token_deltas(
    tx: &Connection,
    tokens: &FxHashSet<String>,
    d_spam: i64,
    d_ham: i64,
) -> Result<(), MailError> {
    let mut upsert = tx.prepare_cached(
        "INSERT INTO spam_tokens (token, spam, ham) VALUES (?1, MAX(0, ?2), MAX(0, ?3))
         ON CONFLICT(token) DO UPDATE
         SET spam = MAX(0, spam + ?2), ham = MAX(0, ham + ?3)",
    )?;
    for tok in tokens {
        upsert.execute(params![tok, d_spam, d_ham])?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::index::index_maildir;
    use crate::db::schema::open_writer;
    use crate::model::MailConfig;

    #[test]
    fn retrain_is_idempotent_and_moves_counts_between_classes() {
        let dir = tempfile::tempdir().expect("tmp");
        let cur = dir.path().join("Inbox/cur");
        std::fs::create_dir_all(&cur).expect("cur");
        std::fs::write(
            cur.join("1000.1:2,S"),
            "Message-ID: <idem1@example.test>\r\nFrom: a@example.test\r\nTo: b@example.test\r\nSubject: Lottery Winner\r\n\r\nClaim prize jackpot immediately.\r\n",
        )
        .expect("write");

        let mut conn = open_writer(&dir.path().join("idx.sqlite")).expect("open");
        let cfg = MailConfig {
            root: dir.path().to_string_lossy().into_owned(),
            readonly: true,
            ..MailConfig::default()
        };
        index_maildir(&mut conn, &cfg, |_, _| {}).expect("index");
        let msg_id: i64 = conn
            .query_row(
                "SELECT id FROM messages WHERE message_id = 'idem1@example.test'",
                [],
                |r| r.get(0),
            )
            .expect("id");

        assert_eq!(retrain_messages(&mut conn, &[msg_id], SpamClass::Spam).unwrap(), 1);
        assert_eq!(load_corpus_counts(&conn).unwrap(), CorpusCounts { nspam: 1, nham: 0 });
        // Second call with same class is a no-op.
        assert_eq!(retrain_messages(&mut conn, &[msg_id], SpamClass::Spam).unwrap(), 0);
        assert_eq!(load_corpus_counts(&conn).unwrap(), CorpusCounts { nspam: 1, nham: 0 });
        let tok_counts = |conn: &Connection| -> (i64, i64) {
            conn.query_row(
                "SELECT spam, ham FROM spam_tokens WHERE token = 'b:jackpot'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .expect("tok")
        };
        assert_eq!(tok_counts(&conn), (1, 0));

        // Flip to ham: moves count from spam to ham.
        assert_eq!(retrain_messages(&mut conn, &[msg_id], SpamClass::Ham).unwrap(), 1);
        assert_eq!(load_corpus_counts(&conn).unwrap(), CorpusCounts { nspam: 0, nham: 1 });
        assert_eq!(tok_counts(&conn), (0, 1));
        // Second ham call is a no-op.
        assert_eq!(retrain_messages(&mut conn, &[msg_id], SpamClass::Ham).unwrap(), 0);
        assert_eq!(tok_counts(&conn), (0, 1));
    }
}
