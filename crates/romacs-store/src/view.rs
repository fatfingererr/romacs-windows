//! What layout reads of a snapshot (`rr/store/READ-API.md`): text without
//! copying lines, face and invisible runs, and what changed since a
//! version.

use crate::buffer::{Buffer, Place};
use crate::chunk::Slice;
use crate::ops::{Change, Op, OverlayEdit};
use crate::props::InvisibleKey;
use crate::props::{DisplayKey, FaceKey, Value};
use rustc_hash::FxHashMap;
use std::borrow::Cow;
use std::ops::Range;
use std::sync::Arc;

/// `buffer-invisibility-spec` lowered: t, or which `invisible` values hide
/// text and whether with an ellipsis.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct InvisibilitySpec {
    pub all: bool,
    pub keys: Arc<FxHashMap<InvisibleKey, bool>>,
}

impl InvisibilitySpec {
    /// Whether text whose `invisible` value is KEY is hidden, and if so
    /// whether with an ellipsis (GNU's `TEXT_PROP_MEANS_INVISIBLE`).
    #[must_use]
    pub fn hides(&self, key: InvisibleKey) -> Option<bool> {
        if self.all {
            Some(false)
        } else {
            self.keys.get(&key).copied()
        }
    }
}

/// Whether an invisible span shows an ellipsis.
pub type Ellipsis = bool;

/// The reads layout makes of a buffer version. Byte positions throughout.
pub trait LineView {
    /// The version read; a layout keyed by it holds until it changes.
    fn version(&self) -> u64;
    /// The accessible part.
    fn bounds(&self) -> Range<usize>;
    /// RANGE's text as borrowed chunks tagged by kind, each with its start.
    fn chunks(&self, range: Range<usize>) -> impl Iterator<Item = (Slice<'_>, usize)>;
    /// RANGE as one UTF-8 string when all chunks are `Utf8`; borrowed when one chunk holds it.
    fn contiguous(&self, range: Range<usize>) -> Option<Cow<'_, str>>;
    /// RANGE in GNU internal bytes, borrowed when one non-expanded chunk holds it.
    fn bytes(&self, range: Range<usize>) -> Cow<'_, [u8]>;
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
    fn hidden_at(&self, owner: u32, at: usize, spec: &InvisibilitySpec) -> Option<Ellipsis> {
        let from_overlay = self
            .overlays()
            .overlays_at(owner, at)
            .into_iter()
            .find_map(|id| self.overlays().get(id)?.invisible);
        let key = from_overlay.or_else(|| self.props_at(at).invisible())?;
        spec.hides(key)
    }

    /// The boundaries in RANGE where invisibility may change.
    fn visibility_breaks(&self, owner: u32, range: &Range<usize>) -> Vec<usize> {
        let mut breaks: Vec<usize> = self
            .prop_runs(range.clone())
            .map(|(r, _)| r.start)
            .collect();
        breaks.extend(self.overlays().ends_in(owner, range.clone()));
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
        Change::Recode => None,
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
        Change::Recode => None,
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

/// A text as one buffer shows it: the text's version, the buffer's place
/// (its narrowing bounds what layout reads), and the buffer as overlays
/// name their owner.
#[derive(Clone, Copy)]
pub struct Shown<'a, V> {
    pub text: &'a Buffer<V>,
    pub place: Place,
    pub owner: u32,
}

impl<V: Value> LineView for Shown<'_, V> {
    fn version(&self) -> u64 {
        self.text.version()
    }

    fn bounds(&self) -> Range<usize> {
        self.place.accessible()
    }

    fn chunks(&self, range: Range<usize>) -> impl Iterator<Item = (Slice<'_>, usize)> {
        self.text.text().chunks(range)
    }

    fn contiguous(&self, range: Range<usize>) -> Option<Cow<'_, str>> {
        self.text.text().contiguous(range)
    }

