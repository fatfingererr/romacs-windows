//! Markers and overlay ends: byte positions that move with edits, with
//! GNU's insertion types.
//!
//! A treap ordered by (position, bias) whose subtrees carry pending offsets
//! (`lazy`, applied to descendants, not the node), so an edit costs
//! O(log m) whatever the number of anchors. Ported from
//! `crates/romacs-vm/src/anchors.rs`. Each anchor has a stable id: a
//! transaction's new markers keep theirs when the commit applies them.
//! Positions are below 4 GiB, as today's.

use rustc_hash::FxHashMap;

/// Whether text inserted at an anchor goes before it (`Right`, GNU's
/// insertion type t) or after it (`Left`, nil).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Bias {
    Left,
    Right,
}

/// An anchor's identity: who made it (0 the core, else a transaction's
/// origin) and its serial there. Plain data, so ops can carry it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct AnchorId {
    pub origin: u32,
    pub serial: u32,
}

const NIL: u32 = u32::MAX;

#[derive(Clone, Copy)]
struct Node {
    l: u32,
    r: u32,
    p: u32,
    pos: u32,
    lazy: u32,
    right: bool,
}

fn prio(i: u32) -> u32 {
    let mut x = i.wrapping_mul(0x9E37_79B9) ^ 0x85EB_CA6B;
    x ^= x >> 16;
    x = x.wrapping_mul(0x7FEB_352D);
    x ^ (x >> 15)
}

fn narrow(pos: usize) -> u32 {
    u32::try_from(pos).unwrap_or(u32::MAX - 1)
}

/// The anchors of one text.
#[derive(Clone, Default)]
pub struct Anchors {
    n: Vec<Node>,
    ids: Vec<Option<AnchorId>>,
    births: Vec<u64>,
    slots: FxHashMap<AnchorId, u32>,
    free: Vec<u32>,
    root: Option<u32>,
    born: u64,
}

impl Anchors {
    fn node(&self, t: u32) -> Node {
        self.n[t as usize]
    }

    fn key_lt(&self, t: u32, key: (u32, bool)) -> bool {
        let n = self.node(t);
        (n.pos, n.right) < key
    }

    fn apply(&mut self, t: u32, d: u32) {
        if t != NIL {
            let n = &mut self.n[t as usize];
            n.pos = n.pos.wrapping_add(d);
            n.lazy = n.lazy.wrapping_add(d);
        }
    }

    fn push(&mut self, t: u32) {
        let n = self.node(t);
        if n.lazy != 0 {
            self.apply(n.l, n.lazy);
            self.apply(n.r, n.lazy);
            self.n[t as usize].lazy = 0;
        }
    }

    fn set_parent(&mut self, child: u32, parent: u32) {
        if child != NIL {
            self.n[child as usize].p = parent;
        }
    }

    fn split(&mut self, t: u32, key: (u32, bool)) -> (u32, u32) {
        if t == NIL {
            return (NIL, NIL);
        }
        self.push(t);
        if self.key_lt(t, key) {
            let (a, b) = self.split(self.node(t).r, key);
            self.n[t as usize].r = a;
            self.set_parent(a, t);
            (t, b)
        } else {
            let (a, b) = self.split(self.node(t).l, key);
            self.n[t as usize].l = b;
            self.set_parent(b, t);
            (a, t)
        }
    }

    fn merge(&mut self, a: u32, b: u32) -> u32 {
        if a == NIL {
            return b;
        }
        if b == NIL {
            return a;
        }
        if prio(a) > prio(b) {
            self.push(a);
            let m = self.merge(self.node(a).r, b);
            self.n[a as usize].r = m;
            self.set_parent(m, a);
            a
        } else {
            self.push(b);
            let m = self.merge(a, self.node(b).l);
            self.n[b as usize].l = m;
            self.set_parent(m, b);
            b
        }
    }

    fn link_root(&mut self, t: u32) {
        self.root = (t != NIL).then_some(t);
        self.set_parent(t, NIL);
    }

    fn root(&self) -> u32 {
        self.root.unwrap_or(NIL)
    }

    fn place(&mut self, slot: u32) {
        let node = self.node(slot);
        let (before, after) = self.split(self.root(), (node.pos, node.right));
        let joined = self.merge(before, slot);
        let root = self.merge(joined, after);
        self.link_root(root);
    }

