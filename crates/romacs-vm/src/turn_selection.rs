//! A host turn's selected window across its parks (`park.rs`). A resumed
//! turn runs in the window and frame it parked in, as GNU's command would
//! after its wait; the user's selection comes back once it parks again or
//! ends, unless it selected another window itself after resuming: then its
//! choice stands, as GNU's command result does (`pop-to-buffer` at a
//! command's end). The current buffer is the turn's throughout.
use crate::{Value, Vm};

/// A window and its frame, by their stable ids: no heap reference to trace.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Selection {
    window: u64,
    frame: u64,
}

/// The selection a resumed turn's own replaced, and the window it then ran
/// in.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Swapped {
    user: Selection,
    own: Option<u64>,
}

impl Vm {
    /// The selected window and frame now, once the windows exist.
    pub(crate) fn selection_now(&self) -> Option<Selection> {
        let window = self.window(self.selected_window_peek()).ok()?;
        Some(Selection { window: window.id, frame: self.frame(window.frame).ok()?.id })
    }

    /// Select TO's window, or when it was deleted its frame's selected
    /// window, or nothing when that frame went too: no hook, no use time,
    /// no `buffer-list' change, and the current buffer kept.
    fn select_quietly(&mut self, to: Selection) {
        let Some(window) = self.live_window_with_id(to).or_else(|| self.frame_selected_with_id(to.frame)) else { return };
        let current = self.buffer_cell();
        let selected = self.select_window_value(window, false);
        debug_assert!(selected.is_ok(), "a live window selects: {selected:?}");
        self.set_buffer_cell(current);
    }

    /// The live window with TO's id, among its frame's windows first.
    fn live_window_with_id(&self, to: Selection) -> Option<Value> {
        let mut frames: Vec<Value> = self.frame_list().collect();
        frames.sort_by_key(|&frame| self.frame(frame).map_or(true, |f| f.id != to.frame));
        frames.into_iter().find_map(|frame| {
            let f = self.frame(frame).ok()?;
            let mut leaves = Vec::new();
            self.window_leaves(f.root, &mut leaves).ok()?;
            leaves.push(f.minibuffer);
            leaves.into_iter().find(|&w| self.window(w).is_ok_and(|w| w.id == to.window && w.live()))
        })
    }

    /// The selected window of the live frame with id FRAME.
    fn frame_selected_with_id(&self, frame: u64) -> Option<Value> {
        self.frame_list().find_map(|f| self.frame(f).ok().filter(|f| f.id == frame).map(|f| f.selected))
    }

    /// The resuming turn's OWN selection in place of the user's, noted to
    /// give back (`swap_out_selection`).
    pub(crate) fn swap_in_selection(&mut self, own: Option<Selection>) {
        let Some(user) = self.selection_now() else { return };
        if let Some(own) = own { self.select_quietly(own); }
        self.owner_turns.swapped = Some(Swapped { user, own: self.selected_window_id_peek() });
    }

    /// The running turn parks or ends: the user's selection back, unless
    /// the turn selected another window since it resumed.
    pub(crate) fn swap_out_selection(&mut self) {
        let Some(swapped) = self.owner_turns.swapped.take() else { return };
        if self.selected_window_id_peek() == swapped.own { self.select_quietly(swapped.user); }
    }
}
