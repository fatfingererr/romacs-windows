//! One-line snippet of a message body: its first own line, past quotes,
//! attributions ("X writes:", "On ... wrote:") and blank lines.

/// Longest snippet, in characters.
pub const SNIPPET_CHARS: usize = 160;

/// The first line of `body` its author wrote, at most `SNIPPET_CHARS` long,
/// or "" when there is none before the signature.
#[must_use]
pub fn snippet(body: &str) -> String {
    let lines: Vec<&str> = body.lines().map(str::trim).collect();
    let mut i = 0;
    while i < lines.len() {
        let line = lines[i];
        if line == "--" || line.starts_with("-----BEGIN PGP SIGNATURE") {
            break;
        }
        if line.is_empty() || quoted(line) || line.starts_with("-----BEGIN PGP SIGNED") || line.starts_with("Hash:") {
            i += 1;
            continue;
        }
        if line.starts_with("[[[") {
            i += lines[i..].iter().position(|l| l.ends_with("]]]")).map_or(lines.len(), |n| n + 1);
            continue;
        }
        if greeting(line) {
            i += 1;
            continue;
        }
        if let Some(end) = attribution_end(&lines, i) {
            i = end + 1;
            continue;
        }
        return clip(line);
    }
    String::new()
}

/// "Hi Ann," / "Hello,": a short line ending in a comma.
fn greeting(line: &str) -> bool {
    line.ends_with(',') && line.split_whitespace().count() <= 3
}

fn quoted(line: &str) -> bool {
    line.starts_with('>') || line.starts_with('|')
}

/// Whether line `i` starts an attribution: it, or it and the next line,
/// end in a colon before a quote, or say "wrote:"/"writes:".  Returns the
/// index of its last line.  A line ending a sentence is no wrapped
/// attribution's start.
fn attribution_end(lines: &[&str], i: usize) -> Option<usize> {
    let wraps = !lines[i].trim_end().ends_with(['.', '!', '?']);
    (i..lines.len().min(if wraps { i + 2 } else { i + 1 })).find(|&j| {
        let line = lines[j].trim_end();
        let says = ["wrote:", "writes:", "said:", "a écrit :", "schrieb:"]
            .iter()
            .any(|w| line.ends_with(w));
        let before_quote = line.ends_with(':') && next_own(lines, j + 1).is_some_and(quoted);
        says || before_quote
    })
}

fn next_own<'a>(lines: &[&'a str], from: usize) -> Option<&'a str> {
    lines[from.min(lines.len())..].iter().copied().find(|l| !l.is_empty())
}

fn clip(line: &str) -> String {
    let collapsed: String = line.split_whitespace().collect::<Vec<_>>().join(" ").replace("...", "…");
    match collapsed.char_indices().nth(SNIPPET_CHARS) {
        Some((at, _)) => format!("{}…", &collapsed[..at]),
        None => collapsed,
    }
}

#[cfg(test)]
mod tests {
    use super::snippet;

    #[test]
    fn skips_quotes_and_attributions() {
        assert_eq!(snippet("Ann Example <ann@example.org> writes:\n\n> old\n> text\n\nNew point here.\n"), "New point here.");
        assert_eq!(snippet("I agree with the plan.\nAnn writes:\n> old text\n"), "I agree with the plan.");
        assert_eq!(snippet("Well... maybe.\n"), "Well… maybe.");
        assert_eq!(snippet("On Mon, 1 Dec 2026 at 10:00, Ann Example\n<ann@example.org> wrote:\n> old\nReply."), "Reply.");
        assert_eq!(snippet("Ann said earlier:\n\n> old\n\nAgreed."), "Agreed.");
        assert_eq!(snippet("\n\n  First   line\nsecond"), "First line");
        assert_eq!(snippet("Hi Ann,\n\nThe fix works."), "The fix works.");
        assert_eq!(snippet("[[[ boilerplate\n   more ]]]\n\nReal text."), "Real text.");
    }

    #[test]
    fn stops_at_signature_and_clips() {
        assert_eq!(snippet("> only quoted\n-- \nAnn"), "");
        assert_eq!(snippet("Note: this keeps its colon\nmore"), "Note: this keeps its colon");
        let long = "x".repeat(400);
        assert_eq!(snippet(&long).chars().count(), super::SNIPPET_CHARS + 1);
    }

    #[test]
    fn pgp_armour_is_not_a_snippet() {
        assert_eq!(snippet("-----BEGIN PGP SIGNED MESSAGE-----\nHash: SHA256\n\nSigned text."), "Signed text.");
    }
}
