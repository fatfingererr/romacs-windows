//! A buffer: one version of everything the store holds for it. A clone is
//! a snapshot (O(1)); edits are [`Op`]s applied through [`Buffer::apply`],
//! which records undo and logs the op under the next version.

use crate::anchors::{AnchorId, Anchors};
use crate::locals::Locals;
use crate::ops::{Change, Insert, Op};
use crate::overlays::Overlays;
use crate::plist::PList;
use crate::props::{self, PropSet, Value};
use crate::runs::Runs;
use crate::text::{Piece, Text};
use crate::undo::Undo;
use std::ops::Range;
use std::sync::Arc;

/// How many ops a buffer's log keeps for `since` before it trims.
pub const LOG_KEEP: usize = 4096;

/// Why an op was refused. Nothing changed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    /// A byte position outside the text or inside a character.
    Position(usize),
    /// A range outside the text, reversed, or off character boundaries.
    Range(Range<usize>),
    /// A marker or overlay the buffer does not hold.
    Unknown(AnchorId),
    /// An undo entry outside the accessible part (GNU: "Changes to be
    /// undone are outside visible portion of buffer").
    OutsideVisible,
}

/// One version of a buffer.
#[derive(Clone)]
pub struct Buffer<V> {
    pub(crate) text: Text,
    pub(crate) props: Runs<PropSet<V>>,
    pub(crate) markers: Arc<Anchors>,
    pub(crate) overlays: Arc<Overlays<V>>,
    pub(crate) locals: Arc<Locals<V>>,
    pub(crate) undo: Undo<V>,
    pub(crate) log: PList<(u64, Op<V>)>,
    pub(crate) begv: usize,
    pub(crate) zv: usize,
    pub(crate) point: usize,
    pub(crate) version: u64,
    pub(crate) modiff: u64,
    pub(crate) save_modiff: u64,
    pub(crate) command_point: Option<usize>,
    pub(crate) modtime: Option<V>,
}

impl<V: Value> Buffer<V> {
    /// A buffer holding PIECE, point at its start, unmodified.
    #[must_use]
    pub fn new(piece: &Piece, multibyte: bool) -> Self {
        let text = Text::new(piece, multibyte);
        let len = text.len_bytes();
        Self {
            text,
            props: Runs::new(len, PropSet::default()),
            markers: Arc::default(),
            overlays: Arc::default(),
            locals: Arc::default(),
            undo: Undo::default(),
            log: PList::default(),
            begv: 0,
            zv: len,
            point: 0,
            version: 0,
            modiff: 0,
            save_modiff: 0,
            command_point: None,
            modtime: None,
        }
    }

    pub fn text(&self) -> &Text {
        &self.text
    }

    /// The properties of the character at byte AT (empty past the end).
    pub fn props_at(&self, at: usize) -> PropSet<V> {
        self.props
            .at(at)
            .map(|(p, _)| p.clone())
            .unwrap_or_default()
    }

    /// The property runs meeting RANGE.
    pub fn prop_runs(
        &self,
        range: Range<usize>,
    ) -> impl Iterator<Item = (Range<usize>, &PropSet<V>)> {
        self.props.iter(range)
    }

    /// GNU's `next-property-change` over every property.
    pub fn next_prop_change(&self, at: usize, limit: usize) -> usize {
        self.props.next_change(at, limit)
    }

    /// GNU's `previous-property-change` over every property.
    pub fn previous_prop_change(&self, at: usize, limit: usize) -> usize {
        self.props.previous_change(at, limit)
    }

    pub fn markers(&self) -> &Anchors {
        &self.markers
    }

    pub fn overlays(&self) -> &Overlays<V> {
        &self.overlays
    }

    pub fn locals(&self) -> &Locals<V> {
        &self.locals
    }

    pub fn undo(&self) -> &Undo<V> {
        &self.undo
    }

    /// Point, a byte.
    pub fn point(&self) -> usize {
        self.point
    }

    /// The accessible part (narrowing), bytes.
    pub fn accessible(&self) -> Range<usize> {
        self.begv..self.zv
    }

    /// This version's number: one per applied op.
    pub fn version(&self) -> u64 {
        self.version
    }

