//! Lightweight HTML-to-plain-text converter for indexing and `show`.

/// Convert an HTML document or fragment to readable plain text.
#[must_use]
pub fn html_to_text(html: &str) -> String {
    let mut out = String::with_capacity(html.len() / 2);
    let bytes = html.as_bytes();
    let mut i = 0;
    let mut skip_until: Option<&'static str> = None;

    while i < bytes.len() {
        if let Some(end_tag) = skip_until {
            if let Some(pos) = find_ascii_ci(&bytes[i..], end_tag.as_bytes()) {
                i += pos + end_tag.len();
                skip_until = None;
                continue;
            }
            break;
        }
        match bytes[i] {
            b'<' => {
                let (next_i, skip) = handle_tag(html, i, &mut out);
                i = next_i;
                skip_until = skip;
            }
            b'&' => {
                let (next_i, decoded) = decode_entity(html, i);
                out.push_str(&decoded);
                i = next_i;
            }
            _ => {
                let ch = html[i..].chars().next().unwrap_or(' ');
                out.push(if ch == '\r' { ' ' } else { ch });
                i += ch.len_utf8();
            }
        }
    }
    collapse_whitespace(&out)
}

fn handle_tag(html: &str, start: usize, out: &mut String) -> (usize, Option<&'static str>) {
    let bytes = html.as_bytes();
    if bytes[start..].starts_with(b"<!--") {
        let next = find_subslice(&bytes[start + 4..], b"-->")
            .map_or(bytes.len(), |p| start + 4 + p + 3);
        return (next, None);
    }
    let Some(rel_end) = memchr::memchr(b'>', &bytes[start + 1..]) else {
        return (bytes.len(), None);
    };
    let tag_inner = &html[start + 1..start + 1 + rel_end];
    let next = start + 2 + rel_end;
    let trimmed = tag_inner.trim();
    let closing = trimmed.starts_with('/');
    let name_part = trimmed.trim_start_matches('/');
    let name_end = name_part
        .find(|c: char| c.is_ascii_whitespace() || c == '/')
        .unwrap_or(name_part.len());
    let name = name_part[..name_end].to_ascii_lowercase();

    if !closing
        && let Some(end_marker) = skip_body_marker(&name) {
            return (next, Some(end_marker));
        }
    emit_tag_break(&name, closing, out);
    (next, None)
}

fn skip_body_marker(tag: &str) -> Option<&'static str> {
    match tag {
        "script" => Some("</script>"),
        "style" => Some("</style>"),
        "head" => Some("</head>"),
        _ => None,
    }
}

fn emit_tag_break(tag: &str, closing: bool, out: &mut String) {
    match tag {
        "br" | "hr" | "tr" | "div" | "p" | "blockquote" | "pre"
        | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "section" | "article" => {
            if !out.ends_with('\n') {
                out.push('\n');
            }
        }
        "li" if !closing => {
            if !out.ends_with('\n') {
                out.push('\n');
            }
            out.push_str("- ");
        }
        "td" | "th" if closing => out.push(' '),
        _ => {}
    }
}

fn decode_entity(html: &str, start: usize) -> (usize, String) {
    let rest = &html[start + 1..];
    let limit = rest.len().min(12);
    let Some(semi) = memchr::memchr(b';', &rest.as_bytes()[..limit]) else {
        return (start + 1, "&".into());
    };
    let entity = &rest[..semi];
    let next = start + 1 + semi + 1;
    let decoded = if let Some(num) = entity.strip_prefix('#') {
        decode_numeric_entity(num)
    } else {
        decode_named_entity(entity)
    };
    match decoded {
        Some(s) => (next, s),
        None => (start + 1, "&".into()),
    }
}

fn decode_numeric_entity(num: &str) -> Option<String> {
    let cp = if let Some(hex) = num.strip_prefix('x').or_else(|| num.strip_prefix('X')) {
        u32::from_str_radix(hex, 16).ok()?
    } else {
        num.parse::<u32>().ok()?
    };
    char::from_u32(cp).map(|c| c.to_string())
}

fn decode_named_entity(name: &str) -> Option<String> {
    let s = match name {
        "amp" => "&",
        "lt" => "<",
        "gt" => ">",
        "quot" | "ldquo" | "rdquo" => "\"",
        "apos" | "rsquo" | "lsquo" => "'",
        "nbsp" => " ",
        "mdash" => "--",
        "ndash" => "-",
        "hellip" => "...",
        "copy" => "(c)",
        "laquo" => "<<",
        "raquo" => ">>",
        _ => return None,
    };
    Some(s.into())
}

fn collapse_whitespace(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut blank_lines = 0u8;
    for raw_line in text.split('\n') {
        let mut line = String::new();
        let mut prev_space = false;
        for ch in raw_line.chars() {
            if ch.is_whitespace() {
                if !prev_space && !line.is_empty() {
                    line.push(' ');
                    prev_space = true;
                }
            } else {
                line.push(ch);
                prev_space = false;
            }
        }
        let trimmed = line.trim_end();
        if trimmed.is_empty() {
            if !out.is_empty() && blank_lines < 1 {
                out.push('\n');
                blank_lines += 1;
            }
        } else {
            if !out.is_empty() {
                out.push('\n');
            }
            out.push_str(trimmed);
            blank_lines = 0;
        }
    }
    out
}

fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}

fn find_ascii_ci(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack
        .windows(needle.len())
        .position(|w| w.eq_ignore_ascii_case(needle))
}
