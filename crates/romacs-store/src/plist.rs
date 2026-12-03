//! A persistent list, newest first: pushing and cloning are O(1), as
//! GNU's cons lists are. The undo history and the op log are these.

#[cfg(test)]
use crate::live::Seen;
use std::sync::Arc;

struct Cell<T> {
    item: T,
    next: Option<Arc<Cell<T>>>,
}

/// A shared, immutable list with a count.
pub struct PList<T> {
    head: Option<Arc<Cell<T>>>,
    len: usize,
}

impl<T> Clone for PList<T> {
    fn clone(&self) -> Self {
        Self {
            head: self.head.clone(),
            len: self.len,
        }
    }
}

impl<T> Default for PList<T> {
    fn default() -> Self {
        Self { head: None, len: 0 }
    }
}

impl<T> Drop for PList<T> {
    /// Unlink cells this list alone holds one at a time: a long list must
    /// not drop recursively.
    fn drop(&mut self) {
        let mut next = self.head.take();
        while let Some(cell) = next {
            match Arc::try_unwrap(cell) {
                Ok(mut cell) => next = cell.next.take(),
                Err(_) => break,
            }
        }
    }
}

impl<T: Clone> PList<T> {
    /// How many items there are.
    #[must_use]
    pub fn len(&self) -> usize {
        self.len
    }

    /// Calls F on the items newest first, up to the first cell SEEN has
    /// met: the tail from there is shared with a list walked before.
    #[cfg(test)]
    pub(crate) fn walk_new(&self, seen: &mut Seen, f: &mut impl FnMut(&T)) {
        let mut cell = self.head.as_ref();
        while let Some(c) = cell
            && seen.first(Arc::as_ptr(c))
        {
            f(&c.item);
            cell = c.next.as_ref();
        }
    }

    /// Whether there are none.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// Add ITEM in front.
    pub fn push(&mut self, item: T) {
        self.head = Some(Arc::new(Cell {
            item,
            next: self.head.take(),
        }));
        self.len += 1;
    }

    /// The newest item.
    #[must_use]
    pub fn first(&self) -> Option<&T> {
        self.head.as_deref().map(|c| &c.item)
    }

    /// Remove the newest item and give it back.
    pub fn pop(&mut self) -> Option<T> {
        let head = self.head.take()?;
        self.len -= 1;
        match Arc::try_unwrap(head) {
            Ok(mut cell) => {
                self.head = cell.next.take();
                Some(cell.item)
            }
            Err(shared) => {
                self.head.clone_from(&shared.next);
                Some(shared.item.clone())
            }
        }
    }

    /// The items, newest first.
    pub fn iter(&self) -> impl Iterator<Item = &T> {
        std::iter::successors(self.head.as_deref(), |c| c.next.as_deref()).map(|c| &c.item)
    }

    /// The newest KEEP items alone, when there are more than KEEP: a copy
    /// of those, O(KEEP).
    pub fn truncate(&mut self, keep: usize) {
        if self.len <= keep {
            return;
        }
        let kept: Vec<T> = self.iter().take(keep).cloned().collect();
        *self = Self::from_oldest(kept.into_iter().rev());
    }

    /// A list of ITEMS given oldest first.
    pub fn from_oldest(items: impl IntoIterator<Item = T>) -> Self {
        let mut list = Self::default();
        for item in items {
            list.push(item);
        }
        list
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn push_pop_share_and_truncate() {
        let mut a = PList::from_oldest(1..=5);
        let b = a.clone();
        assert_eq!(a.pop(), Some(5));
        a.push(9);
        assert_eq!(a.iter().copied().collect::<Vec<_>>(), vec![9, 4, 3, 2, 1]);
        assert_eq!(b.iter().copied().collect::<Vec<_>>(), vec![5, 4, 3, 2, 1]);
        a.truncate(2);
        assert_eq!(
            (a.len(), a.iter().copied().collect::<Vec<_>>()),
            (2, vec![9, 4])
        );
    }

    #[test]
    fn a_long_list_drops_without_recursion() {
        let list = PList::from_oldest(0..1_000_000);
        assert_eq!(list.len(), 1_000_000);
        drop(list);
    }
}
