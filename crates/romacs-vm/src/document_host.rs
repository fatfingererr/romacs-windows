//! The document engine as the VM asks it: questions about a document (its
//! pages' text, outline, labels, search) answered synchronously by the
//! embedder (crates/romacs-vm-gui/src/documents.rs), which owns the engine.
//! The engine is the process's, shared by every VM in it, so the host is
//! too: set once at startup. Showing a document is the display's
//! (`DisplayHost::create_document`).
use romacs_display_protocol::document::{DocumentAnswer, DocumentQuery};
use std::sync::OnceLock;

/// The embedder's document engine.
pub trait DocumentHost: Send + Sync {
    /// QUERY about the document in PATH, opened with PASSWORD if it needs one.
    ///
    /// # Errors
    /// Why the engine could not answer: no such file, a damaged document, a
    /// page out of range, a wrong password.
    fn query(&self, path: &str, password: Option<&str>, query: DocumentQuery) -> Result<DocumentAnswer, String>;
}

// CELL(Plain): set once at startup to the embedder's host, which holds no Lisp value.
static HOST: OnceLock<Box<dyn DocumentHost>> = OnceLock::new();

/// Make HOST the process's document engine; a second call is ignored.
pub fn set_document_host(host: Box<dyn DocumentHost>) {
    let _ = HOST.set(host);
}

/// QUERY of the process's document engine about PATH.
///
/// # Errors
/// The engine's, or that no engine is set (a VM embedded without one).
pub(crate) fn query(path: &str, password: Option<&str>, query: DocumentQuery) -> Result<DocumentAnswer, String> {
    HOST.get().ok_or("Romacs was built without a document engine")?.query(path, password, query)
}
