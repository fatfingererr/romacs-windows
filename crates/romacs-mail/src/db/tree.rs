//! Thread tree (`tree`): one row per message, in reply order, with the
//! graph that draws it and a one-line snippet of each body.

use crate::mime::msgid::plausible;
use crate::mime::parse_snippet;
use crate::model::MailError;
use rusqlite::Connection;
use rustc_hash::FxHashMap;
use serde::Serialize;
use std::io::Read;

/// Bytes of a message file read for its snippet.
const SNIPPET_HEAD_BYTES: u64 = 16 * 1024;

/// Threads reading snippets of one tree.
const SNIPPET_READERS: usize = 16;

/// Ancestor levels drawn before the graph is cut short with `┄`.
const MAX_GRAPH_LEVELS: usize = 12;

/// A message of a thread, as the tree is built from it.
#[derive(Debug, Clone)]
pub struct TreeMessage {
    /// Database message id.
    pub id: i64,
    /// `Message-ID` without brackets.
    pub message_id: String,
    /// Stored `In-Reply-To` ids, space separated.
    pub in_reply_to: String,
    /// Stored `References` ids, space separated, oldest first.
    pub references: String,
    /// Unix seconds.
    pub date: i64,
}

/// Where a message sits in the tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Placed {
    /// Index into the messages given to `layout`.
    pub index: usize,
    /// Index of the parent message, if any.
    pub parent: Option<usize>,
    /// Levels below its root.
    pub depth: usize,
    /// Box-drawing prefix: `│ ` / `  ` per ancestor level, then `├─` / `╰─`.
    pub graph: String,
}

/// A row of a `tree` reply.
#[derive(Debug, Clone, Serialize)]
pub struct TreeRow {
    /// Database message id.
    pub id: i64,
    /// Parent's database id, or null for a root.
    pub parent: Option<i64>,
    /// Levels below its root.
    pub depth: usize,
    /// Graph prefix to draw before the author.
    pub graph: String,
    /// Sender display name.
    pub name: String,
    /// Decoded `From` header.
    pub from: String,
    /// Unix seconds.
    pub date: i64,
    /// Sorted tags.
    pub tags: Vec<String>,
    /// First own body line.
    pub snippet: String,
    /// Subject.
    pub subject: String,
    /// Whether the normalised subject differs from the parent's (always for roots).
    pub subject_changed: bool,
}

/// Lay out `msgs` (date order) as a forest: a message's parent is its first
/// `In-Reply-To` id in the thread, else its last `References` id in the
/// thread, unless that would make a cycle.  Roots and siblings go by date.
#[must_use]
pub fn layout(msgs: &[TreeMessage]) -> Vec<Placed> {
    let parents = resolve_parents(msgs);
    let mut children: Vec<Vec<usize>> = vec![Vec::new(); msgs.len()];
    let mut roots = Vec::new();
    for (i, parent) in parents.iter().enumerate() {
        match parent {
            Some(p) => children[*p].push(i),
            None => roots.push(i),
        }
    }
    let by_date = |list: &mut Vec<usize>| list.sort_by_key(|&i| (msgs[i].date, msgs[i].id));
    by_date(&mut roots);
    children.iter_mut().for_each(by_date);

    let mut out = Vec::with_capacity(msgs.len());
    // (index, depth, ancestor "has later sibling" flags, is last sibling)
    let mut stack: Vec<(usize, usize, Vec<bool>, bool)> = Vec::new();
    for (k, &r) in roots.iter().enumerate().rev() {
        stack.push((r, 0, Vec::new(), k + 1 == roots.len()));
    }
    while let Some((i, depth, rails, last)) = stack.pop() {
        out.push(Placed { index: i, parent: parents[i], depth, graph: graph(&rails, depth, last) });
        let mut below = rails.clone();
        if depth > 0 {
            below.push(!last);
        }
        let kids = &children[i];
        for (k, &c) in kids.iter().enumerate().rev() {
            stack.push((c, depth + 1, below.clone(), k + 1 == kids.len()));
        }
    }
    out
}

fn graph(rails: &[bool], depth: usize, last: bool) -> String {
    if depth == 0 {
        return String::new();
    }
    let shown = rails.len().saturating_sub(MAX_GRAPH_LEVELS - 1);
    let mut s = String::new();
    if shown > 0 {
        s.push('┄');
    }
    for &rail in &rails[shown..] {
        s.push_str(if rail { "│ " } else { "  " });
    }
    s.push_str(if last { "╰─" } else { "├─" });
    s
}

