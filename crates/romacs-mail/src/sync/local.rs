//! The local side of one synced folder: its Maildir files, their names, and
//! atomic delivery of downloaded messages.

use super::flags::Flags;
use mail_parser::MessageParser;
use std::io::{Read, Write};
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

/// Split a Maildir file name into its base and flags.
#[must_use]
pub fn split_name(name: &str) -> (&str, Flags) {
    match name.rfind(":2,") {
        Some(idx) => (&name[..idx], Flags::from_letters(&name[idx + 3..])),
        None => (name, Flags::EMPTY),
    }
}

/// List the message files of the Maildir at `dir` (missing dir: none).
#[must_use]
pub fn list_folder(dir: &Path) -> Vec<LocalFile> {
    let mut out = Vec::new();
    for sub in ["cur", "new"] {
        let Ok(entries) = std::fs::read_dir(dir.join(sub)) else {
            continue;
        };
        for entry in entries.flatten() {
            let name = entry.file_name();
            let Some(name) = name.to_str() else { continue };
            if name.starts_with('.') || !entry.file_type().is_ok_and(|t| t.is_file()) {
                continue;
            }
            let (base, flags) = split_name(name);
            out.push(LocalFile {
                base: base.to_owned(),
                flags,
                path: entry.path(),
            });
        }
    }
    out
}

/// The part of a downloaded file's name that is a pure function of
/// (UIDVALIDITY, UID), so a download whose state commit was lost is found
/// again instead of fetched twice.
#[must_use]
pub fn uid_marker(uidvalidity: u32, uid: u32) -> String {
    format!(".R{uidvalidity}U{uid}.")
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

/// Make `dir` a Maildir (`cur`, `new`, `tmp`).
///
/// # Errors
/// I/O errors from creating the directories.
pub fn ensure_maildir(dir: &Path) -> std::io::Result<()> {
    for sub in ["cur", "new", "tmp"] {
        std::fs::create_dir_all(dir.join(sub))?;
    }
    Ok(())
}

/// Deliver `bytes` into the Maildir at `dir`: written and synced in `tmp/`,
/// then renamed into `cur/` (seen) or `new/` with its flags.  Returns the path.
///
/// # Errors
/// I/O errors from writing or renaming.
pub fn deliver(dir: &Path, base: &str, flags: Flags, bytes: &[u8]) -> std::io::Result<PathBuf> {
    let tmp = dir.join("tmp").join(base);
    {
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
    }
    let sub = if flags.contains(Flags::SEEN) {
        "cur"
    } else {
        "new"
    };
    let dest = dir.join(sub).join(format!("{base}:2,{}", flags.letters()));
    std::fs::rename(&tmp, &dest)?;
    Ok(dest)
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

    #[test]
    fn names_split_into_base_and_flags() {
        assert_eq!(
            split_name("1.2_3.h,U=4:2,FS"),
            ("1.2_3.h,U=4", Flags::from_letters("FS"))
        );
        assert_eq!(split_name("1.2_3.h"), ("1.2_3.h", Flags::EMPTY));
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
        ensure_maildir(dir.path()).expect("maildir");
        let base = download_base(7, 42);
        assert!(base.contains(&uid_marker(7, 42)));
        let seen = deliver(
            dir.path(),
            &base,
            Flags::from_letters("S"),
            b"Message-ID: <x@y>\r\nSubject: hi\r\n\r\nbody",
        )
        .expect("deliver");
        assert!(seen.parent().is_some_and(|p| p.ends_with("cur")));
        let unseen = deliver(dir.path(), "b2", Flags::EMPTY, b"x").expect("deliver");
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
