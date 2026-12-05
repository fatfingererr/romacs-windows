//! RFC 5322 header splitting, unfolding, parameter parsing, and address/ID extraction.

use crate::mime::decode::{decode_rfc2047, decode_rfc2231};

/// One unfolded header `(lowercase_name, raw_value)`.
#[derive(Debug, Clone)]
pub struct Header {
    /// ASCII-lowercased header field name.
    pub name: String,
    /// Unfolded header value (UTF-8 lossy).
    pub value: String,
}

/// Split raw RFC 5322 bytes into `(headers, body)`.
#[must_use]
pub fn split_headers_body(raw: &[u8]) -> (Vec<Header>, &[u8]) {
    let (hdr_bytes, body) = find_header_boundary(raw);
    let headers = parse_header_block(hdr_bytes);
    (headers, body)
}

fn find_header_boundary(raw: &[u8]) -> (&[u8], &[u8]) {
    let mut i = 0;
    while i < raw.len() {
        let line_end = memchr::memchr(b'\n', &raw[i..]).map_or(raw.len(), |p| i + p);
        let line = &raw[i..line_end];
        let trimmed = line.strip_suffix(b"\r").unwrap_or(line);
        if trimmed.is_empty() {
            let body_start = if line_end < raw.len() { line_end + 1 } else { raw.len() };
            return (&raw[..i], &raw[body_start..]);
        }
        i = if line_end < raw.len() { line_end + 1 } else { raw.len() };
    }
    (raw, &[])
}

fn parse_header_block(block: &[u8]) -> Vec<Header> {
    let mut headers: Vec<Header> = Vec::with_capacity(16);
    let mut i = 0;
    while i < block.len() {
        let line_end = memchr::memchr(b'\n', &block[i..]).map_or(block.len(), |p| i + p);
        let line = block[i..line_end].strip_suffix(b"\r").unwrap_or(&block[i..line_end]);
        i = if line_end < block.len() { line_end + 1 } else { block.len() };

        if line.first().is_some_and(|&b| b == b' ' || b == b'\t') {
            if let Some(last) = headers.last_mut() {
                last.value.push(' ');
                last.value.push_str(String::from_utf8_lossy(line).trim());
            }
            continue;
        }
        if let Some(colon) = memchr::memchr(b':', line) {
            let name_bytes = &line[..colon];
            if !name_bytes.is_empty() && !name_bytes.contains(&b' ') {
                let name = String::from_utf8_lossy(name_bytes).to_ascii_lowercase();
                let value = String::from_utf8_lossy(&line[colon + 1..]).trim().to_owned();
                headers.push(Header { name, value });
            }
        }
    }
    headers
}

/// Look up the first header with the given lowercase name.
#[must_use]
pub fn get_header<'a>(headers: &'a [Header], name: &str) -> Option<&'a str> {
    headers.iter().find(|h| h.name == name).map(|h| h.value.as_str())
}

/// Look up and RFC-2047-decode the first header with the given lowercase name.
#[must_use]
pub fn get_decoded_header(headers: &[Header], name: &str) -> String {
    get_header(headers, name).map_or_else(String::new, decode_rfc2047)
}

/// Extract all `<...>` message identifiers from a header value (`Message-ID`, `References`, `In-Reply-To`).
#[must_use]
pub fn extract_message_ids(value: &str) -> Vec<String> {
    let mut ids = Vec::new();
    let mut rest = value;
    while let Some(lt) = rest.find('<') {
        let after = &rest[lt + 1..];
        let Some(gt) = after.find('>') else {
            break;
        };
        let id = after[..gt].trim();
        if !id.is_empty() {
            ids.push(id.to_owned());
        }
        rest = &after[gt + 1..];
    }
    if ids.is_empty() {
        let trimmed = value.trim().trim_matches(|c| c == '<' || c == '>');
        if trimmed.contains('@') && !trimmed.contains(char::is_whitespace) {
            ids.push(trimmed.to_owned());
        }
    }
    ids
}

/// Extract a concise display name from a decoded `From` header for `threads.authors`.
#[must_use]
pub fn extract_display_name(from_decoded: &str) -> String {
    let trimmed = from_decoded.trim();
    if trimmed.is_empty() {
        return "Unknown".into();
    }
    if let Some(lt) = trimmed.find('<') {
        let before = trimmed[..lt].trim().trim_matches('"').trim();
        if !before.is_empty() {
            return before.to_owned();
        }
        if let Some(gt) = trimmed[lt + 1..].find('>') {
            let addr = trimmed[lt + 1..lt + 1 + gt].trim();
            return addr.split('@').next().unwrap_or(addr).to_owned();
        }
    }
    if let (Some(lp), Some(rp)) = (trimmed.find('('), trimmed.rfind(')'))
        && lp < rp {
            let comment = trimmed[lp + 1..rp].trim();
            if !comment.is_empty() {
                return comment.to_owned();
            }
        }
    trimmed.split('@').next().unwrap_or(trimmed).trim().to_owned()
}

