//! A buffer's op log: the newest ops, in chunks of `CHUNK` slots each
//! written once. Cloning it (a snapshot) shares every chunk. A push writes
//! the open chunk's next slot, which no clone has read, so it copies and
//! clones nothing; only two clones pushing at the same slot (a transaction
//! and the head it began from) copy that chunk's prefix, once. A full
//! chunk is sealed by moving it, and a trim drops the oldest whole chunk:
//! no kept op is copied, cloned or freed. An op a clone set past this
//! log's length (an abandoned transaction's) lives, unread, until the
//! open chunk goes: this log's next push forks it.

#[cfg(test)]
use crate::live::Seen;
use std::collections::VecDeque;
use std::sync::{Arc, OnceLock};

/// Ops a chunk holds.
pub(crate) const CHUNK: usize = 64;

/// `CHUNK` slots, each set once.
pub(crate) struct Chunk<T>(Box<[OnceLock<T>]>);

impl<T> Chunk<T> {
    fn new() -> Self {
        Self((0..CHUNK).map(|_| OnceLock::new()).collect())
    }

    /// The items set, oldest first.
    pub(crate) fn items(&self) -> impl DoubleEndedIterator<Item = &T> {
        self.0.iter().filter_map(OnceLock::get)
    }
}

/// The log: full chunks oldest first, then the open one.
pub(crate) struct OpLog<T> {
    sealed: Arc<VecDeque<Arc<Chunk<T>>>>,
    open: Arc<Chunk<T>>,
    /// The open chunk's slots this log holds; a clone may have set more.
    open_len: usize,
}

impl<T> Clone for OpLog<T> {
    fn clone(&self) -> Self {
        Self {
            sealed: Arc::clone(&self.sealed),
            open: Arc::clone(&self.open),
            open_len: self.open_len,
        }
    }
}

impl<T> Default for OpLog<T> {
    fn default() -> Self {
        Self {
            sealed: Arc::default(),
            open: Arc::new(Chunk::new()),
            open_len: 0,
        }
    }
}

impl<T: Clone> OpLog<T> {
    /// How many items it holds.
    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.sealed.len() * CHUNK + self.open_len
    }

    /// The items, newest first.
    pub(crate) fn iter(&self) -> impl Iterator<Item = &T> {
        let open = self.open.0[..self.open_len]
            .iter()
            .rev()
            .filter_map(OnceLock::get);
        open.chain(self.sealed.iter().rev().flat_map(|c| c.items().rev()))
    }

    /// Add ITEM, the newest. When that seals a chunk and the full chunks
    /// then hold at least KEEP items without it, the oldest chunk leaves
    /// the log and is given back: the log keeps at least KEEP items, and
    /// at most KEEP + `CHUNK` when KEEP is a multiple of `CHUNK`.
    pub(crate) fn push(&mut self, item: T, keep: usize) -> Option<Arc<Chunk<T>>> {
        let mut gone = None;
        if self.open_len == CHUNK {
            let full = std::mem::replace(&mut self.open, Arc::new(Chunk::new()));
            let sealed = Arc::make_mut(&mut self.sealed);
            sealed.push_back(full);
            if (sealed.len() - 1) * CHUNK >= keep {
                gone = sealed.pop_front();
            }
            self.open_len = 0;
        }
        if let Err(item) = self.open.0[self.open_len].set(item) {
            self.fork();
            let _ = self.open.0[self.open_len].set(item);
        }
        self.open_len += 1;
        gone
    }

    /// A fresh open chunk holding this log's prefix of the shared one,
    /// which a clone has pushed past.
    fn fork(&mut self) {
        let fresh = Chunk::new();
        for (slot, item) in fresh.0.iter().zip(self.open.items().take(self.open_len)) {
            let _ = slot.set(item.clone());
        }
        self.open = Arc::new(fresh);
    }

    /// Calls F on the items whose slot SEEN has not met, newest first:
    /// every set slot of the chunks it holds, those a clone set past its
    /// length too, since they live as long.
    #[cfg(test)]
    pub(crate) fn walk_new(&self, seen: &mut Seen, f: &mut impl FnMut(&T)) {
        let open = self.open.0.iter().rev();
        for slot in open.chain(self.sealed.iter().rev().flat_map(|c| c.0.iter().rev())) {
            if let Some(item) = slot.get()
                && seen.first(slot)
            {
                f(item);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn items(log: &OpLog<u32>) -> Vec<u32> {
        log.iter().copied().collect()
    }

    #[test]
    fn it_keeps_at_least_keep_items_in_whole_chunks() {
        let mut log = OpLog::default();
        let mut gone = Vec::new();
        for i in 0..1_000 {
            if let Some(chunk) = log.push(i, 192) {
                gone.extend(chunk.items().copied());
            }
            assert!(log.len() >= 192.min(i as usize + 1) && log.len() <= 192 + CHUNK);
            assert_eq!(log.len() + gone.len(), i as usize + 1);
        }
        let cut = u32::try_from(gone.len()).unwrap_or(u32::MAX);
        assert_eq!(gone, (0..cut).collect::<Vec<_>>());
        let newest: Vec<u32> = (cut..1_000).rev().collect();
        assert_eq!(items(&log), newest);
    }

    #[test]
    fn a_clone_shares_chunks_and_a_second_push_at_a_slot_forks_it() {
        let mut head = OpLog::default();
        for i in 0..70 {
            let _ = head.push(i, 1_000);
        }
        let snap = head.clone();
        let mut txn = head.clone();
        let _ = txn.push(100, 1_000);
        let _ = head.push(200, 1_000);
        assert!(Arc::ptr_eq(&snap.sealed, &head.sealed));
        assert!(
            Arc::ptr_eq(&snap.open, &txn.open),
            "the first push wrote in place"
        );
        assert!(!Arc::ptr_eq(&snap.open, &head.open), "the second forked");
        assert_eq!(items(&txn)[..2], [100, 69]);
        assert_eq!(items(&head)[..2], [200, 69]);
        assert_eq!(items(&snap)[0], 69);
        assert_eq!((snap.len(), txn.len(), head.len()), (70, 71, 71));
    }
}
