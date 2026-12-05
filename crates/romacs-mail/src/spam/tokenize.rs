//! Pure message tokenizer and feature extraction for the Bayes spam filter.

use rustc_hash::FxHashSet;

/// `Authentication-Results` failure bitmask flags.
pub const AUTH_FAIL_DKIM: u8 = 1;
pub const AUTH_FAIL_SPF: u8 = 2;
pub const AUTH_FAIL_DMARC: u8 = 4;

const MIN_WORD_CHARS: usize = 3;
const MAX_WORD_CHARS: usize = 20;
const MAX_SCAN_BODY_BYTES: usize = 32 * 1024;
const MAX_BODY_TOKENS: usize = 500;
const MAX_RECIPIENT_ADDRS: usize = 20;

/// Pure message fields fed into the spam tokenizer.
#[derive(Debug, Clone, Copy)]
pub struct TokenInput<'a> {
    pub subject: &'a str,
    pub from: &'a str,
    pub to: &'a str,
    pub body: &'a str,
    pub auth_fail: u8,
    pub known_correspondent: bool,
}

/// Extract deduplicated spam-filter tokens from a parsed message.
#[must_use]
pub fn tokenize(input: &TokenInput<'_>) -> FxHashSet<String> {
    let mut tokens = FxHashSet::default();
    emit_text_tokens(input.subject, "s:", usize::MAX, &mut tokens);
    emit_address_tokens(input.from, "from:", "fromd:", MAX_RECIPIENT_ADDRS, &mut tokens);
    emit_address_tokens(input.to, "to:", "tod:", MAX_RECIPIENT_ADDRS, &mut tokens);
    let body = slice_utf8_prefix(input.body, MAX_SCAN_BODY_BYTES);
    emit_text_tokens(body, "b:", MAX_BODY_TOKENS, &mut tokens);
    emit_feature_tokens(input.auth_fail, input.known_correspondent, &mut tokens);
    tokens
}

/// Extract all normalized lowercase email addresses from an RFC 5322 header value.
#[must_use]
pub fn extract_addresses(header: &str) -> Vec<String> {
    let mut out = Vec::new();
    for part in header.split([',', ';', ' ', '\t', '\r', '\n', '<', '>', '"', '(', ')']) {
        let trimmed = part.trim_matches(['\'', '.', ':', '[', ']']);
        if let Some((local, domain)) = trimmed.split_once('@')
            && !local.is_empty()
            && !domain.is_empty()
            && !domain.contains('@')
        {
            out.push(trimmed.to_ascii_lowercase());
        }
    }
    out
}

/// Scan the RFC 5322 header block of `raw` for `Authentication-Results` failures
/// (`dkim=fail`, `spf=fail`, `dmarc=fail`).
#[must_use]
pub fn extract_auth_fail(raw: &[u8]) -> u8 {
    let header_block = raw_header_block(raw);
    let text = String::from_utf8_lossy(header_block);
    let mut flags = 0u8;
    let mut in_auth_results = false;
    for line in text.lines() {
        let line = line.strip_suffix('\r').unwrap_or(line);
        if line.starts_with([' ', '\t']) {
            if in_auth_results {
                flags |= parse_auth_fail_fragment(line);
            }
            continue;
        }
        if let Some((name, val)) = line.split_once(':') {
            in_auth_results = name.trim().eq_ignore_ascii_case("authentication-results");
            if in_auth_results {
                flags |= parse_auth_fail_fragment(val);
            }
        } else {
            in_auth_results = false;
        }
    }
    flags
}

fn raw_header_block(raw: &[u8]) -> &[u8] {
    for i in 0..raw.len() {
        if raw[i..].starts_with(b"\r\n\r\n") {
            return &raw[..i];
        }
        if raw[i..].starts_with(b"\n\n") {
            return &raw[..i];
        }
    }
    raw
}

fn parse_auth_fail_fragment(fragment: &str) -> u8 {
    let lower = fragment.to_ascii_lowercase();
    let mut flags = 0u8;
    for tok in lower.split(|c: char| c.is_whitespace() || matches!(c, ';' | '(' | ')' | ',')) {
        match tok {
            "dkim=fail" => flags |= AUTH_FAIL_DKIM,
            "spf=fail" => flags |= AUTH_FAIL_SPF,
            "dmarc=fail" => flags |= AUTH_FAIL_DMARC,
            _ => {}
        }
    }
    flags
}

fn emit_address_tokens(
    header: &str,
    addr_prefix: &str,
    domain_prefix: &str,
    limit: usize,
    out: &mut FxHashSet<String>,
) {
    for addr in extract_addresses(header).into_iter().take(limit) {
        if let Some((_, domain)) = addr.split_once('@') {
            out.insert(format!("{domain_prefix}{domain}"));
        }
        out.insert(format!("{addr_prefix}{addr}"));
    }
}

