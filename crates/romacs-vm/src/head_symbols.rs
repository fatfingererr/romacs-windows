//! The symbols `functionp` and the hook walk compare a list's head with.
//! GNU compares with Qlambda and Qautoload, made once; here each slot is
//! resolved on first use, so a call interns nothing.
use super::*;

/// A list head the VM's own primitives test for.
#[derive(Clone, Copy)]
pub(crate) enum Head {
    Lambda,
    Autoload,
}
pub(crate) const HEAD_COUNT: usize = 2;
const HEAD_NAMES: [&str; HEAD_COUNT] = ["lambda", "autoload"];

impl Vm {
    /// The symbol H names, interned in the initial obarray on first use.
    pub(crate) fn head_symbol(&mut self, h: Head) -> Value {
        let mut slot = self.head_slots[h as usize];
        if slot == usize::MAX {
            slot = self.slot(HEAD_NAMES[h as usize]);
            self.head_slots[h as usize] = slot;
        }
        Value::reference(slot + 1, 7)
    }
}