fn resolve_parents(msgs: &[TreeMessage]) -> Vec<Option<usize>> {
    let by_mid: FxHashMap<&str, usize> =
        msgs.iter().enumerate().map(|(i, m)| (m.message_id.as_str(), i)).collect();
    let mut parents: Vec<Option<usize>> = vec![None; msgs.len()];
    for (i, m) in msgs.iter().enumerate() {
        let in_thread = |id: &str| by_mid.get(id).copied().filter(|&p| p != i);
        let candidate = m
            .in_reply_to
            .split_whitespace()
            .filter(|t| plausible(t))
            .find_map(in_thread)
            .or_else(|| m.references.split_whitespace().rev().filter(|t| plausible(t)).find_map(in_thread));
        parents[i] = candidate.filter(|&p| !descends_from(&parents, p, i));
    }
    parents
}

/// Whether `node`'s ancestor chain reaches `ancestor`.
fn descends_from(parents: &[Option<usize>], mut node: usize, ancestor: usize) -> bool {
    for _ in 0..parents.len() {
        if node == ancestor {
            return true;
        }
        match parents[node] {
            Some(p) => node = p,
            None => return false,
        }
    }
    true
}

/// Subject without `Re:` / `Fwd:` / `[list]` prefixes, lowercased.
#[must_use]
pub fn normalize_subject(subject: &str) -> String {
    let mut s = subject.trim();
    loop {
        let lower = s.to_ascii_lowercase();
        let cut = ["re:", "fwd:", "fw:", "aw:", "sv:", "re :"]
            .iter()
            .find(|p| lower.starts_with(*p))
            .map(|p| p.len())
            .or_else(|| {
                (s.starts_with('[')).then(|| s.find(']').map(|e| e + 1)).flatten()
            });
        match cut {
            Some(n) => s = s[n..].trim_start(),
            None => break,
        }
    }
    s.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase()
}

struct DbRow {
    msg: TreeMessage,
    name: String,
    from: String,
    subject: String,
    path: String,
}

/// The tree of `thread_id`: rows in display order.
///
/// # Errors
/// Returns `MailError::NotFound` or `MailError::Db`.
pub fn thread_tree(conn: &Connection, thread_id: i64) -> Result<Vec<TreeRow>, MailError> {
    let rows = load_rows(conn, thread_id)?;
    if rows.is_empty() {
        return Err(MailError::NotFound(format!("thread {thread_id} not found")));
    }
    let mut tags = load_tags(conn, thread_id)?;
    let msgs: Vec<TreeMessage> = rows.iter().map(|r| r.msg.clone()).collect();
    let placed = layout(&msgs);
    let subjects: Vec<String> = rows.iter().map(|r| normalize_subject(&r.subject)).collect();
    let mut snippets = read_snippets(&rows);
    Ok(placed
        .into_iter()
        .map(|p| {
            let r = &rows[p.index];
            TreeRow {
                id: r.msg.id,
                parent: p.parent.map(|i| rows[i].msg.id),
                depth: p.depth,
                graph: p.graph,
                name: r.name.clone(),
                from: r.from.clone(),
                date: r.msg.date,
                tags: tags.remove(&r.msg.id).unwrap_or_default(),
                snippet: std::mem::take(&mut snippets[p.index]),
                subject: r.subject.clone(),
                subject_changed: p.parent.is_none_or(|i| subjects[i] != subjects[p.index]),
            }
        })
        .collect())
}

/// Snippets of `rows`, in their order, read by `SNIPPET_READERS` threads:
/// a cold page cache waits on the disk once per file.
fn read_snippets(rows: &[DbRow]) -> Vec<String> {
    let per = rows.len().div_ceil(SNIPPET_READERS).max(1);
    std::thread::scope(|scope| {
        let chunks: Vec<_> = rows
            .chunks(per)
            .map(|chunk| (chunk.len(), scope.spawn(move || chunk.iter().map(|r| read_snippet(&r.path)).collect())))
            .collect();
        chunks
            .into_iter()
            .flat_map(|(len, h)| h.join().unwrap_or_else(|_| vec![String::new(); len]))
            .collect()
    })
}

