//! A session's Claude transcript read in pages: its end first, the rest on
//! demand.  What is not yet read is a hole, named by a token.

use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io;
use std::os::unix::fs::FileExt;
use std::path::PathBuf;

use crate::chain::{Pos, Walk, Want};
use crate::claude::Record;
use crate::lines::{Backward, Forward, RawLine, complete_end};

/// One log of a session: its file, and where to stop reading it (a size it
/// had, as at a turn's start), else its end when opened.
#[derive(Clone, Debug)]
pub struct Log {
    pub path: PathBuf,
    pub end: Option<u64>,
}

/// How much one page shows and reads.  Past any of its limits a page ends
/// at the next place it may.
#[derive(Clone, Copy, Debug)]
pub struct Budget {
    /// Lines shown, after which the page ends at the next turn's start, and
    /// at twice as many wherever it may.
    pub lines: usize,
    /// Bytes of the lines shown: what the chat draws, on its main thread.
    pub bytes: u64,
    /// Bytes read, shown or passed over: the reader's own work.
    pub scan: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    /// From the hole's end back: scrolling up into it.
    Up,
    /// From the hole's start on: `M-<`.
    Down,
}

/// A shown line: where it is, and its JSON text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Line {
    pub segment: usize,
    pub offset: u64,
    pub text: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Item {
    Line(Line),
    /// What is not read yet, by its token.
    Hole(u64),
}

/// One page: its items in the transcript's order, at most one hole among
/// them (before the lines reading up, after them reading down).
#[derive(Debug, Default)]
pub struct Page {
    pub items: Vec<Item>,
    /// Bytes read.
    pub scanned: u64,
    /// Shown lines read so far, by every page of this hole, that are off
    /// the conversation (an abandoned branch, or a line the walk missed).
    pub off_chain: usize,
    /// Reading up reached the first log's start still wanting a line: the
    /// tree was broken, and what was passed over is not shown.
    pub lost: bool,
    /// Reading down met a rewind: an abandoned branch may be among the lines.
    pub forked: bool,
    /// Lines shown whose pair is past the page's edge, a result's call above
    /// it reading up, a call's result below it reading down: the hard limit
    /// cut between them.
    pub unpaired: usize,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Error {
    /// No hole has the token (it was filled, or never made).
    NoHole(u64),
    Io(io::ErrorKind, String),
}

impl From<io::Error> for Error {
    fn from(error: io::Error) -> Self {
        Error::Io(error.kind(), error.to_string())
    }
}

/// Past a limit, a page reads at most this many times its `bytes` more
/// while a line it read still wants its pair (a result its call, a call its
/// result); then it ends anyway.
const PAIR_SLACK: u64 = 4;

/// A place between lines: a segment and an offset in it.
type Place = (usize, u64);

struct Hole {
    start: Place,
    end: Place,
    walk: Walk,
}

/// A session's transcript: its logs in order, and its holes.
pub struct Transcript {
    files: Vec<(File, u64)>,
    holes: HashMap<u64, Hole>,
    next: u64,
}

impl Transcript {
    /// Open LOGS, each read to its end or the end given (a line being
    /// written left out): the transcript, and the token of its one hole,
    /// all of it, or None when it has no line.
    ///
    /// # Errors
    ///
    /// A log that cannot be opened or read.
    pub fn open(logs: &[Log]) -> Result<(Transcript, Option<u64>), Error> {
        let mut files = Vec::new();
        for log in logs {
            let file = File::open(&log.path)?;
            let size = file.metadata()?.len();
            let end = complete_end(&file, log.end.map_or(size, |end| end.min(size)))?;
            files.push((file, end));
        }
        let last = files.len().saturating_sub(1);
        let end = (last, files.last().map_or(0, |f| f.1));
        let mut transcript = Transcript { files, holes: HashMap::new(), next: 0 };
        let token = transcript.hole((0, 0), end, Walk::new());
        Ok((transcript, token))
    }

    /// The tokens of the holes left.
    #[must_use]
    pub fn holes(&self) -> Vec<u64> {
        let mut tokens: Vec<u64> = self.holes.keys().copied().collect();
        tokens.sort_unstable();
        tokens
    }

    /// Read the hole TOKEN names from DIRECTION's side for about BUDGET: a
    /// page of its lines, with what is left of it as a new hole.  The old
    /// token is spent.  A page reads at least one line, so the hole always
    /// shrinks, though it may show none.
    ///
    /// # Errors
    ///
    /// `Error::NoHole` for a token no hole has; `Error::Io` when a log
    /// cannot be read.
    pub fn fill(&mut self, token: u64, direction: Direction, budget: Budget) -> Result<Page, Error> {
        let hole = self.holes.remove(&token).ok_or(Error::NoHole(token))?;
        match direction {
            Direction::Up => self.fill_up(hole, budget),
            Direction::Down => self.fill_down(hole, budget),
        }
        .map_err(Error::from)
    }

