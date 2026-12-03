//! A text: one version of what every buffer sharing it sees (an indirect
//! buffer shares its base's). A clone is a snapshot (O(1)); edits are
//! [`Op`]s applied through [`Buffer::apply`],
//! which logs the op under the next version: `(text, version)` names it.

use crate::anchors::{AnchorId, Anchors, Bias};
use crate::apply::Delta;
use crate::ops::{Change, Insert, Op};
use crate::overlays::Overlays;
use crate::plist::PList;
use crate::props::{self, DefaultNonsticky, PropSet, Value};
use crate::runs::Runs;
use crate::text::{Piece, Text};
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
}

/// One Lisp buffer's place in a text: point and narrowing, plain byte
/// offsets the VM keeps and reads in place. An edit shifts the place it is
/// given; the places of the other buffers sharing the text are parked as
/// anchors ([`Buffer::park`]), as GNU keeps `pt_marker`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Place {
    pub point: usize,
    pub begv: usize,
    pub zv: usize,
}

impl Place {
    /// The whole of a text LEN bytes long, point at its start.
    #[must_use]
    pub fn whole(len: usize) -> Self {
        Self {
            point: 0,
            begv: 0,
            zv: len,
        }
    }

    /// The accessible part (narrowing), bytes.
    #[must_use]
    pub fn accessible(&self) -> Range<usize> {
        self.begv..self.zv
    }
}

/// The anchor maker that parked places use, apart from markers'.
const PARKED: u32 = u32::MAX;

/// One version of a text, shared by the buffers that show it.
#[derive(Clone)]
pub struct Buffer<V> {
    pub(crate) text: Text,
    pub(crate) props: Runs<PropSet<V>>,
    pub(crate) markers: Arc<Anchors>,
    pub(crate) overlays: Arc<Overlays>,
    pub(crate) log: PList<(u64, Op<V>)>,
    pub(crate) version: u64,
    pub(crate) modiff: u64,
    pub(crate) chars_modiff: u64,
    pub(crate) save_modiff: u64,
}

impl<V: Value> Buffer<V> {
    /// A text holding PIECE, unmodified.
    #[must_use]
    pub fn new(piece: &Piece, multibyte: bool) -> Self {
        let text = Text::new(piece, multibyte);
        let len = text.len_bytes();
        Self {
            text,
            props: Runs::new(len, PropSet::default()),
            markers: Arc::default(),
            overlays: Arc::default(),
            log: PList::default(),
            version: 0,
            modiff: 0,
            chars_modiff: 0,
            save_modiff: 0,
        }
    }

    #[must_use]
    pub fn text(&self) -> &Text {
        &self.text
    }

    /// The properties of the character at byte AT (empty past the end).
    #[must_use]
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
    #[must_use]
    pub fn next_prop_change(&self, at: usize, limit: usize) -> usize {
        self.props.next_change(at, limit)
    }

    /// GNU's `previous-property-change` over every property.
    #[must_use]
    pub fn previous_prop_change(&self, at: usize, limit: usize) -> usize {
        self.props.previous_change(at, limit)
    }

    #[must_use]
    pub fn markers(&self) -> &Anchors {
        &self.markers
    }

    #[must_use]
    pub fn overlays(&self) -> &Overlays {
        &self.overlays
    }

    /// The whole text as a place: point at its start, not narrowed.
    #[must_use]
    pub fn whole(&self) -> Place {
        Place::whole(self.text.len_bytes())
    }

    /// Narrow PLACE to RANGE (`narrow-to-region`; the whole text widens),
    /// keeping point inside it.
    ///
    /// # Errors
    /// A range outside the text or off character boundaries.
    pub fn narrow(&self, place: &mut Place, range: Range<usize>) -> Result<(), Error> {
        self.check_range(&range)?;
        place.point = place.point.clamp(range.start, range.end);
        (place.begv, place.zv) = (range.start, range.end);
        Ok(())
    }

    /// Move PLACE's point to AT, kept inside its narrowing (`goto-char`).
    ///
    /// # Errors
    /// A position outside the text or inside a character.
    pub fn goto(&self, place: &mut Place, at: usize) -> Result<(), Error> {
        self.check_pos(at)?;
        place.point = at.clamp(place.begv, place.zv);
        Ok(())
    }

    /// Park PLACE under KEY while its buffer is not current and other
    /// buffers edit the text: point, BEGV and ZV become anchors (left, left,
    /// right) that edits move. Only a text with more than one buffer parks.
    pub fn park(&mut self, key: u32, place: &Place) {
        let markers = Arc::make_mut(&mut self.markers);
        for (k, (pos, bias)) in parked(place).into_iter().enumerate() {
            markers.create(parked_id(key, k), pos, bias);
        }
    }

    /// The place parked under KEY, unparked; None when none is.
    pub fn unpark(&mut self, key: u32) -> Option<Place> {
        let markers = Arc::make_mut(&mut self.markers);
        let ids = [0, 1, 2].map(|k| parked_id(key, k));
        let [point, begv, zv] = ids.map(|id| markers.resolve(id));
        for id in ids {
            markers.remove(id);
        }
        Some(Place {
            point: point?,
            begv: begv?,
            zv: zv?,
        })
    }

