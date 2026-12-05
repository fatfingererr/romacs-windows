//! IMAP sync (replaces mbsync): one thread per account, IDLE on its inbox,
//! a pure planner between server, Maildir and the remembered pairs, and
//! one-time adoption of the Maildirs mbsync kept.  See doc/mail-protocol.org
//! (`sync`) and the planner's rules in [`plan`].

pub mod account;
pub mod flags;
pub mod folder;
pub mod layout;
pub mod local;
pub mod mbsync;
pub mod plan;
pub mod store;

use crate::db::schema::expand_tilde;
use crate::model::{AccountStatus, MailConfig, MailError};
use crate::net::AccountConfig;
use account::{AccountCtx, AccountReport, dry_run, run_account};
use crossbeam_channel::{Sender, unbounded};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use store::{CommitOutcome, SyncCommit};

/// What sync needs from the daemon.
pub trait SyncHost: Send + Sync {
    /// Run a folder pass's commit on the writer thread and wait for it.
    ///
    /// # Errors
    /// The writer's failure.
    fn commit(&self, commit: SyncCommit) -> Result<CommitOutcome, MailError>;
    /// An account's status changed.
    fn set_status(&self, status: AccountStatus);
    /// New mail in an account's IDLE folder.
    fn arrived(&self, account: &str, folder: &str, count: usize, threads: &[i64]);
}

/// Why an account thread wakes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Wake {
    All,
    Folder(String),
    Stop,
}

impl Wake {
    /// Coalesce queued wake-ups into one pass.
    #[must_use]
    pub fn merge(self, other: Self) -> Self {
        match (self, other) {
            (Self::Stop, _) | (_, Self::Stop) => Self::Stop,
            (Self::Folder(a), Self::Folder(b)) if a == b => Self::Folder(a),
            _ => Self::All,
        }
    }
}

struct Running {
    key: String,
    tx: Sender<Wake>,
    stop: Arc<AtomicBool>,
}

impl Running {
    fn stop(&self) {
        self.stop.store(true, Ordering::SeqCst);
        let _ = self.tx.send(Wake::Stop);
    }
}

/// The daemon's account threads and their status.
pub struct SyncManager {
    host: Arc<dyn SyncHost>,
    index_path: PathBuf,
    running: Mutex<BTreeMap<String, Running>>,
    status: Mutex<BTreeMap<String, AccountStatus>>,
}

impl SyncManager {
    #[must_use]
    pub fn new(host: Arc<dyn SyncHost>, index_path: PathBuf) -> Self {
        Self {
            host,
            index_path,
            running: Mutex::new(BTreeMap::new()),
            status: Mutex::new(BTreeMap::new()),
        }
    }

    /// Start, keep or stop account threads for a new configuration: an
    /// account whose settings did not change keeps running.
    pub fn configure(&self, cfg: &MailConfig) {
        let root = expand_tilde(&cfg.root);
        let mut wanted: BTreeMap<String, (String, AccountCtx)> = BTreeMap::new();
        let mut notes: Vec<AccountStatus> = Vec::new();
        for raw in &cfg.accounts {
            let account: AccountConfig = match serde_json::from_value(raw.clone()) {
                Ok(a) => a,
                Err(e) => {
                    if let Some(name) = raw.get("name").and_then(serde_json::Value::as_str) {
                        notes.push(note(name, "failed", format!("bad account: {e}")));
                    }
                    continue;
                }
            };
            let Some(ctx) = AccountCtx::new(&account, root.clone(), self.index_path.clone()) else {
                continue;
            };
            if cfg.readonly || cfg.root.is_empty() {
                notes.push(note(&ctx.name, "idle", "readonly: sync is off".into()));
                continue;
            }
            let key = serde_json::to_string(&(&cfg.root, &account)).unwrap_or_default();
            wanted.insert(ctx.name.clone(), (key, ctx));
        }
        let Ok(mut running) = self.running.lock() else {
            return;
        };
        running.retain(|name, r| {
            let keep = wanted.get(name).is_some_and(|(key, _)| *key == r.key);
            if !keep {
                r.stop();
            }
            keep
        });
        if let Ok(mut status) = self.status.lock() {
            status.retain(|name, _| running.contains_key(name));
            for n in notes {
                status.insert(n.name.clone(), n);
            }
        }
        for (name, (key, ctx)) in wanted {
            if running.contains_key(&name) {
                continue;
            }
            let (tx, rx) = unbounded();
            let stop = Arc::new(AtomicBool::new(false));
            let (host, tx2, stop2) = (Arc::clone(&self.host), tx.clone(), Arc::clone(&stop));
            std::thread::spawn(move || run_account(ctx, rx, tx2, stop2, host));
            running.insert(name, Running { key, tx, stop });
        }
    }

