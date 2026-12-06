//! Pure compiler from query AST (`Expr`) to SQL + bound parameters.

use crate::model::{EXCLUDED_TAGS, MailError, SearchReply, excluded_tag_bit};
use crate::query::date::parse_date_range;
use crate::query::parser::{Expr, Term, parse_query};
use rustc_hash::FxHashSet;

/// Bound parameter value for compiled SQL.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SqlParam {
    /// 64-bit integer parameter.
    Int(i64),
    /// UTF-8 string parameter.
    Text(String),
}

impl SqlParam {
    /// Convert into a JSON value for `SearchReply.args`.
    #[must_use]
    pub fn to_json(&self) -> serde_json::Value {
        match self {
            Self::Int(n) => serde_json::Value::from(*n),
            Self::Text(s) => serde_json::Value::from(s.as_str()),
        }
    }
}

/// Strategy chosen for executing a compiled query.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CompiledSearch {
    /// Fast direct relation over `threads` or `thread_tag_rows` (no materialization, <0.3 ms/page).
    Direct(SearchReply),
    /// Pure FTS5 query executed via the compact `FastIndex` bitset + sorted `search_results` insert.
    FtsFast {
        /// FTS5 `MATCH` expression.
        fts_match: String,
        /// Bitmask of excluded tags (`spam=1, deleted=2, muted=4`).
        excl_mask: u8,
    },
    /// General message-level predicate over `messages m` materialized into `search_results`.
    Materialize {
        /// SQL boolean predicate referencing table alias `m` (`messages`).
        msg_where: String,
        /// Positional `?` arguments matching `msg_where`.
        args: Vec<SqlParam>,
    },
}

/// Compile a query string for `search` (applying default spam/deleted/muted exclusion).
///
/// # Errors
/// Returns `MailError::Query` on invalid syntax or date/thread values.
pub fn compile_search(
    query: &str,
    now_unix: i64,
    utc_offset: i64,
) -> Result<CompiledSearch, MailError> {
    let expr = parse_query(query)?;
    compile_expr(&expr, now_unix, utc_offset, true)
}

/// Compile a query string to a message-level SQL predicate (used by `tag`).
///
/// # Errors
/// Returns `MailError::Query` on invalid syntax or date/thread values.
pub fn compile_message_where(
    query: &str,
    now_unix: i64,
    utc_offset: i64,
    exclude_defaults: bool,
) -> Result<(String, Vec<SqlParam>), MailError> {
    let expr = parse_query(query)?;
    compile_to_message_sql(&expr, now_unix, utc_offset, exclude_defaults)
}

/// Compile a parsed `Expr` into a `CompiledSearch`.
///
/// # Errors
/// Returns `MailError::Query` on invalid date terms.
pub fn compile_expr(
    expr: &Expr,
    now_unix: i64,
    utc_offset: i64,
    exclude_defaults: bool,
) -> Result<CompiledSearch, MailError> {
    if exclude_defaults
        && let Some(direct) = try_direct_search(expr) {
            return Ok(CompiledSearch::Direct(direct));
        }
    if let Some(fts_match) = try_pure_fts_match(expr) {
        let excl_mask = if exclude_defaults {
            compute_excl_mask(expr)
        } else {
            0
        };
        return Ok(CompiledSearch::FtsFast {
            fts_match,
            excl_mask,
        });
    }
    let (msg_where, args) = compile_to_message_sql(expr, now_unix, utc_offset, exclude_defaults)?;
    Ok(CompiledSearch::Materialize { msg_where, args })
}

fn try_direct_search(expr: &Expr) -> Option<SearchReply> {
    match expr {
        Expr::All => Some(SearchReply {
            from: "threads".into(),
            where_clause: "visible = 1".into(),
            args: Vec::new(),
            search: None,
            total: None,
            terms: Vec::new(),
        }),
        Expr::Term(Term::Tag(tag)) if !EXCLUDED_TAGS.contains(&tag.as_str()) => Some(SearchReply {
            from: "thread_tag_rows".into(),
            where_clause: "_tag = ? AND _visible = 1".into(),
            args: vec![serde_json::Value::from(tag.as_str())],
            search: None,
            total: None,
            terms: Vec::new(),
        }),
        _ => None,
    }
}

