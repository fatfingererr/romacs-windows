//! The symbols the VM's own primitives name on hot paths: the list heads
//! `functionp` and the hook walk compare with, and the hooks and functions
//! a buffer's making and killing run. GNU's are its Q constants, made once;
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
}
pub(crate) const KNOWN_COUNT: usize = 13;
const KNOWN_NAMES: [&str; KNOWN_COUNT] = [
    "lambda", "autoload", "buffer-list-update-hook", "kill-buffer-query-functions",
    "kill-buffer--possibly-save", "kill-buffer-hook", "kill-buffer", "replace-buffer-in-windows",
    "other-buffer", "unlock-file", "romacs--kill-buffer-processes", "buffer-predicate",
    "buffer-file-truename",
];

impl Vm {
    /// The symbol K names, interned in the initial obarray on first use.
    pub(crate) fn known_symbol(&mut self, k: Known) -> Value {
        let mut slot = self.known_slots[k as usize];
        if slot == usize::MAX {
            slot = self.slot(KNOWN_NAMES[k as usize]);
            self.known_slots[k as usize] = slot;
        }
        Value::reference(slot + 1, 7)
    }
}
