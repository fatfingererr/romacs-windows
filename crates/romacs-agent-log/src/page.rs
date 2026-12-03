//! A session's Claude transcript read in pages, in the file's own order:
//! its end first, the rest on demand.  What is not yet read is one hole,
//! named by its caller's token for as long as any of it is left.

use std::collections::HashSet;
use std::fs::File;
use std::io;
use std::path::PathBuf;

use crate::claude::Record;
use crate::lines::{Backward, Forward, Next, RawLine, ends_line};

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
    /// The turn after it does not follow the line before it: the
    /// conversation was rewound there, and what is above was left.
    Rewound,
}

/// One page: its items in the file's order, and the hole read, under its
/// own token, if any of it is left (before the lines reading up, after
/// them reading down): what `romacs_store::rows`'s `replace` takes.
#[derive(Debug, Default)]
pub struct Page {
    pub items: Vec<Item>,
    /// Bytes read from the logs.
    pub scanned: u64,
    /// Calls or results shown whose other half is past the page's edge:
    /// the hard limit cut between them.
    pub unpaired: usize,
    /// Lines passed over that are no JSON object, or a log's last line cut
    /// short before a later log began.
    pub torn: usize,
    /// The session's last log ends in a line still being written, passed
    /// over: the chat says one is coming.
    pub writing: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Error {
    /// No hole has the token (all of it was read, or it never named one).
    NoHole(u64),
    Io(io::ErrorKind, String),
}

impl From<io::Error> for Error {
    fn from(error: io::Error) -> Self {
        Error::Io(error.kind(), error.to_string())
    }
}

/// Past a limit, a page reads at most this many times its `bytes` more
/// while a line it shows still wants its pair (a result its call, a call
/// its result); no page reads past `scan` and that.
const PAIR_SLACK: u64 = 4;

/// The least a fill may read to pass over a line being written.
const LEAST_STEP: u64 = 64 * 1024;

/// A place between lines: a segment and an offset in it.
type Place = (usize, u64);

struct Segment {
    file: File,
    /// Where its snapshot ends.
    end: u64,
    /// Whether that end is just past a newline.
    ended: bool,
}

/// What is not read: a byte range, and the one link each side needs to
/// tell a rewind at its edge.
struct Hole {
    lo: Place,
    hi: Place,
    /// Whether `hi` is just past a newline; else the bytes back to the
    /// last newline before it are a line still being written.
    ended: bool,
    /// The last conversation line's uuid before `lo`, in its log.
    above: Option<String>,
    /// The parent the turn's start at `hi` names, still to be checked
    /// against the conversation line before it.
    below: Option<String>,
}

/// A session's transcript: its logs in order, and what of them is not
/// read yet, under its token.  A page leaves at most one hole of the one it
/// read, so there is never more than one.
pub struct Transcript {
    segments: Vec<Segment>,
    hole: Option<(u64, Hole)>,
}

impl Transcript {
    /// Open LOGS, each to its end given or its file's: the transcript, and
    /// TOKEN for its one hole, all of it, or None when it has no byte.  The
    /// token is the caller's, who names the rows of the same text from one
    /// space (the store refuses a token twice) and keeps it to a fixnum.
    /// It reads one byte of each log, the one before its end.
    ///
    /// # Errors
    ///
    /// A log that cannot be opened or read.
    pub fn open(logs: &[Log], token: u64) -> Result<(Transcript, Option<u64>), Error> {
        let mut segments = Vec::new();
        for log in logs {
            // HOST(File::open, block): a harness log its caller names; an open by path, which a FIFO there would block
            let file = File::open(&log.path)?;
            // HOST(metadata, pure): the log's size, where its snapshot ends unless one is given
            let size = file.metadata()?.len();
            let end = log.end.map_or(size, |end| end.min(size));
            let ended = ends_line(&file, end, &mut 0)?;
            segments.push(Segment { file, end, ended });
        }
        let hi = (segments.len().saturating_sub(1), segments.last().map_or(0, |s| s.end));
        let ended = segments.last().is_none_or(|s| s.ended);
        let mut transcript = Transcript { segments, hole: None };
        let token = transcript.keep(token, Hole { lo: (0, 0), hi, ended, above: None, below: None });
        Ok((transcript, token))
    }

