use std::collections::HashSet;

/// Parsed envelope headers extracted from an RFC 5322 message.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ParsedEnvelope {
    pub from: Option<String>,
    pub to: Vec<String>,
    pub cc: Vec<String>,
    pub bcc: Vec<String>,
    pub message_id: Option<String>,
}

impl ParsedEnvelope {
    /// All To/Cc/Bcc recipients, deduplicated case-insensitively in encounter order.
    #[must_use]
    pub fn all_recipients(&self) -> Vec<String> {
        let mut seen = HashSet::new();
        let mut out = Vec::new();
        for addr in self.to.iter().chain(&self.cc).chain(&self.bcc) {
            if seen.insert(addr.to_ascii_lowercase()) {
                out.push(addr.clone());
            }
        }
        out
    }
}

/// Parse From, To, Cc, Bcc, and Message-ID from raw RFC 5322 message bytes.
#[must_use]
pub fn parse_envelope(raw: &[u8]) -> ParsedEnvelope {
    let (header_bytes, _) = split_header_body(raw);
    let headers = unfold_headers(header_bytes);
    let mut env = ParsedEnvelope::default();
    for (name, value) in headers {
        if name.eq_ignore_ascii_case("from") && env.from.is_none() {
            env.from = extract_addresses(&value).into_iter().next();
        } else if name.eq_ignore_ascii_case("to") {
            env.to.extend(extract_addresses(&value));
        } else if name.eq_ignore_ascii_case("cc") {
            env.cc.extend(extract_addresses(&value));
        } else if name.eq_ignore_ascii_case("bcc") {
            env.bcc.extend(extract_addresses(&value));
        } else if name.eq_ignore_ascii_case("message-id") && env.message_id.is_none() {
            let trimmed = value.trim();
            if !trimmed.is_empty() {
                env.message_id = Some(trimmed.to_string());
            }
        }
    }
    env
}

/// Extract the `Message-ID` header value from a header block (such as IMAP `BODY[HEADER.FIELDS (MESSAGE-ID)]`).
#[must_use]
pub fn extract_message_id(header_bytes: &[u8]) -> Option<String> {
    unfold_headers(header_bytes).into_iter().find_map(|(k, v)| {
        if k.eq_ignore_ascii_case("message-id") {
            let trimmed = v.trim();
            (!trimmed.is_empty()).then(|| trimmed.to_string())
        } else {
            None
        }
    })
}

/// Prepare raw RFC 5322 bytes for SMTP `DATA`:
/// - strips `Bcc` headers (including folded continuation lines);
/// - normalizes line endings to CRLF (`\r\n`);
/// - dot-stuffs lines beginning with `.`;
/// - terminates with `\r\n.\r\n`.
#[must_use]
pub fn prepare_smtp_data(raw: &[u8]) -> Vec<u8> {
    let (header_bytes, body_bytes) = split_header_body(raw);
    let mut out = Vec::with_capacity(raw.len() + 64);
    write_headers_without_bcc(header_bytes, &mut out);
    out.extend_from_slice(b"\r\n");
    if let Some(body) = body_bytes {
        write_crlf_dot_stuffed(body, &mut out);
    }
    if !out.ends_with(b"\r\n") {
        out.extend_from_slice(b"\r\n");
    }
    out.extend_from_slice(b".\r\n");
    out
}

/// Extract bare email addresses (`local@domain`) from an RFC 5322 address list.
#[must_use]
pub fn extract_addresses(header_value: &str) -> Vec<String> {
    let mut out = Vec::new();
    for segment in split_address_segments(header_value) {
        if let Some(addr) = extract_single_address(&segment) {
            out.push(addr);
        }
    }
    out
}

fn split_header_body(raw: &[u8]) -> (&[u8], Option<&[u8]>) {
    let mut i = 0;
    while i < raw.len() {
        let line_end = find_line_end(raw, i);
        let content_end = strip_crlf_end(raw, i, line_end);
        if content_end == i {
            return (&raw[..i], Some(&raw[line_end..]));
        }
        i = line_end;
    }
    (raw, None)
}

fn unfold_headers(header_bytes: &[u8]) -> Vec<(String, String)> {
    let text = String::from_utf8_lossy(header_bytes);
    let mut folded: Vec<String> = Vec::new();
    for line in text.split('\n') {
        let line = line.strip_suffix('\r').unwrap_or(line);
        if line.is_empty() {
            break;
        }
        if (line.starts_with(' ') || line.starts_with('\t'))
            && let Some(prev) = folded.last_mut()
        {
            prev.push(' ');
            prev.push_str(line.trim());
        } else {
            folded.push(line.to_string());
        }
    }
    folded
        .into_iter()
        .filter_map(|line| {
            let (name, val) = line.split_once(':')?;
            Some((name.trim().to_string(), val.trim().to_string()))
        })
        .collect()
}

fn write_headers_without_bcc(header_bytes: &[u8], out: &mut Vec<u8>) {
    let mut i = 0;
    let mut skipping_bcc = false;
    while i < header_bytes.len() {
        let line_end = find_line_end(header_bytes, i);
        let content_end = strip_crlf_end(header_bytes, i, line_end);
        let line = &header_bytes[i..content_end];
        let is_continuation = line.starts_with(b" ") || line.starts_with(b"\t");
        if !is_continuation {
            skipping_bcc = is_bcc_header(line);
        }
        if !skipping_bcc {
            write_stuffed_line(line, out);
        }
        i = line_end;
    }
}

