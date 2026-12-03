//! A persistent treap of items that each cover a length of text.
//!
//! Nodes are shared through `Arc`: cloning a tree is O(1), and a write
//! copies only the nodes on its path (`Arc::make_mut`), so a snapshot taken
//! before the write keeps its own. Nothing a reader does mutates a node.

#[cfg(test)]
use crate::live::Seen;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

/// Monoidal summary cached at each treap node.
pub(crate) trait Summary: Copy + Default {
    fn add(self, other: Self) -> Self;
    fn len(self) -> usize;
}

impl Summary for usize {
    fn add(self, other: Self) -> Self {
        self + other
    }

    fn len(self) -> usize {
        self
    }
}

/// An item of a [`Tree`]: it covers `len()` bytes, never zero, and can be
/// cut in two inside that length.
pub(crate) trait Item: Clone {
    type Summary: Summary;

    fn summary(&self) -> Self::Summary;

    fn len(&self) -> usize {
        self.summary().len()
    }

    /// The item cut at AT, 0 < AT < `len()`: the part before and after.
    fn split(&self, at: usize) -> (Self, Self);

    /// Add BY to the item's length.
    fn grow(&mut self, by: usize);
}

#[derive(Clone)]
struct Node<T, S> {
    item: T,
    prio: u32,
    summary: S,
    count: usize,
    left: Link<T, S>,
    right: Link<T, S>,
}

type Link<T, S> = Option<Arc<Node<T, S>>>;

fn summary_of<T, S: Summary>(link: Option<&Arc<Node<T, S>>>) -> S {
    link.map_or_else(S::default, |n| n.summary)
}

fn total<T, S: Summary>(link: Option<&Arc<Node<T, S>>>) -> usize {
    summary_of(link).len()
}

fn count<T, S>(link: Option<&Arc<Node<T, S>>>) -> usize {
    link.map_or(0, |n| n.count)
}

impl<T: Item> Node<T, T::Summary> {
    fn fix(&mut self) {
        self.summary = summary_of(self.left.as_ref())
            .add(self.item.summary())
            .add(summary_of(self.right.as_ref()));
        self.count = count(self.left.as_ref()) + 1 + count(self.right.as_ref());
    }
}

fn single<T: Item>(item: T, prio: u32) -> Arc<Node<T, T::Summary>> {
    let summary = item.summary();
    Arc::new(Node {
        item,
        prio,
        summary,
        count: 1,
        left: None,
        right: None,
    })
}