    /// Whether the buffer changed since it was last marked saved.
    pub fn modified(&self) -> bool {
        self.modiff > self.save_modiff
    }

    /// Text and property changes so far (GNU's `buffer-modified-tick`).
    pub fn modiff(&self) -> u64 {
        self.modiff
    }

    /// The ops applied after version V, oldest first; None when the log no
    /// longer reaches back to V.
    pub fn since(&self, v: u64) -> Option<Vec<&Op<V>>> {
        if v > self.version {
            return None;
        }
        let wanted = usize::try_from(self.version - v).ok()?;
        let ops: Vec<&Op<V>> = self.log.iter().take(wanted).map(|(_, op)| op).collect();
        (ops.len() == wanted).then(|| ops.into_iter().rev().collect())
    }

    /// The text changes after version V, oldest first.
    pub fn changes_since(&self, v: u64) -> Option<Vec<Change>> {
        Some(self.since(v)?.into_iter().filter_map(Op::change).collect())
    }

    /// Mark the buffer saved (`set-buffer-modified-p` nil), with the
    /// visited file's modification time MODTIME for undo's (t . TIME).
    pub fn mark_saved(&mut self, modtime: Option<V>) {
        self.save_modiff = self.modiff;
        self.modtime = modtime;
    }

    /// Start a command: undo records POINT (a byte) before its first
    /// change (GNU's `point_before_last_command_or_undo`).
    pub fn begin_command(&mut self) {
        self.command_point = Some(self.text.char_of_byte(self.point));
    }

    /// An insertion of PIECE at point, as GNU's `insert` makes it: the
    /// text's own runs PROPS (none: no properties), or, when INHERIT, the
    /// sticky properties around point merged under them
    /// (`insert-and-inherit`).
    pub fn insert_op(
        &self,
        piece: Piece,
        props: Option<Vec<(usize, PropSet<V>)>>,
        inherit: bool,
        rank: u64,
    ) -> Op<V> {
        let at = self.point;
        let own = props.unwrap_or_else(|| vec![(piece.len(), PropSet::default())]);
        let props = if inherit {
            self.inherited(at, own)
        } else {
            own
        };
        Op::Insert(Insert {
            at,
            piece,
            props,
            before_markers: false,
            moves_point: true,
            rank,
        })
    }

    fn inherited(&self, at: usize, own: Vec<(usize, PropSet<V>)>) -> Vec<(usize, PropSet<V>)> {
        let left = if at > self.begv {
            self.props_at(at - 1)
        } else {
            PropSet::default()
        };
        let right = if at < self.zv {
            self.props_at(at)
        } else {
            PropSet::default()
        };
        let defaults = self
            .locals
            .default_nonsticky()
            .unwrap_or_else(|| Arc::from([]));
        let sticky = props::inherit(&left, &right, &defaults);
        own.into_iter()
            .map(|(len, set)| {
                let merged = set
                    .props()
                    .iter()
                    .rev()
                    .fold(sticky.clone(), |acc, p| acc.put(p.key, &p.value, &p.typed));
                (len, merged)
            })
            .collect()
    }

    pub(crate) fn check_pos(&self, at: usize) -> Result<(), Error> {
        if at <= self.text.len_bytes() && self.text.is_boundary(at) {
            Ok(())
        } else {
            Err(Error::Position(at))
        }
    }

    pub(crate) fn check_range(&self, range: &Range<usize>) -> Result<(), Error> {
        let ok = range.start <= range.end
            && range.end <= self.text.len_bytes()
            && self.text.is_boundary(range.start)
            && self.text.is_boundary(range.end);
        if ok {
            Ok(())
        } else {
            Err(Error::Range(range.clone()))
        }
    }

    /// Apply OP: change this version into the next one.
    ///
    /// # Errors
    /// An op naming positions or ids the buffer does not hold; nothing
    /// changes then.
    pub fn apply(&mut self, op: Op<V>) -> Result<(), Error> {
        self.apply_op(&op)?;
        self.version += 1;
        self.log.push((self.version, op));
        if self.log.len() > 2 * LOG_KEEP {
            self.log.truncate(LOG_KEEP);
        }
        Ok(())
    }
}
