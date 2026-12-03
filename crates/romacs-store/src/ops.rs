//! Ops: every change to a buffer, as plain data (byte positions, text,
//! handles, ids; no pointers), and their rebase over concurrent ops.
//!
//! The overlap rules a commit follows:
//! 1. A deletion or a property change covers only text that existed at its
//!    version: text inserted meanwhile inside its range splits it and
//!    survives unchanged.
//! 2. Inserts at one position go in origin-rank order (key order): the one
//!    whose key came first goes first; on equal ranks the transaction's.
//!
//! With those a commit equals "the transaction, then the keys typed while
//! it ran" (`crates/romacs-store/tests/rebase.rs` checks it).

use crate::anchors::{AnchorId, Bias};
use crate::locals::LocalValue;
use crate::overlays::OverlayId;
use crate::props::{Key, PropSet, Typed};
use crate::text::Piece;
use crate::undo::UndoEdit;
use std::ops::Range;

/// The order of the key an edit came from: lower came first.
pub type Rank = u64;

/// An insertion.
#[derive(Clone, Debug)]
pub struct Insert<V> {
    pub at: usize,
    pub piece: Piece,
    /// The inserted text's property runs (lengths sum to the piece's).
    pub props: Vec<(usize, PropSet<V>)>,
    /// GNU's `insert-before-markers`: every marker at AT moves past it.
    pub before_markers: bool,
    /// Whether point at AT moves past the text (GNU inserts at point).
    pub moves_point: bool,
    pub rank: Rank,
}

/// A change to text properties over a range.
#[derive(Clone, Debug)]
pub enum PropEdit<V> {
    /// `put-text-property`.
    Put { key: Key, value: V, typed: Typed },
    /// `remove-text-properties` / `remove-list-of-text-properties`.
    Remove { keys: Vec<Key> },
    /// `set-text-properties`, or a restore: these runs over the range.
    Set { runs: Vec<(usize, PropSet<V>)> },
}

/// A change to an overlay.
#[derive(Clone, Debug)]
pub enum OverlayEdit<V> {
    Make {
        range: Range<usize>,
        front_advance: bool,
        rear_advance: bool,
    },
    Move {
        range: Range<usize>,
    },
    Delete,
    Put {
        key: Key,
        value: V,
        typed: Typed,
    },
}

/// One change to a buffer.
#[derive(Clone, Debug)]
pub enum Op<V> {
    Insert(Insert<V>),
    Delete {
        range: Range<usize>,
    },
    Props {
        range: Range<usize>,
        edit: PropEdit<V>,
    },
    /// Place a marker, or take it out of the buffer (None).
    Marker {
        id: AnchorId,
        at: Option<(usize, Bias)>,
    },
    Overlay {
        id: OverlayId,
        edit: OverlayEdit<V>,
    },
    /// The accessible part (`narrow-to-region`; the whole text widens).
    Narrow {
        range: Range<usize>,
    },
    Point {
        at: usize,
    },
    /// A buffer-local variable set (Some) or killed (None).
    Local {
        key: Key,
        value: Option<LocalValue<V>>,
    },
    /// A write to the undo history (`buffer-undo-list`, `undo-boundary`).
    Undo(UndoEdit<V>),
}

/// The positional shadow of a text op, which others rebase over.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Change {
    Ins { at: usize, len: usize, rank: Rank },
    Del { at: usize, len: usize },
}

impl<V> Op<V> {
    /// The text change the op makes, if any.
    pub fn change(&self) -> Option<Change> {
        match self {
            Op::Insert(i) => Some(Change::Ins {
                at: i.at,
                len: i.piece.len(),
                rank: i.rank,
            }),
            Op::Delete { range } => Some(Change::Del {
                at: range.start,
                len: range.len(),
            }),
            _ => None,
        }
    }
}

/// A transformed over B; A goes first at a tie when `A_FIRST`.
fn over(a: Change, b: Change, a_first: bool) -> Vec<Change> {
    use Change::{Del, Ins};
    match (a, b) {
        (
            Ins { at, len, rank },
            Ins {
                at: other,
                len: grown,
                ..
            },
        ) => {
            let stays = at < other || (at == other && a_first);
            vec![Ins {
                at: if stays { at } else { at + grown },
                len,
                rank,
            }]
        }
        (Ins { at, len, rank }, Del { at: cut, len: gone }) => vec![Ins {
            at: shift_out(at, cut, gone),
            len,
            rank,
        }],
        (
            Del { at, len },
            Ins {
                at: put,
                len: grown,
                ..
            },
        ) => {
            if put <= at {
                vec![Del {
                    at: at + grown,
                    len,
                }]
            } else if put >= at + len {
                vec![Del { at, len }]
            } else {
                vec![
                    Del { at, len: put - at },
                    Del {
                        at: at + grown,
                        len: len - (put - at),
                    },
                ]
            }
        }
        (Del { at, len }, Del { at: cut, len: gone }) => deletion_over_deletion(at, len, cut, gone),
    }
}

/// Deletion AT..AT+LEN after CUT..CUT+GONE was deleted: what is left of it.
fn deletion_over_deletion(at: usize, len: usize, cut: usize, gone: usize) -> Vec<Change> {
    if at + len <= cut {
        vec![Change::Del { at, len }]
    } else if at >= cut + gone {
        vec![Change::Del { at: at - gone, len }]
    } else {
        let overlap = (at + len).min(cut + gone) - at.max(cut);
        let left = len - overlap;
        if left == 0 {
            vec![]
        } else {
            vec![Change::Del {
                at: at.min(cut),
                len: left,
            }]
        }
    }
}

