//! Bounded, rotated diagnostic log for the browser helper and service.
//!
//! Writes single-line UTC-timestamped entries to
//! `$XDG_STATE_HOME/romacs/browser.log` (falling back to
//! `$HOME/.local/state/romacs/browser.log`, or `ROMACS_BROWSER_LOG` when set).
//! When appending would exceed [`MAX_BYTES`] (`1 MiB`), `browser.log` is
//! rotated to `browser.log.1`, bounding disk usage to `<= 2 MiB`.
//! All I/O errors are ignored so logging can never disrupt browsing.

use std::ffi::OsString;
use std::fs::{DirBuilder, OpenOptions, Permissions};
use std::io::Write;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use romacs_keeper::spawn::Status;

/// Maximum size in bytes of `browser.log` before rotating to `browser.log.1`.
pub(crate) const MAX_BYTES: u64 = 1_048_576;

/// Maximum size in bytes of a single formatted log line (including trailing `\n`).
pub(crate) const MAX_LINE_BYTES: usize = 4096;

/// Process-wide write serialization so concurrent threads never interleave a
/// rotation and an append on the same log file.
static WRITE_LOCK: Mutex<()> = Mutex::new(());

/// A handle to the bounded browser diagnostic log.
#[derive(Clone, Debug)]
pub(crate) struct BrowserLog {
    path: Arc<PathBuf>,
    max_bytes: u64,
}

impl Default for BrowserLog {
    fn default() -> Self {
        Self::default_env()
    }
}

impl BrowserLog {
    /// Resolve the default log path from the current process environment.
    #[must_use]
    pub(crate) fn default_env() -> Self {
        let path = resolve_path(
            std::env::var_os("ROMACS_BROWSER_LOG").as_deref(),
            std::env::var_os("XDG_STATE_HOME").as_deref(),
            std::env::var_os("HOME").as_deref(),
            &std::env::temp_dir(),
        );
        Self::with_limit(path, MAX_BYTES)
    }

    /// A log writing to `path` with the default `1 MiB` rotation cap.
    #[cfg(test)]
    #[must_use]
    pub(crate) fn at(path: PathBuf) -> Self {
        Self::with_limit(path, MAX_BYTES)
    }

    /// A log writing to `path`, rotating when appending would exceed `max_bytes`.
    #[must_use]
    pub(crate) fn with_limit(path: PathBuf, max_bytes: u64) -> Self {
        Self { path: Arc::new(path), max_bytes }
    }

    /// Append one UTC-timestamped line `[component] message` to the log.
    /// I/O failures are ignored.
    pub(crate) fn write(&self, component: &str, message: &str) {
        let line = format_entry(now_epoch_secs(), component, message);
        let _ = append_line(&self.path, self.max_bytes, &line);
    }

    /// The path this log writes to.
    #[cfg(test)]
    #[must_use]
    pub(crate) fn path(&self) -> &Path {
        &self.path
    }
}

/// Resolve the log file path from environment components without touching global
/// state: `ROMACS_BROWSER_LOG`, else `$XDG_STATE_HOME/romacs/browser.log`,
/// else `$HOME/.local/state/romacs/browser.log`, else `fallback/romacs/browser.log`.
#[must_use]
pub(crate) fn resolve_path(
    override_path: Option<&std::ffi::OsStr>,
    xdg_state_home: Option<&std::ffi::OsStr>,
    home: Option<&std::ffi::OsStr>,
    fallback: &Path,
) -> PathBuf {
    if let Some(path) = override_path.filter(|value| !value.is_empty()) {
        return PathBuf::from(path);
    }
    if let Some(state) = xdg_state_home.filter(|value| !value.is_empty()) {
        return PathBuf::from(state).join("romacs/browser.log");
    }
    if let Some(home) = home.filter(|value| !value.is_empty()) {
        return PathBuf::from(home).join(".local/state/romacs/browser.log");
    }
    fallback.join("romacs/browser.log")
}

/// Format a child exit status as `code=N`, `signal=N (SIGNAME)`, etc.
#[must_use]
pub(crate) fn format_status(status: Option<Status>) -> String {
    match status {
        Some(Status::Exited(code)) => format!("code={code}"),
        Some(Status::Signaled(sig)) => match signal_name(sig) {
            Some(name) => format!("signal={sig} ({name})"),
            None => format!("signal={sig}"),
        },
        Some(Status::Stopped(sig)) => format!("stopped={sig}"),
        Some(Status::Continued) => "continued".to_owned(),
        Some(Status::Running) | None => "status=unknown".to_owned(),
    }
}

