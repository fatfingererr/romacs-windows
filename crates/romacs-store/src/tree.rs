//! A persistent treap of items that each cover a length of text.
//!
//! Nodes are shared through `Arc`: cloning a tree is O(1), and a write
//! copies only the nodes on its path (`Arc::make_mut`), so a snapshot taken
//! before the write keeps its own. Nothing a reader does mutates a node.

#[cfg(test)]
use crate::live::Seen;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

/// An item of a [`Tree`]: it covers `len()` bytes, never zero, and can be
/// cut in two inside that length.
pub(crate) trait Item: Clone {
    fn len(&self) -> usize;
    /// The item cut at AT, 0 < AT < `len()`: the part before and after.
    fn split(&self, at: usize) -> (Self, Self);
    /// Add BY to the item's length.
    fn grow(&mut self, by: usize);
}

#[derive(Clone)]
struct Node<T> {
    item: T,
    prio: u32,
    total: usize,
    count: usize,
    left: Link<T>,
    right: Link<T>,
}

type Link<T> = Option<Arc<Node<T>>>;

fn total<T>(link: Option<&Arc<Node<T>>>) -> usize {
    link.map_or(0, |n| n.total)
}

fn count<T>(link: Option<&Arc<Node<T>>>) -> usize {
    link.map_or(0, |n| n.count)
}

impl<T: Item> Node<T> {
    fn fix(&mut self) {
        self.total = total(self.left.as_ref()) + self.item.len() + total(self.right.as_ref());
        self.count = count(self.left.as_ref()) + 1 + count(self.right.as_ref());
    }
}

fn single<T: Item>(item: T, prio: u32) -> Arc<Node<T>> {
    let total = item.len();
    Arc::new(Node {
        item,
        prio,
        total,
        count: 1,
        left: None,
        right: None,
    })
}

fn merge<T: Item>(a: Link<T>, b: Link<T>) -> Link<T> {
    match (a, b) {
        (None, b) => b,
        (a, None) => a,
        (Some(mut a), Some(mut b)) => {
            if a.prio >= b.prio {
                let n = Arc::make_mut(&mut a);
                n.right = merge(n.right.take(), Some(b));
                n.fix();
                Some(a)
            } else {
                let n = Arc::make_mut(&mut b);
                n.left = merge(Some(a), n.left.take());
                n.fix();
                Some(b)
            }
        }
    }
}

/// The process's priority stream. Every node takes the next one, whatever
/// tree it is made for: a per-tree seed gave each fresh one-run tree the
/// same first priority, and appending those built a spine.
static NEXT_PRIO: AtomicU32 = AtomicU32::new(1);

/// A treap priority: a well-mixed hash of the next number in the stream.
fn next_prio() -> u32 {
    let n = NEXT_PRIO.fetch_add(0x9E37_79B9, Ordering::Relaxed);
    let mut x = n ^ 0x85EB_CA6B;
    x ^= x >> 16;
    x = x.wrapping_mul(0x7FEB_352D);
    x ^ (x >> 15)
}

fn split<T: Item>(link: Link<T>, at: usize) -> (Link<T>, Link<T>) {
    let Some(mut node) = link else {
        return (None, None);
    };
    let n = Arc::make_mut(&mut node);
    let before = total(n.left.as_ref());
    let len = n.item.len();
    if at <= before {
        let (a, b) = split(n.left.take(), at);
        n.left = b;
        n.fix();
        (a, Some(node))
    } else if at >= before + len {
        let (a, b) = split(n.right.take(), at - before - len);
        n.right = a;
        n.fix();
        (Some(node), b)
    } else {
        let (x, y) = n.item.split(at - before);
        let (left, right) = (n.left.take(), n.right.take());
        let low = merge(left, Some(single(x, n.prio)));
        (low, merge(Some(single(y, next_prio())), right))
    }
}

/// Add BY to the item holding offset AT (its end included when it is last).
fn grow<T: Item>(link: &mut Link<T>, at: usize, by: usize) {
    let Some(node) = link else { return };
    let n = Arc::make_mut(node);
    let before = total(n.left.as_ref());
    if at < before {
        grow(&mut n.left, at, by);
    } else if at < before + n.item.len() || n.right.is_none() {
        n.item.grow(by);
    } else {
        grow(&mut n.right, at - before - n.item.len(), by);
    }
    n.fix();
}

#[cfg(test)]
fn walk_new<T>(link: Option<&Arc<Node<T>>>, seen: &mut Seen, f: &mut impl FnMut(&T)) {
    let Some(n) = link else { return };
    if seen.first(Arc::as_ptr(n)) {
        walk_new(n.left.as_ref(), seen, f);
        f(&n.item);
        walk_new(n.right.as_ref(), seen, f);
    }
}

/// A persistent sequence of items, addressed by offset.
#[derive(Clone)]
pub(crate) struct Tree<T> {
    root: Link<T>,
}

impl<T: Item> Default for Tree<T> {
    fn default() -> Self {
        Self { root: None }
    }
}

impl<T: Item> Tree<T> {
    /// Calls F on the items of the nodes SEEN has not met, in order,
    /// skipping a subtree whose root it has: one shared whole with a
    /// version walked before.
    #[cfg(test)]
    pub(crate) fn walk_new(&self, seen: &mut Seen, f: &mut impl FnMut(&T)) {
        walk_new(self.root.as_ref(), seen, f);
    }

