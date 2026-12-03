//! The store: each buffer's head, the core's direct edits, and Lisp turns'
//! transactions, which commit by rebasing their ops over the head's.

use crate::anchors::{AnchorId, Bias};
use crate::buffer::{Buffer, Error};
use crate::ops::{self, Change, Insert, Op, OverlayEdit, PropEdit, Rank};
use crate::props::Value;
use crate::undo::UndoEdit;
use rustc_hash::FxHashMap;

/// A buffer's identity in the store.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct BufferId(pub u64);

/// Why a commit did not apply whole.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CommitError {
    /// The store holds no such buffer.
    NoBuffer(BufferId),
    /// The head's log no longer reaches the transaction's base.
    TooOld { base: u64 },
    /// These rebased ops were refused; the others applied (no rollback).
    Refused(Vec<Error>),
}

/// The buffers.
pub struct Store<V> {
    heads: FxHashMap<BufferId, Buffer<V>>,
    origins: u32,
}

impl<V> Default for Store<V> {
    fn default() -> Self {
        Self {
            heads: FxHashMap::default(),
            origins: 0,
        }
    }
}

/// A Lisp turn's edits to one buffer: its reads see the snapshot it began
/// from plus its own edits; its ops commit together.
pub struct Txn<V> {
    id: BufferId,
    base: u64,
    rank: Rank,
    origin: u32,
    serial: u32,
    working: Buffer<V>,
    ops: Vec<Op<V>>,
}

impl<V: Value> Txn<V> {
    /// What the transaction sees.
    pub fn buffer(&self) -> &Buffer<V> {
        &self.working
    }

    /// The version it began from.
    pub fn base(&self) -> u64 {
        self.base
    }

    /// Its key's rank.
    pub fn rank(&self) -> Rank {
        self.rank
    }

    /// Its ops so far.
    pub fn ops(&self) -> &[Op<V>] {
        &self.ops
    }

    /// A new marker or overlay id, unique to this transaction.
    pub fn new_id(&mut self) -> AnchorId {
        self.serial += 1;
        AnchorId {
            origin: self.origin,
            serial: self.serial,
        }
    }

    /// Apply OP to what the transaction sees, and keep it for the commit.
    ///
    /// # Errors
    /// As [`Buffer::apply`].
    pub fn apply(&mut self, op: Op<V>) -> Result<(), Error> {
        self.working.apply(op.clone())?;
        self.ops.push(op);
        Ok(())
    }
}

impl<V: Value> Store<V> {
    /// Hold BUFFER under ID.
    pub fn insert(&mut self, id: BufferId, buffer: Buffer<V>) {
        self.heads.insert(id, buffer);
    }

    /// Drop ID's buffer and give back its head.
    pub fn remove(&mut self, id: BufferId) -> Option<Buffer<V>> {
        self.heads.remove(&id)
    }

    /// ID's head.
    #[must_use]
    pub fn head(&self, id: BufferId) -> Option<&Buffer<V>> {
        self.heads.get(&id)
    }

    /// A snapshot of ID's head: a clone, O(1).
    #[must_use]
    pub fn snapshot(&self, id: BufferId) -> Option<Buffer<V>> {
        self.heads.get(&id).cloned()
    }

    /// Apply the core's OP to ID's head, and give the new version.
    ///
    /// # Errors
    /// As [`Buffer::apply`]; `Unknown` for a missing buffer is not raised:
    /// a missing buffer answers None.
    pub fn apply(&mut self, id: BufferId, op: Op<V>) -> Option<Result<u64, Error>> {
        let head = self.heads.get_mut(&id)?;
        Some(head.apply(op).map(|()| head.version()))
    }

    /// Begin a transaction on ID for the key of RANK.
    pub fn begin(&mut self, id: BufferId, rank: Rank) -> Option<Txn<V>> {
        let working = self.heads.get(&id)?.clone();
        self.origins += 1;
        Some(Txn {
            id,
            base: working.version(),
            rank,
            origin: self.origins,
            serial: 0,
            working,
            ops: Vec::new(),
        })
    }

    /// Commit TXN as one undo group and give the head's new version.
    ///
    /// # Errors
    /// `NoBuffer`, `TooOld` (nothing applied), or `Refused` (the rest
    /// applied).
    pub fn commit(&mut self, txn: Txn<V>) -> Result<u64, CommitError> {
        let head = self
            .heads
            .get_mut(&txn.id)
            .ok_or(CommitError::NoBuffer(txn.id))?;
        if head.version() == txn.base {
            *head = txn.working;
            let _ = head.apply(Op::Undo(UndoEdit::Boundary));
            return Ok(head.version());
        }
        let concurrent = head
            .changes_since(txn.base)
            .ok_or(CommitError::TooOld { base: txn.base })?;
        let biases = |id: AnchorId| overlay_biases(head, id);
        let rebased = rebase(txn.ops, concurrent, &biases);
        let refused: Vec<Error> = rebased
            .into_iter()
            .filter_map(|op| head.apply(op).err())
            .collect();
        let _ = head.apply(Op::Undo(UndoEdit::Boundary));
        if refused.is_empty() {
            Ok(head.version())
        } else {
            Err(CommitError::Refused(refused))
        }
    }
}

