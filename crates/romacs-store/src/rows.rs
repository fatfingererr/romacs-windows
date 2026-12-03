//! Rows of a log read tail-first, by one writer, for readers on any thread.
//!
//! A row is a line with its property runs; a hole is one short line that
//! stands for a part of the log not read yet, carrying a `Typed::Hole`
//! with the adapter's opaque token. The writer appends rows at the tail and
//! replaces a hole with a page (which may hold smaller holes) when the
//! adapter has read it; readers `load` the latest published text and never
//! wait. A hole's position is a right-biased anchor, so text inserted just
//! above it stays above it.

use crate::anchors::{AnchorId, Bias};
use crate::buffer::{Buffer, Error, Place};
use crate::ops::{Change, Insert, Op};
use crate::props::{Key, PropSet, Typed, Value};
use crate::text::Piece;
use arc_swap::ArcSwap;
use rustc_hash::{FxHashMap, FxHashSet};
use std::sync::Arc;

/// One line: its text (no newline) and its property runs, as (length,
/// set) from its start; text past the runs is plain.
#[derive(Clone, Debug)]
pub struct Row<V> {
    pub text: String,
    pub runs: Vec<(usize, PropSet<V>)>,
}

/// What a page holds, in order.
#[derive(Clone, Debug)]
pub enum Item<V> {
    Row(Row<V>),
    /// A part not read yet, named by the adapter's token (a fixnum to Lisp).
    Hole(u64),
}

/// Why a page did not land. Nothing past the refused op changed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RowError {
    /// No hole has that token.
    NoHole(u64),
    /// A page names a hole whose token is live elsewhere, or twice.
    LiveToken(u64),
    /// The text refused an op: the writer is not its only one.
    Refused(Error),
}

impl From<Error> for RowError {
    fn from(e: Error) -> Self {
        RowError::Refused(e)
    }
}

/// A page as one insertion: its text, its runs, and each hole's token and
/// offset in it.
struct Page<V> {
    text: String,
    props: Vec<(usize, PropSet<V>)>,
    holes: Vec<(u64, usize)>,
}

/// Where the writer publishes, and readers load from.
pub type Slot<V> = Arc<ArcSwap<Buffer<V>>>;

/// The latest published text: a load, never a lock.
#[must_use]
pub fn load<V>(slot: &Slot<V>) -> Arc<Buffer<V>> {
    slot.load_full()
}

/// The token of the hole at POS in TEXT, if POS is in one: a search or a
/// motion that reaches it reports the token instead of waiting.
#[must_use]
pub fn hole_at<V: Value>(text: &Buffer<V>, pos: usize) -> Option<u64> {
    text.props_at(pos)
        .props()
        .iter()
        .find_map(|p| match p.typed {
            Typed::Hole(token) => Some(token),
            _ => None,
        })
}

/// POS in TEXT as it was at version FROM, followed through the edits
/// since: an insertion at POS goes after it, as after a marker of insertion
/// type nil. How a reader keeps point and window-start as plain offsets in
/// a text it does not write; None when the log no longer reaches FROM.
#[must_use]
pub fn follow<V: Value>(text: &Buffer<V>, from: u64, pos: usize) -> Option<usize> {
    let changes = text.changes_since(from)?;
    Some(changes.into_iter().fold(pos, |pos, change| match change {
        Change::Ins { at, len } if at < pos => pos + len,
        Change::Del { at, len } if at < pos => at.max(pos.saturating_sub(len)),
        _ => pos,
    }))
}

/// A hole's line.
const HOLE: &str = "\u{22ef}\n";

/// The anchor maker holes use, apart from markers' and parked places'.
const ROWS: u32 = u32::MAX - 1;

/// The single writer of a text of rows and holes.
pub struct Rows<V> {
    head: Buffer<V>,
    place: Place,
    slot: Slot<V>,
    hole_key: Key,
    holes: FxHashMap<u64, AnchorId>,
    serial: u32,
}

impl<V: Value> Rows<V> {
    /// A text of ITEMS (usually a hole, then the tail's rows), published.
    /// `hole_key` is the property a hole's token goes under.
    ///
    /// # Errors
    ///
    /// `Refused` when the text refuses the first page.
    pub fn open(hole_key: Key, items: &[Item<V>]) -> Result<Self, RowError> {
        let head = Buffer::new(&Piece::plain(""), true);
        let slot = Arc::new(ArcSwap::from_pointee(head.clone()));
        let mut rows = Self {
            place: head.whole(),
            head,
            slot,
            hole_key,
            holes: FxHashMap::default(),
            serial: 0,
        };
        rows.insert(0, items)?;
        rows.publish();
        Ok(rows)
    }

