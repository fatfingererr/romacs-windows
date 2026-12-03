//! How each op changes a buffer, and the undo entries it records (GNU's
//! insdel.c and undo.c, on the store's structures).

use crate::anchors::Bias;
use crate::buffer::{Buffer, Error};
use crate::ops::{Insert, Op, OverlayEdit, PropEdit};
use crate::props::{PropSet, Value};
use crate::runs::Runs;
use crate::undo::Entry;
use std::ops::Range;
use std::sync::Arc;

/// P after LEN bytes are inserted at AT, P moving when at AT and MOVES.
fn shift_in(p: usize, at: usize, len: usize, moves: bool) -> usize {
    if p > at || (p == at && moves) {
        p + len
    } else {
        p
    }
}

/// P after RANGE is deleted: inside it goes to its start.
fn shift_out(p: usize, range: &Range<usize>) -> usize {
    if p >= range.end {
        p - range.len()
    } else {
        p.min(range.start)
    }
}

impl<V: Value> Buffer<V> {
    pub(crate) fn apply_op(&mut self, op: &Op<V>) -> Result<(), Error> {
        match op {
            Op::Insert(ins) => self.insert(ins),
            Op::Delete { range } => self.delete(range),
            Op::Props { range, edit } => self.edit_props(range, edit),
            Op::Marker {
                id,
                at: Some((pos, bias)),
            } => {
                self.check_pos(*pos)?;
                Arc::make_mut(&mut self.markers).create(*id, *pos, *bias);
                Ok(())
            }
            Op::Marker { id, at: None } => {
                Arc::make_mut(&mut self.markers).remove(*id);
                Ok(())
            }
            Op::Overlay { id, edit } => self.edit_overlay(*id, edit),
            Op::Narrow { range } => {
                self.check_range(range)?;
                (self.begv, self.zv) = (range.start, range.end);
                self.point = self.point.clamp(range.start, range.end);
                Ok(())
            }
            Op::Point { at } => {
                self.check_pos(*at)?;
                self.point = (*at).clamp(self.begv, self.zv);
                Ok(())
            }
            Op::Local { key, value } => {
                Arc::make_mut(&mut self.locals).set(*key, value.clone());
                Ok(())
            }
            Op::Undo(edit) => {
                self.undo.edit(edit.clone());
                Ok(())
            }
        }
    }

    /// GNU's `record_point`, and `record_first_change` before it.
    fn record_point(&mut self, beg: usize) {
        if !self.undo.enabled() {
            return;
        }
        let at_boundary = self.undo.at_boundary();
        self.record_first_change();
        if let (true, Some(p)) = (at_boundary, self.command_point)
            && p != beg
        {
            self.undo.push(Entry::Point(p));
        }
    }

    fn record_first_change(&mut self) {
        if self.modiff <= self.save_modiff
            && let Some(time) = self.modtime.clone()
        {
            self.undo.push(Entry::FirstChange(time));
        }
    }

    fn insert(&mut self, ins: &Insert<V>) -> Result<(), Error> {
        self.check_pos(ins.at)?;
        let (at, len) = (ins.at, ins.piece.len());
        if len == 0 {
            return Ok(());
        }
        let start = self.text.char_of_byte(at);
        self.record_point(start);
        self.text.insert(at, &ins.piece);
        let runs: Runs<PropSet<V>> = Runs::from_runs(ins.props.iter().cloned());
        if runs.len() == len {
            self.props.insert_runs(at, runs);
        } else {
            self.props.insert(at, len, PropSet::default());
        }
        if !self.markers.is_empty() {
            Arc::make_mut(&mut self.markers).insert(at, len, ins.before_markers);
        }
        if !self.overlays.is_empty() {
            Arc::make_mut(&mut self.overlays).insert(at, len, ins.before_markers);
        }
        self.begv = shift_in(self.begv, at, len, false);
        self.zv = shift_in(self.zv, at, len, true);
        self.point = shift_in(self.point, at, len, ins.moves_point || ins.before_markers);
        self.undo
            .record_insert(start, self.text.char_of_byte(at + len));
        self.modiff += 1;
        Ok(())
    }

    fn delete(&mut self, range: &Range<usize>) -> Result<(), Error> {
        self.check_range(range)?;
        if range.is_empty() {
            return Ok(());
        }
        let (from, to) = (
            self.text.char_of_byte(range.start),
            self.text.char_of_byte(range.end),
        );
        let point_at_end = self.point == range.end;
        self.record_point(if point_at_end { to } else { from });
        if self.undo.enabled() {
            self.record_marker_adjustments(range, from, to);
        }
        let text = self.text.remove(range.clone());
        let props: Vec<(usize, PropSet<V>)> = self
            .props
            .remove(range.clone())
            .runs()
            .map(|(l, p)| (l, p.clone()))
            .collect();
        if !self.markers.is_empty() {
            Arc::make_mut(&mut self.markers).delete(range.start, range.end);
        }
        if !self.overlays.is_empty() {
            let _ = Arc::make_mut(&mut self.overlays).delete_text(range.start, range.end);
        }
        self.begv = shift_out(self.begv, range);
        self.zv = shift_out(self.zv, range);
        self.point = shift_out(self.point, range);
        self.undo.push(Entry::Deleted {
            at: from,
            text,
            props,
            point_at_end,
        });
        self.modiff += 1;
        Ok(())
    }

