use std::env;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdout, Command, ExitStatus, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use super::config::SecretString;
use super::{ErrorKind, NetError};

const CREDENTIAL_TIMEOUT: Duration = Duration::from_mins(2);
const POLL_INTERVAL: Duration = Duration::from_millis(25);

/// Resolve a password from an explicit password-store entry or auth-source lookup.
///
/// # Errors
///
/// Returns `ErrorKind::Auth` if `pass`/`gpg` fails or no matching credential is found.
pub fn resolve_password(
    pass_entry: Option<&str>,
    host: &str,
    port: u16,
    user: &str,
) -> Result<SecretString, NetError> {
    if let Some(entry) = pass_entry.map(str::trim).filter(|s| !s.is_empty()) {
        return pass_show(entry);
    }
    if let Some(entry) = lookup_pass_store(host, port, user) {
        return pass_show(&entry);
    }
    if let Some(secret) = lookup_auth_files(host, port, user)? {
        return Ok(SecretString::new(secret));
    }
    Err(NetError::new(
        ErrorKind::Auth,
        format!("no credentials found for {user}@{host}:{port}"),
    ))
}

/// Read the first line of `pass show ENTRY` without logging it.
///
/// # Errors
///
/// Returns `ErrorKind::Auth` if `pass` cannot be executed, times out waiting on a locked
/// password store, exits non-zero, or outputs no password.
pub fn pass_show(entry: &str) -> Result<SecretString, NetError> {
    let mut cmd = Command::new("pass");
    cmd.args(["show", entry]);
    let (status, stdout) = run_with_deadline(&mut cmd, "pass", CREDENTIAL_TIMEOUT)?;
    if !status.success() {
        return Err(NetError::new(
            ErrorKind::Auth,
            format!("pass show failed for entry {entry:?} (status {status})"),
        ));
    }
    first_line_secret(&stdout).ok_or_else(|| {
        NetError::new(ErrorKind::Auth, format!("empty password entry {entry:?}"))
    })
}

/// Extract the first line of command stdout as a secret, stripping CR/LF.
#[must_use]
pub fn first_line_secret(stdout: &[u8]) -> Option<SecretString> {
    let text = std::str::from_utf8(stdout).ok()?;
    let line = text.lines().next()?;
    let trimmed = line.trim_end_matches('\r');
    if trimmed.is_empty() {
        None
    } else {
        Some(SecretString::new(trimmed.to_string()))
    }
}

/// Pure matcher over password-store entry names (relative paths without `.gpg`).
///
/// Matches in specificity order:
/// 1. `HOST:PORT/USER`, `USER@HOST:PORT`
/// 2. `HOST/USER`, `USER@HOST`
/// 3. `HOST:PORT`, `HOST`
///
/// For each candidate, an exact top-level match wins over a nested suffix match
/// (`.../<candidate>`), and among nested matches the shortest path wins.
#[must_use]
pub fn match_pass_entry<'a>(
    entries: &'a [String],
    host: &str,
    port: u16,
    user: &str,
) -> Option<&'a str> {
    let candidates = pass_candidates(host, port, user);
    for candidate in &candidates {
        if let Some(found) = entries.iter().find(|e| e.eq_ignore_ascii_case(candidate)) {
            return Some(found.as_str());
        }
        let suffix = format!("/{candidate}");
        let suffix_lower = suffix.to_ascii_lowercase();
        let nested = entries
            .iter()
            .filter(|e| e.to_ascii_lowercase().ends_with(&suffix_lower))
            .min_by_key(|e| (e.len(), e.as_str()));
        if let Some(found) = nested {
            return Some(found.as_str());
        }
    }
    None
}

fn pass_candidates(host: &str, port: u16, user: &str) -> Vec<String> {
    vec![
        format!("{host}:{port}/{user}"),
        format!("{user}@{host}:{port}"),
        format!("{host}/{user}"),
        format!("{user}@{host}"),
        format!("{host}:{port}"),
        host.to_string(),
    ]
}

