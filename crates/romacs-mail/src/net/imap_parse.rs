use std::io::{self, BufRead};

use super::message::extract_message_id;
use super::{ErrorKind, NetError};

const MAX_LITERAL_BYTES: usize = 128 * 1024 * 1024;
const MAX_LIST_DEPTH: usize = 32;

/// One piece of a raw IMAP wire response before tokenization.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RawSegment {
    Text(String),
    Literal(Vec<u8>),
}

/// Complete logical IMAP wire line, including any `{n}` literal payloads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RawLine {
    pub segments: Vec<RawSegment>,
}

/// Parsed IMAP S-expression value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ImapValue {
    Atom(String),
    Quoted(String),
    Literal(Vec<u8>),
    List(Vec<ImapValue>),
    Nil,
}

impl ImapValue {
    /// Extract text from an atom, quoted string, or UTF-8 literal.
    #[must_use]
    pub fn as_text(&self) -> Option<String> {
        match self {
            Self::Atom(s) | Self::Quoted(s) => Some(s.clone()),
            Self::Literal(b) => Some(String::from_utf8_lossy(b).into_owned()),
            Self::List(_) | Self::Nil => None,
        }
    }

    /// Extract raw bytes from a literal, quoted string, or atom.
    #[must_use]
    pub fn as_bytes(&self) -> Option<&[u8]> {
        match self {
            Self::Literal(b) => Some(b),
            Self::Atom(s) | Self::Quoted(s) => Some(s.as_bytes()),
            Self::List(_) | Self::Nil => None,
        }
    }

    /// Parse an unsigned 32-bit integer from an atom.
    #[must_use]
    pub fn as_u32(&self) -> Option<u32> {
        match self {
            Self::Atom(s) => s.parse().ok(),
            _ => None,
        }
    }

    /// Parse an unsigned 64-bit integer from an atom.
    #[must_use]
    pub fn as_u64(&self) -> Option<u64> {
        match self {
            Self::Atom(s) => s.parse().ok(),
            _ => None,
        }
    }
}

/// IMAP tagged or untagged status keyword.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StatusKind {
    Ok,
    No,
    Bad,
    Preauth,
    Bye,
}

/// UIDPLUS `APPENDUID` response code value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AppendUid {
    pub uid_validity: u32,
    pub uid: u32,
}

/// Bracketed response code following `OK`/`NO`/`BAD`/`PREAUTH`/`BYE`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ResponseCode {
    Capability(Vec<String>),
    UidValidity(u32),
    UidNext(u32),
    AppendUid(AppendUid),
    ReadOnly,
    ReadWrite,
    Other(String),
}

/// One mailbox returned by `LIST`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MailboxInfo {
    pub name: String,
    pub delimiter: Option<String>,
    pub attributes: Vec<String>,
}

/// Summary returned by `SELECT` or `EXAMINE`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SelectedMailbox {
    pub name: String,
    pub exists: u32,
    pub uid_validity: Option<u32>,
    pub uid_next: Option<u32>,
    pub flags: Vec<String>,
    pub read_only: bool,
}

/// Metadata returned by `UID FETCH ... (UID FLAGS INTERNALDATE RFC822.SIZE BODY.PEEK[HEADER.FIELDS (MESSAGE-ID)])`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MessageHeaderInfo {
    pub uid: u32,
    pub flags: Vec<String>,
    pub internal_date: Option<String>,
    pub rfc822_size: Option<u64>,
    pub message_id: Option<String>,
}

/// Event observed from an untagged response during `NOOP` or `IDLE`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UntaggedEvent {
    Exists(u32),
    Expunge(u32),
    Recent(u32),
    FetchFlags { seq: u32, uid: Option<u32>, flags: Vec<String> },
    Bye(String),
}

/// Outcome of an IMAP `IDLE` wait.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IdleEvent {
    Timeout,
    Event(UntaggedEvent),
}

/// Parsed untagged `* ...` response.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Untagged {
    Status {
        status: StatusKind,
        code: Option<ResponseCode>,
        text: String,
    },
    Capability(Vec<String>),
    List(MailboxInfo),
    Flags(Vec<String>),
    Search(Vec<u32>),
    Exists(u32),
    Expunge(u32),
    Recent(u32),
    Fetch {
        seq: u32,
        items: Vec<(String, ImapValue)>,
    },
    Other(String),
}

