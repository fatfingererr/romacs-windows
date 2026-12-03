//! The conversation a Claude transcript shows, walked from its end.
//!
//! The file is a tree: each line names the one before it (`parentUuid`), a
//! rewind leaves the branch it abandoned in the file, and a compaction's
//! boundary starts a new root that names the old leaf (`logicalParentUuid`).
//! Read backwards, the conversation is the line wanted next, then the line
//! it names, and so on, through every line with a uuid, shown or not.
//!
//! A parallel tool call's result names the line that made its call, not the
//! line before it, so it falls off that walk.  Claude Code's own resume puts
//! these back (its `tengu_chain_parallel_tr_recovered`): a line passed over
//! is kept aside, and claimed when a line on the walk is its message's
//! (`message.id`), or made its call.

use std::collections::HashMap;

use crate::claude::{Kind, Record};

/// A line's place: its segment, offset, and length without the newline.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Pos {
    pub segment: usize,
    pub offset: u64,
    pub len: u64,
}

/// What one line did to the walk.
#[derive(Debug, Default)]
pub(crate) struct Step {
    /// The line is on the conversation.
    pub on: bool,
    /// The passed lines it claimed, by place.
    pub claimed: Vec<Pos>,
}

/// The line a backward walk wants next.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Want {
    /// The last message line read: the conversation's end, or, past a root
    /// that names nothing, the end of what came before it.
    Leaf,
    Uuid(String),
}

/// A shown line the walk passed over.
#[derive(Clone, Debug)]
struct Passed {
    at: Pos,
    uuid: Option<String>,
    message: Option<String>,
    calls: Vec<String>,
}

/// The walk's state, which a hole carries from one page to the next.
#[derive(Clone, Debug)]
pub(crate) struct Walk {
    pub want: Want,
    passed: Vec<Option<Passed>>,
    /// Passed lines by what claims them.
    by_parent: HashMap<String, Vec<usize>>,
    by_result: HashMap<String, Vec<usize>>,
    by_message: HashMap<String, Vec<usize>>,
    /// How many passed lines are still unclaimed.
    unclaimed: usize,
}

impl Walk {
    pub fn new() -> Walk {
        Walk {
            want: Want::Leaf,
            passed: Vec::new(),
            by_parent: HashMap::new(),
            by_result: HashMap::new(),
            by_message: HashMap::new(),
            unclaimed: 0,
        }
    }

    /// Shown lines read so far that are off the conversation.
    pub fn off_chain(&self) -> usize {
        self.unclaimed
    }

    /// Take REC, the line at AT, the next read backwards: whether it is on
    /// the conversation, and the passed lines it claims.
    pub fn step(&mut self, rec: &Record, at: Pos) -> Step {
        let Some(uuid) = rec.uuid.as_deref().filter(|_| !rec.sidechain) else { return Step::default() };
        let on = match &self.want {
            Want::Leaf => rec.kind != Kind::Other,
            Want::Uuid(wanted) => wanted == uuid,
        };
        if on {
            // A line naming itself (the CLI writes one, and logs it as
            // `tengu_chain_self_reference_write`) ends the walk: the line read
            // next is the nearest earlier one, as Claude Code falls back by time.
            self.want = rec.parent.clone().filter(|parent| parent != uuid).map_or(Want::Leaf, Want::Uuid);
            let mut step = self.claim(Some(uuid), rec.message.as_deref(), &rec.calls);
            step.on = true;
            step
        } else {
            if rec.shown() {
                self.pass(rec, at);
            }
            Step::default()
        }
    }

    fn pass(&mut self, rec: &Record, at: Pos) {
        let i = self.passed.len();
        // Only a tool's result names its call's line rather than the one before.
        if !rec.results.is_empty() {
            if let Some(parent) = &rec.parent {
                self.by_parent.entry(parent.clone()).or_default().push(i);
            }
            for id in &rec.results {
                self.by_result.entry(id.clone()).or_default().push(i);
            }
        }
        if let Some(message) = &rec.message {
            self.by_message.entry(message.clone()).or_default().push(i);
        }
        self.passed.push(Some(Passed { at, uuid: rec.uuid.clone(), message: rec.message.clone(), calls: rec.calls.clone() }));
        self.unclaimed += 1;
    }

    /// The passed lines a line on the walk claims, with those they claim in
    /// turn: of its UUID, MESSAGE and CALLS.
    fn claim(&mut self, uuid: Option<&str>, message: Option<&str>, calls: &[String]) -> Step {
        let mut step = Step::default();
        let mut queue = vec![(uuid.map(str::to_owned), message.map(str::to_owned), calls.to_vec())];
        while let Some((uuid, message, calls)) = queue.pop() {
            let mut take = Vec::new();
            take.extend(uuid.and_then(|u| self.by_parent.remove(&u)).unwrap_or_default());
            take.extend(message.and_then(|m| self.by_message.remove(&m)).unwrap_or_default());
            for call in &calls {
                take.extend(self.by_result.remove(call).unwrap_or_default());
            }
            for i in take {
                if let Some(line) = self.passed.get_mut(i).and_then(Option::take) {
                    self.unclaimed -= 1;
                    step.claimed.push(line.at);
                    queue.push((line.uuid, line.message, line.calls));
                }
            }
        }
        step
    }
}