/// Pure lookup over `~/.authinfo` / `~/.netrc` text.
///
/// Parses `machine HOST login USER [port P] password S` records (one per line,
/// `#` comments ignored, quoted tokens supported). Exact machine + port beats
/// exact machine without port, which beats `default`.
#[must_use]
pub fn lookup_netrc(text: &str, host: &str, port: u16, user: &str) -> Option<String> {
    let mut best: Option<(u8, String)> = None;
    for raw_line in text.lines() {
        let Some(rec) = parse_netrc_line(raw_line) else {
            continue;
        };
        let Some(score) = score_netrc_record(&rec, host, port, user) else {
            continue;
        };
        if best.as_ref().is_none_or(|(s, _)| score > *s) {
            best = Some((score, rec.password));
        }
    }
    best.map(|(_, pass)| pass)
}

struct NetrcRecord {
    machine: Option<String>,
    is_default: bool,
    login: Option<String>,
    port: Option<String>,
    password: String,
}

fn parse_netrc_line(line: &str) -> Option<NetrcRecord> {
    let trimmed = line.trim();
    if trimmed.is_empty() || trimmed.starts_with('#') {
        return None;
    }
    let tokens = tokenize_netrc(trimmed);
    let mut machine = None;
    let mut is_default = false;
    let mut login = None;
    let mut port = None;
    let mut password = None;
    let mut i = 0;
    while i < tokens.len() {
        let key = tokens[i].to_ascii_lowercase();
        if key == "default" {
            is_default = true;
            i += 1;
            continue;
        }
        let val = tokens.get(i + 1).cloned();
        match key.as_str() {
            "machine" => machine = val,
            "login" => login = val,
            "port" => port = val,
            "password" => password = val,
            _ => {}
        }
        i += 2;
    }
    Some(NetrcRecord {
        machine,
        is_default,
        login,
        port,
        password: password?,
    })
}

fn tokenize_netrc(line: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut chars = line.chars().peekable();
    while let Some(&ch) = chars.peek() {
        if ch.is_whitespace() {
            chars.next();
            continue;
        }
        if ch == '#' {
            break;
        }
        tokens.push(read_netrc_token(&mut chars));
    }
    tokens
}

fn read_netrc_token(chars: &mut std::iter::Peekable<std::str::Chars<'_>>) -> String {
    let mut out = String::new();
    if chars.peek() == Some(&'"') {
        chars.next();
        while let Some(ch) = chars.next() {
            if ch == '\\' {
                if let Some(esc) = chars.next() {
                    out.push(esc);
                }
            } else if ch == '"' {
                break;
            } else {
                out.push(ch);
            }
        }
        return out;
    }
    while let Some(&ch) = chars.peek() {
        if ch.is_whitespace() {
            break;
        }
        out.push(ch);
        chars.next();
    }
    out
}

fn score_netrc_record(rec: &NetrcRecord, host: &str, port: u16, user: &str) -> Option<u8> {
    let host_score = match rec.machine.as_deref() {
        Some(m) if m.eq_ignore_ascii_case(host) => 4,
        None if rec.is_default => 1,
        _ => return None,
    };
    if let Some(login) = rec.login.as_deref()
        && login != user
    {
        return None;
    }
    let user_score = u8::from(rec.login.is_some()) * 2;
    let port_score = match rec.port.as_deref() {
        Some(p) if port_matches(p, port) => 1,
        Some(_) => return None,
        None => 0,
    };
    Some(host_score + user_score + port_score)
}

fn port_matches(spec: &str, port: u16) -> bool {
    if let Ok(n) = spec.parse::<u16>() {
        return n == port;
    }
    match spec.to_ascii_lowercase().as_str() {
        "smtp" => port == 25 || port == 587,
        "submission" => port == 587,
        "smtps" | "submissions" => port == 465,
        "imap" => port == 143,
        "imaps" => port == 993,
        _ => false,
    }
}

fn lookup_pass_store(host: &str, port: u16, user: &str) -> Option<String> {
    let dir = pass_store_dir()?;
    if !dir.is_dir() {
        return None;
    }
    let mut entries = Vec::new();
    collect_pass_entries(&dir, &dir, &mut entries);
    match_pass_entry(&entries, host, port, user).map(str::to_string)
}