fn read_snippet(path: &str) -> String {
    let mut head = Vec::with_capacity(4096);
    let read = std::fs::File::open(path).and_then(|f| f.take(SNIPPET_HEAD_BYTES).read_to_end(&mut head));
    if read.is_ok() { parse_snippet(&head) } else { String::new() }
}

fn load_rows(conn: &Connection, thread_id: i64) -> Result<Vec<DbRow>, MailError> {
    let mut stmt = conn.prepare_cached(
        "SELECT m.id, m.message_id, m.in_reply_to, m.references_ids, m.date,
                m.from_name, m.from_addr, m.subject,
                COALESCE((SELECT f.path FROM files f WHERE f.message_id = m.id LIMIT 1), '')
         FROM messages m WHERE m.thread_id = ?1 ORDER BY m.date ASC, m.id ASC",
    )?;
    let iter = stmt.query_map([thread_id], |r| {
        Ok(DbRow {
            msg: TreeMessage {
                id: r.get(0)?,
                message_id: r.get(1)?,
                in_reply_to: r.get(2)?,
                references: r.get(3)?,
                date: r.get(4)?,
            },
            name: r.get(5)?,
            from: r.get(6)?,
            subject: r.get(7)?,
            path: r.get(8)?,
        })
    })?;
    iter.collect::<Result<_, _>>().map_err(MailError::from)
}

fn load_tags(conn: &Connection, thread_id: i64) -> Result<FxHashMap<i64, Vec<String>>, MailError> {
    let mut stmt = conn.prepare_cached(
        "SELECT t.message_id, t.tag FROM tags t JOIN messages m ON m.id = t.message_id
         WHERE m.thread_id = ?1 ORDER BY t.message_id, t.tag",
    )?;
    let mut rows = stmt.query([thread_id])?;
    let mut out: FxHashMap<i64, Vec<String>> = FxHashMap::default();
    while let Some(row) = rows.next()? {
        out.entry(row.get(0)?).or_default().push(row.get(1)?);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn msg(id: i64, mid: &str, irt: &str, refs: &str) -> TreeMessage {
        TreeMessage { id, message_id: mid.into(), in_reply_to: irt.into(), references: refs.into(), date: id }
    }

    fn shape(msgs: &[TreeMessage]) -> Vec<(i64, String)> {
        layout(msgs).into_iter().map(|p| (msgs[p.index].id, p.graph)).collect()
    }

    #[test]
    fn draws_replies_under_parents() {
        let msgs = [
            msg(1, "a@x", "", ""),
            msg(2, "b@x", "a@x", "a@x"),
            msg(3, "c@x", "a@x", "a@x"),
            msg(4, "d@x", "b@x", "a@x b@x"),
            msg(5, "e@x", "", "a@x c@x"),
        ];
        assert_eq!(
            shape(&msgs),
            [
                (1, String::new()),
                (2, "├─".into()),
                (4, "│ ╰─".into()),
                (3, "╰─".into()),
                (5, "  ╰─".into()),
            ]
        );
    }

    #[test]
    fn missing_parents_and_cycles_make_roots() {
        let msgs = [
            msg(1, "a@x", "b@x", ""),
            msg(2, "b@x", "a@x", ""),
            msg(3, "c@x", "gone@x", "gone@x"),
            msg(4, "d@x", "d@x", ""),
        ];
        let placed = layout(&msgs);
        let roots: Vec<i64> = placed.iter().filter(|p| p.parent.is_none()).map(|p| msgs[p.index].id).collect();
        assert_eq!(roots, [2, 3, 4]);
        assert_eq!((msgs[placed[1].index].id, placed[1].parent), (1, Some(1)));
    }

    #[test]
    fn deep_chains_cut_the_graph() {
        let msgs: Vec<TreeMessage> = (0..40)
            .map(|i| msg(i, &format!("m{i}@x"), &if i == 0 { String::new() } else { format!("m{}@x", i - 1) }, ""))
            .collect();
        let placed = layout(&msgs);
        assert_eq!(placed[39].depth, 39);
        assert!(placed[39].graph.starts_with('┄'));
        assert_eq!(placed[39].graph.chars().count(), 1 + 2 * (MAX_GRAPH_LEVELS - 1) + 2);
    }

    #[test]
    fn subjects_normalise() {
        assert_eq!(normalize_subject("Re: [list] RE: Fwd:  Hello  World"), "hello world");
        assert_eq!(normalize_subject("Hello"), "hello");
    }
}