fn merge<T: Item>(a: Link<T, T::Summary>, b: Link<T, T::Summary>) -> Link<T, T::Summary> {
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

fn split<T: Item>(link: Link<T, T::Summary>, at: usize) -> (Link<T, T::Summary>, Link<T, T::Summary>) {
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
fn grow<T: Item>(link: &mut Link<T, T::Summary>, at: usize, by: usize) {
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

fn pop_first<T: Item>(link: Link<T, T::Summary>) -> (Option<T>, Link<T, T::Summary>) {
    let Some(mut node) = link else {
        return (None, None);
    };
    if node.left.is_none() {
        let n = Arc::make_mut(&mut node);
        let right = n.right.take();
        return (Some(n.item.clone()), right);
    }
    let n = Arc::make_mut(&mut node);
    let (item, rest) = pop_first(n.left.take());
    n.left = rest;
    n.fix();
    (item, Some(node))
}

fn pop_last<T: Item>(link: Link<T, T::Summary>) -> (Link<T, T::Summary>, Option<T>) {
    let Some(mut node) = link else {
        return (None, None);
    };
    if node.right.is_none() {
        let n = Arc::make_mut(&mut node);
        let left = n.left.take();
        return (left, Some(n.item.clone()));
    }
    let n = Arc::make_mut(&mut node);
    let (rest, item) = pop_last(n.right.take());
    n.right = rest;
    n.fix();
    (Some(node), item)
}

struct BuildNode<T, S> {
    item: T,
    prio: u32,
    left: Link<T, S>,
}

fn finish_node<T: Item>(
    b: BuildNode<T, T::Summary>,
    right: Link<T, T::Summary>,
) -> Arc<Node<T, T::Summary>> {
    let mut node = Node {
        summary: b.item.summary(),
        item: b.item,
        prio: b.prio,
        count: 1,
        left: b.left,
        right,
    };
    node.fix();
    Arc::new(node)
}

#[cfg(test)]
fn walk_new<T, S>(link: Option<&Arc<Node<T, S>>>, seen: &mut Seen, f: &mut impl FnMut(&T)) {
    let Some(n) = link else { return };
    if seen.first(Arc::as_ptr(n)) {
        walk_new(n.left.as_ref(), seen, f);
        f(&n.item);
        walk_new(n.right.as_ref(), seen, f);
    }
}

/// A persistent sequence of items, addressed by offset or summary.
#[derive(Clone)]
pub(crate) struct Tree<T, S = usize> {
    root: Link<T, S>,
}

impl<T, S> Default for Tree<T, S> {
    fn default() -> Self {
        Self { root: None }
    }
}

impl<T: Item> Tree<T, T::Summary> {
    /// Calls F on the items of the nodes SEEN has not met, in order,
    /// skipping a subtree whose root it has: one shared whole with a
    /// version walked before.
    #[cfg(test)]
    pub(crate) fn walk_new(&self, seen: &mut Seen, f: &mut impl FnMut(&T)) {
        walk_new(self.root.as_ref(), seen, f);
    }

    /// A tree of ITEMS in order, built in O(k) via a Cartesian stack.
    pub(crate) fn from_items(items: impl IntoIterator<Item = T>) -> Self {
        let mut stack: Vec<BuildNode<T, T::Summary>> = Vec::new();
        for item in items {
            let prio = next_prio();
            let mut last: Link<T, T::Summary> = None;
            while stack.last().is_some_and(|top| top.prio < prio) {
                if let Some(top) = stack.pop() {
                    last = Some(finish_node(top, last));
                }
            }
            stack.push(BuildNode {
                item,
                prio,
                left: last,
            });
        }
        let mut root: Link<T, T::Summary> = None;
        while let Some(top) = stack.pop() {
            root = Some(finish_node(top, root));
        }
        Self { root }
    }

    pub(crate) fn summary(&self) -> T::Summary {
        summary_of(self.root.as_ref())
    }

    pub(crate) fn len(&self) -> usize {
        self.summary().len()
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.root.is_none()
    }

    /// The longest path from the root, in nodes.
    #[cfg(test)]
    pub(crate) fn depth(&self) -> usize {
        fn depth<T, S>(link: Option<&Arc<Node<T, S>>>) -> usize {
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

    /// Prepend ITEM.
    pub(crate) fn push_front(&mut self, item: T) {
        let prio = next_prio();
        self.root = merge(Some(single(item, prio)), self.root.take());
    }

    /// The first item, without mutating.
    pub(crate) fn first(&self) -> Option<&T> {
        let mut node = self.root.as_deref()?;
        while let Some(left) = node.left.as_deref() {
            node = left;
        }
        Some(&node.item)
    }

    /// The last item, without mutating.
    pub(crate) fn last(&self) -> Option<&T> {
        let mut node = self.root.as_deref()?;
        while let Some(right) = node.right.as_deref() {
            node = right;
        }
        Some(&node.item)
    }

    /// Remove and return the first item.
    pub(crate) fn pop_first(&mut self) -> Option<T> {
        let (item, rest) = pop_first(self.root.take());
        self.root = rest;
        item
    }

    /// Remove and return the last item.
    pub(crate) fn pop_last(&mut self) -> Option<T> {
        let (rest, item) = pop_last(self.root.take());
        self.root = rest;
        item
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

    /// The first item whose cumulative summary satisfies `reached` (or the
    /// last item if none), with the summary of everything before it.
    pub(crate) fn seek_by(
        &self,
        mut reached: impl FnMut(T::Summary) -> bool,
    ) -> Option<(&T, T::Summary)> {
        let mut link = &self.root;
        let mut base = T::Summary::default();
        while let Some(n) = link {
            let before = base.add(summary_of(n.left.as_ref()));
            if reached(before) {
                link = &n.left;
            } else {
                let after = before.add(n.item.summary());
                if reached(after) || n.right.is_none() {
                    return Some((&n.item, before));
                }
                base = after;
                link = &n.right;
            }
        }
        None
    }

    /// The item holding offset AT and where it starts; at the end, the last.
    pub(crate) fn seek(&self, at: usize) -> Option<(&T, usize)> {
        self.seek_by(|s| at < s.len())
            .map(|(item, before)| (item, before.len()))
    }

    /// The items from the one holding AT on, each with its start.
    pub(crate) fn iter_from(&self, at: usize) -> Iter<'_, T, T::Summary> {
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
pub(crate) struct Iter<'a, T, S> {
    stack: Vec<(&'a Node<T, S>, usize)>,
}

impl<'a, T: Item> Iterator for Iter<'a, T, T::Summary> {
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
        type Summary = usize;
        fn summary(&self) -> usize {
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

    #[test]
    fn linear_build_keeps_order_and_shallow_depth() {
        let items: Vec<_> = (0..10_000).map(|i| Span(i % 5 + 1, 'a')).collect();
        let expected: Vec<_> = items.iter().map(|s| (s.0, s.1)).collect();
        let t = Tree::from_items(items);
        assert_eq!(spans(&t), expected);
        assert!(t.depth() < 60, "depth {}", t.depth());
    }

    #[test]
    fn pop_ends_and_push_front_preserve_snapshots() {
        let mut t = Tree::from_items([Span(2, 'a'), Span(3, 'b'), Span(4, 'c')]);
        let snap = t.clone();
        assert_eq!(t.pop_first(), Some(Span(2, 'a')));
        assert_eq!(t.pop_last(), Some(Span(4, 'c')));
        t.push_front(Span(1, 'z'));
        assert_eq!(spans(&t), vec![(1, 'z'), (3, 'b')]);
        assert_eq!(spans(&snap), vec![(2, 'a'), (3, 'b'), (4, 'c')]);
    }
}
