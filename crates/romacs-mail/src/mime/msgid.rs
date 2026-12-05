//! Message-ID lists from raw `In-Reply-To` / `References` header text.
//!
//! Mailers put free text in these headers: `Name's message of "Wed, ..."`,
//! `<id> (message from Name <addr> on ...)`.  Splitting that on whitespace
//! makes ids out of words (`message`, `of`) and addresses shared by
//! thousands of messages, which threading then merges.  Only `<...>` ids
//! outside comments and quoted strings count here.

/// Message ids in a `References` value: every `<local@domain>` outside
/// comments and quoted strings.  A value with no brackets that is a single
/// `local@domain` token counts as that id.
#[must_use]
pub fn references(raw: &str) -> Vec<String> {
    let (ids, rest) = bracketed(raw);
    if ids.is_empty() { bare(&rest) } else { ids }
}

/// Message ids in an `In-Reply-To` value, only when it holds nothing but
/// ids: free text around them (`Name <addr>'s message of ...`) makes the
/// whole value unusable, as the bracketed part is often an address.
#[must_use]
pub fn in_reply_to(raw: &str) -> Vec<String> {
    let (ids, rest) = bracketed(raw);
    if ids.is_empty() {
        bare(&rest)
    } else if rest.trim().is_empty() {
        ids
    } else {
        Vec::new()
    }
}

/// Whether `token` can be a stored message id (`local@domain`, no blanks).
#[must_use]
pub fn plausible(token: &str) -> bool {
    match token.split_once('@') {
        Some((local, domain)) => {
            !local.is_empty()
                && !domain.is_empty()
                && !token.contains(|c: char| c.is_whitespace() || matches!(c, '<' | '>' | '"' | '(' | ')'))
        }
        None => false,
    }
}

fn bare(rest: &str) -> Vec<String> {
    let token = rest.trim();
    if plausible(token) { vec![token.to_owned()] } else { Vec::new() }
}

/// The `<...>` ids of `raw` and the text outside them, comments and quoted
/// strings dropped.
fn bracketed(raw: &str) -> (Vec<String>, String) {
    let mut ids = Vec::new();
    let mut rest = String::new();
    let mut depth = 0usize;
    let mut quoted = false;
    let mut escaped = false;
    let mut id: Option<String> = None;
    for c in raw.chars() {
        if escaped {
            escaped = false;
            continue;
        }
        if (quoted || depth > 0) && c == '\\' {
            escaped = true;
            continue;
        }
        if quoted {
            quoted = c != '"';
            continue;
        }
        if depth > 0 {
            match c {
                '(' => depth += 1,
                ')' => depth -= 1,
                _ => {}
            }
            continue;
        }
        match (c, id.as_mut()) {
            ('>', Some(_)) => {
                let token = id.take().unwrap_or_default();
                if plausible(&token) {
                    ids.push(token);
                }
            }
            (c, Some(buf)) if !c.is_whitespace() => buf.push(c),
            (_, Some(_)) => {}
            ('<', None) => id = Some(String::new()),
            ('"', None) => quoted = true,
            ('(', None) => depth = 1,
            (',', None) => {}
            (c, None) => rest.push(c),
        }
    }
    (ids, rest)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_lists() {
        assert_eq!(references("<a@x.example.org> <b@y.example.org>"), ["a@x.example.org", "b@y.example.org"]);
        assert_eq!(references("<a@x.example.org>\r\n\t<b@y.example.org>"), ["a@x.example.org", "b@y.example.org"]);
        assert_eq!(in_reply_to(" <a@x.example.org> "), ["a@x.example.org"]);
        assert_eq!(in_reply_to("a@x.example.org"), ["a@x.example.org"]);
        assert_eq!(in_reply_to("<a@x.example.org>, <b@x.example.org>"), ["a@x.example.org", "b@x.example.org"]);
    }

    #[test]
    fn free_text_is_not_ids() {
        assert!(in_reply_to("Ann Example's message of \"Wed, 24 Jul 2024 19:45:23 +0300\"").is_empty());
        assert!(in_reply_to("Ann Example <ann@example.org>'s message of \"Wed, 24 Jul 2024\"").is_empty());
        assert!(references("message of Wed").is_empty());
        assert_eq!(
            references("<a@x.example.org> (message from Ann Example <ann@example.org> on Tue,\r\n\t28 Nov 2017)"),
            ["a@x.example.org"]
        );
        assert_eq!(
            in_reply_to("<a@x.example.org> (Ann Example's message of \"Mon, 01 Apr 2019\")"),
            ["a@x.example.org"]
        );
        assert!(references("<no-at-sign> <>").is_empty());
    }

    #[test]
    fn plausible_ids() {
        assert!(plausible("a.b@x"));
        assert!(!plausible("message"));
        assert!(!plausible("@x"));
        assert!(!plausible("a@"));
        assert!(!plausible("a@x\"y"));
    }
}