fn pass_store_dir() -> Option<PathBuf> {
    if let Ok(dir) = env::var("PASSWORD_STORE_DIR")
        && !dir.is_empty()
    {
        return Some(PathBuf::from(dir));
    }
    env::var_os("HOME").map(|h| PathBuf::from(h).join(".password-store"))
}

fn collect_pass_entries(root: &Path, dir: &Path, out: &mut Vec<String>) {
    let Ok(read_dir) = fs::read_dir(dir) else {
        return;
    };
    for entry in read_dir.flatten() {
        let path = entry.path();
        let name = entry.file_name();
        if name.to_str().is_some_and(|s| s.starts_with('.')) {
            continue;
        }
        if path.is_dir() {
            collect_pass_entries(root, &path, out);
        } else if let Some(rel) = strip_gpg_relative(root, &path) {
            out.push(rel);
        }
    }
}

fn strip_gpg_relative(root: &Path, path: &Path) -> Option<String> {
    if path.extension().and_then(|e| e.to_str()) != Some("gpg") {
        return None;
    }
    let rel = path.strip_prefix(root).ok()?;
    let rel_str = rel.to_str()?;
    rel_str.strip_suffix(".gpg").map(str::to_string)
}

fn lookup_auth_files(host: &str, port: u16, user: &str) -> Result<Option<String>, NetError> {
    let Some(home) = env::var_os("HOME").map(PathBuf::from) else {
        return Ok(None);
    };
    let gpg_path = home.join(".authinfo.gpg");
    if gpg_path.is_file()
        && let Some(secret) = lookup_gpg_authinfo(&gpg_path, host, port, user)?
    {
        return Ok(Some(secret));
    }
    for name in [".authinfo", ".netrc"] {
        let path = home.join(name);
        if path.is_file()
            && let Ok(text) = fs::read_to_string(&path)
            && let Some(secret) = lookup_netrc(&text, host, port, user)
        {
            return Ok(Some(secret));
        }
    }
    Ok(None)
}

fn lookup_gpg_authinfo(
    path: &Path,
    host: &str,
    port: u16,
    user: &str,
) -> Result<Option<String>, NetError> {
    let mut cmd = Command::new("gpg");
    cmd.args(["--quiet", "--batch", "--decrypt"]).arg(path);
    let (status, stdout) = run_with_deadline(&mut cmd, "gpg", CREDENTIAL_TIMEOUT)?;
    if !status.success() {
        return Ok(None);
    }
    let Ok(text) = String::from_utf8(stdout) else {
        return Ok(None);
    };
    Ok(lookup_netrc(&text, host, port, user))
}

fn run_with_deadline(
    cmd: &mut Command,
    label: &str,
    timeout: Duration,
) -> Result<(ExitStatus, Vec<u8>), NetError> {
    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| NetError::new(ErrorKind::Auth, format!("failed to run {label}: {e}")))?;
    let stdout_reader = child.stdout.take().map(spawn_stdout_reader);
    let status = wait_child_with_deadline(&mut child, label, timeout)?;
    let stdout = stdout_reader
        .and_then(|handle| handle.join().ok())
        .unwrap_or_default();
    Ok((status, stdout))
}

fn spawn_stdout_reader(mut pipe: ChildStdout) -> thread::JoinHandle<Vec<u8>> {
    thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = pipe.read_to_end(&mut buf);
        buf
    })
}

