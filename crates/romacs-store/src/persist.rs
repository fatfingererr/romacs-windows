//! Shared storage for the anchor registry, so a snapshot does not copy it:
//! a vector of chunks (a clone copies a pointer per 64 entries, a write
//! one chunk) and a hash trie (a clone is O(1), a write copies one path of
//! 32-wide nodes). The vector is flat because a trie's levels cost a
//! `make_mut` each on every tree write: 1.6x the markers row.

use std::hash::{BuildHasher, Hash};
use std::sync::Arc;

const BITS: u32 = 5;
const WIDTH: usize = 1 << BITS;
const MASK: usize = WIDTH - 1;

const CHUNK: usize = 64;

/// A vector of 64-entry chunks, each shared until written: a clone copies
/// one pointer per chunk, and a write copies one chunk.
#[derive(Clone)]
pub(crate) struct PVec<T> {
    chunks: Vec<Arc<Vec<T>>>,
    len: usize,
}

impl<T> Default for PVec<T> {
    fn default() -> Self {
        Self {
            chunks: Vec::new(),
            len: 0,
        }
    }
}

impl<T: Clone> PVec<T> {
    pub(crate) fn len(&self) -> usize {
        self.len
    }

    pub(crate) fn get(&self, i: usize) -> &T {
        &self.chunks[i / CHUNK][i % CHUNK]
    }

    pub(crate) fn get_mut(&mut self, i: usize) -> &mut T {
        &mut Arc::make_mut(&mut self.chunks[i / CHUNK])[i % CHUNK]
    }

    pub(crate) fn push(&mut self, x: T) {
        if self.len.is_multiple_of(CHUNK) {
            self.chunks.push(Arc::new(Vec::with_capacity(CHUNK)));
        }
        if let Some(last) = self.chunks.last_mut() {
            Arc::make_mut(last).push(x);
        }
        self.len += 1;
    }

    /// How many of this vector's chunks are not shared with OTHER's.
    #[cfg(test)]
    pub(crate) fn unshared(&self, other: &Self) -> usize {
        self.chunks
            .iter()
            .enumerate()
            .filter(|(i, c)| !other.chunks.get(*i).is_some_and(|o| Arc::ptr_eq(c, o)))
            .count()
    }
}

/// An inner node's children, by the next five bits of the hash.
type Kids<K, V> = Box<[Option<Arc<MNode<K, V>>>; WIDTH]>;

enum MNode<K, V> {
    Leaf(Vec<(u64, K, V)>),
    Inner(Kids<K, V>),
}

impl<K: Clone, V: Clone> Clone for MNode<K, V> {
    fn clone(&self) -> Self {
        match self {
            MNode::Leaf(items) => MNode::Leaf(items.clone()),
            MNode::Inner(kids) => MNode::Inner(kids.clone()),
        }
    }
}

/// Entries a leaf holds before it splits (unless the hash is used up).
const LEAF: usize = 8;

/// A hash trie of 32-wide nodes, copied by path on write.
pub(crate) struct PMap<K, V> {
    root: Arc<MNode<K, V>>,
    len: usize,
}

impl<K, V> Clone for PMap<K, V> {
    fn clone(&self) -> Self {
        Self {
            root: Arc::clone(&self.root),
            len: self.len,
        }
    }
}

impl<K, V> Default for PMap<K, V> {
    fn default() -> Self {
        Self {
            root: Arc::new(MNode::Leaf(Vec::new())),
            len: 0,
        }
    }
}

fn hash(k: &impl Hash) -> u64 {
    let h = rustc_hash::FxBuildHasher
        .hash_one(k)
        .wrapping_mul(0x9E37_79B9_7F4A_7C15);
    h ^ (h >> 29)
}

fn slot(h: u64, shift: u32) -> usize {
    usize::try_from(h >> shift).unwrap_or(0) & MASK
}