    /// GNU's `record_marker_adjustments`: for each marker in FROM..=TO
    /// (characters), what undoing the deletion must move it back by.
    fn record_marker_adjustments(&mut self, range: &Range<usize>, from: usize, to: usize) {
        for (id, pos, bias) in self.markers.between(range.start, range.end) {
            let charpos = self.text.char_of_byte(pos);
            let (a, b) = if bias == Bias::Right {
                (to, charpos)
            } else {
                (from, charpos)
            };
            let adjustment =
                isize::try_from(a).unwrap_or(isize::MAX) - isize::try_from(b).unwrap_or(isize::MAX);
            if adjustment != 0 {
                self.undo.push(Entry::Marker { id, adjustment });
            }
        }
    }

    /// The runs RANGE has after EDIT.
    fn edited_runs(&self, range: &Range<usize>, edit: &PropEdit<V>) -> Vec<(usize, PropSet<V>)> {
        match edit {
            PropEdit::Set { runs } if runs.iter().map(|(l, _)| l).sum::<usize>() == range.len() => {
                runs.clone()
            }
            PropEdit::Set { .. } => vec![(range.len(), PropSet::default())],
            PropEdit::Put { key, value, typed } => self
                .props
                .iter(range.clone())
                .map(|(r, set)| (r.len(), set.put(*key, value, typed)))
                .collect(),
            PropEdit::Remove { keys } => self
                .props
                .iter(range.clone())
                .map(|(r, set)| (r.len(), set.without(keys)))
                .collect(),
        }
    }

    fn edit_props(&mut self, range: &Range<usize>, edit: &PropEdit<V>) -> Result<(), Error> {
        self.check_range(range)?;
        if range.is_empty() {
            return Ok(());
        }
        let new = self.edited_runs(range, edit);
        let old: Vec<(Range<usize>, PropSet<V>)> = self
            .props
            .iter(range.clone())
            .map(|(r, p)| (r, p.clone()))
            .collect();
        let changed = self.record_prop_changes(&old, &new, range.start);
        if changed {
            self.props.splice(range.clone(), Runs::from_runs(new));
            self.modiff += 1;
        }
        Ok(())
    }

    /// Record (nil PROP OLD BEG . END) for each key whose value NEW changes
    /// over OLD, segment by segment; whether anything changed.
    fn record_prop_changes(
        &mut self,
        old: &[(Range<usize>, PropSet<V>)],
        new: &[(usize, PropSet<V>)],
        start: usize,
    ) -> bool {
        let mut changed = false;
        let mut new_at = start;
        let mut segments = Vec::new();
        for (len, set) in new {
            for (r, was) in old
                .iter()
                .filter(|(r, _)| r.start < new_at + len && r.end > new_at)
            {
                segments.push((
                    r.start.max(new_at)..r.end.min(new_at + len),
                    was.clone(),
                    set.clone(),
                ));
            }
            new_at += len;
        }
        for (seg, was, now) in segments {
            if was == now {
                continue;
            }
            changed = true;
            if self.undo.enabled() {
                self.record_first_change();
                self.record_segment(&seg, &was, &now);
            }
        }
        changed
    }

    fn record_segment(&mut self, seg: &Range<usize>, was: &PropSet<V>, now: &PropSet<V>) {
        let (s, e) = (
            self.text.char_of_byte(seg.start),
            self.text.char_of_byte(seg.end),
        );
        for p in was.props() {
            if now.get(p.key).is_none_or(|q| q.value != p.value) {
                self.undo.push(Entry::Prop {
                    key: p.key,
                    value: p.value.clone(),
                    typed: p.typed.clone(),
                    start: s,
                    end: e,
                });
            }
        }
        for q in now.props() {
            if was.get(q.key).is_none() {
                self.undo.push(Entry::Prop {
                    key: q.key,
                    value: V::nil(),
                    typed: crate::props::Typed::None,
                    start: s,
                    end: e,
                });
            }
        }
    }

    fn edit_overlay(
        &mut self,
        id: crate::overlays::OverlayId,
        edit: &OverlayEdit<V>,
    ) -> Result<(), Error> {
        match edit {
            OverlayEdit::Make {
                range,
                front_advance,
                rear_advance,
            } => {
                self.check_range(range)?;
                let overlays = Arc::make_mut(&mut self.overlays);
                overlays.make(id, range.clone(), *front_advance, *rear_advance);
            }
            OverlayEdit::Move { range } => {
                self.check_range(range)?;
                let overlays = Arc::make_mut(&mut self.overlays);
                if !overlays.move_to(id, range.clone()) {
                    return Err(Error::Unknown(id));
                }
            }
            OverlayEdit::Delete => {
                let _ = Arc::make_mut(&mut self.overlays).delete(id);
            }
            OverlayEdit::Put { key, value, typed } => {
                let props = Arc::make_mut(&mut self.overlays)
                    .props_mut(id)
                    .ok_or(Error::Unknown(id))?;
                *props = props.put(*key, value, typed);
            }
        }
        Ok(())
    }
}
