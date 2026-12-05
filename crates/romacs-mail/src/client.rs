//! Unix-socket JSON-RPC client for the `romacs-mail` CLI and tests.

use crate::model::{MAX_LINE_BYTES, MailError};
use crate::proto::{HelloBanner, ReadLineResult, read_bounded_line};
use serde_json::{Value, json};
use std::io::{BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::Path;

/// Blocking client connected to a running `romacs-mail serve` Unix socket.
pub struct MailClient {
    hello: HelloBanner,
    reader: BufReader<UnixStream>,
    writer: UnixStream,
    next_id: u64,
}

impl MailClient {
    /// Connect to `socket_path` and read the daemon's initial `hello` banner.
    ///
    /// # Errors
    /// Returns `MailError::Io` or `MailError::Json` if connecting or reading hello fails.
    pub fn connect(socket_path: &Path) -> Result<Self, MailError> {
        let stream = UnixStream::connect(socket_path)?;
        let writer = stream.try_clone()?;
        let mut reader = BufReader::new(stream);
        let line = match read_bounded_line(&mut reader, MAX_LINE_BYTES)? {
            ReadLineResult::Line(l) => l,
            ReadLineResult::Eof => {
                return Err(MailError::Internal("daemon closed socket before hello".into()));
            }
            ReadLineResult::TooLong => {
                return Err(MailError::Invalid("daemon hello exceeded max line".into()));
            }
        };
        let hello: HelloBanner = serde_json::from_str(&line)?;
        Ok(Self {
            hello,
            reader,
            writer,
            next_id: 1,
        })
    }

    /// Handshake banner received on connect.
    #[must_use]
    pub const fn hello(&self) -> &HelloBanner {
        &self.hello
    }

    /// Send one JSON-RPC request and wait for its matching reply (skipping interleaved events).
    ///
    /// # Errors
    /// Returns `MailError` if I/O fails or the daemon returns a JSON-RPC error.
    pub fn call(&mut self, method: &str, params: &Value) -> Result<Value, MailError> {
        let id = self.next_id;
        self.next_id += 1;
        let mut req = json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": method,
            "params": params,
        })
        .to_string();
        req.push('\n');
        self.writer.write_all(req.as_bytes())?;
        self.writer.flush()?;

        loop {
            let line = match read_bounded_line(&mut self.reader, MAX_LINE_BYTES)? {
                ReadLineResult::Line(l) => l,
                ReadLineResult::Eof => {
                    return Err(MailError::Internal("daemon closed socket unexpectedly".into()));
                }
                ReadLineResult::TooLong => {
                    return Err(MailError::Invalid("daemon reply exceeded max line".into()));
                }
            };
            let msg: Value = serde_json::from_str(&line)?;
            if msg.get("id").and_then(Value::as_u64) != Some(id) {
                continue;
            }
            if let Some(err) = msg.get("error") {
                return Err(decode_rpc_error(err));
            }
            return Ok(msg.get("result").cloned().unwrap_or(Value::Null));
        }
    }
}

fn decode_rpc_error(err: &Value) -> MailError {
    let message = err
        .get("message")
        .and_then(Value::as_str)
        .unwrap_or("unknown daemon error")
        .to_owned();
    let kind = err
        .get("data")
        .and_then(|d| d.get("kind"))
        .and_then(Value::as_str)
        .unwrap_or("internal");
    match kind {
        "query" => MailError::Query(message),
        "not_found" => MailError::NotFound(message),
        "invalid" => MailError::Invalid(message),
        "unsupported" => MailError::Unsupported(message),
        "refused" => MailError::Refused(message),
        "auth" => MailError::Auth(message),
        "network" => MailError::Network(message),
        "smtp" => MailError::Smtp(message),
        _ => MailError::Internal(message),
    }
}