impl<K: Clone + Eq + Hash, V: Clone> PMap<K, V> {
    pub(crate) fn len(&self) -> usize {
        self.len
    }

    pub(crate) fn get(&self, k: &K) -> Option<&V> {
        let (h, mut node, mut shift) = (hash(k), &*self.root, 0);
        loop {
            match node {
                MNode::Inner(kids) => {
                    node = kids[slot(h, shift)].as_deref()?;
                    shift += BITS;
                }
                MNode::Leaf(items) => {
                    return items
                        .iter()
                        .find(|(eh, ek, _)| *eh == h && ek == k)
                        .map(|e| &e.2);
                }
            }
        }
    }

    /// Set K to V; the old value, if any.
    pub(crate) fn insert(&mut self, k: K, v: V) -> Option<V> {
        let old = put(&mut self.root, hash(&k), 0, k, v);
        if old.is_none() {
            self.len += 1;
        }
        old
    }

    pub(crate) fn remove(&mut self, k: &K) -> Option<V> {
        let (h, mut node, mut shift) = (hash(k), &mut self.root, 0);
        let old = loop {
            match Arc::make_mut(node) {
                MNode::Inner(kids) => {
                    node = kids[slot(h, shift)].as_mut()?;
                    shift += BITS;
                }
                MNode::Leaf(items) => {
                    let i = items.iter().position(|(eh, ek, _)| *eh == h && ek == k)?;
                    break items.swap_remove(i).2;
                }
            }
        };
        self.len -= 1;
        Some(old)
    }
}

fn put<K: Clone + Eq, V: Clone>(
    node: &mut Arc<MNode<K, V>>,
    h: u64,
    shift: u32,
    k: K,
    v: V,
) -> Option<V> {
    let node = Arc::make_mut(node);
    if let MNode::Leaf(items) = node {
        if let Some(e) = items.iter_mut().find(|(eh, ek, _)| *eh == h && *ek == k) {
            return Some(std::mem::replace(&mut e.2, v));
        }
        if items.len() < LEAF || shift + BITS >= u64::BITS {
            items.push((h, k, v));
            return None;
        }
        let mut kids: Kids<K, V> = Box::new(std::array::from_fn(|_| None));
        for (eh, ek, ev) in items.drain(..) {
            let kid =
                kids[slot(eh, shift)].get_or_insert_with(|| Arc::new(MNode::Leaf(Vec::new())));
            put(kid, eh, shift + BITS, ek, ev);
        }
        *node = MNode::Inner(kids);
    }
    match node {
        MNode::Inner(kids) => {
            let kid = kids[slot(h, shift)].get_or_insert_with(|| Arc::new(MNode::Leaf(Vec::new())));
            put(kid, h, shift + BITS, k, v)
        }
        MNode::Leaf(_) => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_vector_grows_and_shares_untouched_nodes() {
        let mut v = PVec::default();
        for i in 0..5_000 {
            v.push(i);
        }
        assert_eq!((v.len(), *v.get(0), *v.get(4_999)), (5_000, 0, 4_999));
        let snap = v.clone();
        *v.get_mut(1_234) = 7;
        assert_eq!((*v.get(1_234), *snap.get(1_234)), (7, 1_234));
        assert_eq!(v.unshared(&snap), 1);
    }

    #[test]
    fn a_map_splits_its_leaves_and_keeps_every_key() {
        let mut m = PMap::default();
        for i in 0..10_000_u32 {
            assert_eq!(m.insert(i, i * 2), None);
        }
        let snap = m.clone();
        assert_eq!(m.insert(5, 0), Some(10));
        assert_eq!(m.remove(&6), Some(12));
        assert_eq!(
            (m.len(), m.get(&5), m.get(&6), m.get(&9_999)),
            (9_999, Some(&0), None, Some(&19_998))
        );
        assert_eq!(
            (snap.len(), snap.get(&5), snap.get(&6)),
            (10_000, Some(&10), Some(&12))
        );
    }
}
