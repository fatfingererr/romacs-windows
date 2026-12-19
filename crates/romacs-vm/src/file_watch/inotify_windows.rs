//! No file watcher on Windows yet: what asks for a watch is told so, and
//! Lisp then looks at its files itself (`auto-revert-mode`). Windows's own,
//! `ReadDirectoryChangesW`, is to stand here.
use super::table::{Delivery, Spec, WatchId};
use std::io;

use crate::subprocess::endpoint::WaitSource;

/// `inotify.rs`'s of this name, which watches nothing.
#[derive(Default)]
pub(crate) struct FileWatch;

#[expect(clippy::unused_self, reason = "the watcher's calls, one for every system")]
impl FileWatch {
    pub(crate) fn is_empty(&self) -> bool {
        true
    }

    pub(crate) fn is_watching(&self) -> bool {
        false
    }

    pub(crate) fn has_deliveries(&self) -> bool {
        false
    }

    pub(crate) fn wake_fd(&self) -> Option<WaitSource> {
        None
    }

    /// Refused, as the inotify instance a watch needs is.
    pub(crate) fn add(&mut self, _: Spec) -> io::Result<WatchId> {
        crate::host::inotify_init().map(|_| 0)
    }

    pub(crate) fn remove(&mut self, _: WatchId) -> Option<Delivery> {
        None
    }

    pub(crate) fn valid(&self, _: WatchId) -> bool {
        false
    }

    pub(crate) fn take_deliveries(&mut self) -> Vec<Delivery> {
        Vec::new()
    }
}
