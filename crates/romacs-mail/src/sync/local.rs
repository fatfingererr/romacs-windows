//! The local side of one synced folder: its Maildir files, the names sync
//! gives its downloads, and their headers and line endings.

use super::flags::Flags;
use crate::maildir::{list_message_files, split_maildir_info};
use mail_parser::MessageParser;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

/// One message file in a local folder's `cur/` or `new/`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalFile {
    /// File name without the `:2,FLAGS` info: stable across flag renames.
    pub base: String,
    pub flags: Flags,
    pub path: PathBuf,
}

/// List the message files of the Maildir at `dir` (missing dir: none).
#[must_use]
pub fn list_folder(dir: &Path) -> Vec<LocalFile> {
    list_message_files(dir)
        .into_iter()
        .filter_map(|path| {
            let name = path.file_name()?.to_str()?;
            let (base, letters) = split_maildir_info(name);
            Some(LocalFile {
                base: base.to_owned(),
                flags: Flags::from_letters(letters),
                path: path.clone(),
            })
        })
        .collect()
}

/// The part of a downloaded file's name that is a pure function of
/// (UIDVALIDITY, UID), so a download whose state commit was lost is found
/// again instead of fetched twice.
#[must_use]
pub fn uid_marker(uidvalidity: u32, uid: u32) -> String {
    format!(".R{uidvalidity}U{uid}.")
}

/// The UID in a base carrying this UIDVALIDITY's [`uid_marker`].
#[must_use]
pub fn marker_uid(base: &str, uidvalidity: u32) -> Option<u32> {
    let tag = format!(".R{uidvalidity}U");
    let rest = &base[base.find(&tag)? + tag.len()..];
    let end = rest.find('.')?;
    rest[..end].parse().ok()
}

/// Base name for a new download: `<secs>.R<uidvalidity>U<uid>.<host>`.
#[must_use]
pub fn download_base(uidvalidity: u32, uid: u32) -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    format!("{secs}{}{}", uid_marker(uidvalidity, uid), hostname())
}

fn hostname() -> String {
    std::fs::read_to_string("/proc/sys/kernel/hostname")
        .ok()
        .map(|h| h.trim().replace(['/', ':', '.'], "_"))
        .filter(|h| !h.is_empty())
        .unwrap_or_else(|| "romacs".into())
}

/// The server's CRLF lines as the Maildir's LF (as mbsync stores them); a
/// lone CR stays.
#[must_use]
pub fn crlf_to_lf(bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\r' && bytes.get(i + 1) == Some(&b'\n') {
            i += 1;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    out
}

/// A Maildir file's LF lines as the CRLF IMAP wants; lines already ending
/// in CRLF stay as they are.
#[must_use]
pub fn lf_to_crlf(bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(bytes.len() + bytes.len() / 40);
    for (i, &b) in bytes.iter().enumerate() {
        if b == b'\n' && (i == 0 || bytes[i - 1] != b'\r') {
            out.push(b'\r');
        }
        out.push(b);
    }
    out
}

/// Headers of a message file: its first 64 KiB is plenty.
fn read_head(path: &Path) -> Option<Vec<u8>> {
    let mut buf = Vec::with_capacity(16 * 1024);
    std::fs::File::open(path)
        .ok()?
        .take(64 * 1024)
        .read_to_end(&mut buf)
        .ok()?;
    Some(buf)
}

/// A file's Message-ID, normalized by [`normalize_message_id`].
#[must_use]
pub fn file_message_id(path: &Path) -> Option<String> {
    let head = read_head(path)?;
    let msg = MessageParser::default().parse_headers(&head)?;
    normalize_message_id(msg.message_id()?)
}

/// A file's decoded Subject (empty when absent).
#[must_use]
pub fn file_subject(path: &Path) -> String {
    read_head(path)
        .and_then(|head| {
            MessageParser::default()
                .parse_headers(&head)
                .and_then(|msg| msg.subject().map(str::to_owned))
        })
        .unwrap_or_default()
}

/// Message-ID without angle brackets or whitespace, so the server's
/// `<id>` and a file's header compare equal.
#[must_use]
pub fn normalize_message_id(raw: &str) -> Option<String> {
    let t = raw.trim();
    let inner = match (t.find('<'), t.rfind('>')) {
        (Some(a), Some(b)) if a < b => &t[a + 1..b],
        _ => t,
    };
    let id: String = inner.chars().filter(|c| !c.is_whitespace()).collect();
    (!id.is_empty()).then_some(id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::maildir::deliver;

    #[test]
    fn uid_marker_round_trips_for_its_uidvalidity_only() {
        let base = download_base(7, 42);
        assert!(base.contains(&uid_marker(7, 42)));
        assert_eq!(marker_uid(&base, 7), Some(42));
        assert_eq!(marker_uid(&base, 8), None);
        assert_eq!(marker_uid("1700.R5U4x.host", 5), None);
    }

    #[test]
    fn message_ids_normalize_alike() {
        assert_eq!(normalize_message_id(" <a@b.c> "), Some("a@b.c".into()));
        assert_eq!(normalize_message_id("a@b.c"), Some("a@b.c".into()));
        assert_eq!(normalize_message_id("<>"), None);
    }

    #[test]
    fn line_endings_convert_both_ways() {
        assert_eq!(crlf_to_lf(b"a\r\nb\rc\r\n\r\n"), b"a\nb\rc\n\n");
        assert_eq!(lf_to_crlf(b"\na\nb\r\nc"), b"\r\na\r\nb\r\nc");
        let wire = b"Subject: x\r\n\r\nbody\r\n".to_vec();
        assert_eq!(lf_to_crlf(&crlf_to_lf(&wire)), wire);
    }

    #[test]
    fn deliver_lists_back_with_marker() {
        let dir = tempfile::tempdir().expect("tmp");
        let base = download_base(7, 42);
        let seen = deliver(
            dir.path(),
            &base,
            "S",
            b"Message-ID: <x@y>\r\nSubject: hi\r\n\r\nbody",
        )
        .expect("deliver");
        assert!(seen.parent().is_some_and(|p| p.ends_with("cur")));
        let unseen = deliver(dir.path(), "b2", "", b"x").expect("deliver");
        assert!(unseen.to_string_lossy().ends_with("new/b2:2,"));
        let mut files = list_folder(dir.path());
        files.sort_by(|a, b| a.base.cmp(&b.base));
        assert_eq!(files.len(), 2);
        assert_eq!(file_message_id(&seen).as_deref(), Some("x@y"));
        assert_eq!(file_subject(&seen), "hi");
        assert!(
            std::fs::read_dir(dir.path().join("tmp"))
                .expect("tmp")
                .next()
                .is_none()
        );
    }
}
