//! A run-length map from byte ranges to values, on the persistent treap.
//!
//! Adjacent runs always hold different values (`==`), so a run boundary is a
//! change: `next_change` is GNU's `next-property-change` over these runs.

#[cfg(test)]
use crate::live::Seen;
use crate::tree::{Item, Summarized, Tree};
use std::ops::Range;

#[derive(Clone, Debug, PartialEq)]
struct Run<V> {
    len: usize,
    value: V,
}

impl<V> Summarized for Run<V> {
    type Summary = usize;
    fn summary(&self) -> usize {
        self.len
    }
}

impl<V: Clone> Item for Run<V> {
    fn split(&self, at: usize) -> (Self, Self) {
        (
            Run {
                len: at,
                value: self.value.clone(),
            },
            Run {
                len: self.len - at,
                value: self.value.clone(),
            },
        )
    }
}

/// Values over a length of text, in maximal runs.
#[derive(Clone)]
pub struct Runs<V> {
    tree: Tree<Run<V>>,
}

impl<V: Clone + PartialEq> Runs<V> {
    /// LEN bytes of VALUE (none when LEN is 0).
    pub fn new(len: usize, value: V) -> Self {
        let mut tree = Tree::default();
        if len > 0 {
            tree.push(Run { len, value });
        }
        Self { tree }
    }

    /// Runs from (length, value) pairs, merging equal neighbours.
    pub fn from_runs(runs: impl IntoIterator<Item = (usize, V)>) -> Self {
        let mut out = Self {
            tree: Tree::default(),
        };
        for (len, value) in runs {
            out.push(len, value);
        }
        out
    }

    fn push(&mut self, len: usize, value: V) {
        if len == 0 {
            return;
        }
        let end = self.len();
        if end > 0 && self.at(end - 1).is_some_and(|(v, _)| *v == value) {
            self.tree.update_at(end - 1, |r| r.len += len);
        } else {
            self.tree.push(Run { len, value });
        }
    }

    /// The length covered.
    #[must_use]
    pub fn len(&self) -> usize {
        self.tree.len()
    }

    /// Calls F on the values of the runs SEEN has not met.
    #[cfg(test)]
    pub(crate) fn walk_new(&self, seen: &mut Seen, f: &mut impl FnMut(&V)) {
        self.tree.walk_new(seen, &mut |run| f(&run.value));
    }

