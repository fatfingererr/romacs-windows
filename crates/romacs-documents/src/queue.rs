//! The pending work: one queue of four lanes, pure data.
//!
//! Visible renders run first, then blocking queries (a caller waits on
//! them), then Ahead and Background renders; first come first served within
//! a lane.

use std::collections::VecDeque;

use crate::{DocId, Priority};

/// A lane of the queue, in the order the lanes are served.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Lane {
    Visible,
    Query,
    Ahead,
    Background,
}

impl From<Priority> for Lane {
    fn from(priority: Priority) -> Self {
        match priority {
            Priority::Visible => Lane::Visible,
            Priority::Ahead => Lane::Ahead,
            Priority::Background => Lane::Background,
        }
    }
}

impl Lane {
    fn index(self) -> usize {
        match self {
            Lane::Visible => 0,
            Lane::Query => 1,
            Lane::Ahead => 2,
            Lane::Background => 3,
        }
    }
}

/// Pending items, each tagged with the document it reads, if any.
pub(crate) struct Queue<T> {
    lanes: [VecDeque<(Option<DocId>, T)>; 4],
}

impl<T> Default for Queue<T> {
    fn default() -> Self {
        Self {
            lanes: Default::default(),
        }
    }
}

impl<T> Queue<T> {
    pub(crate) fn push(&mut self, lane: Lane, doc: Option<DocId>, item: T) {
        self.lanes[lane.index()].push_back((doc, item));
    }

    /// The oldest item of the first lane that has one.
    pub(crate) fn pop(&mut self) -> Option<T> {
        self.lanes
            .iter_mut()
            .find_map(VecDeque::pop_front)
            .map(|(_, item)| item)
    }

    /// Takes out every item of `doc`, in queue order.
    pub(crate) fn remove_doc(&mut self, doc: DocId) -> Vec<T> {
        let mut removed = Vec::new();
        for lane in &mut self.lanes {
            let (gone, kept) = std::mem::take(lane)
                .into_iter()
                .partition(|(tag, _)| *tag == Some(doc));
            *lane = kept;
            removed.extend(gone.into_iter().map(|(_, item): (_, T)| item));
        }
        removed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn drain(queue: &mut Queue<&'static str>) -> Vec<&'static str> {
        std::iter::from_fn(|| queue.pop()).collect()
    }

    #[test]
    fn lanes_are_served_in_order_and_fifo_within() {
        let mut queue = Queue::default();
        queue.push(Lane::Background, None, "b1");
        queue.push(Lane::Ahead, None, "a1");
        queue.push(Lane::Background, None, "b2");
        queue.push(Lane::Query, None, "q1");
        queue.push(Lane::Visible, None, "v1");
        queue.push(Lane::Visible, None, "v2");
        assert_eq!(drain(&mut queue), ["v1", "v2", "q1", "a1", "b1", "b2"]);
    }

    #[test]
    fn remove_doc_takes_only_that_documents_items() {
        let mut queue = Queue::default();
        queue.push(Lane::Visible, Some(DocId(1)), "one");
        queue.push(Lane::Visible, Some(DocId(2)), "two");
        queue.push(Lane::Background, Some(DocId(1)), "one-later");
        queue.push(Lane::Query, None, "open");
        assert_eq!(queue.remove_doc(DocId(1)), ["one", "one-later"]);
        assert_eq!(drain(&mut queue), ["two", "open"]);
    }
}
