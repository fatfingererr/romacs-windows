//! The window a paint shows selected. Lisp may select a window no frame
//! shows (one on a hidden child frame, or a minibuffer whose host is
//! hidden): the paint then shows none selected and says so once per
//! window, rather than ending the session.
use romacs_layout_input::FrameSnapshot;
use romacs_vm::Vm;
use serde_json::json;
use std::sync::atomic::{AtomicU64, Ordering};

/// The window last told of as selected but not shown, 0 for none.
static UNSHOWN: AtomicU64 = AtomicU64::new(0);

/// The selected window's id, once the GUI's own Lisp lays out windows,
/// when SNAPSHOT shows it: a window of the root frame or of a child frame
/// shown over it.
pub(crate) fn id(vm: &mut Vm, snapshot: &FrameSnapshot) -> Result<Option<u64>, String> {
    if vm.variable_non_nil("romacs-gui-quit-requested").is_none() { return Ok(None); }
    let id = vm.selected_window_id()?;
    let shown = snapshot.windows.iter().chain(snapshot.children.iter().flat_map(|c| &c.windows)).any(|w| w.snapshot.id == id);
    if shown {
        UNSHOWN.store(0, Ordering::Relaxed);
        return Ok(Some(id));
    }
    if UNSHOWN.swap(id, Ordering::Relaxed) != id {
        romacs_vm_gui::stderr::line(&format!("romacs: selected window {id} is not shown; painting none selected"));
        if crate::diagnostics() {
            crate::diagnostic_line(&json!({"diagnostic": "selected-window-not-in-frame", "window": id}));
        }
    }
    Ok(None)
}