/// Extract a normalized lowercase email address from `"Name <addr>"` or `"addr"`.
#[must_use]
pub fn normalize_address(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let candidate = if let (Some(lt), Some(gt)) = (trimmed.rfind('<'), trimmed.rfind('>')) {
        if lt < gt { &trimmed[lt + 1..gt] } else { trimmed }
    } else {
        trimmed
    };
    let clean = candidate.trim().trim_matches('"').trim();
    if clean.contains('@') && !clean.contains(char::is_whitespace) {
        Some(clean.to_ascii_lowercase())
    } else {
        None
    }
}

/// Parsed MIME header value with parameters (e.g. `Content-Type` or `Content-Disposition`).
#[derive(Debug, Clone)]
pub struct MimeHeaderValue {
    /// Main token in ASCII lowercase (e.g. `"text/plain"`, `"attachment"`).
    pub main: String,
    /// `(lowercase_key, decoded_value)` pairs.
    pub params: Vec<(String, String)>,
}

impl MimeHeaderValue {
    /// Get a parameter by lowercase name (checking RFC 2231 `name*` first, then `name`).
    #[must_use]
    pub fn param(&self, key: &str) -> Option<String> {
        let star = format!("{key}*");
        if let Some((_, val)) = self.params.iter().find(|(k, _)| k == &star) {
            return Some(decode_rfc2231(val));
        }
        let prefix = format!("{key}*");
        let mut numbered: Vec<(u32, bool, &str)> = self
            .params
            .iter()
            .filter_map(|(k, v)| {
                let tail = k.strip_prefix(&prefix)?;
                let (num_str, encoded) = match tail.strip_suffix('*') {
                    Some(n) => (n, true),
                    None => (tail, false),
                };
                let idx: u32 = num_str.parse().ok()?;
                Some((idx, encoded, v.as_str()))
            })
            .collect();
        if !numbered.is_empty() {
            numbered.sort_by_key(|(idx, _, _)| *idx);
            let joined: String = numbered.iter().map(|(_, _, v)| *v).collect();
            let any_enc = numbered.iter().any(|(_, e, _)| *e);
            return Some(if any_enc { decode_rfc2231(&joined) } else { decode_rfc2047(&joined) });
        }
        self.params
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| decode_rfc2047(v))
    }
}

/// Parse a parameterized MIME header (`Content-Type`, `Content-Disposition`).
#[must_use]
pub fn parse_mime_header(value: &str) -> MimeHeaderValue {
    let segments = split_semicolons(value);
    let main = segments
        .first()
        .map_or_else(String::new, |s| s.trim().to_ascii_lowercase());
    let mut params = Vec::new();
    for seg in segments.iter().skip(1) {
        if let Some(eq) = seg.find('=') {
            let k = seg[..eq].trim().to_ascii_lowercase();
            let v = unquote(seg[eq + 1..].trim());
            if !k.is_empty() {
                params.push((k, v));
            }
        }
    }
    MimeHeaderValue { main, params }
}

fn split_semicolons(input: &str) -> Vec<String> {
    let mut parts = Vec::new();
    let mut cur = String::new();
    let mut in_quotes = false;
    let mut escaped = false;
    for ch in input.chars() {
        if escaped {
            cur.push(ch);
            escaped = false;
            continue;
        }
        match ch {
            '\\' if in_quotes => {
                cur.push(ch);
                escaped = true;
            }
            '"' => {
                in_quotes = !in_quotes;
                cur.push(ch);
            }
            ';' if !in_quotes => {
                parts.push(std::mem::take(&mut cur));
            }
            _ => cur.push(ch),
        }
    }
    parts.push(cur);
    parts
}

fn unquote(val: &str) -> String {
    let trimmed = val.trim();
    if trimmed.len() >= 2 && trimmed.starts_with('"') && trimmed.ends_with('"') {
        let inner = &trimmed[1..trimmed.len() - 1];
        let mut out = String::with_capacity(inner.len());
        let mut chars = inner.chars();
        while let Some(ch) = chars.next() {
            if ch == '\\' {
                if let Some(next) = chars.next() {
                    out.push(next);
                }
            } else {
                out.push(ch);
            }
        }
        return out;
    }
    trimmed.to_owned()
}
