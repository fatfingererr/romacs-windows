//! What layout reads of a snapshot (`rr/store/READ-API.md`): text without
//! copying lines, face and invisible runs, and what changed since a
//! version.

use crate::buffer::Buffer;
use crate::locals::InvisibilitySpec;
use crate::ops::{Change, Op, OverlayEdit};
use crate::props::{DisplayKey, FaceKey, Value};
use std::borrow::Cow;
use std::ops::Range;

/// Whether an invisible span shows an ellipsis.
pub type Ellipsis = bool;

/// The reads layout makes of a buffer version. Byte positions throughout.
pub trait LineView {
    /// The version read; a layout keyed by it holds until it changes.
    fn version(&self) -> u64;
    /// The accessible part.
    fn bounds(&self) -> Range<usize>;
    /// RANGE's text as borrowed chunks, each with its start.
    fn chunks(&self, range: Range<usize>) -> impl Iterator<Item = (&str, usize)>;
    /// RANGE as one string, borrowed when one chunk holds it.
    fn contiguous(&self, range: Range<usize>) -> Cow<'_, str>;
    /// The raw-byte placeholders starting in RANGE.
    fn raw_bytes(&self, range: Range<usize>) -> Vec<usize>;
    /// The first newline at or after AT, before LIMIT.
    fn newline_after(&self, at: usize, limit: usize) -> Option<usize>;
    /// The last newline before AT, at or after LIMIT.
    fn newline_before(&self, at: usize, limit: usize) -> Option<usize>;
    /// The line holding AT, from 0 (lines end at \n).
    fn line_of(&self, at: usize) -> usize;
    /// Where LINE starts.
    fn line_start(&self, line: usize) -> usize;
    /// The runs of RANGE whose text properties name a face.
    fn face_runs(&self, range: Range<usize>) -> impl Iterator<Item = (Range<usize>, FaceKey)>;
    /// The runs of RANGE whose text properties hold a `display` value.
    fn display_runs(&self, range: Range<usize>)
    -> impl Iterator<Item = (Range<usize>, DisplayKey)>;
    /// The invisible spans of RANGE under SPEC, text properties and
    /// overlays together, merged.
    fn invisible_spans(
        &self,
        range: Range<usize>,
        spec: &InvisibilitySpec,
    ) -> Vec<(Range<usize>, Ellipsis)>;
    /// The whole invisible span holding AT.
    fn invisible_run_at(
        &self,
        at: usize,
        spec: &InvisibilitySpec,
    ) -> Option<(Range<usize>, Ellipsis)>;
    /// RANGE at version V, now; None when text inside it changed.
    fn map_range(&self, v: u64, range: Range<usize>) -> Option<Range<usize>>;
    /// Whether RANGE (now) changed since V: text, text properties or
    /// overlays over it. A version the log no longer reaches answers true.
    fn changed_since(&self, v: u64, range: Range<usize>) -> bool;
}

impl<V: Value> Buffer<V> {
    /// Whether AT is hidden under SPEC, and with an ellipsis.
    fn hidden_at(&self, at: usize, spec: &InvisibilitySpec) -> Option<Ellipsis> {
        let from_overlay = self.overlays().overlays_at(at).into_iter().find_map(|id| {
            let o = self.overlays().get(id)?;
            o.props.invisible()
        });
        let key = from_overlay.or_else(|| self.props_at(at).invisible())?;
        spec.hides(key)
    }

    /// The boundaries in RANGE where invisibility may change.
    fn visibility_breaks(&self, range: &Range<usize>) -> Vec<usize> {
        let mut breaks: Vec<usize> = self
            .prop_runs(range.clone())
            .map(|(r, _)| r.start)
            .collect();
        for (_, r) in self.overlays().all() {
            breaks.extend([r.start, r.end].into_iter().filter(|p| range.contains(p)));
        }
        breaks.push(range.start);
        breaks.sort_unstable();
        breaks.dedup();
        breaks
    }
}

/// R mapped forward over CHANGE; None when the change is inside it.
fn forward(r: Range<usize>, change: Change) -> Option<Range<usize>> {
    match change {
        Change::Ins { at, .. } if at > r.start && at < r.end => None,
        Change::Ins { at, len, .. } if at <= r.start => Some(r.start + len..r.end + len),
        Change::Del { at, len } if at < r.end && at + len > r.start => None,
        Change::Del { at, len } if at + len <= r.start => Some(r.start - len..r.end - len),
        Change::Ins { .. } | Change::Del { .. } => Some(r),
    }
}

/// R (after CHANGE) mapped back before it; None when the change meets it.
fn backward(r: Range<usize>, change: Change) -> Option<Range<usize>> {
    match change {
        Change::Ins { at, len, .. } if at < r.end && at + len > r.start => None,
        Change::Ins { at, len, .. } if at + len <= r.start => Some(r.start - len..r.end - len),
        Change::Del { at, .. } if at >= r.start && at <= r.end => None,
        Change::Del { at, len } if at < r.start => Some(r.start + len..r.end + len),
        Change::Ins { .. } | Change::Del { .. } => Some(r),
    }
}

impl<V: Value> Buffer<V> {
    /// Whether non-text OP shows over R.
    fn op_meets(&self, op: &Op<V>, r: &Range<usize>) -> bool {
        let meets = |o: &Range<usize>| o.start <= r.end && o.end >= r.start;
        match op {
            Op::Props { range, .. }
            | Op::Overlay {
                edit: OverlayEdit::Make { range, .. } | OverlayEdit::Move { range },
                ..
            } => meets(range),
            Op::Overlay { id, .. } => self.overlays().range(*id).is_none_or(|o| meets(&o)),
            _ => false,
        }
    }
}

