use std::fmt;

use serde::{Deserialize, Serialize};

/// Top-level `configure` request payload from `doc/mail-protocol.org`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConfigureParams {
    pub root: String,
    #[serde(default)]
    pub ignore: Vec<String>,
    #[serde(default)]
    pub readonly: bool,
    #[serde(default)]
    pub accounts: Vec<AccountConfig>,
}

/// One configured mail account.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccountConfig {
    pub name: String,
    pub address: String,
    #[serde(default)]
    pub display: Option<String>,
    pub maildir: String,
    #[serde(default)]
    pub smtp: Option<SmtpConfig>,
    #[serde(default)]
    pub imap: Option<ImapConfig>,
    #[serde(default)]
    pub sent: Option<String>,
}

/// SMTP submission endpoint configuration.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SmtpConfig {
    pub host: String,
    pub port: u16,
    #[serde(default)]
    pub tls: TlsMode,
    pub user: String,
    #[serde(default)]
    pub pass: Option<String>,
}

/// IMAP server and sync configuration.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImapConfig {
    pub host: String,
    pub port: u16,
    #[serde(default)]
    pub tls: TlsMode,
    pub user: String,
    #[serde(default)]
    pub pass: Option<String>,
    #[serde(default)]
    pub sync: SyncMode,
    #[serde(default)]
    pub folders: Vec<(String, Option<SyncMode>)>,
    #[serde(default)]
    pub idle: Option<String>,
}

/// Transport TLS negotiation mode.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum TlsMode {
    #[default]
    #[serde(rename = "tls")]
    Tls,
    #[serde(rename = "starttls")]
    Starttls,
}

/// Per-account or per-folder sync direction.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum SyncMode {
    #[default]
    #[serde(rename = "pull")]
    Pull,
    #[serde(rename = "two-way")]
    TwoWay,
    #[serde(rename = "pull-push")]
    PullPush,
}

/// Password wrapper that never prints its contents in `Debug` output.
#[derive(Clone, PartialEq, Eq)]
pub struct SecretString(String);

impl SecretString {
    #[must_use]
    pub fn new(secret: String) -> Self {
        Self(secret)
    }

    #[must_use]
    pub fn expose_secret(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for SecretString {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("[REDACTED]")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn configure_json_matches_protocol_doc() {
        let json = r#"{
            "root": "~/Mail",
            "ignore": [".notmuch", "bin", "git"],
            "readonly": false,
            "accounts": [
                {
                    "name": "Work",
                    "address": "me@example.org",
                    "display": "Me",
                    "maildir": "Work",
                    "smtp": {
                        "host": "smtp.example.org",
                        "port": 587,
                        "tls": "starttls",
                        "user": "me@example.org",
                        "pass": null
                    },
                    "imap": {
                        "host": "imap.example.org",
                        "port": 993,
                        "tls": "tls",
                        "user": "me@example.org",
                        "pass": "mail/work",
                        "sync": "two-way",
                        "folders": [["*", null], ["Sent", "pull-push"]],
                        "idle": "INBOX"
                    },
                    "sent": "Sent"
                }
            ]
        }"#;
        let cfg: ConfigureParams = serde_json::from_str(json).expect("valid protocol json");
        assert_eq!(cfg.root, "~/Mail");
        assert!(!cfg.readonly);
        assert_eq!(cfg.accounts.len(), 1);
        let acc = &cfg.accounts[0];
        assert_eq!(acc.name, "Work");
        assert_eq!(acc.display.as_deref(), Some("Me"));
        let smtp = acc.smtp.as_ref().expect("smtp present");
        assert_eq!(smtp.tls, TlsMode::Starttls);
        assert_eq!(smtp.pass, None);
        let imap = acc.imap.as_ref().expect("imap present");
        assert_eq!(imap.tls, TlsMode::Tls);
        assert_eq!(imap.sync, SyncMode::TwoWay);
        assert_eq!(
            imap.folders,
            vec![
                ("*".to_string(), None),
                ("Sent".to_string(), Some(SyncMode::PullPush)),
            ]
        );
        assert_eq!(imap.idle.as_deref(), Some("INBOX"));
    }

    #[test]
    fn secret_string_debug_redacts() {
        let secret = SecretString::new("super-secret-value".to_string());
        assert_eq!(format!("{secret:?}"), "[REDACTED]");
        assert_eq!(secret.expose_secret(), "super-secret-value");
    }
}
