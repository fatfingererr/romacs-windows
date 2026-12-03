//! The open documents: what any worker needs to open its own handle, and
//! what is computed once per document and shared.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};

use crate::mupdf_doc::Summary;
use crate::{DocId, DocInfo, Error};

/// The path, revision and password a document was opened with: also its
/// identity, so a file rewritten in place opens afresh.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub(crate) struct Source {
    pub(crate) path: PathBuf,
    pub(crate) revision: Option<(u64, std::time::SystemTime)>,
    pub(crate) password: Option<String>,
}

/// One open document.
pub(crate) struct Entry {
    pub(crate) source: Source,
    pub(crate) info: DocInfo,
    pub(crate) sizes: OnceLock<Arc<Vec<(f32, f32)>>>,
    pub(crate) labels: OnceLock<Arc<Vec<Option<String>>>>,
}

#[derive(Default)]
struct Table {
    next: u64,
    by_source: HashMap<Source, DocId>,
    entries: HashMap<DocId, Arc<Entry>>,
}

/// The open documents, shared by the engine and its workers.
#[derive(Default)]
pub(crate) struct Registry {
    table: Mutex<Table>,
}

/// Locks `mutex`, taking its state over from a thread that panicked.
pub(crate) fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Registry {
    pub(crate) fn find(&self, source: &Source) -> Option<DocInfo> {
        let table = lock(&self.table);
        let id = table.by_source.get(source)?;
        table.entries.get(id).map(|entry| entry.info.clone())
    }

    pub(crate) fn entry(&self, id: DocId) -> Result<Arc<Entry>, Error> {
        lock(&self.table)
            .entries
            .get(&id)
            .cloned()
            .ok_or(Error::NotOpen(id))
    }

    pub(crate) fn is_open(&self, id: DocId) -> bool {
        lock(&self.table).entries.contains_key(&id)
    }

    /// Records `source` as open, unless an open raced this one in first.
    /// Returns its info, and whether this call made the entry.
    pub(crate) fn register(
        &self,
        source: Source,
        summary: Summary,
    ) -> (DocInfo, bool) {
        let mut table = lock(&self.table);
        if let Some(entry) = table.by_source.get(&source).and_then(|id| table.entries.get(id)) {
            return (entry.info.clone(), false);
        }
        table.next += 1;
        let info = DocInfo {
            id: DocId(table.next),
            pages: summary.pages,
            title: summary.title,
            first_page: summary.first_page,
        };
        let entry = Entry {
            source: source.clone(),
            info: info.clone(),
            sizes: OnceLock::new(),
            labels: OnceLock::new(),
        };
        table.by_source.insert(source, info.id);
        table.entries.insert(info.id, Arc::new(entry));
        (info, true)
    }

    pub(crate) fn forget(&self, id: DocId) {
        let mut table = lock(&self.table);
        if let Some(entry) = table.entries.remove(&id) {
            table.by_source.remove(&entry.source);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn source(path: &str) -> Source {
        Source {
            path: PathBuf::from(path),
            revision: None,
            password: None,
        }
    }

    fn summary() -> Summary {
        Summary {
            pages: 3,
            title: None,
            first_page: (1.0, 1.0),
        }
    }

    #[test]
    fn the_same_source_keeps_its_id_until_forgotten() {
        let registry = Registry::default();
        let (first, made) = registry.register(source("/a.pdf"), summary());
        assert!(made);
        let (again, made) = registry.register(source("/a.pdf"), summary());
        assert!(!made);
        assert_eq!(first.id, again.id);
        assert_eq!(registry.find(&source("/a.pdf")), Some(first.clone()));
        registry.forget(first.id);
        assert!(!registry.is_open(first.id));
        assert_eq!(registry.find(&source("/a.pdf")), None);
        let (reopened, _) = registry.register(source("/a.pdf"), summary());
        assert_ne!(reopened.id, first.id);
    }
}