impl<V: Value> LineView for Buffer<V> {
    fn version(&self) -> u64 {
        Buffer::version(self)
    }

    fn bounds(&self) -> Range<usize> {
        self.accessible()
    }

    fn chunks(&self, range: Range<usize>) -> impl Iterator<Item = (&str, usize)> {
        self.text().chunks(range)
    }

    fn contiguous(&self, range: Range<usize>) -> Cow<'_, str> {
        self.text().contiguous(range)
    }

    fn raw_bytes(&self, range: Range<usize>) -> Vec<usize> {
        self.text().raw_in(range)
    }

    fn newline_after(&self, at: usize, limit: usize) -> Option<usize> {
        self.text().newline_after(at, limit)
    }

    fn newline_before(&self, at: usize, limit: usize) -> Option<usize> {
        self.text().newline_before(at, limit)
    }

    fn line_of(&self, at: usize) -> usize {
        self.text().line_of_byte(at)
    }

    fn line_start(&self, line: usize) -> usize {
        self.text().byte_of_line(line)
    }

    fn face_runs(&self, range: Range<usize>) -> impl Iterator<Item = (Range<usize>, FaceKey)> {
        self.prop_runs(range)
            .filter_map(|(r, set)| set.face().map(|f| (r, f)))
    }

    fn display_runs(
        &self,
        range: Range<usize>,
    ) -> impl Iterator<Item = (Range<usize>, DisplayKey)> {
        self.prop_runs(range)
            .filter_map(|(r, set)| set.display().map(|d| (r, d)))
    }

    fn invisible_spans(
        &self,
        range: Range<usize>,
        spec: &InvisibilitySpec,
    ) -> Vec<(Range<usize>, Ellipsis)> {
        let breaks = self.visibility_breaks(&range);
        let mut out: Vec<(Range<usize>, Ellipsis)> = Vec::new();
        for (i, &start) in breaks.iter().enumerate() {
            let end = breaks.get(i + 1).copied().unwrap_or(range.end);
            let Some(ellipsis) = self.hidden_at(start, spec) else {
                continue;
            };
            match out.last_mut() {
                Some((last, e)) if last.end == start && *e == ellipsis => last.end = end,
                _ => out.push((start..end, ellipsis)),
            }
        }
        out
    }

    fn invisible_run_at(
        &self,
        at: usize,
        spec: &InvisibilitySpec,
    ) -> Option<(Range<usize>, Ellipsis)> {
        let ellipsis = self.hidden_at(at, spec)?;
        let mut start = at;
        while start > 0 && self.hidden_at(start - 1, spec) == Some(ellipsis) {
            start = self
                .previous_prop_change(start, 0)
                .max(self.overlays().previous_change(start, 0));
        }
        let len = self.text().len_bytes();
        let mut end = at;
        while end < len && self.hidden_at(end, spec) == Some(ellipsis) {
            end = self
                .next_prop_change(end, len)
                .min(self.overlays().next_change(end, len));
        }
        Some((start..end, ellipsis))
    }

    fn map_range(&self, v: u64, range: Range<usize>) -> Option<Range<usize>> {
        self.changes_since(v)?.into_iter().try_fold(range, forward)
    }

    fn changed_since(&self, v: u64, range: Range<usize>) -> bool {
        let Some(ops) = self.since(v) else {
            return true;
        };
        let mut r = range;
        for op in ops.into_iter().rev() {
            match op.change() {
                Some(change) => match backward(r, change) {
                    Some(back) => r = back,
                    None => return true,
                },
                None if self.op_meets(op, &r) => return true,
                None => {}
            }
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ops::{Insert, PropEdit};
    use crate::props::tests::V;
    use crate::props::{InvisibleKey, Key, Typed};
    use crate::text::Piece;
    use std::sync::Arc;

    fn insert(at: usize, s: &str) -> Op<V> {
        Op::Insert(Insert {
            at,
            piece: Piece::plain(s),
            props: vec![],
            before_markers: false,
            moves_point: true,
            rank: 0,
        })
    }

    #[test]
    fn ranges_map_forward_and_changes_show() {
        let mut b: Buffer<V> = Buffer::new(&Piece::plain("one\ntwo\nthree\n"), true);
        let v = b.version();
        assert_eq!(b.apply(insert(0, "zero\n")), Ok(()));
        assert_eq!(b.map_range(v, 4..8), Some(9..13));
        assert!(!b.changed_since(v, 9..13));
        assert_eq!(b.apply(insert(11, "X")), Ok(()));
        assert_eq!(b.map_range(v, 4..8), None);
        assert!(b.changed_since(v, 9..14));
        assert!(!b.changed_since(v, 14..20));
    }

    #[test]
    fn invisible_spans_merge_and_hold_a_position() {
        let mut b: Buffer<V> = Buffer::new(&Piece::plain("abcdefghij"), true);
        let hide = |r: Range<usize>| Op::Props {
            range: r,
            edit: PropEdit::Put {
                key: Key(7),
                value: V::N(1),
                typed: Typed::Invisible(InvisibleKey(1)),
            },
        };
        assert_eq!(b.apply(hide(2..4)), Ok(()));
        assert_eq!(b.apply(hide(4..6)), Ok(()));
        let spec = InvisibilitySpec {
            all: false,
            keys: Arc::new([(InvisibleKey(1), true)].into_iter().collect()),
        };
        assert_eq!(b.invisible_spans(0..10, &spec), vec![(2..6, true)]);
        assert_eq!(b.invisible_run_at(5, &spec), Some((2..6, true)));
        assert_eq!(b.invisible_run_at(7, &spec), None);
        assert!(
            b.invisible_spans(0..10, &InvisibilitySpec::default())
                .is_empty()
        );
    }
}
