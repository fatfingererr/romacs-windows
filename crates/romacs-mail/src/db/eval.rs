//! A query's messages from the in-memory index (`FastIndex`): full text
//! through FTS5, everything else as sets in memory.  Two shapes: every
//! matching message of the index (`matching`, set algebra), or which of a
//! few messages match (`Scoped`, one message at a time, for a thread).

use crate::db::bitset::Bitset;
use crate::db::fast_index::FastIndex;
use crate::model::MailError;
use crate::query::compiler::{compute_excl_mask, try_pure_fts_match};
use crate::query::date::parse_date_range;
use crate::query::parser::{Expr, Term};
use rusqlite::{Connection, OptionalExtension};

/// When a query is evaluated: date terms resolve against it.
#[derive(Debug, Clone, Copy)]
pub struct Clock {
    /// Unix seconds now.
    pub now: i64,
    /// The caller's offset east of UTC, in seconds.
    pub utc_offset: i64,
}

/// Every message `expr` matches; with `exclude`, none tagged `spam`,
/// `deleted` or `muted` unless `expr` names that tag.
///
/// # Errors
/// Returns `MailError::Query` on a bad date, `MailError::Db` on `SQLite` failure.
pub fn matching(fi: &FastIndex, conn: &Connection, expr: &Expr, clock: Clock, exclude: bool) -> Result<Bitset, MailError> {
    let mut set = eval(fi, conn, expr, clock)?;
    if exclude {
        set.and_not(&fi.excluded(compute_excl_mask(expr)));
    }
    Ok(set)
}

fn eval(fi: &FastIndex, conn: &Connection, expr: &Expr, clock: Clock) -> Result<Bitset, MailError> {
    if let Some(fts) = try_pure_fts_match(expr) {
        return fts_messages(conn, &fts);
    }
    match expr {
        Expr::All => Ok(fi.all()),
        Expr::Term(term) => term_messages(fi, conn, term, clock),
        Expr::Not(inner) => {
            let mut all = fi.all();
            all.and_not(&eval(fi, conn, inner, clock)?);
            Ok(all)
        }
        Expr::Or(items) => {
            let mut set = Bitset::default();
            for item in items {
                set.or(&eval(fi, conn, item, clock)?);
            }
            Ok(set)
        }
        Expr::And(items) => eval_and(fi, conn, items, clock),
    }
}

/// The text terms of an `and` go to FTS5 as one `MATCH`; a `not` item
/// removes its messages instead of adding its complement.
fn eval_and(fi: &FastIndex, conn: &Connection, items: &[Expr], clock: Clock) -> Result<Bitset, MailError> {
    let fts: Vec<String> = items.iter().filter_map(try_pure_fts_match).map(|m| format!("({m})")).collect();
    let mut set = if fts.is_empty() { fi.all() } else { fts_messages(conn, &fts.join(" AND "))? };
    for item in items.iter().filter(|e| try_pure_fts_match(e).is_none()) {
        match item {
            Expr::Not(inner) => set.and_not(&eval(fi, conn, inner, clock)?),
            _ => set.and(&eval(fi, conn, item, clock)?),
        }
    }
    Ok(set)
}

fn term_messages(fi: &FastIndex, conn: &Connection, term: &Term, clock: Clock) -> Result<Bitset, MailError> {
    Ok(match term {
        Term::Tag(tag) => fi.tagged(tag),
        Term::Folder(folder) => fi.in_folder(folder),
        Term::Thread(thread) => fi.in_thread(*thread),
        Term::Date(spec) => {
            let range = parse_date_range(spec, clock.now, clock.utc_offset)?;
            fi.dated(range.start, range.end)
        }
        Term::Id(mid) => message_by_id(conn, mid)?.into_iter().collect(),
        // A text term with no word in it finds nothing.
        Term::From(_) | Term::To(_) | Term::Subject(_) | Term::Text(_) | Term::Phrase(_) => Bitset::default(),
    })
}

