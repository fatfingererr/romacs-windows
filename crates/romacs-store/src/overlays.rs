//! Overlays' geometry: two anchors each, in their own anchor tree, with
//! GNU's front and rear advance, evaporation and creation order. Plists stay
//! with the VM in step 1; the VM lowers `evaporate` (through `category`
//! too) and `invisible` into typed fields here.
//!
//! Queries scan the overlays: O(o) per call. GNU's itree answers in
//! O(log o + k); an interval index over the anchor tree is the open item
//! for buffers with many overlays (`crates/romacs-store/AGENTS.md`).

use crate::anchors::{AnchorId, Anchors, Bias};
use crate::props::InvisibleKey;
use rustc_hash::{FxHashMap, FxHashSet};
use std::ops::Range;

/// An overlay's identity: its maker and serial, as an anchor's.
pub type OverlayId = AnchorId;

/// One overlay's geometry and the typed fields the store reads.
#[derive(Clone, Debug)]
pub struct Overlay {
    pub front_advance: bool,
    pub rear_advance: bool,
    /// When it last entered the buffer: GNU orders equal starts by this.
    pub inserted: u64,
    /// Whether `overlay-get` gives a non-nil `evaporate`.
    pub evaporate: bool,
    /// `invisible`, lowered; the core's other display fields come in step 2.
    pub invisible: Option<InvisibleKey>,
}

fn ends(id: OverlayId) -> (AnchorId, AnchorId) {
    let serial = id.serial.wrapping_mul(2);
    (
        AnchorId {
            origin: id.origin,
            serial,
        },
        AnchorId {
            origin: id.origin,
            serial: serial | 1,
        },
    )
}

fn owner(end: AnchorId) -> OverlayId {
    AnchorId {
        origin: end.origin,
        serial: end.serial / 2,
    }
}

/// The overlays of one buffer.
#[derive(Clone, Default)]
pub struct Overlays {
    anchors: Anchors,
    table: FxHashMap<OverlayId, Overlay>,
    /// Those that advance at the front and not the rear: the only ones an
    /// insertion can turn over, so the only ones it checks.
    front_only: FxHashSet<OverlayId>,
    inserted: u64,
}

impl Overlays {
    /// How many there are.
    #[must_use]
    pub fn len(&self) -> usize {
        self.table.len()
    }