    /// Where readers load from.
    #[must_use]
    pub fn slot(&self) -> Slot<V> {
        Arc::clone(&self.slot)
    }

    /// The writer's text, ahead of what is published.
    #[must_use]
    pub fn head(&self) -> &Buffer<V> {
        &self.head
    }

    /// ITEMS at the tail.
    ///
    /// # Errors
    ///
    /// `LiveToken` when ITEMS name a live hole's token or one twice,
    /// `Refused` when the text refuses the insertion.
    pub fn append(&mut self, items: &[Item<V>]) -> Result<(), RowError> {
        self.insert(self.head.text().len_bytes(), items).map(|_| ())
    }

    /// The hole named HOLE replaced by ITEMS, which may hold smaller holes,
    /// HOLE's token among them.
    ///
    /// # Errors
    ///
    /// `NoHole` when no hole has that token, `LiveToken` when the page names
    /// another live hole's, `Refused` when the text refuses an edit.
    pub fn replace(&mut self, hole: u64, items: &[Item<V>]) -> Result<(), RowError> {
        let id = *self.holes.get(&hole).ok_or(RowError::NoHole(hole))?;
        let at = self
            .head
            .markers()
            .resolve(id)
            .ok_or(RowError::NoHole(hole))?;
        // The page may name this token again, for the part it left unread.
        self.holes.remove(&hole);
        // The page goes in before the hole goes out, so a reader's offset
        // at the hole's start stays on the page's first row, and one after
        // the hole stays on its text.
        let start = at
            + self.insert(at, items).inspect_err(|_| {
                self.holes.insert(hole, id);
            })?;
        self.apply(Op::Delete {
            range: start..start + HOLE.len(),
            keep: false,
        })?;
        self.apply(Op::Marker { id, at: None })?;
        Ok(())
    }

    /// Makes the writer's text the one readers load: at most once a frame.
    pub fn publish(&mut self) {
        self.slot.store(Arc::new(self.head.clone()));
    }

    /// ITEMS inserted at AT; how many bytes they took.
    fn insert(&mut self, at: usize, items: &[Item<V>]) -> Result<usize, RowError> {
        let page = self.page(items);
        let mut tokens = FxHashSet::default();
        if let Some(&(token, _)) = page
            .holes
            .iter()
            .find(|(t, _)| self.holes.contains_key(t) || !tokens.insert(*t))
        {
            return Err(RowError::LiveToken(token));
        }
        let len = page.text.len();
        if len == 0 {
            return Ok(0);
        }
        self.apply(Op::Insert(Insert {
            at,
            piece: Piece::plain(&page.text),
            props: page.props,
            before_markers: false,
            moves_point: false,
        }))?;
        for (token, offset) in page.holes {
            let id = AnchorId {
                origin: ROWS,
                serial: self.serial,
            };
            self.serial = self.serial.wrapping_add(1);
            self.apply(Op::Marker {
                id,
                at: Some((at + offset, Bias::Right)),
            })?;
            self.holes.insert(token, id);
        }
        Ok(len)
    }

    fn page(&self, items: &[Item<V>]) -> Page<V> {
        let mut page = Page {
            text: String::new(),
            props: Vec::new(),
            holes: Vec::new(),
        };
        for item in items {
            match item {
                Item::Row(row) => {
                    let mut covered = 0;
                    for (len, set) in &row.runs {
                        let len = (*len).min(row.text.len() - covered);
                        if len > 0 {
                            page.props.push((len, set.clone()));
                        }
                        covered += len;
                    }
                    page.props
                        .push((row.text.len() - covered + 1, PropSet::default()));
                    page.text.push_str(&row.text);
                    page.text.push('\n');
                }
                Item::Hole(token) => {
                    page.holes.push((*token, page.text.len()));
                    let typed = Typed::Hole(*token);
                    let set = PropSet::default().put(self.hole_key, &V::fixnum(*token), &typed);
                    page.props.push((HOLE.len(), set));
                    page.text.push_str(HOLE);
                }
            }
        }
        page
    }