/// Top-level parsed IMAP server response.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ImapResponse {
    Continuation(String),
    Untagged(Untagged),
    Tagged {
        tag: String,
        status: StatusKind,
        code: Option<ResponseCode>,
        text: String,
    },
}

/// Read one complete IMAP wire line (including any `{n}` literal bytes).
///
/// # Errors
///
/// Propagates underlying read errors or returns `InvalidData`/`UnexpectedEof` on malformed literals.
pub fn read_raw_line<R: BufRead>(reader: &mut R) -> io::Result<Option<RawLine>> {
    let mut segments = Vec::new();
    loop {
        let mut buf = Vec::new();
        let n = reader.read_until(b'\n', &mut buf)?;
        if n == 0 {
            if segments.is_empty() {
                return Ok(None);
            }
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "EOF in middle of IMAP literal response",
            ));
        }
        strip_trailing_crlf(&mut buf);
        let text = String::from_utf8_lossy(&buf).into_owned();
        if let Some((prefix, literal_len)) = split_trailing_literal(&text) {
            if literal_len > MAX_LITERAL_BYTES {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("IMAP literal too large: {literal_len} bytes"),
                ));
            }
            if !prefix.is_empty() {
                segments.push(RawSegment::Text(prefix.to_string()));
            }
            let mut literal = vec![0u8; literal_len];
            reader.read_exact(&mut literal)?;
            segments.push(RawSegment::Literal(literal));
        } else {
            segments.push(RawSegment::Text(text));
            return Ok(Some(RawLine { segments }));
        }
    }
}

/// Parse a `RawLine` into a structured `ImapResponse`.
///
/// # Errors
///
/// Returns `ErrorKind::Imap` if the line violates IMAP response syntax.
pub fn parse_raw_line(line: &RawLine) -> Result<ImapResponse, NetError> {
    let first_text = match line.segments.first() {
        Some(RawSegment::Text(t)) => t.as_str(),
        _ => {
            return Err(NetError::new(
                ErrorKind::Imap,
                "IMAP response did not start with text",
            ));
        }
    };
    if let Some(rest) = first_text.strip_prefix('+') {
        return Ok(ImapResponse::Continuation(rest.trim_start().to_string()));
    }
    if let Some(rest) = first_text.strip_prefix("* ") {
        return Ok(ImapResponse::Untagged(parse_untagged(rest, line)?));
    }
    parse_tagged(first_text)
}

/// Extract header metadata from a `FETCH` item list.
#[must_use]
pub fn fetch_items_to_header_info(items: &[(String, ImapValue)]) -> Option<MessageHeaderInfo> {
    let mut info = MessageHeaderInfo::default();
    let mut saw_uid = false;
    for (key, val) in items {
        let upper = key.to_ascii_uppercase();
        if upper == "UID" {
            if let Some(u) = val.as_u32() {
                info.uid = u;
                saw_uid = true;
            }
        } else if upper == "FLAGS" {
            if let ImapValue::List(list) = val {
                info.flags = list.iter().filter_map(ImapValue::as_text).collect();
            }
        } else if upper == "INTERNALDATE" {
            info.internal_date = val.as_text();
        } else if upper == "RFC822.SIZE" {
            info.rfc822_size = val.as_u64();
        } else if upper.starts_with("BODY[HEADER.FIELDS")
            && let Some(bytes) = val.as_bytes()
        {
            info.message_id = extract_message_id(bytes);
        }
    }
    saw_uid.then_some(info)
}

/// Extract `(uid, raw_body)` from a `FETCH` item list containing `BODY[]`.
#[must_use]
pub fn fetch_items_to_body(items: &[(String, ImapValue)]) -> Option<(Option<u32>, Vec<u8>)> {
    let mut uid = None;
    let mut body = None;
    for (key, val) in items {
        let upper = key.to_ascii_uppercase();
        if upper == "UID" {
            uid = val.as_u32();
        } else if (upper == "BODY[]" || upper.starts_with("BODY[]<"))
            && let Some(bytes) = val.as_bytes()
        {
            body = Some(bytes.to_vec());
        }
    }
    body.map(|b| (uid, b))
}