    /// This version's number: one per applied op.
    #[must_use]
    pub fn version(&self) -> u64 {
        self.version
    }

    /// Whether the buffer changed since it was last marked saved.
    #[must_use]
    pub fn modified(&self) -> bool {
        self.modiff > self.save_modiff
    }

    /// Text and property changes so far (GNU's `buffer-modified-tick`).
    /// A tick, not a version: the VM may set it (`restore-buffer-modified-p`).
    #[must_use]
    pub fn modiff(&self) -> u64 {
        self.modiff
    }

    /// The tick of the last text change (`buffer-chars-modified-tick`).
    #[must_use]
    pub fn chars_modiff(&self) -> u64 {
        self.chars_modiff
    }

    /// The ops applied after version V, oldest first; None when the log no
    /// longer reaches back to V.
    #[must_use]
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

    /// Mark the buffer saved (`set-buffer-modified-p` nil).
    pub fn mark_saved(&mut self) {
        self.save_modiff = self.modiff;
    }

    /// An insertion of PIECE at PLACE's point, as GNU's `insert` makes it: the
    /// text's own runs PROPS (none: no properties), or, when INHERIT gives
    /// `text-property-default-nonsticky` (a buffer-local the VM reads), the
    /// sticky properties around point merged under them
    /// (`insert-and-inherit`).
    #[must_use]
    pub fn insert_op(
        &self,
        piece: Piece,
        props: Option<Vec<(usize, PropSet<V>)>>,
        inherit: Option<&DefaultNonsticky>,
        place: &Place,
    ) -> Op<V> {
        let at = place.point;
        let own = props.unwrap_or_else(|| vec![(piece.len(), PropSet::default())]);
        let props = match inherit {
            Some(defaults) => self.inherited(at, own, defaults),
            None => own,
        };
        Op::Insert(Insert {
            at,
            piece,
            props,
            before_markers: false,
            moves_point: true,
        })
    }

    fn inherited(
        &self,
        at: usize,
        own: Vec<(usize, PropSet<V>)>,
        defaults: &DefaultNonsticky,
    ) -> Vec<(usize, PropSet<V>)> {
        // The neighbours in the whole text: GNU inherits from text hidden by
        // the narrowing too (review S8).
        let left = if at > 0 {
            self.props_at(at - 1)
        } else {
            PropSet::default()
        };
        let right = self.props_at(at);
        // Inside a run GNU extends the interval: the text takes its set
        // whole, stickiness properties included.
        let sticky = if at > 0 && left == right {
            left
        } else {
            props::inherit(&left, &right, defaults)
        };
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

    /// AT is a boundary inside PLACE's accessible part, ends included
    /// (GNU's insertion signals `args-out-of-range` outside it).
    pub(crate) fn check_visible_pos(&self, at: usize, place: &Place) -> Result<(), Error> {
        self.check_pos(at)?;
        if (place.begv..=place.zv).contains(&at) {
            Ok(())
        } else {
            Err(Error::Position(at))
        }
    }

    /// RANGE lies on boundaries inside PLACE's accessible part (GNU's
    /// `validate_region` for deletions and `put-text-property`).
    pub(crate) fn check_visible_range(
        &self,
        range: &Range<usize>,
        place: &Place,
    ) -> Result<(), Error> {
        self.check_range(range)?;
        if place.begv <= range.start && range.end <= place.zv {
            Ok(())
        } else {
            Err(Error::Range(range.clone()))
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

    /// Apply OP through PLACE, the current buffer's (it is shifted, and
    /// bounds the edit): change this version into the next one, whose number
    /// names the op, and give what it changed. No transaction is involved.
    ///
    /// # Errors
    /// An op naming positions or ids the text does not hold, or an edit
    /// outside PLACE's narrowing; nothing changes then.
    pub fn apply(&mut self, op: Op<V>, place: &mut Place) -> Result<Delta<V>, Error> {
        let delta = self.apply_op(&op, place)?;
        self.version += 1;
        self.log.push((self.version, op));
        if self.log.len() > 2 * LOG_KEEP {
            self.log.truncate(LOG_KEEP);
        }
        Ok(delta)
    }
}

/// A parked place's anchors: point and BEGV stay before an insertion there,
/// ZV goes after it.
fn parked(place: &Place) -> [(usize, Bias); 3] {
    [
        (place.point, Bias::Left),
        (place.begv, Bias::Left),
        (place.zv, Bias::Right),
    ]
}

/// The anchor of the Kth position of the place parked under KEY.
fn parked_id(key: u32, k: usize) -> AnchorId {
    let k = u32::try_from(k).unwrap_or(0);
    AnchorId {
        origin: PARKED,
        serial: key.wrapping_mul(3).wrapping_add(k),
    }
}