fn is_bcc_header(line: &[u8]) -> bool {
    let Some(colon) = line.iter().position(|&b| b == b':') else {
        return false;
    };
    let name = line[..colon].trim_ascii();
    name.eq_ignore_ascii_case(b"bcc")
}

fn write_crlf_dot_stuffed(bytes: &[u8], out: &mut Vec<u8>) {
    let mut i = 0;
    while i < bytes.len() {
        let line_end = find_line_end(bytes, i);
        let content_end = strip_crlf_end(bytes, i, line_end);
        write_stuffed_line(&bytes[i..content_end], out);
        i = line_end;
    }
}

fn write_stuffed_line(line: &[u8], out: &mut Vec<u8>) {
    if line.starts_with(b".") {
        out.push(b'.');
    }
    out.extend_from_slice(line);
    out.extend_from_slice(b"\r\n");
}

fn find_line_end(bytes: &[u8], start: usize) -> usize {
    match bytes[start..].iter().position(|&b| b == b'\n') {
        Some(rel) => start + rel + 1,
        None => bytes.len(),
    }
}

fn strip_crlf_end(bytes: &[u8], start: usize, line_end: usize) -> usize {
    let mut end = line_end;
    if end > start && bytes[end - 1] == b'\n' {
        end -= 1;
    }
    if end > start && bytes[end - 1] == b'\r' {
        end -= 1;
    }
    end
}

fn split_address_segments(input: &str) -> Vec<String> {
    let mut segments = Vec::new();
    let mut cur = String::new();
    let mut in_quotes = false;
    let mut escaped = false;
    let mut comment_depth: usize = 0;
    for ch in input.chars() {
        if escaped {
            cur.push(ch);
            escaped = false;
            continue;
        }
        if ch == '\\' && (in_quotes || comment_depth > 0) {
            cur.push(ch);
            escaped = true;
            continue;
        }
        if comment_depth == 0 && ch == '"' {
            in_quotes = !in_quotes;
            cur.push(ch);
            continue;
        }
        if !in_quotes && ch == '(' {
            comment_depth += 1;
            continue;
        }
        if !in_quotes && ch == ')' && comment_depth > 0 {
            comment_depth -= 1;
            continue;
        }
        if comment_depth > 0 {
            continue;
        }
        if !in_quotes && (ch == ',' || ch == ';') {
            push_non_empty(&mut segments, &mut cur);
        } else if !in_quotes && ch == ':' {
            cur.clear();
        } else {
            cur.push(ch);
        }
    }
    push_non_empty(&mut segments, &mut cur);
    segments
}

fn push_non_empty(segments: &mut Vec<String>, cur: &mut String) {
    let trimmed = cur.trim();
    if !trimmed.is_empty() {
        segments.push(trimmed.to_string());
    }
    cur.clear();
}

fn extract_single_address(segment: &str) -> Option<String> {
    let candidate = if let Some(start) = segment.rfind('<')
        && let Some(end_rel) = segment[start + 1..].find('>')
    {
        segment[start + 1..start + 1 + end_rel].trim()
    } else {
        segment.trim()
    };
    if candidate.contains('@') && !candidate.contains(char::is_whitespace) {
        Some(candidate.to_string())
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_envelope_handles_folded_headers_groups_and_bcc() {
        let raw = concat!(
            "From: \"Alice, M.\" <alice@example.org>\n",
            "To: Bob <bob@example.net>,\n",
            "  carol@example.org (Carol)\n",
            "Cc: Team: dave@example.org, BOB@example.net;\n",
            "Bcc: secret@example.org,\n",
            "  hidden@example.org\n",
            "Message-ID: <msg-1@example.org>\n",
            "\n",
            "Hello\n.leading dot\n"
        );
        let env = parse_envelope(raw.as_bytes());
        assert_eq!(env.from.as_deref(), Some("alice@example.org"));
        assert_eq!(env.to, vec!["bob@example.net", "carol@example.org"]);
        assert_eq!(env.cc, vec!["dave@example.org", "BOB@example.net"]);
        assert_eq!(env.bcc, vec!["secret@example.org", "hidden@example.org"]);
        assert_eq!(env.message_id.as_deref(), Some("<msg-1@example.org>"));
        assert_eq!(
            env.all_recipients(),
            vec![
                "bob@example.net",
                "carol@example.org",
                "dave@example.org",
                "secret@example.org",
                "hidden@example.org",
            ]
        );
    }

    #[test]
    fn prepare_smtp_data_strips_bcc_normalizes_crlf_and_dot_stuffs() {
        let raw = concat!(
            "From: alice@example.org\n",
            "To: bob@example.net\n",
            "Bcc: secret@example.org,\n",
            "  folded-secret@example.org\n",
            "Subject: Test\n",
            "\n",
            "First line\n",
            ".dot line\r\n",
            "Last line"
        );
        let wire = prepare_smtp_data(raw.as_bytes());
        let expected = concat!(
            "From: alice@example.org\r\n",
            "To: bob@example.net\r\n",
            "Subject: Test\r\n",
            "\r\n",
            "First line\r\n",
            "..dot line\r\n",
            "Last line\r\n",
            ".\r\n"
        );
        assert_eq!(String::from_utf8(wire).expect("utf8"), expected);
    }

    #[test]
    fn extract_message_id_reads_folded_header() {
        let raw = b"Message-ID:\r\n <abc-123@example.org>\r\n\r\n";
        assert_eq!(
            extract_message_id(raw).as_deref(),
            Some("<abc-123@example.org>")
        );
    }
}