fn wait_child_with_deadline(
    child: &mut Child,
    label: &str,
    timeout: Duration,
) -> Result<ExitStatus, NetError> {
    let deadline = Instant::now() + timeout;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return Ok(status),
            Ok(None) => {
                let remaining = deadline.saturating_duration_since(Instant::now());
                if remaining.is_zero() {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(NetError::new(
                        ErrorKind::Auth,
                        format!(
                            "password store is locked ({label} timed out after {}s)",
                            timeout.as_secs()
                        ),
                    ));
                }
                thread::sleep(POLL_INTERVAL.min(remaining));
            }
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(NetError::new(
                    ErrorKind::Auth,
                    format!("waiting for {label} failed: {e}"),
                ));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pass_entry_matching_prefers_more_specific() {
        let entries = vec![
            "mail.example.org".to_string(),
            "mail.example.org/alice@example.org".to_string(),
            "mail.example.org:587/alice@example.org".to_string(),
            "work/mail.example.org/bob@example.org".to_string(),
        ];
        assert_eq!(
            match_pass_entry(&entries, "mail.example.org", 587, "alice@example.org"),
            Some("mail.example.org:587/alice@example.org")
        );
        assert_eq!(
            match_pass_entry(&entries, "mail.example.org", 993, "alice@example.org"),
            Some("mail.example.org/alice@example.org")
        );
        assert_eq!(
            match_pass_entry(&entries, "mail.example.org", 993, "bob@example.org"),
            Some("work/mail.example.org/bob@example.org")
        );
        assert_eq!(
            match_pass_entry(&entries, "mail.example.org", 993, "carol@example.org"),
            Some("mail.example.org")
        );
        assert_eq!(
            match_pass_entry(&entries, "other.example.org", 993, "carol@example.org"),
            None
        );
    }

    #[test]
    fn pass_entry_matches_user_at_host_forms() {
        let entries = vec![
            "alice@smtp.example.org".to_string(),
            "mail/bob@imap.example.org:993".to_string(),
        ];
        assert_eq!(
            match_pass_entry(&entries, "smtp.example.org", 587, "alice"),
            Some("alice@smtp.example.org")
        );
        assert_eq!(
            match_pass_entry(&entries, "imap.example.org", 993, "bob"),
            Some("mail/bob@imap.example.org:993")
        );
    }

    #[test]
    fn netrc_lookup_handles_ports_quotes_comments_and_priority() {
        let text = r#"
# Comment line
default login fallback password defpass
machine smtp.example.org login alice@example.org password "generic \"pass\""
machine smtp.example.org login alice@example.org port 587 password portpass
machine imap.example.org login alice@example.org port imaps password imappass
"#;
        assert_eq!(
            lookup_netrc(text, "smtp.example.org", 587, "alice@example.org").as_deref(),
            Some("portpass")
        );
        assert_eq!(
            lookup_netrc(text, "smtp.example.org", 465, "alice@example.org").as_deref(),
            Some("generic \"pass\"")
        );
        assert_eq!(
            lookup_netrc(text, "imap.example.org", 993, "alice@example.org").as_deref(),
            Some("imappass")
        );
        assert_eq!(
            lookup_netrc(text, "other.example.org", 993, "fallback").as_deref(),
            Some("defpass")
        );
        assert_eq!(
            lookup_netrc(text, "other.example.org", 993, "nobody"),
            None
        );
    }

    #[test]
    fn first_line_secret_strips_crlf_and_ignores_extra_lines() {
        let secret = first_line_secret(b"my-pass-123\r\nuser: alice\n").expect("secret");
        assert_eq!(secret.expose_secret(), "my-pass-123");
        assert!(first_line_secret(b"\nsecond").is_none());
    }

    #[test]
    fn run_with_deadline_collects_stdout_and_kills_on_expiry() {
        let mut ok_cmd = Command::new("sh");
        ok_cmd.args(["-c", "printf 'tok\\n'"]);
        let (status, out) =
            run_with_deadline(&mut ok_cmd, "test", Duration::from_secs(2)).expect("ok");
        assert!(status.success());
        assert_eq!(out, b"tok\n");

        let mut hang_cmd = Command::new("sleep");
        hang_cmd.arg("5");
        let start = Instant::now();
        let err = run_with_deadline(&mut hang_cmd, "pass", Duration::from_millis(80))
            .unwrap_err();
        assert_eq!(err.kind, ErrorKind::Auth);
        assert!(err.message.contains("password store is locked"));
        assert!(start.elapsed() < Duration::from_secs(2));
    }
}