/// Convert an untagged response into a high-level `UntaggedEvent` if relevant to IDLE/NOOP.
#[must_use]
pub fn untagged_to_event(untagged: &Untagged) -> Option<UntaggedEvent> {
    match untagged {
        Untagged::Exists(n) => Some(UntaggedEvent::Exists(*n)),
        Untagged::Expunge(n) => Some(UntaggedEvent::Expunge(*n)),
        Untagged::Recent(n) => Some(UntaggedEvent::Recent(*n)),
        Untagged::Status {
            status: StatusKind::Bye,
            text,
            ..
        } => Some(UntaggedEvent::Bye(text.clone())),
        Untagged::Fetch { seq, items } => {
            let mut uid = None;
            let mut flags = Vec::new();
            for (k, v) in items {
                if k.eq_ignore_ascii_case("UID") {
                    uid = v.as_u32();
                } else if k.eq_ignore_ascii_case("FLAGS")
                    && let ImapValue::List(list) = v
                {
                    flags = list.iter().filter_map(ImapValue::as_text).collect();
                }
            }
            Some(UntaggedEvent::FetchFlags {
                seq: *seq,
                uid,
                flags,
            })
        }
        _ => None,
    }
}

fn strip_trailing_crlf(buf: &mut Vec<u8>) {
    if buf.last() == Some(&b'\n') {
        buf.pop();
    }
    if buf.last() == Some(&b'\r') {
        buf.pop();
    }
}

fn split_trailing_literal(line: &str) -> Option<(&str, usize)> {
    let without_close = line.strip_suffix('}')?;
    let open = without_close.rfind('{')?;
    let digits = without_close[open + 1..].trim_end_matches('+');
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let len = digits.parse().ok()?;
    Some((&line[..open], len))
}

fn parse_tagged(first_text: &str) -> Result<ImapResponse, NetError> {
    let (tag, rest) = first_text.split_once(' ').ok_or_else(|| {
        NetError::new(
            ErrorKind::Imap,
            format!("malformed tagged IMAP response: {first_text:?}"),
        )
    })?;
    let (status_word, tail) = split_first_word(rest);
    let status = parse_status_kind(status_word).ok_or_else(|| {
        NetError::new(
            ErrorKind::Imap,
            format!("unknown IMAP status {status_word:?} in {first_text:?}"),
        )
    })?;
    let (code, text) = parse_optional_code(tail);
    Ok(ImapResponse::Tagged {
        tag: tag.to_string(),
        status,
        code,
        text,
    })
}

fn parse_untagged(first_rest: &str, line: &RawLine) -> Result<Untagged, NetError> {
    let (first_word, tail) = split_first_word(first_rest);
    if let Some(status) = parse_status_kind(first_word) {
        let (code, text) = parse_optional_code(tail);
        return Ok(Untagged::Status { status, code, text });
    }
    if first_word.eq_ignore_ascii_case("CAPABILITY") {
        let caps = tail.split_whitespace().map(str::to_string).collect();
        return Ok(Untagged::Capability(caps));
    }
    if first_word.eq_ignore_ascii_case("SEARCH") {
        let uids = tail
            .split_whitespace()
            .filter_map(|t| t.parse::<u32>().ok())
            .collect();
        return Ok(Untagged::Search(uids));
    }
    if first_word.eq_ignore_ascii_case("FLAGS") {
        return parse_untagged_flags(line);
    }
    if first_word.eq_ignore_ascii_case("LIST") {
        return parse_untagged_list(line);
    }
    if let Ok(num) = first_word.parse::<u32>() {
        return parse_numbered_untagged(num, tail, line);
    }
    Ok(Untagged::Other(first_rest.to_string()))
}