    fn bytes(&self, range: Range<usize>) -> Cow<'_, [u8]> {
        self.text.text().bytes(range)
    }

    fn newline_after(&self, at: usize, limit: usize) -> Option<usize> {
        self.text.text().newline_after(at, limit)
    }

    fn newline_before(&self, at: usize, limit: usize) -> Option<usize> {
        self.text.text().newline_before(at, limit)
    }

    fn line_of(&self, at: usize) -> usize {
        self.text.text().line_of_byte(at)
    }

    fn line_start(&self, line: usize) -> usize {
        self.text.text().byte_of_line(line)
    }

    fn face_runs(&self, range: Range<usize>) -> impl Iterator<Item = (Range<usize>, FaceKey)> {
        self.text
            .prop_runs(range)
            .filter_map(|(r, set)| set.face().map(|f| (r, f)))
    }

    fn display_runs(
        &self,
        range: Range<usize>,
    ) -> impl Iterator<Item = (Range<usize>, DisplayKey)> {
        self.text
            .prop_runs(range)
            .filter_map(|(r, set)| set.display().map(|d| (r, d)))
    }

    fn invisible_spans(
        &self,
        range: Range<usize>,
        spec: &InvisibilitySpec,
    ) -> Vec<(Range<usize>, Ellipsis)> {
        let breaks = self.text.visibility_breaks(self.owner, &range);
        let mut out: Vec<(Range<usize>, Ellipsis)> = Vec::new();
        for (i, &start) in breaks.iter().enumerate() {
            let end = breaks.get(i + 1).copied().unwrap_or(range.end);
            let Some(ellipsis) = self.text.hidden_at(self.owner, start, spec) else {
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
        let ellipsis = self.text.hidden_at(self.owner, at, spec)?;
        let mut start = at;
        while start > 0 && self.text.hidden_at(self.owner, start - 1, spec) == Some(ellipsis) {
            start = self
                .text
                .previous_prop_change(start, 0)
                .max(self.text.overlays().previous_change(self.owner, start, 0));
        }
        let len = self.text.text().len_bytes();
        let mut end = at;
        while end < len && self.text.hidden_at(self.owner, end, spec) == Some(ellipsis) {
            end = self
                .text
                .next_prop_change(end, len)
                .min(self.text.overlays().next_change(self.owner, end, len));
        }
        Some((start..end, ellipsis))
    }

    fn map_range(&self, v: u64, range: Range<usize>) -> Option<Range<usize>> {
        self.text
            .changes_since(v)?
            .into_iter()
            .try_fold(range, forward)
    }

    fn changed_since(&self, v: u64, range: Range<usize>) -> bool {
        let Some(ops) = self.text.since(v) else {
            return true;
        };
        let mut r = range;
        for op in ops.into_iter().rev() {
            match op.change() {
                Some(change) => match backward(r, change) {
                    Some(back) => r = back,
                    None => return true,
                },
                None if self.text.op_meets(op, &r) => return true,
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
            props: Arc::from([]),
            before_markers: false,
            moves_point: true,
        })
    }

    #[test]
    fn ranges_map_forward_and_changes_show() {
        let mut b: Buffer<V> = Buffer::new(&Piece::plain("one\ntwo\nthree\n"), true);
        let mut p = b.whole();
        let v = b.version();
        assert!(b.apply(insert(0, "zero\n"), &mut p).is_ok());
        let shown = Shown {
            text: &b,
            place: p,
            owner: 0,
        };
        assert_eq!(shown.map_range(v, 4..8), Some(9..13));
        assert!(!shown.changed_since(v, 9..13));
        assert!(b.apply(insert(11, "X"), &mut p).is_ok());
        let shown = Shown {
            text: &b,
            place: p,
            owner: 0,
        };
        assert_eq!(shown.map_range(v, 4..8), None);
        assert!(shown.changed_since(v, 9..14));
        assert!(!shown.changed_since(v, 14..20));
    }

    #[test]
    fn invisible_spans_merge_and_hold_a_position() {
        let mut b: Buffer<V> = Buffer::new(&Piece::plain("abcdefghij"), true);
        let mut p = b.whole();
        let hide = |r: Range<usize>| Op::Props {
            range: r,
            edit: PropEdit::Put {
                key: Key(7),
                value: V::N(1),
                typed: Typed::Invisible(InvisibleKey(1)),
            },
        };
        assert!(b.apply(hide(2..4), &mut p).is_ok());
        assert!(b.apply(hide(4..6), &mut p).is_ok());
        let b = Shown {
            text: &b,
            place: p,
            owner: 0,
        };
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