    /// Sync an account (all when `None`) now.
    ///
    /// # Errors
    /// `MailError::Invalid` for an account that does not sync here.
    pub fn request(&self, account: Option<&str>) -> Result<(), MailError> {
        let running = self
            .running
            .lock()
            .map_err(|_| MailError::Internal("sync state poisoned".into()))?;
        let mut hit = false;
        for (name, r) in running.iter() {
            if account.is_none_or(|a| a == name) {
                hit = true;
                let _ = r.tx.send(Wake::All);
            }
        }
        if let Some(a) = account
            && !hit
        {
            return Err(MailError::Invalid(format!(
                "account '{a}' does not sync here"
            )));
        }
        Ok(())
    }

    /// Record an account's status (called through the host).
    pub fn record(&self, status: AccountStatus) {
        if let Ok(mut s) = self.status.lock() {
            s.insert(status.name.clone(), status);
        }
    }

    /// The account's sync status, if sync knows it.
    #[must_use]
    pub fn status(&self, account: &str) -> Option<AccountStatus> {
        self.status.lock().ok()?.get(account).cloned()
    }

    /// Stop every account thread.
    pub fn stop_all(&self) {
        if let Ok(mut running) = self.running.lock() {
            for r in running.values() {
                r.stop();
            }
            running.clear();
        }
    }
}

fn note(name: &str, state: &str, error: String) -> AccountStatus {
    AccountStatus {
        name: name.to_owned(),
        state: state.to_owned(),
        error: Some(error),
        last: None,
    }
}

/// Plan every configured account (or one) against its server and print what
/// a pass would do; writes nothing, so it runs under `readonly` too.
///
/// # Errors
/// `MailError::Invalid` for an unknown account name.
pub fn dry_run_accounts(
    cfg: &MailConfig,
    index_path: &std::path::Path,
    account: Option<&str>,
) -> Result<Vec<AccountReport>, MailError> {
    let root = expand_tilde(&cfg.root);
    let ctxs: Vec<AccountCtx> = cfg
        .accounts
        .iter()
        .filter_map(|raw| serde_json::from_value::<AccountConfig>(raw.clone()).ok())
        .filter(|a| account.is_none_or(|n| n == a.name))
        .filter_map(|a| AccountCtx::new(&a, root.clone(), index_path.to_path_buf()))
        .collect();
    if let Some(a) = account
        && ctxs.is_empty()
    {
        return Err(MailError::Invalid(format!(
            "account '{a}' does not sync here"
        )));
    }
    Ok(ctxs.iter().map(dry_run).collect())
}

#[cfg(test)]
mod tests {
    use super::Wake;

    #[test]
    fn wakes_coalesce() {
        let f = |s: &str| Wake::Folder(s.into());
        assert_eq!(f("INBOX").merge(f("INBOX")), f("INBOX"));
        assert_eq!(f("INBOX").merge(f("Sent")), Wake::All);
        assert_eq!(Wake::All.merge(Wake::Stop), Wake::Stop);
    }
}