fn parse_numbered_untagged(num: u32, tail: &str, line: &RawLine) -> Result<Untagged, NetError> {
    let (kind, _) = split_first_word(tail);
    if kind.eq_ignore_ascii_case("EXISTS") {
        return Ok(Untagged::Exists(num));
    }
    if kind.eq_ignore_ascii_case("EXPUNGE") {
        return Ok(Untagged::Expunge(num));
    }
    if kind.eq_ignore_ascii_case("RECENT") {
        return Ok(Untagged::Recent(num));
    }
    if kind.eq_ignore_ascii_case("FETCH") {
        let values = tokenize_after_prefix(line, 2 + number_and_keyword_offset(line))?;
        let items = match values.into_iter().next() {
            Some(ImapValue::List(list)) => pairs_from_fetch_list(list)?,
            _ => {
                return Err(NetError::new(
                    ErrorKind::Imap,
                    "FETCH response missing parenthesized item list",
                ));
            }
        };
        return Ok(Untagged::Fetch { seq: num, items });
    }
    Ok(Untagged::Other(format!("{num} {tail}")))
}

fn number_and_keyword_offset(line: &RawLine) -> usize {
    let Some(RawSegment::Text(first)) = line.segments.first() else {
        return 0;
    };
    let rest = first.strip_prefix("* ").unwrap_or(first);
    let mut skipped = 0;
    for (idx, ch) in rest.char_indices() {
        if ch == '(' {
            return idx;
        }
        skipped = idx + ch.len_utf8();
    }
    skipped
}

fn pairs_from_fetch_list(list: Vec<ImapValue>) -> Result<Vec<(String, ImapValue)>, NetError> {
    let mut pairs = Vec::with_capacity(list.len() / 2);
    let mut iter = list.into_iter();
    while let Some(key_val) = iter.next() {
        let Some(val) = iter.next() else {
            break;
        };
        let key = key_val.as_text().ok_or_else(|| {
            NetError::new(ErrorKind::Imap, "non-string key in FETCH response")
        })?;
        pairs.push((key, val));
    }
    Ok(pairs)
}

fn parse_untagged_flags(line: &RawLine) -> Result<Untagged, NetError> {
    let offset = "* FLAGS".len();
    let values = tokenize_after_prefix(line, offset)?;
    let flags = match values.into_iter().next() {
        Some(ImapValue::List(items)) => items.into_iter().filter_map(|v| v.as_text()).collect(),
        _ => Vec::new(),
    };
    Ok(Untagged::Flags(flags))
}

fn parse_untagged_list(line: &RawLine) -> Result<Untagged, NetError> {
    let offset = "* LIST".len();
    let mut values = tokenize_after_prefix(line, offset)?.into_iter();
    let attributes = match values.next() {
        Some(ImapValue::List(items)) => items.into_iter().filter_map(|v| v.as_text()).collect(),
        _ => {
            return Err(NetError::new(
                ErrorKind::Imap,
                "LIST response missing attributes list",
            ));
        }
    };
    let delimiter = match values.next() {
        Some(ImapValue::Nil) | None => None,
        Some(v) => v.as_text(),
    };
    let name = values
        .next()
        .and_then(|v| v.as_text())
        .ok_or_else(|| NetError::new(ErrorKind::Imap, "LIST response missing mailbox name"))?;
    Ok(Untagged::List(MailboxInfo {
        name,
        delimiter,
        attributes,
    }))
}

fn parse_status_kind(word: &str) -> Option<StatusKind> {
    if word.eq_ignore_ascii_case("OK") {
        Some(StatusKind::Ok)
    } else if word.eq_ignore_ascii_case("NO") {
        Some(StatusKind::No)
    } else if word.eq_ignore_ascii_case("BAD") {
        Some(StatusKind::Bad)
    } else if word.eq_ignore_ascii_case("PREAUTH") {
        Some(StatusKind::Preauth)
    } else if word.eq_ignore_ascii_case("BYE") {
        Some(StatusKind::Bye)
    } else {
        None
    }
}

fn parse_optional_code(text: &str) -> (Option<ResponseCode>, String) {
    let trimmed = text.trim_start();
    let Some(after_open) = trimmed.strip_prefix('[') else {
        return (None, trimmed.to_string());
    };
    let Some(close_idx) = find_matching_bracket(after_open) else {
        return (None, trimmed.to_string());
    };
    let code_str = &after_open[..close_idx];
    let rest = after_open[close_idx + 1..].trim_start().to_string();
    (Some(parse_response_code(code_str)), rest)
}

