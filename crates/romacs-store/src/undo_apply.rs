//! Undoing GNU's entries, as simple.el's `primitive-undo` does, through
//! ops: an undo is logged and recorded like any change, so undoing it
//! redoes.

use crate::buffer::{Buffer, Error};
use crate::ops::{Insert, Op, PropEdit};
use crate::props::Value;
use crate::undo::Entry;

impl<V: Value> Buffer<V> {
    fn visible_chars(&self, start: usize, end: usize) -> Result<(usize, usize), Error> {
        let (s, e) = (self.text.byte_of_char(start), self.text.byte_of_char(end));
        let fits = start <= end && end <= self.text.len_chars() && self.begv <= s && e <= self.zv;
        if fits {
            Ok((s, e))
        } else {
            Err(Error::OutsideVisible)
        }
    }

    /// Undo the entry first in ENTRIES (newest first), with what follows it
    /// that belongs to it (a deletion's marker adjustments). The count of
    /// entries used: 0 for an `Entry::Lisp`, which is the caller's.
    ///
    /// # Errors
    /// An entry outside the accessible part; nothing changes then.
    pub fn undo_entry(&mut self, entries: &[Entry<V>], rank: u64) -> Result<usize, Error> {
        let Some(entry) = entries.first() else {
            return Ok(0);
        };
        match entry {
            Entry::Boundary => Ok(1),
            Entry::Lisp(_) => Ok(0),
            Entry::Inserted { start, end } => {
                let (s, e) = self.visible_chars(*start, *end)?;
                self.apply(Op::Point { at: s })?;
                self.apply(Op::Delete { range: s..e })?;
                Ok(1)
            }
            Entry::Deleted { .. } => self.undo_deletion(entries, rank),
            Entry::Marker { id, adjustment } => {
                let moved = self
                    .markers
                    .resolve(*id)
                    .map(|pos| self.marker_back(pos, *adjustment));
                if let (Some(to), Some(bias)) = (moved, self.markers.bias(*id)) {
                    self.apply(Op::Marker {
                        id: *id,
                        at: Some((to, bias)),
                    })?;
                }
                Ok(1)
            }
            Entry::Prop {
                key,
                value,
                typed,
                start,
                end,
            } => {
                let (s, e) = self.visible_chars(*start, *end)?;
                let edit = PropEdit::Put {
                    key: *key,
                    value: value.clone(),
                    typed: typed.clone(),
                };
                self.apply(Op::Props { range: s..e, edit })?;
                Ok(1)
            }
            Entry::Point(p) => {
                let at = self.text.byte_of_char(*p).clamp(self.begv, self.zv);
                self.apply(Op::Point { at })?;
                Ok(1)
            }
            Entry::FirstChange(time) => {
                if self.modtime.as_ref() == Some(time) {
                    self.save_modiff = self.modiff;
                }
                Ok(1)
            }
        }
    }

    /// The byte a marker at byte POS moves to, ADJUSTMENT characters back.
    fn marker_back(&self, pos: usize, adjustment: isize) -> usize {
        let c = isize::try_from(self.text.char_of_byte(pos)).unwrap_or(isize::MAX) - adjustment;
        self.text.byte_of_char(usize::try_from(c).unwrap_or(0))
    }

    /// Undo the (TEXT . POS) first in ENTRIES and the marker adjustments
    /// after it, which apply only when every marker is still at POS.
    fn undo_deletion(&mut self, entries: &[Entry<V>], rank: u64) -> Result<usize, Error> {
        let Some(Entry::Deleted {
            at,
            text,
            props,
            point_at_end,
        }) = entries.first()
        else {
            return Ok(0);
        };
        let (pos, _) = self.visible_chars(*at, *at)?;
        let adjustments: Vec<_> = entries[1..]
            .iter()
            .map_while(|e| {
                if let Entry::Marker { id, adjustment } = e {
                    Some((*id, *adjustment))
                } else {
                    None
                }
            })
            .collect();
        let valid = adjustments
            .iter()
            .all(|(id, _)| self.markers.resolve(*id) == Some(pos));
        self.apply(Op::Point { at: pos })?;
        let ins = Insert {
            at: pos,
            piece: text.clone(),
            props: props.clone(),
            before_markers: false,
            moves_point: true,
            rank,
        };
        self.apply(Op::Insert(ins))?;
        if !*point_at_end {
            self.apply(Op::Point { at: pos })?;
        }
        if valid {
            for (id, adjustment) in &adjustments {
                let to = self
                    .markers
                    .resolve(*id)
                    .map(|p| self.marker_back(p, *adjustment));
                if let (Some(to), Some(bias)) = (to, self.markers.bias(*id)) {
                    self.apply(Op::Marker {
                        id: *id,
                        at: Some((to, bias)),
                    })?;
                }
            }
        }
        Ok(1 + adjustments.len())
    }
}
