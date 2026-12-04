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

/// An item with a cached monoidal summary (no `Clone` bound so holders of
/// [`Tree`] need not bound their value type).
pub(crate) trait Summarized {
    type Summary: Summary;
    fn summary(&self) -> Self::Summary;
}

/// A splittable, cloneable item of a [`Tree`]: it covers `summary().len()`
/// bytes, never zero, and can be cut in two inside that length.
pub(crate) trait Item: Summarized + Clone {
    /// The item cut at AT, 0 < AT < `summary().len()`: before and after.
    fn split(&self, at: usize) -> (Self, Self);
}

struct Node<T: Summarized> {
    item: T,
    prio: u32,
    summary: T::Summary,
    count: usize,
    left: Link<T>,
    right: Link<T>,
}

impl<T: Summarized + Clone> Clone for Node<T> {
    fn clone(&self) -> Self {
        Self {
            item: self.item.clone(),
            prio: self.prio,
            summary: self.summary,
            count: self.count,
            left: self.left.clone(),
            right: self.right.clone(),
        }
    }
}

type Link<T> = Option<Arc<Node<T>>>;

fn summary_of<T: Summarized>(link: Option<&Arc<Node<T>>>) -> T::Summary {
    link.map_or_else(T::Summary::default, |n| n.summary)
}

fn total<T: Summarized>(link: Option<&Arc<Node<T>>>) -> usize {
    summary_of(link).len()
}

fn count<T: Summarized>(link: Option<&Arc<Node<T>>>) -> usize {
    link.map_or(0, |n| n.count)
}

impl<T: Summarized> Node<T> {
    fn fix(&mut self) {
        self.summary = summary_of(self.left.as_ref())
            .add(self.item.summary())
            .add(summary_of(self.right.as_ref()));
        self.count = count(self.left.as_ref()) + 1 + count(self.right.as_ref());
    }
}

fn single<T: Summarized>(item: T, prio: u32) -> Arc<Node<T>> {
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
    let len = n.item.summary().len();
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

/// Mutate the item holding offset AT (its end included when it is last).
fn update_at<T: Item>(link: &mut Link<T>, at: usize, f: impl FnOnce(&mut T)) {
    let Some(node) = link else { return };
    let n = Arc::make_mut(node);
    let before = total(n.left.as_ref());
    let len = n.item.summary().len();
    if at < before {
        update_at(&mut n.left, at, f);
    } else if at < before + len || n.right.is_none() {
        f(&mut n.item);
    } else {
        update_at(&mut n.right, at - before - len, f);
    }
    n.fix();
}

/// Mutate the item holding offset AT in place only when every node on its path
/// is uniquely owned (`Arc::get_mut` succeeds) and F returns true.
fn try_update_unique<T: Item>(
    link: &mut Link<T>,
    at: usize,
    f: impl FnOnce(&mut T) -> bool,
) -> bool {
    let Some(node) = link.as_mut() else { return false };
    let Some(n) = Arc::get_mut(node) else { return false };
    let before = total(n.left.as_ref());
    let len = n.item.summary().len();
    let ok = if at < before {
        try_update_unique(&mut n.left, at, f)
    } else if at < before + len || n.right.is_none() {
        f(&mut n.item)
    } else {
        try_update_unique(&mut n.right, at - before - len, f)
    };
    if ok {
        n.fix();
    }
    ok
}

struct BuildNode<T: Summarized> {
    item: T,
    prio: u32,
    left: Link<T>,
}

fn finish_node<T: Summarized>(b: BuildNode<T>, right: Link<T>) -> Arc<Node<T>> {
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
fn walk_new<T: Summarized>(link: Option<&Arc<Node<T>>>, seen: &mut Seen, f: &mut impl FnMut(&T)) {
    let Some(n) = link else { return };
    if seen.first(Arc::as_ptr(n)) {
        walk_new(n.left.as_ref(), seen, f);
        f(&n.item);
        walk_new(n.right.as_ref(), seen, f);
    }
}

fn find_first_matching_node<'a, T: Summarized>(
    link: Option<&'a Arc<Node<T>>>,
    base: usize,
    start: usize,
    end: usize,
    summary_ok: &impl Fn(T::Summary) -> bool,
    item_ok: &impl Fn(&T) -> bool,
) -> Option<(&'a T, usize)> {
    let n = link?;
    if base + n.summary.len() <= start || base >= end || !summary_ok(n.summary) {
        return None;
    }
    let left_len = total(n.left.as_ref());
    if start < base + left_len
        && let Some(hit) = find_first_matching_node(n.left.as_ref(), base, start, end, summary_ok, item_ok)
    {
        return Some(hit);
    }
    let item_start = base + left_len;
    let item_end = item_start + n.item.summary().len();
    if item_end > start && item_start < end && item_ok(&n.item) {
        return Some((&n.item, item_start));
    }
    if item_end < end {
        find_first_matching_node(n.right.as_ref(), item_end, start, end, summary_ok, item_ok)
    } else {
        None
    }
}

fn find_last_matching_node<'a, T: Summarized>(
    link: Option<&'a Arc<Node<T>>>,
    base: usize,
    start: usize,
    end: usize,
    summary_ok: &impl Fn(T::Summary) -> bool,
    item_ok: &impl Fn(&T) -> bool,
) -> Option<(&'a T, usize)> {
    let n = link?;
    if base + n.summary.len() <= start || base >= end || !summary_ok(n.summary) {
        return None;
    }
    let item_start = base + total(n.left.as_ref());
    let item_end = item_start + n.item.summary().len();
    if item_end < end
        && let Some(hit) = find_last_matching_node(n.right.as_ref(), item_end, start, end, summary_ok, item_ok)
    {
        return Some(hit);
    }
    if item_end > start && item_start < end && item_ok(&n.item) {
        return Some((&n.item, item_start));
    }
    if start < item_start {
        find_last_matching_node(n.left.as_ref(), base, start, end, summary_ok, item_ok)
    } else {
        None
    }
}