fn fts_messages(conn: &Connection, fts: &str) -> Result<Bitset, MailError> {
    let mut stmt = conn.prepare_cached("SELECT rowid FROM fts WHERE fts MATCH ?1")?;
    let mut rows = stmt.query([fts])?;
    let mut set = Bitset::default();
    while let Some(row) = rows.next()? {
        if let Ok(id) = usize::try_from(row.get::<_, i64>(0)?) {
            set.insert(id);
        }
    }
    Ok(set)
}

fn message_by_id(conn: &Connection, mid: &str) -> Result<Option<usize>, MailError> {
    let id: Option<i64> = conn
        .query_row("SELECT id FROM messages WHERE message_id = ?1", [mid], |r| r.get(0))
        .optional()?;
    Ok(id.and_then(|i| usize::try_from(i).ok()))
}

/// Which of a few messages a query matches, each asked alone: full text
/// with the message's rowid, so FTS5 seeks it instead of listing every
/// match in the index (`emacs` has 560K).
pub struct Scoped<'a> {
    fi: &'a FastIndex,
    conn: &'a Connection,
    expr: &'a Expr,
    clock: Clock,
    excl_mask: u8,
}

impl<'a> Scoped<'a> {
    /// Ask about `expr`, excluding as `matching` does with `exclude`.
    #[must_use]
    pub fn new(fi: &'a FastIndex, conn: &'a Connection, expr: &'a Expr, clock: Clock, exclude: bool) -> Self {
        let excl_mask = if exclude { compute_excl_mask(expr) } else { 0 };
        Self { fi, conn, expr, clock, excl_mask }
    }

    /// Whether message `id` matches.
    ///
    /// # Errors
    /// Returns `MailError::Query` on a bad date, `MailError::Db` on `SQLite` failure.
    pub fn matches(&self, id: i64) -> Result<bool, MailError> {
        let Ok(i) = usize::try_from(id) else { return Ok(false) };
        if self.fi.is_excluded(i, self.excl_mask) {
            return Ok(false);
        }
        self.test(self.expr, id, i)
    }

    fn test(&self, expr: &Expr, id: i64, i: usize) -> Result<bool, MailError> {
        if let Some(fts) = try_pure_fts_match(expr) {
            return self.fts_has(&fts, id);
        }
        Ok(match expr {
            Expr::All => true,
            Expr::Not(inner) => !self.test(inner, id, i)?,
            Expr::Or(items) => {
                for item in items {
                    if self.test(item, id, i)? {
                        return Ok(true);
                    }
                }
                false
            }
            Expr::And(items) => {
                for item in items {
                    if !self.test(item, id, i)? {
                        return Ok(false);
                    }
                }
                true
            }
            Expr::Term(term) => self.term_has(term, i)?,
        })
    }

    fn term_has(&self, term: &Term, i: usize) -> Result<bool, MailError> {
        Ok(match term {
            Term::Tag(tag) => self.fi.has_tag(i, tag),
            Term::Folder(folder) => self.fi.has_folder(i, folder),
            Term::Thread(thread) => self.fi.thread_of(i) == *thread,
            Term::Date(spec) => {
                let range = parse_date_range(spec, self.clock.now, self.clock.utc_offset)?;
                self.fi.date_within(i, range.start, range.end)
            }
            Term::Id(mid) => message_by_id(self.conn, mid)? == Some(i),
            Term::From(_) | Term::To(_) | Term::Subject(_) | Term::Text(_) | Term::Phrase(_) => false,
        })
    }

    fn fts_has(&self, fts: &str, id: i64) -> Result<bool, MailError> {
        let mut stmt = self.conn.prepare_cached("SELECT 1 FROM fts WHERE fts MATCH ?1 AND rowid = ?2")?;
        Ok(stmt.exists(rusqlite::params![fts, id])?)
    }
}
