//! Which server folders sync, in what mode, and where they live locally.
//!
//! The local layout is mbsync's `SubFolders Verbatim` with `Inbox
//! <maildir>/Inbox`: `INBOX` → `<maildir>/Inbox`, any other folder →
//! `<maildir>/<name>` with the server's hierarchy delimiter turned into `/`
//! (Gmail's `[Gmail]/Sent Mail` → `<maildir>/[Gmail]/Sent Mail`).

use crate::net::imap_parse::MailboxInfo;
use crate::net::{ImapConfig, SyncMode};

/// The mode `name` syncs in, or `None` when no pattern selects it.  Patterns
/// are exact names, `*` (all), or `prefix*`; the first match wins.  No
/// patterns means all.
#[must_use]
pub fn folder_mode(imap: &ImapConfig, name: &str) -> Option<SyncMode> {
    if imap.folders.is_empty() {
        return Some(imap.sync);
    }
    imap.folders.iter().find_map(|(pattern, mode)| {
        let hit = match pattern.strip_suffix('*') {
            Some(prefix) => name.starts_with(prefix),
            None => pattern == name || (is_inbox(pattern) && is_inbox(name)),
        };
        hit.then(|| mode.unwrap_or(imap.sync))
    })
}

fn is_inbox(name: &str) -> bool {
    name.eq_ignore_ascii_case("INBOX")
}

/// Whether the server folder can be opened at all.
#[must_use]
pub fn selectable(info: &MailboxInfo) -> bool {
    !info
        .attributes
        .iter()
        .any(|a| a.eq_ignore_ascii_case("\\Noselect") || a.eq_ignore_ascii_case("\\NonExistent"))
}

/// Local folder path relative to the account's Maildir, or `None` for a name
/// that would leave it (`..`, empty parts).
#[must_use]
pub fn local_name(info: &MailboxInfo) -> Option<String> {
    if is_inbox(&info.name) {
        return Some("Inbox".into());
    }
    let parts: Vec<&str> = match info.delimiter.as_deref().filter(|d| !d.is_empty()) {
        Some(d) => info.name.split(d).collect(),
        None => vec![info.name.as_str()],
    };
    let ok = parts.iter().all(|p| {
        !p.is_empty() && *p != "." && *p != ".." && !p.contains('/') && !p.starts_with('.')
    });
    ok.then(|| parts.join("/"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn info(name: &str, delim: Option<&str>, attrs: &[&str]) -> MailboxInfo {
        MailboxInfo {
            name: name.into(),
            delimiter: delim.map(Into::into),
            attributes: attrs.iter().map(|a| (*a).to_string()).collect(),
        }
    }

    fn imap(sync: SyncMode, folders: Vec<(&str, Option<SyncMode>)>) -> ImapConfig {
        ImapConfig {
            host: "imap.example.org".into(),
            port: 993,
            tls: crate::net::TlsMode::Tls,
            user: "me".into(),
            pass: None,
            sync,
            folders: folders
                .into_iter()
                .map(|(p, m)| (p.to_string(), m))
                .collect(),
            idle: Some("INBOX".into()),
        }
    }

    #[test]
    fn layout_matches_mbsync_subfolders_verbatim() {
        assert_eq!(
            local_name(&info("INBOX", Some("/"), &[])).as_deref(),
            Some("Inbox")
        );
        assert_eq!(
            local_name(&info("[Gmail]/Sent Mail", Some("/"), &[])).as_deref(),
            Some("[Gmail]/Sent Mail")
        );
        assert_eq!(
            local_name(&info("Lists.emacs", Some("."), &[])).as_deref(),
            Some("Lists/emacs")
        );
        assert_eq!(local_name(&info("a/../b", Some("/"), &[])), None);
        assert_eq!(local_name(&info(".hidden", Some("/"), &[])), None);
        assert!(!selectable(&info(
            "[Gmail]",
            Some("/"),
            &["\\HasChildren", "\\Noselect"]
        )));
    }

    #[test]
    fn patterns_pick_modes() {
        let own = imap(
            SyncMode::Pull,
            vec![("INBOX", None), ("Sent", Some(SyncMode::PullPush))],
        );
        assert_eq!(folder_mode(&own, "INBOX"), Some(SyncMode::Pull));
        assert_eq!(folder_mode(&own, "Sent"), Some(SyncMode::PullPush));
        assert_eq!(folder_mode(&own, "Trash"), None);
        let gmail = imap(SyncMode::TwoWay, vec![("*", None)]);
        assert_eq!(
            folder_mode(&gmail, "[Gmail]/All Mail"),
            Some(SyncMode::TwoWay)
        );
        assert_eq!(
            folder_mode(&imap(SyncMode::TwoWay, vec![]), "x"),
            Some(SyncMode::TwoWay)
        );
        let pre = imap(SyncMode::Pull, vec![("[Gmail]/*", Some(SyncMode::TwoWay))]);
        assert_eq!(folder_mode(&pre, "[Gmail]/Spam"), Some(SyncMode::TwoWay));
        assert_eq!(folder_mode(&pre, "INBOX"), None);
    }
}