    fn apply(&mut self, op: Op<V>) -> Result<(), Error> {
        self.head.apply(op, &mut self.place).map(|_| ())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::props::tests::V;
    use crate::props::{FaceKey, Typed};

    const HOLE_KEY: Key = Key(30);
    const FACE: Key = Key(1);

    fn row(text: &str) -> Item<V> {
        let face = PropSet::default().put(FACE, &V::N(1), &Typed::Face(FaceKey(1)));
        Item::Row(Row {
            text: text.to_owned(),
            runs: vec![(1, face)],
        })
    }

    fn text(b: &Buffer<V>) -> String {
        b.text().contiguous(0..b.text().len_bytes()).into_owned()
    }

    #[test]
    fn a_page_replaces_its_hole_and_may_leave_a_smaller_one() {
        let mut rows = Rows::open(HOLE_KEY, &[Item::Hole(1), row("b"), row("c")]).expect("opens");
        assert_eq!(text(rows.head()), "\u{22ef}\nb\nc\n");
        assert_eq!(
            (hole_at(rows.head(), 0), hole_at(rows.head(), 4)),
            (Some(1), None)
        );
        assert_eq!(rows.head().props_at(4).face(), Some(FaceKey(1)));
        rows.replace(1, &[row("a"), Item::Hole(2)]).expect("hole 1");
        assert_eq!(text(rows.head()), "a\n\u{22ef}\nb\nc\n");
        assert_eq!(hole_at(rows.head(), 2), Some(2));
        assert_eq!(rows.replace(1, &[]), Err(RowError::NoHole(1)));
        rows.replace(2, &[row("a2")]).expect("hole 2");
        assert_eq!(text(rows.head()), "a\na2\nb\nc\n");
        assert_eq!(rows.head().markers().len(), 0);
    }

    #[test]
    fn readers_see_only_what_is_published() {
        let mut rows = Rows::open(HOLE_KEY, &[row("a")]).expect("opens");
        let slot = rows.slot();
        let before = load(&slot);
        rows.append(&[row("b")]).expect("appends");
        assert_eq!(text(&load(&slot)), "a\n");
        rows.publish();
        assert_eq!(
            (text(&before), text(&load(&slot))),
            ("a\n".to_owned(), "a\nb\n".to_owned())
        );
    }

    #[test]
    fn a_page_above_the_view_leaves_the_view_on_its_text() {
        let mut rows =
            Rows::open(HOLE_KEY, &[Item::Hole(1), Item::Hole(2), row("tail")]).expect("opens");
        let seen = rows.head().clone();
        let top = seen.text().len_bytes() - "tail\n".len();
        rows.replace(2, &[row("two"), row("more")]).expect("hole 2");
        rows.replace(1, &[row("one")]).expect("hole 1");
        let now = rows.head();
        let moved = follow(now, seen.version(), top).expect("in the log");
        assert_eq!(&text(now)[moved..], "tail\n");
        assert_eq!(follow(now, seen.version(), 0), Some(0));
    }

    #[test]
    fn a_page_may_keep_its_token_but_not_take_a_live_one() {
        let mut rows = Rows::open(HOLE_KEY, &[Item::Hole(1), Item::Hole(2)]).expect("opens");
        rows.replace(1, &[row("a"), Item::Hole(1)])
            .expect("reuses its own");
        assert_eq!(hole_at(rows.head(), 2), Some(1));
        rows.replace(1, &[row("b")]).expect("the smaller hole 1");
        assert_eq!(text(rows.head()), "a\nb\n\u{22ef}\n");
        assert_eq!(
            rows.replace(2, &[Item::Hole(3), Item::Hole(3)]),
            Err(RowError::LiveToken(3))
        );
        assert_eq!(rows.append(&[Item::Hole(2)]), Err(RowError::LiveToken(2)));
        rows.replace(2, &[]).expect("hole 2 is still there");
        assert_eq!(text(rows.head()), "a\nb\n");
    }

    #[test]
    fn an_offset_inside_a_removed_hole_follows_to_its_start() {
        let mut rows = Rows::open(HOLE_KEY, &[Item::Hole(1), row("x")]).expect("opens");
        let seen = rows.head().version();
        rows.replace(1, &[]).expect("hole 1");
        assert_eq!(follow(rows.head(), seen, 3), Some(0));
    }
}