/// A persistent sequence of items, addressed by offset or summary.
pub(crate) struct Tree<T: Summarized> {
    root: Link<T>,
}

impl<T: Summarized> Clone for Tree<T> {
    fn clone(&self) -> Self {
        Self {
            root: self.root.clone(),
        }
    }
}

impl<T: Summarized> Default for Tree<T> {
    fn default() -> Self {
        Self { root: None }
    }
}

impl<T: Item> Tree<T> {
    /// Calls F on the items of the nodes SEEN has not met, in order,
    /// skipping a subtree whose root it has.
    #[cfg(test)]
    pub(crate) fn walk_new(&self, seen: &mut Seen, f: &mut impl FnMut(&T)) {
        walk_new(self.root.as_ref(), seen, f);
    }

    /// A tree of ITEMS in order, built in O(k) via a Cartesian stack with
    /// fresh priorities for every node.
    pub(crate) fn from_items(items: impl IntoIterator<Item = T>) -> Self {
        let mut stack: Vec<BuildNode<T>> = Vec::new();
        for item in items {
            let prio = next_prio();
            let mut last: Link<T> = None;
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
        let mut root: Link<T> = None;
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

    /// The longest path from the root, in nodes.
    #[cfg(test)]
    pub(crate) fn depth(&self) -> usize {
        fn depth<T: Summarized>(link: Option<&Arc<Node<T>>>) -> usize {
            link.map_or(0, |n| {
                1 + depth(n.left.as_ref()).max(depth(n.right.as_ref()))
            })
        }
        depth(self.root.as_ref())
    }

    pub(crate) fn count(&self) -> usize {
        count(self.root.as_ref())
    }

    /// Append ITEM with a fresh priority.
    pub(crate) fn push(&mut self, item: T) {
        self.root = merge(self.root.take(), Some(single(item, next_prio())));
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

    /// Mutate the item holding offset AT and refresh its path summaries.
    pub(crate) fn update_at(&mut self, at: usize, f: impl FnOnce(&mut T)) {
        update_at(&mut self.root, at, f);
    }

    /// Mutate the item holding offset AT in place if every node on its path is
    /// uniquely owned and F returns true.
    pub(crate) fn try_update_unique(&mut self, at: usize, f: impl FnOnce(&mut T) -> bool) -> bool {
        try_update_unique(&mut self.root, at, f)
    }

    /// The first item overlapping START..END matching `item_ok`, skipping
    /// subtrees whose summary fails `summary_ok`.
    pub(crate) fn find_first_matching(
        &self,
        start: usize,
        end: usize,
        summary_ok: impl Fn(T::Summary) -> bool,
        item_ok: impl Fn(&T) -> bool,
    ) -> Option<(&T, usize)> {
        if start >= end {
            return None;
        }
        find_first_matching_node(self.root.as_ref(), 0, start, end, &summary_ok, &item_ok)
    }

    /// The last item overlapping START..END matching `item_ok`, skipping
    /// subtrees whose summary fails `summary_ok`.
    pub(crate) fn find_last_matching(
        &self,
        start: usize,
        end: usize,
        summary_ok: impl Fn(T::Summary) -> bool,
        item_ok: impl Fn(&T) -> bool,
    ) -> Option<(&T, usize)> {
        if start >= end {
            return None;
        }
        find_last_matching_node(self.root.as_ref(), 0, start, end, &summary_ok, &item_ok)
    }

    /// The first item whose cumulative summary satisfies `reached` (or the
    /// last item if none), with the summary of everything before it and the
    /// number of tree nodes visited.
    pub(crate) fn seek_by_counted(
        &self,
        mut reached: impl FnMut(T::Summary) -> bool,
    ) -> Option<(&T, T::Summary, usize)> {
        let mut link = &self.root;
        let mut base = T::Summary::default();
        let mut steps = 0usize;
        while let Some(n) = link {
            steps += 1;
            let before = base.add(summary_of(n.left.as_ref()));
            if reached(before) {
                link = &n.left;
            } else {
                let after = before.add(n.item.summary());
                if reached(after) || n.right.is_none() {
                    return Some((&n.item, before, steps));
                }
                base = after;
                link = &n.right;
            }
        }
        None
    }

    /// The first item whose cumulative summary satisfies `reached` (or the
    /// last item if none), with the summary of everything before it.
    pub(crate) fn seek_by(
        &self,
        reached: impl FnMut(T::Summary) -> bool,
    ) -> Option<(&T, T::Summary)> {
        self.seek_by_counted(reached)
            .map(|(item, before, _)| (item, before))
    }

    /// The item holding offset AT and where it starts; at the end, the last.
    pub(crate) fn seek(&self, at: usize) -> Option<(&T, usize)> {
        self.seek_by(|s| at < s.len())
            .map(|(item, before)| (item, before.len()))
    }

    /// The items from the one holding AT on, each with its start.
    pub(crate) fn iter_from(&self, at: usize) -> Iter<'_, T> {
        let mut iter = Iter::new();
        let mut link = &self.root;
        let mut base = 0;
        while let Some(n) = link {
            let start = base + total(n.left.as_ref());
            let len = n.item.summary().len();
            if at < start {
                iter.push((n, start));
                link = &n.left;
            } else if at < start + len {
                iter.push((n, start));
                break;
            } else {
                base = start + len;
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

const ITER_INLINE: usize = 48;

/// An in-order walk from an offset, stack-allocated up to depth 48.
pub(crate) struct Iter<'a, T: Summarized> {
    inline: [Option<(&'a Node<T>, usize)>; ITER_INLINE],
    inline_len: usize,
    overflow: Vec<(&'a Node<T>, usize)>,
}

impl<'a, T: Summarized> Iter<'a, T> {
    #[inline]
    fn new() -> Self {
        Self { inline: [None; ITER_INLINE], inline_len: 0, overflow: Vec::new() }
    }

    #[inline]
    fn push(&mut self, entry: (&'a Node<T>, usize)) {
        if self.overflow.is_empty() && self.inline_len < ITER_INLINE {
            self.inline[self.inline_len] = Some(entry);
            self.inline_len += 1;
        } else {
            self.overflow.push(entry);
        }
    }

    #[inline]
    fn pop(&mut self) -> Option<(&'a Node<T>, usize)> {
        if let Some(entry) = self.overflow.pop() {
            return Some(entry);
        }
        if self.inline_len > 0 {
            self.inline_len -= 1;
            return self.inline[self.inline_len].take();
        }
        None
    }
}

impl<'a, T: Summarized> Iterator for Iter<'a, T> {
    type Item = (&'a T, usize);

    fn next(&mut self) -> Option<Self::Item> {
        let (node, start) = self.pop()?;
        let mut link = &node.right;
        let base = start + node.item.summary().len();
        while let Some(n) = link {
            self.push((n, base + total(n.left.as_ref())));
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
    impl Summarized for Span {
        type Summary = usize;
        fn summary(&self) -> usize {
            self.0
        }
    }
    impl Item for Span {
        fn split(&self, at: usize) -> (Self, Self) {
            (Span(at, self.1), Span(self.0 - at, self.1))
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
        assert_eq!((t.len(), t.count()), (9, 4));
    }

    #[test]
    fn a_clone_keeps_its_items_across_writes() {
        let mut t = Tree::from_items((0..100).map(|i| Span(i % 7 + 1, 'x')));
        let snapshot = t.clone();
        let before = spans(&t);
        t.update_at(50, |s| s.0 += 10);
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
}