    /// The token of the hole left, if any.
    #[must_use]
    pub fn hole(&self) -> Option<u64> {
        self.hole.as_ref().map(|(token, _)| *token)
    }

    /// Read the hole TOKEN names from DIRECTION's side for about BUDGET: a
    /// page of its lines, and what is left of it, under TOKEN still.  A page
    /// takes at least one line or reads some bytes of one being written, so
    /// the hole always shrinks, though it may show nothing.
    ///
    /// # Errors
    ///
    /// `Error::NoHole` for a token no hole has; `Error::Io` when a log
    /// cannot be read, which leaves no hole.
    pub fn fill(&mut self, token: u64, direction: Direction, budget: Budget) -> Result<Page, Error> {
        let hole = match self.hole.take() {
            Some((own, hole)) if own == token => hole,
            other => {
                self.hole = other;
                return Err(Error::NoHole(token));
            }
        };
        match direction {
            Direction::Up => self.fill_up(token, hole, budget),
            Direction::Down => self.fill_down(token, hole, budget),
        }
        .map_err(Error::from)
    }

    /// HOLE kept under TOKEN, its ends moved past empty logs' edges; None
    /// when no byte lies between them.
    fn keep(&mut self, token: u64, mut hole: Hole) -> Option<u64> {
        while hole.lo.0 < hole.hi.0 && hole.lo.1 >= self.segments[hole.lo.0].end {
            hole.lo = (hole.lo.0 + 1, 0);
            hole.above = None;
        }
        while hole.hi.0 > hole.lo.0 && hole.hi.1 == 0 {
            let segment = &self.segments[hole.hi.0 - 1];
            hole.hi = (hole.hi.0 - 1, segment.end);
            hole.ended = segment.ended;
            hole.below = None;
        }
        if hole.lo.0 == hole.hi.0 && hole.lo.1 >= hole.hi.1 {
            return None;
        }
        self.hole = Some((token, hole));
        Some(token)
    }

    fn last_segment(&self, segment: usize) -> bool {
        segment + 1 == self.segments.len()
    }

    fn fill_up(&mut self, token: u64, hole: Hole, budget: Budget) -> io::Result<Page> {
        let Hole { lo: (first, start), hi, ended, above, below } = hole;
        let mut up = Up { edge: Edge::new(budget), page: Page::default(), rev: Vec::new(), pending: below, pending_at: 0, turn: false };
        let ((mut segment, mut at), mut ended) = (hi, ended);
        up.page.writing = !ended && self.last_segment(segment);
        loop {
            let lo = if segment == first { start } else { 0 };
            let stopped;
            (at, ended, stopped) = self.up_segment(&mut up, segment, (lo, at), ended)?;
            if stopped || segment == first {
                break;
            }
            segment -= 1;
            (at, ended) = (self.segments[segment].end, self.segments[segment].ended);
            // No rewind is told across logs.
            up.pending = None;
        }
        let Up { edge, mut page, mut rev, pending, pending_at, .. } = up;
        page.scanned = edge.read;
        let unmatched = pending.is_some() && above.is_some() && pending != above;
        match self.keep(token, Hole { lo: (first, start), hi: (segment, at), ended, above, below: pending }) {
            Some(token) => {
                page.unpaired = edge.open.len();
                rev.push(Item::Hole(token));
            }
            None if unmatched => rev.insert(pending_at, Item::Rewound),
            None => {}
        }
        rev.reverse();
        page.items = rev;
        Ok(page)
    }