fn first(a: Change, b: Change, ours: bool) -> bool {
    match (a, b) {
        (Change::Ins { rank: ra, .. }, Change::Ins { rank: rb, .. }) => {
            ra < rb || (ra == rb && ours)
        }
        _ => ours,
    }
}

/// Sequence A transformed over sequence B, and B over A (OURS says A is the
/// transaction's side, which wins rank ties).
#[must_use]
pub fn transform(a: &[Change], b: &[Change], ours: bool) -> (Vec<Change>, Vec<Change>) {
    match (a, b) {
        ([], _) | (_, []) => (a.to_vec(), b.to_vec()),
        ([x], [y]) => (
            over(*x, *y, first(*x, *y, ours)),
            over(*y, *x, first(*y, *x, !ours)),
        ),
        ([x, rest @ ..], _) if !rest.is_empty() => {
            let (x2, b1) = transform(&[*x], b, ours);
            let (rest2, b2) = transform(rest, &b1, ours);
            ([x2, rest2].concat(), b2)
        }
        (_, [y, rest @ ..]) => {
            let (a1, y2) = transform(a, &[*y], ours);
            let (a2, rest2) = transform(&a1, rest, ours);
            (a2, [y2, rest2].concat())
        }
    }
}

/// Where POS goes over CONCURRENT: a left-biased position stays before an
/// insertion at it, a right-biased one moves past.
#[must_use]
pub fn map_pos(pos: usize, bias: Bias, concurrent: &[Change]) -> usize {
    concurrent.iter().fold(pos, |p, c| match *c {
        Change::Ins { at, len, .. } if at < p || (at == p && bias == Bias::Right) => p + len,
        Change::Del { at, len } => shift_out(p, at, len),
        Change::Ins { .. } => p,
    })
}

/// P after AT..AT+LEN is deleted: inside it goes to AT.
fn shift_out(p: usize, at: usize, len: usize) -> usize {
    if p >= at + len { p - len } else { p.min(at) }
}

/// RANGE over CONCURRENT, as pieces: each (offset into the original range,
/// the piece's range now). Inserts strictly inside split it (rule 1), and
/// deleted text leaves it.
#[must_use]
pub fn map_range(range: Range<usize>, concurrent: &[Change]) -> Vec<(usize, Range<usize>)> {
    let mut pieces = vec![(0, range)];
    for c in concurrent {
        pieces = pieces
            .into_iter()
            .flat_map(|(off, r)| split_piece(off, r, *c))
            .collect();
    }
    pieces
}

fn split_piece(off: usize, r: Range<usize>, c: Change) -> Vec<(usize, Range<usize>)> {
    match c {
        Change::Ins { at, len, .. } if at > r.start && at < r.end => {
            vec![
                (off, r.start..at),
                (off + (at - r.start), at + len..r.end + len),
            ]
        }
        Change::Ins { at, len, .. } if at <= r.start => vec![(off, r.start + len..r.end + len)],
        Change::Ins { .. } => vec![(off, r)],
        Change::Del { at, len } => {
            let end = at + len;
            if r.is_empty() {
                let p = shift_out(r.start, at, len);
                return vec![(off, p..p)];
            }
            let mut out = Vec::new();
            if r.start < at {
                out.push((off, r.start..r.end.min(at)));
            }
            if r.end > end {
                let from = r.start.max(end);
                out.push((off + (from - r.start), from - len..r.end - len));
            }
            out
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_delete_splits_around_concurrent_typing() {
        let ours = [Change::Del { at: 2, len: 6 }];
        let theirs = [Change::Ins {
            at: 4,
            len: 3,
            rank: 5,
        }];
        let (got, _) = transform(&ours, &theirs, true);
        assert_eq!(
            got,
            vec![
                Change::Del { at: 2, len: 2 },
                Change::Del { at: 2 + 3, len: 4 }
            ]
        );
    }

    #[test]
    fn inserts_at_one_place_go_in_rank_order() {
        let ours = [Change::Ins {
            at: 4,
            len: 2,
            rank: 1,
        }];
        let theirs = [Change::Ins {
            at: 4,
            len: 1,
            rank: 2,
        }];
        let (got, rest) = transform(&ours, &theirs, true);
        assert_eq!(
            got,
            vec![Change::Ins {
                at: 4,
                len: 2,
                rank: 1
            }]
        );
        assert_eq!(
            rest,
            vec![Change::Ins {
                at: 6,
                len: 1,
                rank: 2
            }]
        );
        let (late, _) = transform(
            &[Change::Ins {
                at: 4,
                len: 2,
                rank: 3,
            }],
            &theirs,
            true,
        );
        assert_eq!(
            late,
            vec![Change::Ins {
                at: 5,
                len: 2,
                rank: 3
            }]
        );
    }

    #[test]
    fn positions_and_ranges_follow_bias_and_rule_one() {
        let c = [
            Change::Ins {
                at: 5,
                len: 2,
                rank: 0,
            },
            Change::Del { at: 0, len: 1 },
        ];
        assert_eq!(map_pos(5, Bias::Left, &c), 4);
        assert_eq!(map_pos(5, Bias::Right, &c), 6);
        assert_eq!(map_range(3..8, &c), vec![(0, 2..4), (2, 6..9)]);
        assert_eq!(
            map_range(3..8, &[Change::Del { at: 2, len: 3 }]),
            vec![(2, 2..5)]
        );
        assert_eq!(
            map_range(0..8, &[Change::Del { at: 2, len: 3 }]),
            vec![(0, 0..2), (5, 2..5)]
        );
    }
}