fn signal_name(sig: i32) -> Option<&'static str> {
    match sig {
        libc::SIGHUP => Some("SIGHUP"),
        libc::SIGINT => Some("SIGINT"),
        libc::SIGQUIT => Some("SIGQUIT"),
        libc::SIGILL => Some("SIGILL"),
        libc::SIGTRAP => Some("SIGTRAP"),
        libc::SIGABRT => Some("SIGABRT"),
        libc::SIGBUS => Some("SIGBUS"),
        libc::SIGFPE => Some("SIGFPE"),
        libc::SIGKILL => Some("SIGKILL"),
        libc::SIGUSR1 => Some("SIGUSR1"),
        libc::SIGSEGV => Some("SIGSEGV"),
        libc::SIGUSR2 => Some("SIGUSR2"),
        libc::SIGPIPE => Some("SIGPIPE"),
        libc::SIGALRM => Some("SIGALRM"),
        libc::SIGTERM => Some("SIGTERM"),
        libc::SIGSYS => Some("SIGSYS"),
        _ => None,
    }
}

fn now_epoch_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |duration| duration.as_secs())
}

/// Format `epoch_secs` (UTC seconds since 1970-01-01) as `YYYY-MM-DDTHH:MM:SSZ`.
fn format_utc(epoch_secs: u64) -> String {
    let days = epoch_secs / 86_400;
    let rem = epoch_secs % 86_400;
    let hour = rem / 3_600;
    let minute = (rem % 3_600) / 60;
    let second = rem % 60;
    let (year, month, day) = civil_from_days(days);
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}Z")
}

/// Convert non-negative days since 1970-01-01 to `(year, month, day)` in the
/// proleptic Gregorian calendar (Howard Hinnant's civil-from-days algorithm).
fn civil_from_days(days_since_epoch: u64) -> (u64, u64, u64) {
    let z = days_since_epoch + 719_468;
    let era = z / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = y + u64::from(month <= 2);
    (year, month, day)
}

fn format_entry(epoch_secs: u64, component: &str, message: &str) -> String {
    let clean = message.replace(['\r', '\n'], " ");
    let mut line = format!("{} [{component}] {}", format_utc(epoch_secs), clean.trim_end());
    let limit = MAX_LINE_BYTES - 1;
    if line.len() > limit {
        line.truncate(line.floor_char_boundary(limit));
    }
    line.push('\n');
    line
}

fn backup_path(path: &Path) -> PathBuf {
    let mut name = OsString::from(path.as_os_str());
    name.push(".1");
    PathBuf::from(name)
}