/// How an overlay's ends move at an insertion there: front, rear.
fn overlay_biases<V: Value>(head: &Buffer<V>, id: AnchorId) -> (Bias, Bias) {
    let side = |advance: bool| if advance { Bias::Right } else { Bias::Left };
    head.overlays()
        .get(id)
        .map_or((Bias::Left, Bias::Right), |o| {
            (side(o.front_advance), side(o.rear_advance))
        })
}

/// OPS, made one after another from a base, rebased over CONCURRENT text
/// changes made after that base (`ops` states the rules). BIASES gives an
/// existing overlay's end biases.
pub fn rebase<V: Value>(
    ops: Vec<Op<V>>,
    mut concurrent: Vec<Change>,
    biases: &dyn Fn(AnchorId) -> (Bias, Bias),
) -> Vec<Op<V>> {
    let mut out = Vec::with_capacity(ops.len());
    for op in ops {
        if let Some(change) = op.change() {
            let (mine, theirs) = ops::transform(&[change], &concurrent, true);
            concurrent = theirs;
            out.extend(rebuilt(op, &mine));
        } else {
            out.extend(mapped(op, &concurrent, biases));
        }
    }
    out
}

fn rebuilt<V: Value>(op: Op<V>, pieces: &[Change]) -> Vec<Op<V>> {
    match op {
        Op::Insert(ins) => pieces
            .iter()
            .filter_map(|c| {
                if let Change::Ins { at, .. } = c {
                    Some(Op::Insert(Insert {
                        at: *at,
                        ..ins.clone()
                    }))
                } else {
                    None
                }
            })
            .collect(),
        _ => pieces
            .iter()
            .filter_map(|c| {
                if let Change::Del { at, len } = c {
                    Some(Op::Delete {
                        range: *at..at + len,
                    })
                } else {
                    None
                }
            })
            .collect(),
    }
}

fn mapped<V: Value>(
    op: Op<V>,
    concurrent: &[Change],
    biases: &dyn Fn(AnchorId) -> (Bias, Bias),
) -> Vec<Op<V>> {
    let pos = |p: usize, bias: Bias| ops::map_pos(p, bias, concurrent);
    match op {
        Op::Props { range, edit } => ops::map_range(range, concurrent)
            .into_iter()
            .map(|(off, r)| Op::Props {
                edit: sliced(&edit, off, r.len()),
                range: r,
            })
            .collect(),
        Op::Marker {
            id,
            at: Some((p, bias)),
        } => vec![Op::Marker {
            id,
            at: Some((pos(p, bias), bias)),
        }],
        Op::Overlay { id, edit } => vec![Op::Overlay {
            id,
            edit: mapped_overlay(id, edit, concurrent, biases),
        }],
        Op::Narrow { range } => vec![Op::Narrow {
            range: pos(range.start, Bias::Left)..pos(range.end, Bias::Right),
        }],
        Op::Point { at } => vec![Op::Point {
            at: pos(at, Bias::Left),
        }],
        other => vec![other],
    }
}

/// Overlay ID's EDIT with its positions mapped over CONCURRENT: a new
/// overlay's ends by its own advance types, a moved one's by its current.
fn mapped_overlay<V: Value>(
    id: AnchorId,
    edit: OverlayEdit<V>,
    concurrent: &[Change],
    biases: &dyn Fn(AnchorId) -> (Bias, Bias),
) -> OverlayEdit<V> {
    let pos = |p: usize, bias: Bias| ops::map_pos(p, bias, concurrent);
    match edit {
        OverlayEdit::Make {
            range,
            front_advance,
            rear_advance,
        } => {
            let side = |advance: bool| if advance { Bias::Right } else { Bias::Left };
            let range = pos(range.start, side(front_advance))..pos(range.end, side(rear_advance));
            OverlayEdit::Make {
                range,
                front_advance,
                rear_advance,
            }
        }
        OverlayEdit::Move { range } => {
            let (front, rear) = biases(id);
            OverlayEdit::Move {
                range: pos(range.start, front)..pos(range.end, rear),
            }
        }
        other => other,
    }
}

/// EDIT restricted to LEN bytes from OFF of its range.
fn sliced<V: Value>(edit: &PropEdit<V>, off: usize, len: usize) -> PropEdit<V> {
    let PropEdit::Set { runs } = edit else {
        return edit.clone();
    };
    let mut out = Vec::new();
    let mut at = 0;
    for (l, set) in runs {
        let (s, e) = (at.max(off), (at + l).min(off + len));
        if s < e {
            out.push((e - s, set.clone()));
        }
        at += l;
    }
    PropEdit::Set { runs: out }
}