    /// Read SEGMENT's lines in [LO, AT) up into UP; ENDED, whether AT is
    /// just past a newline.  Where it stopped, whether that is past a
    /// newline, and whether the page ends there.
    fn up_segment(&self, up: &mut Up, segment: usize, (lo, mut at): (u64, u64), mut ended: bool) -> io::Result<(u64, bool, bool)> {
        let base = up.edge.read;
        let mut lines = Backward::new(&self.segments[segment].file, lo, at, ended);
        loop {
            let allow = if ended { up.edge.allow() } else { up.edge.hard.max(LEAST_STEP).saturating_sub(up.edge.read) };
            let next = lines.next_line(allow);
            up.edge.read = base + lines.read;
            match next? {
                Next::End => return Ok((at, ended, false)),
                Next::TooLong => return Ok((if ended { at } else { lines.low() }, ended, true)),
                Next::Line(line) if !line.ended => {
                    up.passed_unended(self.last_segment(segment));
                    (at, ended) = (line.start, true);
                }
                Next::Line(line) => {
                    at = line.start;
                    up.take(line, segment);
                    if up.done() {
                        return Ok((at, ended, true));
                    }
                }
            }
        }
    }

    fn fill_down(&mut self, token: u64, hole: Hole, budget: Budget) -> io::Result<Page> {
        let Hole { lo, hi: (end_segment, end), ended, above, below } = hole;
        let mut down = Down { edge: Edge::new(budget), page: Page::default(), last: above };
        let (mut segment, mut at) = lo;
        loop {
            let hi = if segment == end_segment { end } else { self.segments[segment].end };
            let stopped;
            (at, stopped) = self.down_segment(&mut down, segment, (at, hi))?;
            if stopped || segment == end_segment {
                break;
            }
            (segment, at) = (segment + 1, 0);
            down.last = None;
        }
        let Down { edge, mut page, last } = down;
        page.scanned = edge.read;
        let unmatched = below.is_some() && last.is_some() && below != last;
        match self.keep(token, Hole { lo: (segment, at), hi: (end_segment, end), ended, above: last, below }) {
            Some(token) => {
                page.unpaired = edge.open.len();
                page.items.push(Item::Hole(token));
            }
            None if unmatched => page.items.push(Item::Rewound),
            None => {}
        }
        Ok(page)
    }

    /// Read SEGMENT's lines in [AT, HI) down into DOWN: where it stopped,
    /// and whether the page ends there.
    fn down_segment(&self, down: &mut Down, segment: usize, (mut at, hi): (u64, u64)) -> io::Result<(u64, bool)> {
        let base = down.edge.read;
        let mut lines = Forward::new(&self.segments[segment].file, at, hi);
        loop {
            if down.done() {
                return Ok((at, true));
            }
            let next = lines.next_line(down.edge.allow());
            down.edge.read = base + lines.read;
            match next? {
                Next::End => return Ok((at, false)),
                Next::TooLong => return Ok((at, true)),
                Next::Line(line) if !line.ended => {
                    down.passed_unended(self.last_segment(segment));
                    at = line.end();
                }
                Next::Line(line) => {
                    let rec = Record::parse(&line.bytes);
                    if down.ends_before(rec.as_ref()) {
                        return Ok((at, true));
                    }
                    at = line.end();
                    down.take(line, rec, segment);
                }
            }
        }
    }
}

/// Where a page may end, read either way: never before its first line,
/// never between a call and its result in one turn, and never past what
/// its budget lets it read.
struct Edge {
    budget: Budget,
    /// What no page reads past, but for its first line.
    hard: u64,
    read: u64,
    taken: usize,
    /// Lines shown, and their bytes.
    shown: usize,
    shown_bytes: u64,
    /// The ids of the calls whose other half is still to be read: a call's
    /// result reading down, a result's call reading up.
    open: HashSet<String>,
}

impl Edge {
    fn new(budget: Budget) -> Edge {
        let hard = budget.scan.saturating_add(budget.bytes.saturating_mul(PAIR_SLACK));
        Edge { budget, hard, read: 0, taken: 0, shown: 0, shown_bytes: 0, open: HashSet::new() }
    }

    /// The bytes the next line may take reading: any for the page's first.
    fn allow(&self) -> u64 {
        if self.taken == 0 { u64::MAX } else { self.hard.saturating_sub(self.read) }
    }