/// The one FTS5 `MATCH` expression `expr` is, when it is only text terms.
pub(crate) fn try_pure_fts_match(expr: &Expr) -> Option<String> {
    match expr {
        Expr::Term(t) => term_to_fts(t),
        Expr::And(items) => {
            let mut clauses = Vec::with_capacity(items.len());
            // FTS5's AND binds tighter than OR: an OR among the children
            // must stay one child.
            for item in items {
                clauses.push(format!("({})", try_pure_fts_match(item)?));
            }
            Some(clauses.join(" AND "))
        }
        Expr::Or(items) => {
            let mut clauses = Vec::with_capacity(items.len());
            for item in items {
                clauses.push(format!("({})", try_pure_fts_match(item)?));
            }
            Some(clauses.join(" OR "))
        }
        Expr::All | Expr::Not(_) => None,
    }
}

/// The excluded tags (`spam`, `deleted`, `muted`) `expr` does not name, as a mask.
pub(crate) fn compute_excl_mask(expr: &Expr) -> u8 {
    let mut named_tags = FxHashSet::default();
    collect_named_tags(expr, &mut named_tags);
    EXCLUDED_TAGS
        .iter()
        .filter(|&&t| !named_tags.contains(t))
        .fold(0u8, |acc, &t| acc | excluded_tag_bit(t))
}

fn compile_to_message_sql(
    expr: &Expr,
    now_unix: i64,
    utc_offset: i64,
    exclude_defaults: bool,
) -> Result<(String, Vec<SqlParam>), MailError> {
    let mut ctx = EmitCtx {
        now_unix,
        utc_offset,
        args: Vec::new(),
    };
    let core = emit_expr(expr, &mut ctx)?;
    if !exclude_defaults {
        return Ok((core, ctx.args));
    }
    let excl_mask = compute_excl_mask(expr);
    if excl_mask == 0 {
        return Ok((core, ctx.args));
    }
    ctx.args.push(SqlParam::Int(i64::from(excl_mask)));
    let sql = format!("({core}) AND (m.excluded_mask & ?) = 0");
    Ok((sql, ctx.args))
}

struct EmitCtx {
    now_unix: i64,
    utc_offset: i64,
    args: Vec<SqlParam>,
}

fn emit_expr(expr: &Expr, ctx: &mut EmitCtx) -> Result<String, MailError> {
    match expr {
        Expr::All => Ok("1 = 1".into()),
        Expr::Term(term) => emit_term(term, ctx),
        Expr::Not(inner) => {
            let sub = emit_expr(inner, ctx)?;
            Ok(format!("NOT ({sub})"))
        }
        Expr::Or(items) => {
            let mut parts = Vec::with_capacity(items.len());
            for item in items {
                parts.push(format!("({})", emit_expr(item, ctx)?));
            }
            Ok(parts.join(" OR "))
        }
        Expr::And(items) => emit_and(items, ctx),
    }
}

fn emit_and(items: &[Expr], ctx: &mut EmitCtx) -> Result<String, MailError> {
    let mut fts_clauses = Vec::new();
    let mut sql_parts = Vec::new();
    for item in items {
        if let Some(fts) = as_fts_clause(item) {
            fts_clauses.push(fts);
        } else {
            sql_parts.push(format!("({})", emit_expr(item, ctx)?));
        }
    }
    if !fts_clauses.is_empty() {
        let combined = fts_clauses.join(" AND ");
        ctx.args.push(SqlParam::Text(combined));
        sql_parts.push("m.id IN (SELECT rowid FROM fts WHERE fts MATCH ?)".into());
    }
    Ok(sql_parts.join(" AND "))
}

fn emit_term(term: &Term, ctx: &mut EmitCtx) -> Result<String, MailError> {
    if let Some(fts) = term_to_fts(term) {
        ctx.args.push(SqlParam::Text(fts));
        return Ok("m.id IN (SELECT rowid FROM fts WHERE fts MATCH ?)".into());
    }
    match term {
        Term::Tag(tag) => {
            ctx.args.push(SqlParam::Text(tag.clone()));
            Ok("EXISTS (SELECT 1 FROM tags t WHERE t.message_id = m.id AND t.tag = ?)".into())
        }
        Term::Folder(folder) => {
            ctx.args.push(SqlParam::Text(folder.clone()));
            Ok("EXISTS (SELECT 1 FROM files f WHERE f.message_id = m.id AND f.folder = ?)".into())
        }
        Term::Id(mid) => {
            ctx.args.push(SqlParam::Text(mid.clone()));
            Ok("m.message_id = ?".into())
        }
        Term::Thread(tid) => {
            ctx.args.push(SqlParam::Int(*tid));
            Ok("m.thread_id = ?".into())
        }
        Term::Date(spec) => emit_date(spec, ctx),
        Term::From(val) => Ok(emit_like("m.from_addr", val, ctx)),
        Term::To(val) => Ok(emit_like("m.to_addr", val, ctx)),
        Term::Subject(val) | Term::Text(val) | Term::Phrase(val) => {
            Ok(emit_like("m.subject", val, ctx))
        }
    }
}