fn find_matching_bracket(s: &str) -> Option<usize> {
    let mut depth = 0usize;
    let mut in_quotes = false;
    let mut escaped = false;
    for (idx, ch) in s.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        if in_quotes {
            if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_quotes = false;
            }
            continue;
        }
        match ch {
            '"' => in_quotes = true,
            '[' => depth += 1,
            ']' if depth == 0 => return Some(idx),
            ']' => depth -= 1,
            _ => {}
        }
    }
    None
}

fn parse_response_code(code_str: &str) -> ResponseCode {
    let (word, rest) = split_first_word(code_str.trim());
    if word.eq_ignore_ascii_case("CAPABILITY") {
        return ResponseCode::Capability(rest.split_whitespace().map(str::to_string).collect());
    }
    if word.eq_ignore_ascii_case("UIDVALIDITY")
        && let Ok(n) = rest.trim().parse::<u32>()
    {
        return ResponseCode::UidValidity(n);
    }
    if word.eq_ignore_ascii_case("UIDNEXT")
        && let Ok(n) = rest.trim().parse::<u32>()
    {
        return ResponseCode::UidNext(n);
    }
    if word.eq_ignore_ascii_case("APPENDUID") {
        let mut parts = rest.split_whitespace();
        if let (Some(v), Some(u)) = (parts.next(), parts.next())
            && let (Ok(uid_validity), Ok(uid)) = (v.parse::<u32>(), u.parse::<u32>())
        {
            return ResponseCode::AppendUid(AppendUid { uid_validity, uid });
        }
    }
    if word.eq_ignore_ascii_case("READ-ONLY") {
        return ResponseCode::ReadOnly;
    }
    if word.eq_ignore_ascii_case("READ-WRITE") {
        return ResponseCode::ReadWrite;
    }
    ResponseCode::Other(code_str.to_string())
}

fn split_first_word(s: &str) -> (&str, &str) {
    let trimmed = s.trim_start();
    match trimmed.find(|c: char| c.is_ascii_whitespace()) {
        Some(idx) => (&trimmed[..idx], trimmed[idx..].trim_start()),
        None => (trimmed, ""),
    }
}

struct Cursor<'a> {
    segments: &'a [RawSegment],
    seg: usize,
    pos: usize,
}

fn tokenize_after_prefix(line: &RawLine, start_offset: usize) -> Result<Vec<ImapValue>, NetError> {
    let mut cursor = Cursor {
        segments: &line.segments,
        seg: 0,
        pos: start_offset,
    };
    let mut out = Vec::new();
    while let Some(val) = parse_next_value(&mut cursor, 0)? {
        out.push(val);
    }
    Ok(out)
}

fn parse_next_value(cursor: &mut Cursor<'_>, depth: usize) -> Result<Option<ImapValue>, NetError> {
    skip_spaces(cursor);
    let Some(seg) = cursor.segments.get(cursor.seg) else {
        return Ok(None);
    };
    match seg {
        RawSegment::Literal(bytes) => {
            cursor.seg += 1;
            cursor.pos = 0;
            Ok(Some(ImapValue::Literal(bytes.clone())))
        }
        RawSegment::Text(text) => parse_text_value(cursor, text, depth),
    }
}

fn parse_text_value(
    cursor: &mut Cursor<'_>,
    text: &str,
    depth: usize,
) -> Result<Option<ImapValue>, NetError> {
    let rest = &text[cursor.pos..];
    let Some(ch) = rest.chars().next() else {
        return Ok(None);
    };
    match ch {
        ')' => Ok(None),
        '(' => parse_list(cursor, depth),
        '"' => Ok(Some(ImapValue::Quoted(parse_quoted(cursor, text)?))),
        _ => Ok(Some(parse_atom(cursor, text))),
    }
}