    /// Whether it is past a limit but the turn's: twice its lines, its
    /// bytes shown or its bytes read.
    fn past(&self) -> bool {
        self.shown >= self.budget.lines.saturating_mul(2)
            || self.shown_bytes >= self.budget.bytes
            || self.read >= self.budget.scan
    }

    /// Count a shown line of LEN bytes, the calls it WANTS and MEETS.
    fn show(&mut self, len: u64, wants: &[String], meets: &[String]) {
        self.shown += 1;
        self.shown_bytes += len;
        for id in meets {
            self.open.remove(id);
        }
        self.open.extend(wants.iter().cloned());
    }
}

fn shown_line(segment: usize, line: RawLine) -> Option<Item> {
    let text = String::from_utf8(line.bytes).ok()?;
    Some(Item::Line(Line { segment, offset: line.start, text }))
}

/// A page being read up: its items last first.
struct Up {
    edge: Edge,
    page: Page,
    rev: Vec<Item>,
    /// The parent the last turn's start taken names, until the line before
    /// it in the conversation is read.
    pending: Option<String>,
    /// Where in `rev` a rewind's mark for it goes: just above that turn's
    /// start, whatever is shown between.
    pending_at: usize,
    /// The last line taken begins a turn.
    turn: bool,
}

impl Up {
    fn passed_unended(&mut self, last: bool) {
        if last { self.page.writing = true } else { self.page.torn += 1 }
    }

    /// Whether the page ends with no more read: no result open, and at a
    /// turn's start once it shows its lines, else past a limit.
    fn done(&self) -> bool {
        self.edge.open.is_empty() && ((self.turn && self.edge.shown >= self.edge.budget.lines) || self.edge.past())
    }

    /// Take LINE of SEGMENT, the next read up.
    fn take(&mut self, line: RawLine, segment: usize) {
        self.edge.taken += 1;
        let Some(rec) = Record::parse(&line.bytes) else {
            self.page.torn += 1;
            self.turn = false;
            return;
        };
        if let Some(link) = rec.link()
            && let Some(parent) = self.pending.take()
            && parent != link
        {
            self.rev.insert(self.pending_at, Item::Rewound);
        }
        if rec.shown() {
            self.edge.show(line.bytes.len() as u64, &rec.results, &rec.calls);
            self.rev.extend(shown_line(segment, line));
        }
        if rec.prompt {
            // Its turn's calls are all below it: a result still open lost its call.
            self.edge.open.clear();
            self.pending.clone_from(&rec.parent);
            self.pending_at = self.rev.len();
        }
        self.turn = rec.prompt;
    }
}

/// A page being read down.
struct Down {
    edge: Edge,
    page: Page,
    /// The uuid of the last conversation line taken, or before the hole.
    last: Option<String>,
}

impl Down {
    fn passed_unended(&mut self, last: bool) {
        if last { self.page.writing = true } else { self.page.torn += 1 }
    }

    /// Whether the page ends with no more read: past a limit, no call open.
    fn done(&self) -> bool {
        self.edge.taken > 0 && self.edge.open.is_empty() && self.edge.past()
    }

    /// Whether the page ends before REC, the next line: a turn's start
    /// once it shows its lines.  A call open then never gets its result.
    fn ends_before(&self, rec: Option<&Record>) -> bool {
        self.edge.taken > 0 && self.edge.shown >= self.edge.budget.lines && rec.is_some_and(|rec| rec.prompt)
    }

    /// Take LINE of SEGMENT, with its record REC, the next read down.
    fn take(&mut self, line: RawLine, rec: Option<Record>, segment: usize) {
        self.edge.taken += 1;
        let Some(rec) = rec else {
            self.page.torn += 1;
            return;
        };
        if let Some(link) = rec.link() {
            if rec.prompt && rec.parent.is_some() && self.last.is_some() && rec.parent != self.last {
                self.page.items.push(Item::Rewound);
            }
            self.last = Some(link.to_owned());
        }
        if rec.prompt {
            self.edge.open.clear();
        }
        if rec.shown() {
            self.edge.show(line.bytes.len() as u64, &rec.calls, &rec.results);
            self.page.items.extend(shown_line(segment, line));
        }
    }
}