    fn push_ancestors(&mut self, i: u32) {
        let p = self.node(i).p;
        if p != NIL {
            self.push_ancestors(p);
            self.push(p);
        }
    }

    fn detach(&mut self, i: u32) {
        self.push_ancestors(i);
        self.push(i);
        let Node { l, r, p, .. } = self.node(i);
        self.set_parent(l, NIL);
        self.set_parent(r, NIL);
        let sub = self.merge(l, r);
        if p == NIL {
            self.link_root(sub);
        } else {
            if self.node(p).l == i {
                self.n[p as usize].l = sub;
            } else {
                self.n[p as usize].r = sub;
            }
            self.set_parent(sub, p);
        }
        let n = &mut self.n[i as usize];
        (n.l, n.r, n.p, n.lazy) = (NIL, NIL, NIL, 0);
    }

    /// Collapse subtree T to POS, split by bias (left-biased first).
    fn collapse(&mut self, t: u32, pos: u32) -> (u32, u32) {
        if t == NIL {
            return (NIL, NIL);
        }
        let node = self.node(t);
        let (ll, lr) = self.collapse(node.l, pos);
        let (rl, rr) = self.collapse(node.r, pos);
        let n = &mut self.n[t as usize];
        (n.l, n.r, n.p, n.lazy, n.pos) = (NIL, NIL, NIL, 0, pos);
        if node.right {
            let right = self.merge(lr, t);
            (self.merge(ll, rl), self.merge(right, rr))
        } else {
            let left = self.merge(ll, t);
            (self.merge(left, rl), self.merge(lr, rr))
        }
    }

    fn slot(&self, id: AnchorId) -> Option<u32> {
        self.slots.get(&id).copied()
    }
}

impl Anchors {
    /// How many anchors there are.
    #[must_use]
    pub fn len(&self) -> usize {
        self.slots.len()
    }