    /// A tree of ITEMS, in order.
    #[cfg(test)]
    pub(crate) fn from_items(items: impl IntoIterator<Item = T>) -> Self {
        let mut tree = Self::default();
        for item in items {
            tree.push(item);
        }
        tree
    }

    pub(crate) fn len(&self) -> usize {
        total(self.root.as_ref())
    }

    /// The longest path from the root, in nodes.
    #[cfg(test)]
    pub(crate) fn depth(&self) -> usize {
        fn depth<T>(link: Option<&Arc<Node<T>>>) -> usize {
            link.map_or(0, |n| {
                1 + depth(n.left.as_ref()).max(depth(n.right.as_ref()))
            })
        }
        depth(self.root.as_ref())
    }

    pub(crate) fn count(&self) -> usize {
        count(self.root.as_ref())
    }

    /// Append ITEM.
    pub(crate) fn push(&mut self, item: T) {
        let prio = next_prio();
        self.root = merge(self.root.take(), Some(single(item, prio)));
    }

    /// The tree cut at AT: this keeps what is before AT, the result the rest.
    pub(crate) fn split_off(&mut self, at: usize) -> Self {
        let (a, b) = split(self.root.take(), at);
        self.root = a;
        Self { root: b }
    }

    /// Append OTHER after this tree.
    pub(crate) fn append(&mut self, other: Self) {
        self.root = merge(self.root.take(), other.root);
    }

    /// Add BY to the length of the item holding AT.
    pub(crate) fn grow(&mut self, at: usize, by: usize) {
        grow(&mut self.root, at, by);
    }

    /// The item holding offset AT and where it starts; at the end, the last.
    pub(crate) fn seek(&self, at: usize) -> Option<(&T, usize)> {
        let mut link = &self.root;
        let mut base = 0;
        while let Some(n) = link {
            let start = base + total(n.left.as_ref());
            if at < start {
                link = &n.left;
            } else if at < start + n.item.len() || (n.right.is_none() && at == start + n.item.len())
            {
                return Some((&n.item, start));
            } else {
                base = start + n.item.len();
                link = &n.right;
            }
        }
        None
    }

    /// The items from the one holding AT on, each with its start.
    pub(crate) fn iter_from(&self, at: usize) -> Iter<'_, T> {
        let mut iter = Iter { stack: Vec::new() };
        let mut link = &self.root;
        let mut base = 0;
        while let Some(n) = link {
            let start = base + total(n.left.as_ref());
            if at < start {
                iter.stack.push((n, start));
                link = &n.left;
            } else if at < start + n.item.len() {
                iter.stack.push((n, start));
                break;
            } else {
                base = start + n.item.len();
                link = &n.right;
            }
        }
        iter
    }

    /// Every item, in order.
    pub(crate) fn items(&self) -> impl Iterator<Item = &T> {
        self.iter_from(0).map(|(item, _)| item)
    }
}

/// An in-order walk from an offset.
pub(crate) struct Iter<'a, T> {
    stack: Vec<(&'a Node<T>, usize)>,
}

impl<'a, T: Item> Iterator for Iter<'a, T> {
    type Item = (&'a T, usize);

    fn next(&mut self) -> Option<Self::Item> {
        let (node, start) = self.stack.pop()?;
        let mut link = &node.right;
        let base = start + node.item.len();
        while let Some(n) = link {
            self.stack.push((n, base + total(n.left.as_ref())));
            link = &n.left;
        }
        Some((&node.item, start))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Clone, Debug, PartialEq)]
    struct Span(usize, char);
    impl Item for Span {
        fn len(&self) -> usize {
            self.0
        }
        fn split(&self, at: usize) -> (Self, Self) {
            (Span(at, self.1), Span(self.0 - at, self.1))
        }
        fn grow(&mut self, by: usize) {
            self.0 += by;
        }
    }

    fn spans(t: &Tree<Span>) -> Vec<(usize, char)> {
        t.items().map(|s| (s.0, s.1)).collect()
    }

    #[test]
    fn split_inside_an_item_cuts_it() {
        let mut t = Tree::from_items([Span(3, 'a'), Span(4, 'b'), Span(2, 'c')]);
        let rest = t.split_off(5);
        assert_eq!(spans(&t), vec![(3, 'a'), (2, 'b')]);
        assert_eq!(spans(&rest), vec![(2, 'b'), (2, 'c')]);
        t.append(rest);
        assert_eq!(t.len(), 9);
        assert_eq!(t.count(), 4);
    }

    #[test]
    fn a_clone_keeps_its_items_across_writes() {
        let mut t = Tree::from_items((0..100).map(|i| Span(i % 7 + 1, 'x')));
        let snapshot = t.clone();
        let before = spans(&t);
        t.grow(50, 10);
        let _ = t.split_off(30);
        assert_eq!(spans(&snapshot), before);
        assert_eq!(t.len(), 30);
    }

    #[test]
    fn seek_and_iterate_from_an_offset() {
        let t = Tree::from_items([Span(3, 'a'), Span(4, 'b'), Span(2, 'c')]);
        assert_eq!(t.seek(0).map(|(s, at)| (s.1, at)), Some(('a', 0)));
        assert_eq!(t.seek(3).map(|(s, at)| (s.1, at)), Some(('b', 3)));
        assert_eq!(t.seek(9).map(|(s, at)| (s.1, at)), Some(('c', 7)));
        let from: Vec<_> = t.iter_from(4).map(|(s, at)| (s.1, at)).collect();
        assert_eq!(from, vec![('b', 3), ('c', 7)]);
    }
}