    /// A new hole from START to END with WALK, or None when no byte lies
    /// between.
    fn hole(&mut self, start: Place, end: Place, walk: Walk) -> Option<u64> {
        if self.bytes_between(start, end) == 0 {
            return None;
        }
        let token = self.next;
        self.next += 1;
        self.holes.insert(token, Hole { start, end, walk });
        Some(token)
    }

    fn bytes_between(&self, start: Place, end: Place) -> u64 {
        if start >= end {
            return 0;
        }
        if start.0 == end.0 {
            return end.1 - start.1;
        }
        let size = |segment: usize| self.files.get(segment).map_or(0, |f| f.1);
        size(start.0).saturating_sub(start.1) + (start.0 + 1..end.0).map(size).sum::<u64>() + end.1
    }

    fn fill_up(&mut self, hole: Hole, budget: Budget) -> io::Result<Page> {
        let mut up = Up::new(hole.walk, budget);
        let (mut segment, mut at) = hole.end;
        'segments: loop {
            let lo = if segment == hole.start.0 { hole.start.1 } else { 0 };
            let mut lines = Backward::new(&self.files[segment].0, lo, at);
            while let Some(line) = lines.next_line()? {
                let rec = Record::parse(&line.bytes);
                if up.ends_before(rec.as_ref()) {
                    at = line.end();
                    break 'segments;
                }
                at = line.start;
                up.take(line, rec, segment);
            }
            if segment == hole.start.0 {
                break;
            }
            segment -= 1;
            at = self.files[segment].1;
        }
        let Up { mut page, walk, shown, claimed, edge, .. } = up;
        page.scanned = edge.scanned;
        page.unpaired = edge.open.len();
        let left = self.bytes_between(hole.start, (segment, at)) > 0;
        page.lost = !left && hole.start == (0, 0) && matches!(walk.want, Want::Uuid(_));
        page.off_chain = walk.off_chain();
        let rest = if left { self.hole(hole.start, (segment, at), walk) } else { None };
        page.items.extend(rest.map(Item::Hole));
        page.items.extend(self.in_order(shown, claimed)?);
        Ok(page)
    }

    /// The lines SHOWN and those at CLAIMED, read again, in the
    /// transcript's order.
    fn in_order(&self, shown: Vec<(Pos, Vec<u8>)>, claimed: Vec<Pos>) -> io::Result<Vec<Item>> {
        let mut lines = shown;
        for pos in claimed {
            let mut bytes = vec![0; usize::try_from(pos.len).unwrap_or(0)];
            self.files[pos.segment].0.read_exact_at(&mut bytes, pos.offset)?;
            lines.push((pos, bytes));
        }
        lines.sort_by_key(|(pos, _)| *pos);
        Ok(lines.into_iter().filter_map(|(pos, bytes)| shown_line(pos, bytes)).collect())
    }

    fn fill_down(&mut self, hole: Hole, budget: Budget) -> io::Result<Page> {
        let mut down = Down::new(budget);
        let (mut segment, mut at) = hole.start;
        'segments: loop {
            let hi = if segment == hole.end.0 { hole.end.1 } else { self.files[segment].1 };
            let mut lines = Forward::new(&self.files[segment].0, at, hi);
            while let Some(line) = lines.next_line()? {
                let rec = Record::parse(&line.bytes);
                if down.edge.ends_before(rec.as_ref(), rec.as_ref().is_some_and(|rec| rec.prompt)) {
                    break 'segments;
                }
                at = line.end();
                down.take(line, rec, segment);
            }
            if segment == hole.end.0 {
                break;
            }
            segment += 1;
            at = 0;
        }
        let rest = self.hole((segment, at), hole.end, hole.walk);
        down.page.scanned = down.edge.scanned;
        down.page.unpaired = down.edge.open.len();
        down.page.items.extend(rest.map(Item::Hole));
        Ok(down.page)
    }
}

fn shown_line(pos: Pos, bytes: Vec<u8>) -> Option<Item> {
    let text = String::from_utf8(bytes).ok()?;
    Some(Item::Line(Line { segment: pos.segment, offset: pos.offset, text }))
}

/// Where a page may end, read either way: before a line, never before its
/// first, never between a call and its result or between two lines of one
/// message, and once past a limit only so far.
struct Edge {
    budget: Budget,
    scanned: u64,
    /// Lines shown, and their bytes.
    shown: usize,
    shown_bytes: u64,
    /// What it had read when it passed a limit.
    crossed: Option<u64>,
    /// The ids of the calls whose other half is still to be read: a call's
    /// result reading up, a result's call reading down.
    open: HashSet<String>,
    /// The assistant message of the last line read.
    message: Option<String>,
}

impl Edge {
    fn new(budget: Budget) -> Edge {
        Edge { budget, scanned: 0, shown: 0, shown_bytes: 0, crossed: None, open: HashSet::new(), message: None }
    }