fn emit_date(spec: &str, ctx: &mut EmitCtx) -> Result<String, MailError> {
    let bounds = parse_date_range(spec, ctx.now_unix, ctx.utc_offset)?;
    match (bounds.start, bounds.end) {
        (Some(s), Some(e)) => {
            ctx.args.push(SqlParam::Int(s));
            ctx.args.push(SqlParam::Int(e));
            Ok("(m.date >= ? AND m.date <= ?)".into())
        }
        (Some(s), None) => {
            ctx.args.push(SqlParam::Int(s));
            Ok("m.date >= ?".into())
        }
        (None, Some(e)) => {
            ctx.args.push(SqlParam::Int(e));
            Ok("m.date <= ?".into())
        }
        (None, None) => Ok("1 = 1".into()),
    }
}

fn emit_like(col: &str, val: &str, ctx: &mut EmitCtx) -> String {
    let escaped = val
        .to_ascii_lowercase()
        .replace('\\', "\\\\")
        .replace('%', "\\%")
        .replace('_', "\\_");
    ctx.args.push(SqlParam::Text(format!("%{escaped}%")));
    format!("lower({col}) LIKE ? ESCAPE '\\'")
}

fn as_fts_clause(expr: &Expr) -> Option<String> {
    match expr {
        Expr::Term(t) => term_to_fts(t),
        _ => None,
    }
}

/// Shortest `from:`/`to:` value matched as a prefix: shorter ones would
/// expand to most of the index's words (`"m"*` reads 176K documents).
const ADDRESS_PREFIX_MIN: usize = 3;

fn term_to_fts(term: &Term) -> Option<String> {
    match term {
        Term::From(v) => format_fts_column("from_addr", &address_prefix(v)),
        Term::To(v) => format_fts_column("to_addr", &address_prefix(v)),
        Term::Subject(v) => format_fts_column("subject", v),
        Term::Text(v) => format_fts_text(v),
        Term::Phrase(v) => format_fts_phrase(v),
        Term::Tag(_) | Term::Date(_) | Term::Folder(_) | Term::Id(_) | Term::Thread(_) => None,
    }
}

/// A `from:`/`to:` value as a prefix: a partial name or address finds
/// the people it starts (`from:kamen` finds Kamens), as one types it.
fn address_prefix(raw: &str) -> String {
    let alnum = raw.chars().filter(|c| c.is_alphanumeric()).count();
    if raw.ends_with('*') || alnum < ADDRESS_PREFIX_MIN {
        raw.to_owned()
    } else {
        format!("{raw}*")
    }
}

fn format_fts_column(col: &str, raw: &str) -> Option<String> {
    let inner = format_fts_text(raw)?;
    Some(format!("{col} : {inner}"))
}

fn format_fts_text(raw: &str) -> Option<String> {
    let prefix_star = raw.ends_with('*');
    let stripped = raw.trim_end_matches('*');
    if !stripped.chars().any(char::is_alphanumeric) {
        return None;
    }
    let escaped = stripped.replace('"', "\"\"");
    if prefix_star {
        Some(format!("\"{escaped}\"*"))
    } else {
        Some(format!("\"{escaped}\""))
    }
}

fn format_fts_phrase(raw: &str) -> Option<String> {
    if !raw.chars().any(char::is_alphanumeric) {
        return None;
    }
    let escaped = raw.replace('"', "\"\"");
    Some(format!("\"{escaped}\""))
}

fn collect_named_tags<'a>(expr: &'a Expr, out: &mut FxHashSet<&'a str>) {
    match expr {
        Expr::Term(Term::Tag(t)) => {
            out.insert(t.as_str());
        }
        Expr::And(items) | Expr::Or(items) => {
            for item in items {
                collect_named_tags(item, out);
            }
        }
        Expr::Not(inner) => collect_named_tags(inner, out),
        Expr::All | Expr::Term(_) => {}
    }
}
