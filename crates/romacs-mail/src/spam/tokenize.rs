//! Pure message tokenizer and feature extraction for the Bayes spam filter.

use crate::mime::ParsedForIndex;
use rustc_hash::FxHashSet;

/// `Authentication-Results` failure bitmask flags.
pub const AUTH_FAIL_DKIM: u8 = 1;
pub const AUTH_FAIL_SPF: u8 = 2;
pub const AUTH_FAIL_DMARC: u8 = 4;

const MAX_BODY_TOKENS: usize = 500;
const MAX_RECIPIENT_ADDRS: usize = 20;

/// Extract deduplicated spam-filter tokens from a parsed message.
#[must_use]
pub fn tokenize(parsed: &ParsedForIndex, known_correspondent: bool) -> FxHashSet<String> {
    let mut tokens = FxHashSet::default();
    emit_text(&parsed.subject, "s:", usize::MAX, &mut tokens);
    emit_addrs(&parsed.from_addr, "from:", "fromd:", &mut tokens);
    emit_addrs(&parsed.to_addr, "to:", "tod:", &mut tokens);
    emit_text(&parsed.body_text, "b:", MAX_BODY_TOKENS, &mut tokens);
    for (flag, name) in [
        (AUTH_FAIL_DKIM, "f:dkim=fail"),
        (AUTH_FAIL_SPF, "f:spf=fail"),
        (AUTH_FAIL_DMARC, "f:dmarc=fail"),
    ] {
        if (parsed.auth_fail & flag) != 0 { tokens.insert(name.into()); }
    }
    if known_correspondent { tokens.insert("f:known-correspondent".into()); }
    tokens
}

/// Extract all normalized lowercase email addresses from an RFC 5322 header value.
#[must_use]
pub fn extract_addresses(header: &str) -> Vec<String> {
    header
        .split([',', ';', ' ', '\t', '\r', '\n', '<', '>', '"', '(', ')'])
        .filter_map(|part| {
            let trimmed = part.trim_matches(['\'', '.', ':', '[', ']']);
            let (local, domain) = trimmed.split_once('@')?;
            (!local.is_empty() && !domain.is_empty() && !domain.contains('@'))
                .then(|| trimmed.to_ascii_lowercase())
        })
        .collect()
}

fn emit_addrs(header: &str, addr_pfx: &str, domain_pfx: &str, out: &mut FxHashSet<String>) {
    for addr in extract_addresses(header).into_iter().take(MAX_RECIPIENT_ADDRS) {
        if let Some((_, domain)) = addr.split_once('@') { out.insert(format!("{domain_pfx}{domain}")); }
        out.insert(format!("{addr_pfx}{addr}"));
    }
}

fn emit_text(text: &str, prefix: &str, limit: usize, out: &mut FxHashSet<String>) {
    let mut added = 0usize;
    for chunk in text.split_whitespace() {
        if added >= limit { break; }
        if let Some(host) = url_host(chunk) {
            added += usize::from(out.insert(format!("u:{host}")));
            continue;
        }
        for word in chunk.split(|c: char| !c.is_alphanumeric()) {
            if added >= limit { break; }
            if (3..=20).contains(&word.chars().count()) && word.chars().any(char::is_alphabetic) {
                added += usize::from(out.insert(format!("{prefix}{}", word.to_lowercase())));
            }
        }
    }
}

fn url_host(chunk: &str) -> Option<String> {
    let lower = chunk
        .trim_start_matches(['<', '(', '[', '{', '"', '\''])
        .trim_end_matches(['>', ')', ']', '}', '"', '\'', '.', ',', ';', ':', '!', '?'])
        .to_ascii_lowercase();
    let rest = lower
        .strip_prefix("https://")
        .or_else(|| lower.strip_prefix("http://"))
        .or_else(|| lower.starts_with("www.").then_some(lower.as_str()))?;
    let host = rest.split(['/', '?', '#']).next()?.rsplit('@').next()?.split(':').next()?.trim_start_matches("www.");
    let valid = host.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-');
    (valid && host.contains('.') && (3..=100).contains(&host.len())).then(|| host.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mime::parse_for_index;

    #[test]
    fn extracts_words_urls_addresses_and_features() {
        let raw = concat!(
            "Authentication-Results: mx.example.org;\r\n",
            "       dkim=fail header.d=bad.test;\r\n",
            "       spf=pass smtp.mailfrom=bad.test\r\n",
            "Authentication-Results: filter.example.org; dmarc=fail (p=reject)\r\n",
            "From: Sender <Promo@Spam.Example.COM>\r\n",
            "To: Alice <alice@example.org>, bob@work.org\r\n",
            "Subject: Urgent Offer 2026!\r\n\r\n",
            "Check https://www.Click.Evil.Test:8443/promo?id=999999&track=abcdef ",
            "and visit www.shop.example.net/deal now ok 12345 superlongwordthatexceedstwenty ",
            "spf=fail inside body must be ignored\r\n",
        );
        let parsed = parse_for_index(raw.as_bytes());
        assert_eq!(parsed.auth_fail, AUTH_FAIL_DKIM | AUTH_FAIL_DMARC);
        let toks = tokenize(&parsed, true);
        assert!(toks.contains("s:urgent") && toks.contains("s:offer") && !toks.contains("s:2026"));
        assert!(toks.contains("from:promo@spam.example.com") && toks.contains("fromd:spam.example.com"));
        assert!(toks.contains("to:alice@example.org") && toks.contains("tod:work.org"));
        assert!(toks.contains("u:click.evil.test") && toks.contains("u:shop.example.net"));
        assert!(!toks.contains("b:abcdef") && !toks.contains("b:ok") && !toks.contains("b:12345"));
        assert!(!toks.contains("b:superlongwordthatexceedstwenty"));
        assert!(toks.contains("f:dkim=fail") && !toks.contains("f:spf=fail"));
        assert!(toks.contains("f:dmarc=fail") && toks.contains("f:known-correspondent"));
    }
}