    /// Whether there are none.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.table.is_empty()
    }

    /// ID's overlay.
    #[must_use]
    pub fn get(&self, id: OverlayId) -> Option<&Overlay> {
        self.table.get(&id)
    }

    /// ID's start and end.
    #[must_use]
    pub fn range(&self, id: OverlayId) -> Option<Range<usize>> {
        let (s, e) = ends(id);
        Some(self.anchors.resolve(s)?..self.anchors.resolve(e)?)
    }

    /// Make ID over RANGE (ends ordered by the caller).
    pub fn make(
        &mut self,
        id: OverlayId,
        range: Range<usize>,
        front_advance: bool,
        rear_advance: bool,
    ) {
        self.inserted += 1;
        let overlay = Overlay {
            front_advance,
            rear_advance,
            inserted: self.inserted,
            evaporate: false,
            invisible: None,
        };
        self.table.insert(id, overlay);
        if front_advance && !rear_advance {
            self.front_only.insert(id);
        }
        self.place(id, range);
    }

    fn place(&mut self, id: OverlayId, range: Range<usize>) {
        let Some(o) = self.table.get(&id) else { return };
        let (s, e) = ends(id);
        let front = if o.front_advance {
            Bias::Right
        } else {
            Bias::Left
        };
        let rear = if o.rear_advance {
            Bias::Right
        } else {
            Bias::Left
        };
        self.anchors.create(s, range.start, front);
        self.anchors.create(e, range.end.max(range.start), rear);
    }

    /// Move ID to RANGE; false when it is unknown.
    pub fn move_to(&mut self, id: OverlayId, range: Range<usize>) -> bool {
        if !self.table.contains_key(&id) {
            return false;
        }
        self.place(id, range);
        true
    }

    /// Drop ID; its record.
    pub fn delete(&mut self, id: OverlayId) -> Option<Overlay> {
        let (s, e) = ends(id);
        self.anchors.remove(s);
        self.anchors.remove(e);
        self.front_only.remove(&id);
        self.table.remove(&id)
    }

    /// ID's record, to set its typed fields.
    pub fn get_mut(&mut self, id: OverlayId) -> Option<&mut Overlay> {
        self.table.get_mut(&id)
    }

    /// Delete ID when it is empty and evaporates (GNU does at once, on
    /// `overlay-put` and `move-overlay` as after a deletion); whether it went.
    pub fn evaporate_if_empty(&mut self, id: OverlayId) -> bool {
        let empty = self.range(id).is_some_and(|r| r.is_empty());
        let evaporates = self.get(id).is_some_and(|o| o.evaporate);
        empty && evaporates && self.delete(id).is_some()
    }

    /// LEN bytes inserted at POS. An empty overlay there that advances at
    /// its front but not its rear stays empty at POS (GNU's
    /// `itree_insert_gap`). `BEFORE_MARKERS` moves every end at POS. Only
    /// the front-only overlays are checked, not every end at POS.
    pub fn insert(&mut self, pos: usize, len: usize, before_markers: bool) {
        let at: Vec<OverlayId> = self
            .front_only
            .iter()
            .copied()
            .filter(|&id| {
                self.range(id)
                    .is_some_and(|r| r.start == pos && r.end == pos)
            })
            .collect();
        self.anchors.insert(pos, len, before_markers);
        for id in at {
            let (s, e) = ends(id);
            if let (Some(start), Some(end)) = (self.anchors.resolve(s), self.anchors.resolve(e))
                && start > end
                && let Some(bias) = self.anchors.bias(s)
            {
                self.anchors.set(s, end, bias);
            }
        }
    }

    /// A..B deleted; the overlays it emptied that evaporate are deleted and
    /// returned, for the VM to detach.
    pub fn delete_text(&mut self, a: usize, b: usize) -> Vec<OverlayId> {
        self.anchors.delete(a, b);
        let mut gone = Vec::new();
        for (end, _, _) in self.anchors.between(a, a) {
            let id = owner(end);
            if self.evaporate_if_empty(id) {
                gone.push(id);
            }
        }
        gone
    }

    /// Every overlay with its range, in creation order of equal starts.
    #[must_use]
    pub fn all(&self) -> Vec<(OverlayId, Range<usize>)> {
        let mut out: Vec<_> = self
            .table
            .keys()
            .filter_map(|&id| Some((id, self.range(id)?)))
            .collect();
        out.sort_by_key(|(id, r)| (r.start, self.table.get(id).map_or(0, |o| o.inserted)));
        out
    }

    /// GNU's `overlays-in`: overlapping BEG..END, or empty at BEG, or at
    /// END when END is the accessible end ZV.
    #[must_use]
    pub fn overlays_in(&self, beg: usize, end: usize, zv: usize) -> Vec<OverlayId> {
        self.all()
            .into_iter()
            .filter(|(_, r)| {
                (r.start < end && r.end > beg)
                    || (r.is_empty()
                        && (r.start == beg
                            || (beg < r.start && r.start < end)
                            || (r.start == end && end == zv)))
            })
            .map(|(id, _)| id)
            .collect()
    }

    /// GNU's `overlays-at`: the overlays holding the character at POS.
    #[must_use]
    pub fn overlays_at(&self, pos: usize) -> Vec<OverlayId> {
        self.all()
            .into_iter()
            .filter(|(_, r)| r.start <= pos && pos < r.end)
            .map(|(id, _)| id)
            .collect()
    }

    /// The first overlay start or end after POS, else LIMIT.
    #[must_use]
    pub fn next_change(&self, pos: usize, limit: usize) -> usize {
        self.all()
            .iter()
            .flat_map(|(_, r)| [r.start, r.end])
            .filter(|&p| p > pos)
            .min()
            .unwrap_or(limit)
            .min(limit)
    }

    /// The last overlay start or end before POS, else LIMIT.
    #[must_use]
    pub fn previous_change(&self, pos: usize, limit: usize) -> usize {
        self.all()
            .iter()
            .flat_map(|(_, r)| [r.start, r.end])
            .filter(|&p| p < pos)
            .max()
            .unwrap_or(limit)
            .max(limit)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(serial: u32) -> OverlayId {
        AnchorId { origin: 0, serial }
    }

    #[test]
    fn front_and_rear_advance() {
        let mut o = Overlays::default();
        o.make(id(1), 2..5, false, false);
        o.make(id(2), 2..5, true, true);
        o.insert(2, 1, false);
        o.insert(6, 1, false);
        assert_eq!(o.range(id(1)), Some(2..6));
        assert_eq!(o.range(id(2)), Some(3..7));
    }

    #[test]
    fn an_empty_front_advance_overlay_stays_empty() {
        let mut o = Overlays::default();
        o.make(id(1), 3..3, true, false);
        o.insert(3, 2, false);
        assert_eq!(o.range(id(1)), Some(3..3));
    }

    #[test]
    fn evaporation_and_queries() {
        let mut o = Overlays::default();
        o.make(id(1), 2..4, false, false);
        o.make(id(2), 6..6, false, false);
        if let Some(rec) = o.get_mut(id(1)) {
            rec.evaporate = true;
        }
        assert_eq!(o.overlays_in(0, 10, 10), vec![id(1), id(2)]);
        assert_eq!(o.overlays_at(3), vec![id(1)]);
        assert_eq!(o.next_change(2, 100), 4);
        assert_eq!(o.previous_change(6, 0), 4);
        let gone = o.delete_text(1, 5);
        assert_eq!(gone, vec![id(1)]);
        assert_eq!(o.len(), 1);
        assert_eq!(o.range(id(2)), Some(2..2));
    }
}
