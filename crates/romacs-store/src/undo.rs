//! Undo: one history per buffer, in GNU's entry forms.
//!
//! The history is a persistent list of [`Entry`], newest first, recorded as
//! ops apply (GNU's undo.c: `record_insert`, `record_delete`,
//! `record_marker_adjustments`, `record_property_change`, `record_point`).
//! `buffer-undo-list` is a view of it: the VM builds GNU's conses from the
//! entries when Lisp reads it (character positions there are these plus
//! one), and maps Lisp's writes back as [`UndoEdit`]s: `t` disables, a
//! pushed `nil` is a boundary, a popped head is `Pop`, a list built anew is
//! `Set`. An entry the store has no form for (`(apply ...)`, a foreign
//! object) is `Entry::Lisp`, kept in place and handed back, never read.

use crate::anchors::AnchorId;
use crate::plist::PList;
use crate::props::{Key, PropSet, Typed};
use crate::text::Piece;

/// One undo entry; positions are characters from 0.
#[derive(Clone, Debug)]
pub enum Entry<V> {
    /// nil.
    Boundary,
    /// (BEG . END): text inserted there.
    Inserted { start: usize, end: usize },
    /// (TEXT . POS): TEXT deleted at AT; POS is negative (`point_at_end`)
    /// when point was at the deletion's end.
    Deleted {
        at: usize,
        text: Piece,
        props: Vec<(usize, PropSet<V>)>,
        point_at_end: bool,
    },
    /// (MARKER . ADJUSTMENT), recorded just before its deletion's entry.
    Marker { id: AnchorId, adjustment: isize },
    /// (nil PROP VAL BEG . END): KEY was VALUE over START..END.
    Prop {
        key: Key,
        value: V,
        typed: Typed,
        start: usize,
        end: usize,
    },
    /// POS: point before the command's first change.
    Point(usize),
    /// (t . TIME): the first change after a save, with the visited file's
    /// modification time then.
    FirstChange(V),
    /// Any other entry: Lisp's own, handed back as it was.
    Lisp(V),
}

/// A write to the history.
#[derive(Clone, Debug)]
pub enum UndoEdit<V> {
    /// `undo-boundary`: a boundary unless one is newest.
    Boundary,
    Push(Entry<V>),
    Pop(usize),
    /// `(setq buffer-undo-list LIST)`: entries newest first; None is `t`.
    Set(Option<Vec<Entry<V>>>),
}

/// A buffer's history and whether it records.
#[derive(Clone)]
pub struct Undo<V> {
    list: PList<Entry<V>>,
    enabled: bool,
}

impl<V> Default for Undo<V> {
    fn default() -> Self {
        Self {
            list: PList::default(),
            enabled: true,
        }
    }
}

impl<V: Clone> Undo<V> {
    /// Whether changes are recorded (`buffer-undo-list` is not t).
    #[must_use]
    pub fn enabled(&self) -> bool {
        self.enabled
    }

    /// The entries, newest first.
    pub fn entries(&self) -> impl Iterator<Item = &Entry<V>> {
        self.list.iter()
    }

    /// How many entries there are.
    #[must_use]
    pub fn len(&self) -> usize {
        self.list.len()
    }

    /// Whether there are none.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.list.is_empty()
    }

    /// Whether the newest entry is a boundary or there is none (GNU's
    /// `at_boundary`).
    #[must_use]
    pub fn at_boundary(&self) -> bool {
        matches!(self.list.first(), None | Some(Entry::Boundary))
    }

    pub(crate) fn push(&mut self, entry: Entry<V>) {
        if self.enabled {
            self.list.push(entry);
        }
    }

    /// Record an insertion of START..END, joining an insertion just before
    /// it as GNU's `record_insert` does.
    pub(crate) fn record_insert(&mut self, start: usize, end: usize) {
        if !self.enabled {
            return;
        }
        if let Some(&Entry::Inserted { start: s, end: e }) = self.list.first()
            && e == start
        {
            let _ = self.list.pop();
            self.list.push(Entry::Inserted { start: s, end });
            return;
        }
        self.list.push(Entry::Inserted { start, end });
    }

    /// Apply EDIT.
    pub(crate) fn edit(&mut self, edit: UndoEdit<V>) {
        match edit {
            UndoEdit::Boundary => {
                if self.enabled && !self.at_boundary() {
                    self.list.push(Entry::Boundary);
                }
            }
            UndoEdit::Push(entry) => self.list.push(entry),
            UndoEdit::Pop(n) => {
                for _ in 0..n {
                    let _ = self.list.pop();
                }
            }
            UndoEdit::Set(None) => {
                self.enabled = false;
                self.list = PList::default();
            }
            UndoEdit::Set(Some(entries)) => {
                self.enabled = true;
                self.list = PList::from_oldest(entries.into_iter().rev());
            }
        }
    }

    /// Keep the newest KEEP entries, cut at a boundary (GNU truncates the
    /// history at a collection by `undo-limit`; the VM picks KEEP).
    pub fn truncate(&mut self, keep: usize) {
        let cut = self
            .list
            .iter()
            .enumerate()
            .skip(keep)
            .find(|(_, e)| matches!(e, Entry::Boundary))
            .map(|(i, _)| i);
        if let Some(cut) = cut {
            self.list.truncate(cut);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::props::tests::V;

    #[test]
    fn consecutive_insertions_join_and_boundaries_do_not_repeat() {
        let mut u: Undo<V> = Undo::default();
        u.record_insert(0, 1);
        u.record_insert(1, 3);
        u.edit(UndoEdit::Boundary);
        u.edit(UndoEdit::Boundary);
        u.record_insert(5, 6);
        let got: Vec<String> = u.entries().map(|e| format!("{e:?}")).collect();
        assert_eq!(
            got,
            vec![
                "Inserted { start: 5, end: 6 }",
                "Boundary",
                "Inserted { start: 0, end: 3 }"
            ]
        );
    }

    #[test]
    fn t_disables_and_a_list_reenables() {
        let mut u: Undo<V> = Undo::default();
        u.edit(UndoEdit::Set(None));
        u.record_insert(0, 1);
        assert!(!u.enabled() && u.is_empty());
        u.edit(UndoEdit::Set(Some(vec![Entry::Point(3), Entry::Boundary])));
        assert!(u.enabled());
        assert!(matches!(u.entries().next(), Some(Entry::Point(3))));
        u.edit(UndoEdit::Pop(1));
        assert!(u.at_boundary());
    }
}