fn parse_list(cursor: &mut Cursor<'_>, depth: usize) -> Result<Option<ImapValue>, NetError> {
    if depth >= MAX_LIST_DEPTH {
        return Err(NetError::new(
            ErrorKind::Imap,
            "IMAP response list nesting too deep",
        ));
    }
    cursor.pos += 1;
    let mut items = Vec::new();
    loop {
        skip_spaces(cursor);
        if peek_byte(cursor) == Some(b')') {
            cursor.pos += 1;
            return Ok(Some(ImapValue::List(items)));
        }
        match parse_next_value(cursor, depth + 1)? {
            Some(v) => items.push(v),
            None => {
                return Err(NetError::new(
                    ErrorKind::Imap,
                    "unterminated parenthesized list in IMAP response",
                ));
            }
        }
    }
}

fn parse_quoted(cursor: &mut Cursor<'_>, text: &str) -> Result<String, NetError> {
    cursor.pos += 1;
    let mut out = String::new();
    let mut escaped = false;
    let mut iter = text[cursor.pos..].char_indices();
    for (rel, ch) in iter.by_ref() {
        if escaped {
            out.push(ch);
            escaped = false;
            continue;
        }
        if ch == '\\' {
            escaped = true;
            continue;
        }
        if ch == '"' {
            cursor.pos += rel + 1;
            return Ok(out);
        }
        out.push(ch);
    }
    Err(NetError::new(
        ErrorKind::Imap,
        "unterminated quoted string in IMAP response",
    ))
}

fn parse_atom(cursor: &mut Cursor<'_>, text: &str) -> ImapValue {
    let start = cursor.pos;
    let bytes = text.as_bytes();
    let mut bracket_depth = 0usize;
    let mut in_quotes = false;
    while cursor.pos < bytes.len() {
        let b = bytes[cursor.pos];
        if in_quotes {
            if b == b'\\' && cursor.pos + 1 < bytes.len() {
                cursor.pos += 2;
                continue;
            }
            if b == b'"' {
                in_quotes = false;
            }
            cursor.pos += 1;
            continue;
        }
        if b == b'[' {
            bracket_depth += 1;
            cursor.pos += 1;
            continue;
        }
        if b == b']' && bracket_depth > 0 {
            bracket_depth -= 1;
            cursor.pos += 1;
            continue;
        }
        if bracket_depth > 0 {
            if b == b'"' {
                in_quotes = true;
            }
            cursor.pos += 1;
            continue;
        }
        if b == b' ' || b == b'\t' || b == b'(' || b == b')' {
            break;
        }
        cursor.pos += 1;
    }
    let atom = &text[start..cursor.pos];
    if atom.eq_ignore_ascii_case("NIL") {
        ImapValue::Nil
    } else {
        ImapValue::Atom(atom.to_string())
    }
}

fn skip_spaces(cursor: &mut Cursor<'_>) {
    while let Some(seg) = cursor.segments.get(cursor.seg) {
        match seg {
            RawSegment::Literal(_) => return,
            RawSegment::Text(text) => {
                let bytes = text.as_bytes();
                while cursor.pos < bytes.len()
                    && (bytes[cursor.pos] == b' ' || bytes[cursor.pos] == b'\t')
                {
                    cursor.pos += 1;
                }
                if cursor.pos < bytes.len() {
                    return;
                }
                cursor.seg += 1;
                cursor.pos = 0;
            }
        }
    }
}

fn peek_byte(cursor: &Cursor<'_>) -> Option<u8> {
    match cursor.segments.get(cursor.seg)? {
        RawSegment::Text(t) => t.as_bytes().get(cursor.pos).copied(),
        RawSegment::Literal(_) => None,
    }
}

#[cfg(test)]
mod tests {
    use std::io::Cursor as IoCursor;

    use super::*;

    fn parse_wire(wire: &[u8]) -> ImapResponse {
        let mut reader = IoCursor::new(wire);
        let raw = read_raw_line(&mut reader)
            .expect("io ok")
            .expect("non-empty line");
        parse_raw_line(&raw).expect("parsed response")
    }