    /// Whether there are none.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.slots.is_empty()
    }

    /// Where ID is, None for an unknown id.
    #[must_use]
    pub fn resolve(&self, id: AnchorId) -> Option<usize> {
        let slot = self.slot(id)?;
        let mut pos = self.node(slot).pos;
        let mut x = self.node(slot).p;
        while x != NIL {
            pos = pos.wrapping_add(self.node(x).lazy);
            x = self.node(x).p;
        }
        usize::try_from(pos).ok()
    }

    /// ID's insertion type.
    #[must_use]
    pub fn bias(&self, id: AnchorId) -> Option<Bias> {
        let slot = self.slot(id)?;
        Some(if self.node(slot).right {
            Bias::Right
        } else {
            Bias::Left
        })
    }

    /// When ID was made relative to the others: GNU's marker chain order.
    #[must_use]
    pub fn birth(&self, id: AnchorId) -> Option<u64> {
        self.slot(id).map(|slot| self.births[slot as usize])
    }

    /// Make ID at POS, or move it there when it exists.
    pub fn create(&mut self, id: AnchorId, pos: usize, bias: Bias) {
        if self.slot(id).is_some() {
            self.set(id, pos, bias);
            return;
        }
        let node = Node {
            l: NIL,
            r: NIL,
            p: NIL,
            pos: narrow(pos),
            lazy: 0,
            right: bias == Bias::Right,
        };
        let slot = if let Some(slot) = self.free.pop() {
            self.n[slot as usize] = node;
            self.ids[slot as usize] = Some(id);
            self.births[slot as usize] = self.born;
            slot
        } else {
            self.n.push(node);
            self.ids.push(Some(id));
            self.births.push(self.born);
            narrow(self.n.len() - 1)
        };
        self.born += 1;
        self.slots.insert(id, slot);
        self.place(slot);
    }

    /// Drop ID; false when it is unknown.
    pub fn remove(&mut self, id: AnchorId) -> bool {
        let Some(slot) = self.slots.remove(&id) else {
            return false;
        };
        self.detach(slot);
        self.ids[slot as usize] = None;
        self.free.push(slot);
        true
    }

    /// Move ID to POS with BIAS; false when it is unknown.
    pub fn set(&mut self, id: AnchorId, pos: usize, bias: Bias) -> bool {
        let Some(slot) = self.slot(id) else {
            return false;
        };
        if self.resolve(id) == Some(pos) && self.bias(id) == Some(bias) {
            return true;
        }
        self.detach(slot);
        let n = &mut self.n[slot as usize];
        n.pos = narrow(pos);
        n.right = bias == Bias::Right;
        self.place(slot);
        true
    }

    /// LEN bytes inserted at POS: anchors after it move, and those at it
    /// move when right-biased or `BEFORE_MARKERS` (`insert-before-markers`).
    pub fn insert(&mut self, pos: usize, len: usize, before_markers: bool) {
        if self.root.is_none() || len == 0 {
            return;
        }
        let (a, b) = self.split(self.root(), (narrow(pos), !before_markers));
        self.apply(b, narrow(len));
        let root = self.merge(a, b);
        self.link_root(root);
    }

    /// A..B deleted: anchors inside go to A, keeping their bias order.
    pub fn delete(&mut self, a: usize, b: usize) {
        if self.root.is_none() || a >= b {
            return;
        }
        let (a, b) = (narrow(a), narrow(b));
        let (lo, rest) = self.split(self.root(), (a + 1, false));
        let (mid, hi) = self.split(rest, (b.saturating_add(1), false));
        self.apply(hi, (b - a).wrapping_neg());
        if mid == NIL {
            let root = self.merge(lo, hi);
            self.link_root(root);
            return;
        }
        let (left, right) = self.collapse(mid, a);
        let (lo1, lo2) = self.split(lo, (a, true));
        let t = self.merge(lo1, left);
        let t = self.merge(t, lo2);
        let t = self.merge(t, right);
        let root = self.merge(t, hi);
        self.link_root(root);
    }

    /// The anchors at positions A..=B, in order, with position and bias.
    #[must_use]
    pub fn between(&self, a: usize, b: usize) -> Vec<(AnchorId, usize, Bias)> {
        let mut out = Vec::new();
        self.collect(self.root(), 0, (a, b), &mut out);
        out
    }

    fn collect(
        &self,
        t: u32,
        offset: u32,
        (a, b): (usize, usize),
        out: &mut Vec<(AnchorId, usize, Bias)>,
    ) {
        if t == NIL {
            return;
        }
        let n = self.node(t);
        let pos = usize::try_from(n.pos.wrapping_add(offset)).unwrap_or(usize::MAX);
        let child = offset.wrapping_add(n.lazy);
        if pos >= a {
            self.collect(n.l, child, (a, b), out);
        }
        if (a..=b).contains(&pos)
            && let Some(id) = self.ids[t as usize]
        {
            out.push((id, pos, if n.right { Bias::Right } else { Bias::Left }));
        }
        if pos <= b {
            self.collect(n.r, child, (a, b), out);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(serial: u32) -> AnchorId {
        AnchorId { origin: 0, serial }
    }

    #[test]
    fn insertion_types_and_insert_before_markers() {
        let mut t = Anchors::default();
        t.create(id(1), 5, Bias::Left);
        t.create(id(2), 5, Bias::Right);
        t.create(id(3), 9, Bias::Left);
        t.insert(5, 3, false);
        assert_eq!(
            (t.resolve(id(1)), t.resolve(id(2)), t.resolve(id(3))),
            (Some(5), Some(8), Some(12))
        );
        t.insert(5, 1, true);
        assert_eq!((t.resolve(id(1)), t.resolve(id(2))), (Some(6), Some(9)));
    }

    #[test]
    fn deletion_collapses_and_later_insertions_split_by_bias() {
        let mut t = Anchors::default();
        t.create(id(1), 2, Bias::Right);
        t.create(id(2), 4, Bias::Left);
        t.create(id(3), 10, Bias::Left);
        t.delete(1, 6);
        assert_eq!(
            (t.resolve(id(1)), t.resolve(id(2)), t.resolve(id(3))),
            (Some(1), Some(1), Some(5))
        );
        t.insert(1, 2, false);
        assert_eq!((t.resolve(id(1)), t.resolve(id(2))), (Some(3), Some(1)));
        let at: Vec<_> = t
            .between(0, 3)
            .into_iter()
            .map(|(i, p, _)| (i.serial, p))
            .collect();
        assert_eq!(at, vec![(2, 1), (1, 3)]);
    }

    #[test]
    fn ids_survive_removal_and_reuse_of_slots() {
        let mut t = Anchors::default();
        t.create(id(1), 1, Bias::Left);
        assert!(t.remove(id(1)));
        t.create(id(2), 7, Bias::Left);
        assert_eq!(t.resolve(id(1)), None);
        assert_eq!(t.resolve(id(2)), Some(7));
        assert!(t.birth(id(2)) > Some(0));
    }
}