    /// Whether the page ends before REC, the next line (None when it is
    /// not one); TURN, at a turn's edge.
    fn ends_before(&self, rec: Option<&Record>, turn: bool) -> bool {
        if self.scanned == 0 {
            return false;
        }
        let slack = self.budget.bytes.saturating_mul(PAIR_SLACK);
        if self.crossed.is_some_and(|crossed| self.scanned - crossed >= slack) {
            return true;
        }
        let same_message = self.message.is_some() && rec.and_then(|rec| rec.message.as_ref()) == self.message.as_ref();
        self.open.is_empty() && !same_message && ((turn && self.shown >= self.budget.lines) || self.past())
    }

    /// Whether it is past a limit but the turn's: twice its lines, its
    /// bytes shown or its bytes read.
    fn past(&self) -> bool {
        self.shown >= self.budget.lines.saturating_mul(2)
            || self.shown_bytes >= self.budget.bytes
            || self.scanned >= self.budget.scan
    }

    /// Count a line of BYTES read, with REC: SHOWN, the lines it shows and
    /// their bytes; WANTS, the ids its other halves are; MEETS, the ids it
    /// is the other half of.
    fn read(&mut self, bytes: u64, rec: Option<&Record>, shown: (usize, u64), wants: &[String], meets: &[String]) {
        self.scanned += bytes;
        self.shown += shown.0;
        self.shown_bytes += shown.1;
        if self.crossed.is_none() && (self.shown >= self.budget.lines || self.past()) {
            self.crossed = Some(self.scanned);
        }
        self.message = rec.and_then(|rec| rec.message.clone());
        for id in meets {
            self.open.remove(id);
        }
        self.open.extend(wants.iter().cloned());
    }
}

/// A page being read up.
struct Up {
    page: Page,
    walk: Walk,
    edge: Edge,
    shown: Vec<(Pos, Vec<u8>)>,
    claimed: Vec<Pos>,
    /// The last line read began a turn, and is shown.
    turn: bool,
}

impl Up {
    fn new(walk: Walk, budget: Budget) -> Up {
        Up { page: Page::default(), walk, edge: Edge::new(budget), shown: Vec::new(), claimed: Vec::new(), turn: false }
    }

    /// Whether the page ends before REC: with the turn it shows begun.
    fn ends_before(&self, rec: Option<&Record>) -> bool {
        self.edge.ends_before(rec, self.turn)
    }

    /// Take LINE of SEGMENT, with its record REC, the next read up.  Every
    /// shown kind of line read counts for pairs, on the walk or not, so a
    /// line the walk passed is claimed in the page that read it.
    fn take(&mut self, line: RawLine, rec: Option<Record>, segment: usize) {
        let bytes = line.end() - line.start;
        let Some(rec) = rec else {
            self.edge.read(bytes, None, (0, 0), &[], &[]);
            self.turn = false;
            return;
        };
        let pos = Pos { segment, offset: line.start, len: line.bytes.len() as u64 };
        let step = self.walk.step(&rec, pos);
        let own = step.on && rec.shown();
        let own_bytes = if own { pos.len } else { 0 };
        let shown = (usize::from(own) + step.claimed.len(), own_bytes + step.claimed.iter().map(|p| p.len).sum::<u64>());
        let (wants, meets) = if rec.shown() { (&rec.results[..], &rec.calls[..]) } else { (&[][..], &[][..]) };
        self.edge.read(bytes, Some(&rec), shown, wants, meets);
        self.turn = own && rec.prompt;
        if own {
            self.shown.push((pos, line.bytes));
        }
        self.claimed.extend(step.claimed);
    }
}

/// A page being read down.
struct Down {
    page: Page,
    edge: Edge,
    /// The parents of the shown lines read, a rewind told by a second child.
    parents: HashSet<String>,
}

impl Down {
    fn new(budget: Budget) -> Down {
        Down { page: Page::default(), edge: Edge::new(budget), parents: HashSet::new() }
    }

    /// Take LINE of SEGMENT, with its record REC, the next read down.
    fn take(&mut self, line: RawLine, rec: Option<Record>, segment: usize) {
        let bytes = line.end() - line.start;
        let Some(rec) = rec.filter(Record::shown) else {
            self.edge.read(bytes, None, (0, 0), &[], &[]);
            return;
        };
        // A result names its call's line: a parent of two then is no rewind.
        if rec.results.is_empty()
            && let Some(parent) = &rec.parent
        {
            self.page.forked |= !self.parents.insert(parent.clone());
        }
        self.edge.read(bytes, Some(&rec), (1, line.bytes.len() as u64), &rec.calls, &rec.results);
        let pos = Pos { segment, offset: line.start, len: line.bytes.len() as u64 };
        self.page.items.extend(shown_line(pos, line.bytes));
    }
}
