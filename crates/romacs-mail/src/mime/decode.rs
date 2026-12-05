//! RFC 2045 transfer decoding, RFC 2047 header words, RFC 2231 params, and charset decoding.

use base64::Engine as _;

/// Decode bytes from the named charset (falling back to UTF-8 / Windows-1252).
#[must_use]
pub fn decode_charset(bytes: &[u8], charset: Option<&str>) -> String {
    if let Some(label) = charset {
        let clean = label.trim().trim_matches('"');
        if let Some(enc) = encoding_rs::Encoding::for_label(clean.as_bytes()) {
            let (cow, _, _) = enc.decode(bytes);
            return cow.into_owned();
        }
    }
    String::from_utf8_lossy(bytes).into_owned()
}

/// Decode a MIME body using its `Content-Transfer-Encoding`.
#[must_use]
pub fn decode_transfer(bytes: &[u8], encoding: &str) -> Vec<u8> {
    match encoding.trim().to_ascii_lowercase().as_str() {
        "base64" => decode_base64_lenient(bytes),
        "quoted-printable" => decode_quoted_printable(bytes, false),
        _ => bytes.to_vec(),
    }
}

/// Decode base64 ignoring ASCII whitespace and padding quirks.
#[must_use]
pub fn decode_base64_lenient(bytes: &[u8]) -> Vec<u8> {
    let mut filtered = Vec::with_capacity(bytes.len());
    for &b in bytes {
        if !b.is_ascii_whitespace() {
            filtered.push(b);
        }
    }
    while filtered.len() % 4 == 1 {
        filtered.pop();
    }
    if let Ok(decoded) = base64::engine::general_purpose::STANDARD.decode(&filtered) {
        return decoded;
    }
    base64::engine::general_purpose::STANDARD_NO_PAD
        .decode(filtered.iter().copied().filter(|&b| b != b'=').collect::<Vec<_>>())
        .unwrap_or_else(|_| bytes.to_vec())
}

/// Decode quoted-printable bytes (`q_encoding` converts `_` to space per RFC 2047).
#[must_use]
pub fn decode_quoted_printable(bytes: &[u8], q_encoding: bool) -> Vec<u8> {
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if q_encoding && b == b'_' {
            out.push(b' ');
            i += 1;
            continue;
        }
        if b == b'=' {
            if !q_encoding && i + 1 < bytes.len() && bytes[i + 1] == b'\n' {
                i += 2;
                continue;
            }
            if !q_encoding && i + 2 < bytes.len() && bytes[i + 1] == b'\r' && bytes[i + 2] == b'\n' {
                i += 3;
                continue;
            }
            if i + 2 < bytes.len()
                && let (Some(hi), Some(lo)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2])) {
                    out.push((hi << 4) | lo);
                    i += 3;
                    continue;
                }
        }
        out.push(b);
        i += 1;
    }
    out
}

/// Decode RFC 2047 `=?charset?B/Q?text?=` encoded words in a header value.
#[must_use]
pub fn decode_rfc2047(input: &str) -> String {
    if !input.contains("=?") {
        return input.to_owned();
    }
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    let mut last_was_encoded = false;

    while let Some(pos) = rest.find("=?") {
        let prefix = &rest[..pos];
        if !(last_was_encoded && prefix.chars().all(char::is_whitespace)) {
            out.push_str(prefix);
        }
        if let Some((decoded, consumed)) = parse_encoded_word(&rest[pos..]) {
            out.push_str(&decoded);
            rest = &rest[pos + consumed..];
            last_was_encoded = true;
        } else {
            out.push_str("=?");
            rest = &rest[pos + 2..];
            last_was_encoded = false;
        }
    }
    out.push_str(rest);
    out
}

fn parse_encoded_word(s: &str) -> Option<(String, usize)> {
    let after_open = s.strip_prefix("=?")?;
    let q1 = after_open.find('?')?;
    let charset_part = &after_open[..q1];
    let charset = charset_part.split('*').next().unwrap_or(charset_part);
    let after_q1 = &after_open[q1 + 1..];
    let q2 = after_q1.find('?')?;
    let enc = &after_q1[..q2];
    let after_q2 = &after_q1[q2 + 1..];
    let end = after_q2.find("?=")?;
    let payload = &after_q2[..end];
    if payload.chars().any(char::is_whitespace) {
        return None;
    }
    let raw_bytes = match enc.to_ascii_uppercase().as_str() {
        "B" => decode_base64_lenient(payload.as_bytes()),
        "Q" => decode_quoted_printable(payload.as_bytes(), true),
        _ => return None,
    };
    let decoded = decode_charset(&raw_bytes, Some(charset));
    let consumed = 2 + q1 + 1 + q2 + 1 + end + 2;
    Some((decoded, consumed))
}

/// Decode an RFC 2231 `charset'lang'percent-encoded` parameter value.
#[must_use]
pub fn decode_rfc2231(value: &str) -> String {
    let mut parts = value.splitn(3, '\'');
    let Some(charset) = parts.next() else {
        return value.to_owned();
    };
    let Some(_lang) = parts.next() else {
        return value.to_owned();
    };
    let Some(encoded) = parts.next() else {
        return value.to_owned();
    };
    let bytes = percent_decode(encoded);
    decode_charset(&bytes, (!charset.is_empty()).then_some(charset))
}

/// Percent-decode a byte sequence (`%XX` -> byte).
#[must_use]
pub fn percent_decode(input: &str) -> Vec<u8> {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len()
            && let (Some(hi), Some(lo)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2])) {
                out.push((hi << 4) | lo);
                i += 3;
                continue;
            }
        out.push(bytes[i]);
        i += 1;
    }
    out
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}