    #[test]
    fn parses_fetch_with_literal_header_and_flags() {
        let hdr = "Message-ID: <test-42@example.org>\r\n\r\n";
        let wire = format!(
            "* 12 FETCH (UID 4501 FLAGS (\\Seen \\Flagged) \
             INTERNALDATE \"05-Dec-2026 04:12:33 +0000\" RFC822.SIZE 2048 \
             BODY[HEADER.FIELDS (MESSAGE-ID)] {{{}}}\r\n{})\r\n",
            hdr.len(),
            hdr
        );
        let resp = parse_wire(wire.as_bytes());
        let ImapResponse::Untagged(Untagged::Fetch { seq, items }) = resp else {
            panic!("expected fetch, got {resp:?}");
        };
        assert_eq!(seq, 12);
        let info = fetch_items_to_header_info(&items).expect("header info");
        assert_eq!(info.uid, 4501);
        assert_eq!(info.flags, vec!["\\Seen", "\\Flagged"]);
        assert_eq!(
            info.internal_date.as_deref(),
            Some("05-Dec-2026 04:12:33 +0000")
        );
        assert_eq!(info.rfc822_size, Some(2048));
        assert_eq!(info.message_id.as_deref(), Some("<test-42@example.org>"));
    }

    #[test]
    fn parses_fetch_body_literal_with_non_utf8_bytes() {
        let mut wire = Vec::new();
        wire.extend_from_slice(b"* 3 FETCH (UID 99 BODY[] {11}\r\n");
        wire.extend_from_slice(b"hi\xff\xfe\r\nbody!");
        wire.extend_from_slice(b")\r\n");
        let resp = parse_wire(&wire);
        let ImapResponse::Untagged(Untagged::Fetch { items, .. }) = resp else {
            panic!("expected fetch, got {resp:?}");
        };
        let (uid, body) = fetch_items_to_body(&items).expect("body");
        assert_eq!(uid, Some(99));
        assert_eq!(body, b"hi\xff\xfe\r\nbody!");
    }

    #[test]
    fn parses_list_with_quoted_escaped_and_literal_names() {
        let resp1 = parse_wire(b"* LIST (\\HasNoChildren \\Sent) \"/\" \"[Gmail]/Sent Mail\"\r\n");
        assert_eq!(
            resp1,
            ImapResponse::Untagged(Untagged::List(MailboxInfo {
                name: "[Gmail]/Sent Mail".to_string(),
                delimiter: Some("/".to_string()),
                attributes: vec!["\\HasNoChildren".to_string(), "\\Sent".to_string()],
            }))
        );
        let resp2 = parse_wire(b"* LIST () NIL {11}\r\nArchive/\"A\"\r\n");
        assert_eq!(
            resp2,
            ImapResponse::Untagged(Untagged::List(MailboxInfo {
                name: "Archive/\"A\"".to_string(),
                delimiter: None,
                attributes: vec![],
            }))
        );
    }

    #[test]
    fn parses_tagged_appenduid_and_uidvalidity_codes() {
        let resp = parse_wire(b"A0007 OK [APPENDUID 1700001 88] Append completed.\r\n");
        assert_eq!(
            resp,
            ImapResponse::Tagged {
                tag: "A0007".to_string(),
                status: StatusKind::Ok,
                code: Some(ResponseCode::AppendUid(AppendUid {
                    uid_validity: 1_700_001,
                    uid: 88,
                })),
                text: "Append completed.".to_string(),
            }
        );
        let uv = parse_wire(b"* OK [UIDVALIDITY 6042] UIDs valid\r\n");
        assert_eq!(
            uv,
            ImapResponse::Untagged(Untagged::Status {
                status: StatusKind::Ok,
                code: Some(ResponseCode::UidValidity(6042)),
                text: "UIDs valid".to_string(),
            })
        );
    }

    #[test]
    fn parses_search_and_exists_and_continuation() {
        assert_eq!(
            parse_wire(b"* SEARCH 10 20 30\r\n"),
            ImapResponse::Untagged(Untagged::Search(vec![10, 20, 30]))
        );
        assert_eq!(
            parse_wire(b"* 5 EXISTS\r\n"),
            ImapResponse::Untagged(Untagged::Exists(5))
        );
        assert_eq!(
            parse_wire(b"+ idling\r\n"),
            ImapResponse::Continuation("idling".to_string())
        );
    }
}
