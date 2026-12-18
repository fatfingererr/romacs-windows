//! Requests that write one message's content to a temporary file for Lisp
//! to open: `part` (a decoded attachment) and `html` (the hardened HTML
//! document a browser view renders).

use super::{SharedState, req_i64};
use crate::db::schema::open_reader;
use crate::db::show::{extract_message_html, extract_message_part};
use crate::mime::HtmlPrivacyPolicy;
use crate::model::MailError;
use rusqlite::Connection;
use serde_json::{Value, json};

pub(super) fn handle_part(
    params: &Value,
    reader_conn: Option<&Connection>,
    shared: &SharedState,
) -> Result<Value, MailError> {
    let message_id = req_i64(params, "message")?;
    let part_no = usize::try_from(req_i64(params, "part")?)
        .map_err(|_| MailError::Invalid("part must be a positive integer".into()))?;
    let path = with_reader(reader_conn, shared, |conn| {
        extract_message_part(conn, message_id, part_no, &shared.paths.tmp_dir)
    })?;
    Ok(json!({ "path": path.to_string_lossy() }))
}

pub(super) fn handle_html(
    params: &Value,
    reader_conn: Option<&Connection>,
    shared: &SharedState,
) -> Result<Value, MailError> {
    let message_id = req_i64(params, "message")?;
    let policy = html_policy(params)?;
    let tmp_dir = std::path::absolute(&shared.paths.tmp_dir)?;
    let path = with_reader(reader_conn, shared, |conn| {
        extract_message_html(conn, message_id, policy, &tmp_dir)
    })?;
    Ok(json!({ "path": path.to_string_lossy(), "tmp_dir": tmp_dir.to_string_lossy() }))
}

/// The policy `params` ask for, each flag absent or null at its default.
fn html_policy(params: &Value) -> Result<HtmlPrivacyPolicy, MailError> {
    let default = HtmlPrivacyPolicy::default();
    Ok(HtmlPrivacyPolicy {
        allow_scripts: opt_bool(params, "allow_scripts", default.allow_scripts)?,
        allow_remote_media: opt_bool(params, "allow_remote_media", default.allow_remote_media)?,
        block_forms: opt_bool(params, "block_forms", default.block_forms)?,
    })
}

fn opt_bool(params: &Value, key: &str, default: bool) -> Result<bool, MailError> {
    match params.get(key) {
        None | Some(Value::Null) => Ok(default),
        Some(Value::Bool(b)) => Ok(*b),
        Some(_) => Err(MailError::Invalid(format!(
            "parameter '{key}' must be a boolean"
        ))),
    }
}

/// `f` on the connection's reader, else on a fresh one.
fn with_reader<T>(
    reader_conn: Option<&Connection>,
    shared: &SharedState,
    f: impl FnOnce(&Connection) -> Result<T, MailError>,
) -> Result<T, MailError> {
    match reader_conn {
        Some(conn) => f(conn),
        None => f(&open_reader(&shared.paths.index_path)?),
    }
}