fn append_line(path: &Path, max_bytes: u64, entry: &str) -> std::io::Result<()> {
    let _guard = WRITE_LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        DirBuilder::new().mode(0o700).recursive(true).create(parent)?;
    }
    let add_len = u64::try_from(entry.len()).unwrap_or(u64::MAX);
    if let Ok(meta) = std::fs::metadata(path)
        && meta.len() > 0
        && meta.len().saturating_add(add_len) > max_bytes
    {
        std::fs::rename(path, backup_path(path))?;
    }
    let existed = path.exists();
    let mut file = OpenOptions::new().create(true).append(true).mode(0o600).open(path)?;
    if !existed {
        let _ = file.set_permissions(Permissions::from_mode(0o600));
    }
    file.write_all(entry.as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsStr;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("romacs-browser-log-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn utc_timestamps_match_known_dates() {
        assert_eq!(format_utc(0), "1970-01-01T00:00:00Z");
        assert_eq!(format_utc(1_700_000_000), "2023-11-14T22:13:20Z");
        assert_eq!(format_utc(1_709_164_800), "2024-02-29T00:00:00Z");
    }

    #[test]
    fn path_resolution_prefers_override_then_xdg_then_home() {
        let fallback = Path::new("/tmp");
        assert_eq!(
            resolve_path(Some(OsStr::new("/custom/b.log")), Some(OsStr::new("/xdg")), Some(OsStr::new("/h")), fallback),
            PathBuf::from("/custom/b.log")
        );
        assert_eq!(
            resolve_path(Some(OsStr::new("")), Some(OsStr::new("/xdg")), Some(OsStr::new("/h")), fallback),
            PathBuf::from("/xdg/romacs/browser.log")
        );
        assert_eq!(
            resolve_path(None, Some(OsStr::new("")), Some(OsStr::new("/h")), fallback),
            PathBuf::from("/h/.local/state/romacs/browser.log")
        );
        assert_eq!(
            resolve_path(None, None, None, fallback),
            PathBuf::from("/tmp/romacs/browser.log")
        );
    }

    #[test]
    fn writes_and_creates_parent_directory_under_isolated_state_home() {
        let state_home = temp_dir("isolated-state");
        let path = resolve_path(None, Some(state_home.as_os_str()), None, Path::new("/tmp"));
        let log = BrowserLog::at(path.clone());
        log.write("start", "launch pid=42 mode=headless");
        let content = std::fs::read_to_string(&path).expect("log file created");
        assert!(content.contains("Z [start] launch pid=42 mode=headless\n"), "{content}");
        let mode = std::fs::metadata(&path).expect("log metadata").permissions().mode() & 0o777;
        assert_eq!(mode, 0o600, "log file must be owner-only 0600, got {mode:o}");
        let _ = std::fs::remove_dir_all(state_home);
    }

    #[test]
    fn oversized_line_is_truncated_to_max_line_bytes_on_utf8_boundary() {
        let dir = temp_dir("oversized");
        let path = dir.join("romacs/browser.log");
        let log = BrowserLog::at(path.clone());
        let big = "é".repeat(MAX_LINE_BYTES);
        log.write("helper:7", &big);
        let content = std::fs::read_to_string(&path).expect("valid utf8 log");
        assert!(content.ends_with('\n'));
        assert!(content.len() <= MAX_LINE_BYTES, "len {} <= {MAX_LINE_BYTES}", content.len());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn failed_rotation_skips_append_instead_of_exceeding_cap() {
        let dir = temp_dir("failed-rotate");
        let path = dir.join("romacs/browser.log");
        let backup = backup_path(&path);
        let blocker = backup.join("keep");
        std::fs::create_dir_all(&blocker).expect("non-empty dir blocks rename");
        let limit = 120;
        let log = BrowserLog::with_limit(path.clone(), limit);
        log.write("start", "first entry that fits under the small limit");
        let initial_len = std::fs::metadata(&path).expect("initial meta").len();
        assert!(initial_len > 0 && initial_len <= limit);
        log.write("start", "second entry that would exceed the cap and force a failing rename");
        let after_len = std::fs::metadata(&path).expect("after meta").len();
        assert_eq!(after_len, initial_len, "append must be skipped when rotation fails");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn rotates_at_size_limit_and_bounds_total_disk_usage() {
        let dir = temp_dir("rotate");
        let path = dir.join("romacs/browser.log");
        let backup = backup_path(&path);
        let limit = 200;
        let log = BrowserLog::with_limit(path.clone(), limit);
        for idx in 0..20 {
            log.write("helper:99", &format!("diagnostic line number {idx:02} with padding text"));
        }
        assert!(path.exists(), "active log exists");
        assert!(backup.exists(), "rotated backup browser.log.1 exists");
        let active_len = std::fs::metadata(&path).expect("active meta").len();
        let backup_len = std::fs::metadata(&backup).expect("backup meta").len();
        assert!(active_len <= limit, "active {active_len} <= {limit}");
        assert!(backup_len <= limit, "backup {backup_len} <= {limit}");
        assert!(active_len + backup_len <= 2 * limit);
        let latest = std::fs::read_to_string(&path).expect("active text");
        assert!(latest.contains("number 19"), "{latest}");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn format_status_names_common_signals_and_exit_codes() {
        assert_eq!(format_status(Some(Status::Exited(0))), "code=0");
        assert_eq!(format_status(Some(Status::Signaled(libc::SIGSEGV))), "signal=11 (SIGSEGV)");
        assert_eq!(format_status(Some(Status::Signaled(libc::SIGABRT))), "signal=6 (SIGABRT)");
        assert_eq!(format_status(None), "status=unknown");
    }
}