fn emit_text_tokens(text: &str, prefix: &str, limit: usize, out: &mut FxHashSet<String>) {
    let mut added = 0usize;
    for chunk in text.split_whitespace() {
        if added >= limit {
            break;
        }
        if let Some(host) = extract_url_host(chunk) {
            if out.insert(format!("u:{host}")) {
                added += 1;
            }
            continue;
        }
        for raw_word in chunk.split(|c: char| !c.is_alphanumeric()) {
            if added >= limit {
                break;
            }
            if let Some(word) = normalize_word(raw_word)
                && out.insert(format!("{prefix}{word}"))
            {
                added += 1;
            }
        }
    }
}

fn normalize_word(raw: &str) -> Option<String> {
    let char_count = raw.chars().count();
    if !(MIN_WORD_CHARS..=MAX_WORD_CHARS).contains(&char_count) {
        return None;
    }
    if !raw.chars().any(char::is_alphabetic) {
        return None;
    }
    Some(raw.to_lowercase())
}

fn extract_url_host(chunk: &str) -> Option<String> {
    let trimmed = chunk
        .trim_start_matches(['<', '(', '[', '{', '"', '\''])
        .trim_end_matches(['>', ')', ']', '}', '"', '\'', '.', ',', ';', ':', '!', '?']);
    let lower = trimmed.to_ascii_lowercase();
    let after_scheme = lower
        .strip_prefix("https://")
        .or_else(|| lower.strip_prefix("http://"))
        .or_else(|| lower.starts_with("www.").then_some(lower.as_str()))?;
    let authority = after_scheme.split(['/', '?', '#']).next()?;
    let host_port = authority.rsplit('@').next()?;
    let host = host_port.split(':').next()?.trim_start_matches("www.");
    let valid_chars = host
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-');
    if valid_chars && host.contains('.') && (3..=100).contains(&host.len()) {
        Some(host.to_owned())
    } else {
        None
    }
}

fn emit_feature_tokens(auth_fail: u8, known_correspondent: bool, out: &mut FxHashSet<String>) {
    if (auth_fail & AUTH_FAIL_DKIM) != 0 {
        out.insert("f:dkim=fail".into());
    }
    if (auth_fail & AUTH_FAIL_SPF) != 0 {
        out.insert("f:spf=fail".into());
    }
    if (auth_fail & AUTH_FAIL_DMARC) != 0 {
        out.insert("f:dmarc=fail".into());
    }
    if known_correspondent {
        out.insert("f:known-correspondent".into());
    }
}

fn slice_utf8_prefix(s: &str, max_bytes: usize) -> &str {
    if s.len() <= max_bytes {
        return s;
    }
    let mut end = max_bytes;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_words_urls_addresses_and_features() {
        let input = TokenInput {
            subject: "Urgent Offer 2026!",
            from: "Sender <Promo@Spam.Example.COM>",
            to: "Alice <alice@example.org>, bob@work.org",
            body: "Check https://www.Click.Evil.Test:8443/promo?id=999999&track=abcdef \
                   and visit www.shop.example.net/deal now ok 12345 superlongwordthatexceedstwenty",
            auth_fail: AUTH_FAIL_DKIM | AUTH_FAIL_DMARC,
            known_correspondent: true,
        };
        let toks = tokenize(&input);
        assert!(toks.contains("s:urgent"));
        assert!(toks.contains("s:offer"));
        assert!(!toks.contains("s:2026"));
        assert!(toks.contains("from:promo@spam.example.com"));
        assert!(toks.contains("fromd:spam.example.com"));
        assert!(toks.contains("to:alice@example.org"));
        assert!(toks.contains("tod:work.org"));
        assert!(toks.contains("u:click.evil.test"));
        assert!(toks.contains("u:shop.example.net"));
        assert!(!toks.contains("b:abcdef"));
        assert!(toks.contains("b:check"));
        assert!(toks.contains("b:visit"));
        assert!(!toks.contains("b:ok"));
        assert!(!toks.contains("b:12345"));
        assert!(!toks.contains("b:superlongwordthatexceedstwenty"));
        assert!(toks.contains("f:dkim=fail"));
        assert!(!toks.contains("f:spf=fail"));
        assert!(toks.contains("f:dmarc=fail"));
        assert!(toks.contains("f:known-correspondent"));
    }

    #[test]
    fn parses_folded_and_multiple_authentication_results_headers() {
        let raw = concat!(
            "Authentication-Results: mx.example.org;\r\n",
            "       dkim=fail header.d=bad.test;\r\n",
            "       spf=pass smtp.mailfrom=bad.test\r\n",
            "Authentication-Results: filter.example.org; dmarc=fail (p=reject)\r\n",
            "From: a@bad.test\r\n\r\n",
            "spf=fail inside body must be ignored\r\n",
        );
        let flags = extract_auth_fail(raw.as_bytes());
        assert_eq!(flags, AUTH_FAIL_DKIM | AUTH_FAIL_DMARC);
    }
}