    /// Whether nothing is covered.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.tree.len() == 0
    }

    /// How many runs there are.
    #[must_use]
    pub fn count(&self) -> usize {
        self.tree.count()
    }

    /// The value at byte AT and its run, or None past the end.
    #[must_use]
    pub fn at(&self, at: usize) -> Option<(&V, Range<usize>)> {
        let (run, start) = self.tree.seek(at)?;
        (at < start + run.len).then(|| (&run.value, start..start + run.len))
    }

    /// Insert LEN bytes of VALUE at AT. They join the run before AT when it
    /// holds VALUE, else the run after.
    pub fn insert(&mut self, at: usize, len: usize, value: V) {
        if len == 0 {
            return;
        }
        if at > 0 && self.at(at - 1).is_some_and(|(v, _)| *v == value) {
            self.tree.update_at(at - 1, |r| r.len += len);
        } else if self.at(at).is_some_and(|(v, _)| *v == value) {
            self.tree.update_at(at, |r| r.len += len);
        } else {
            self.splice(at..at, Runs::new(len, value));
        }
    }

    /// Insert RUNS at AT.
    pub fn insert_runs(&mut self, at: usize, runs: Runs<V>) {
        self.splice(at..at, runs);
    }

    /// Remove RANGE and give back its runs.
    #[must_use]
    pub fn remove(&mut self, range: Range<usize>) -> Runs<V> {
        let mut mid = self.tree.split_off(range.start);
        let rest = mid.split_off(range.end - range.start);
        self.join(Runs { tree: rest });
        Runs { tree: mid }
    }

    /// Replace RANGE with RUNS (any length).
    pub fn splice(&mut self, range: Range<usize>, runs: Runs<V>) {
        let mut mid = self.tree.split_off(range.start);
        let rest = mid.split_off(range.end - range.start);
        self.join(runs);
        self.join(Runs { tree: rest });
    }

    /// Map the values over RANGE through F, given each run's range clipped
    /// to RANGE, merging runs that become equal.
    pub fn map(&mut self, range: Range<usize>, mut f: impl FnMut(Range<usize>, &V) -> V) {
        let mut mid = self.tree.split_off(range.start);
        let rest = mid.split_off(range.end - range.start);
        let mut at = range.start;
        let mapped = Runs::from_runs(mid.items().map(|run| {
            at += run.len;
            (run.len, f(at - run.len..at, &run.value))
        }));
        self.join(mapped);
        self.join(Runs { tree: rest });
    }

    /// Append OTHER, merging the runs that meet when they are equal.
    pub fn join(&mut self, mut other: Runs<V>) {
        let (end, first) = (self.len(), other.at(0).map(|(v, r)| (v.clone(), r.end)));
        let last = end
            .checked_sub(1)
            .and_then(|at| self.at(at))
            .map(|(v, r)| (v.clone(), r.start));
        if let (Some((a, start)), Some((b, first_end))) = (last, first)
            && a == b
        {
            let _ = self.tree.split_off(start);
            let tail = other.tree.split_off(first_end);
            self.tree.push(Run {
                len: end - start + first_end,
                value: a,
            });
            self.tree.append(tail);
            return;
        }
        self.tree.append(other.tree);
    }

    /// The runs meeting RANGE, clipped to it, each with its range.
    pub fn iter(&self, range: Range<usize>) -> impl Iterator<Item = (Range<usize>, &V)> {
        self.tree
            .iter_from(range.start)
            .take_while(move |(_, start)| *start < range.end)
            .map(move |(run, start)| {
                (
                    start.max(range.start)..(start + run.len).min(range.end),
                    &run.value,
                )
            })
    }

    /// Every run as (length, value).
    pub fn runs(&self) -> impl Iterator<Item = (usize, &V)> {
        self.tree.items().map(|run| (run.len, &run.value))
    }

    /// The first run boundary after AT and before LIMIT, else LIMIT.
    #[must_use]
    pub fn next_change(&self, at: usize, limit: usize) -> usize {
        self.at(at).map_or(limit, |(_, run)| run.end.min(limit))
    }

    /// The last run boundary before AT and after LIMIT, else LIMIT.
    #[must_use]
    pub fn previous_change(&self, at: usize, limit: usize) -> usize {
        if at == 0 {
            return limit;
        }
        self.at(at - 1)
            .map_or(limit, |(_, run)| run.start.max(limit))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn flat(r: &Runs<char>) -> Vec<(usize, char)> {
        r.runs().map(|(l, v)| (l, *v)).collect()
    }

    #[test]
    fn insert_joins_an_equal_neighbour() {
        let mut r = Runs::from_runs([(3, 'a'), (3, 'b')]);
        r.insert(3, 2, 'a');
        assert_eq!(flat(&r), vec![(5, 'a'), (3, 'b')]);
        r.insert(5, 1, 'b');
        assert_eq!(flat(&r), vec![(5, 'a'), (4, 'b')]);
        r.insert(2, 1, 'c');
        assert_eq!(flat(&r), vec![(2, 'a'), (1, 'c'), (3, 'a'), (4, 'b')]);
    }

    #[test]
    fn remove_and_map_merge_what_becomes_equal() {
        let mut r = Runs::from_runs([(2, 'a'), (2, 'b'), (2, 'a')]);
        let gone = r.remove(2..4);
        assert_eq!(flat(&gone), vec![(2, 'b')]);
        assert_eq!(flat(&r), vec![(4, 'a')]);
        r.map(1..3, |_, _| 'z');
        assert_eq!(flat(&r), vec![(1, 'a'), (2, 'z'), (1, 'a')]);
        r.map(0..4, |_, _| 'q');
        assert_eq!(flat(&r), vec![(4, 'q')]);
    }

    #[test]
    fn changes_and_clipped_iteration() {
        let r = Runs::from_runs([(2, 'a'), (3, 'b'), (4, 'c')]);
        assert_eq!(r.next_change(0, 9), 2);
        assert_eq!(r.next_change(3, 4), 4);
        assert_eq!(r.previous_change(6, 0), 5);
        assert_eq!(r.previous_change(5, 0), 2);
        let got: Vec<_> = r.iter(1..6).map(|(range, v)| (range, *v)).collect();
        assert_eq!(got, vec![(1..2, 'a'), (2..5, 'b'), (5..6, 'c')]);
    }

    #[test]
    fn appending_alternating_runs_keeps_the_tree_shallow() {
        // Agent rows: one run per row, faces alternating. With a seed per
        // tree each fresh run had the same priority and the runs formed a
        // spine, so appends went quadratic (review S1).
        let mut r = Runs::new(0, 'a');
        let n = 100_000;
        for i in 0..n {
            let at = r.len();
            r.insert_runs(at, Runs::new(1, if i % 2 == 0 { 'a' } else { 'b' }));
        }
        assert_eq!((r.len(), r.count()), (n, n));
        assert!(r.tree.depth() < 80, "depth {}", r.tree.depth());
    }
}
