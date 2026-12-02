//! The symbols the VM's own primitives name on hot paths: the list heads
//! `functionp` and the hook walk compare with, and the hooks and functions
//! a buffer's making and killing run, and the hidden slots they read (the
//! selected frame, the process list). GNU's are its Q constants and C
//! globals, made once;
//! here each slot is resolved on first use, so a call interns nothing.
use super::*;

/// A symbol the VM's own primitives use.
#[derive(Clone, Copy)]
pub(crate) enum Known {
    Lambda,
    Autoload,
    BufferListUpdateHook,
    KillBufferQueryFunctions,
    KillBufferPossiblySave,
    KillBufferHook,
    KillBuffer,
    ReplaceBufferInWindows,
    OtherBuffer,
    UnlockFile,
    KillBufferProcesses,
    BufferPredicate,
    BufferFileTruename,
    WindowReplacer,
    ProcessAlist,
    SelectedFrame,
}
pub(crate) const KNOWN_COUNT: usize = 16;
const KNOWN_NAMES: [&str; KNOWN_COUNT] = [
    "lambda", "autoload", "buffer-list-update-hook", "kill-buffer-query-functions",
    "kill-buffer--possibly-save", "kill-buffer-hook", "kill-buffer", "replace-buffer-in-windows",
    "other-buffer", "unlock-file", "romacs--kill-buffer-processes", "buffer-predicate",
    "buffer-file-truename", "#:vm2-window-replacer", crate::subprocess::PROCESS_ALIST,
    crate::frame::SELECTED_FRAME,
];

impl Vm {
    /// The symbol K names, interned in the initial obarray on first use.
    pub(crate) fn known_symbol(&mut self, k: Known) -> Value {
        Value::reference(self.known_slot(k) + 1, 7)
    }
    /// The slot of the symbol K names, as `known_symbol`.
    pub(crate) fn known_slot(&mut self, k: Known) -> usize {
        let mut slot = self.known_slots[k as usize];
        if slot == usize::MAX {
            slot = self.slot(KNOWN_NAMES[k as usize]);
            self.known_slots[k as usize] = slot;
        }
        slot
    }
    /// The slot of the symbol K names, if made, for a reader that makes
    /// nothing.
    pub(crate) fn known_slot_peek(&self, k: Known) -> Option<usize> {
        match self.known_slots[k as usize] {
            usize::MAX => self.names.get(KNOWN_NAMES[k as usize]).copied(),
            slot => Some(slot),
        }
    }
}
