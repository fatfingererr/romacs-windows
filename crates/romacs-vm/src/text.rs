//! UTF-8 rope storage; properties and restrictions remain byte-canonical.
//! The cached ASCII property changes conversion cost, never the payload type.
use crate::properties::Properties;
#[cfg(test)]
use crate::properties::Key;
use crate::{Result, Value, coordinates::*, indirect::Shared};
use std::borrow::Cow;
use std::ops::Range;
use unicode_segmentation::UnicodeSegmentation;
#[path = "text_gap.rs"]
mod gap;
#[path = "text_rank.rs"]
mod rank;

#[cfg(any(test, feature = "test-hooks"))]
thread_local! {
    /// Bytes this thread's texts copied whole or moved: flattenings,
    /// search views built and their gap moves (the scaling probes).
    static COPIED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}
/// Count N bytes copied (test builds and the `test-hooks` feature only).
pub(crate) fn count_copied(n: usize) {
    #[cfg(any(test, feature = "test-hooks"))]
    COPIED.with(|c| c.set(c.get() + n));
    #[cfg(not(any(test, feature = "test-hooks")))]
    let _ = n;
}
/// The bytes this thread's texts have copied so far. Only under the
/// `test-hooks` feature, which only test targets enable.
#[cfg(any(test, feature = "test-hooks"))]
pub fn copied_bytes() -> usize {
    COPIED.with(|c| c.get())
}
#[cfg(test)]
thread_local! {
    /// Byte positions this thread's texts converted to characters.
    static CHAR_CONVERSIONS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}
/// The byte positions this thread's texts have converted so far.
#[cfg(test)]
pub(crate) fn char_conversions() -> usize {
    CHAR_CONVERSIONS.with(std::cell::Cell::get)
}

/// A rope chunk held for conversions, with its rank index.
#[derive(Clone, Default, romacs_snapshot::Snapshot)]
struct ChunkCursor {
    text: String,
    byte: usize,
    scalar: usize,
    chars: usize,
    rank: rank::CharRank,
}
impl ChunkCursor {
    fn fill(&mut self, text: &str, byte: usize, scalar: usize) {
        self.text.clear();
        self.text.push_str(text);
        self.byte = byte;
        self.scalar = scalar;
        self.chars = self.rank.build(text.as_bytes());
    }
    /// The byte of character LOCAL within the chunk.
    #[inline]
    fn byte_of_char(&self, local: usize) -> usize {
        if self.text.len() == self.chars { local } else { self.rank.byte_of_char(local) }
    }
    /// The character of byte LOCAL within the chunk.
    #[inline]
    fn char_of_byte(&self, local: usize) -> usize {
        if self.text.len() == self.chars { local } else { self.rank.char_of_byte(local) }
    }

    /// Whether byte B of the text lies in the chunk, its end included.
    #[inline]
    fn holds(&self, b: usize) -> bool {
        b >= self.byte && b <= self.byte + self.text.len() && !self.text.is_empty()
    }
    /// The byte N characters from byte LOCAL, None when that leaves the
    /// chunk: a short step from a known position, as GNU's motion takes,
    /// costs less than the rank index's fixed cost.
    #[inline]
    fn step(&self, local: usize, n: i64) -> Option<usize> {
        let bytes = self.text.as_bytes();
        let mut at = local;
        if n >= 0 {
            for _ in 0..n {
                let lead = *bytes.get(at)?;
                at += match lead { 0..0x80 => 1, 0x80..0xE0 => 2, 0xE0..0xF0 => 3, _ => 4 };
            }
        } else {
            for _ in 0..n.unsigned_abs() {
                at = at.checked_sub(1)?;
                while bytes[at] & 0xC0 == 0x80 {
                    at -= 1;
                }
            }
        }
        Some(at)
    }
    /// The characters starting in bytes FROM..TO of the chunk.
    #[inline]
    fn starts(&self, from: usize, to: usize) -> usize {
        self.text.as_bytes()[from..to].iter().filter(|&&b| b & 0xC0 != 0x80).count()
    }
}
/// How far from the cached pair, in characters or bytes, a conversion
/// steps rather than asking the rank index.
const NEAR_CHARS: usize = 16;
const NEAR_BYTES: usize = 64;
/// What redisplay owes a text (`Vm::defer_parse`): the bytes inserted
/// and deleted, or an overwrite's that differ, since a frame last
/// fontified a window of it, and that count when a frame last showed it
/// before its parse or fontification. The text's, not a parser's: an
/// embedded parser out of view may never catch up, and one a query runs
/// is not the frame.
#[derive(Clone, Default, romacs_snapshot::Snapshot)]
pub(crate) struct Unshown {
    // CELL(Plain)
    edited: std::cell::Cell<usize>,
    // CELL(Plain)
    kept: std::cell::Cell<usize>,
}
impl Unshown {
    fn charge(&self, bytes: usize) {
        self.edited.set(self.edited.get().saturating_add(bytes));
    }
    /// The bytes edited since a frame last fontified a window of the text.
    pub(crate) fn edited(&self) -> usize {
        self.edited.get()
    }
    /// Whether the edits since a frame last fontified the text are LIMIT
    /// bytes at most, some of them since a frame last kept it.
    pub(crate) fn small(&self, limit: i64) -> bool {
        let edited = self.edited.get();
        usize::try_from(limit).is_ok_and(|limit| (1..=limit).contains(&edited)) && edited != self.kept.get()
    }
    /// A frame showed the text before its parse or fontification.
    pub(crate) fn kept(&self) {
        self.kept.set(self.edited.get());
    }
    /// A frame fontifies a window of the text: the next edit counts from here.
    pub(crate) fn fontified(&self) {
        self.edited.set(0);
        self.kept.set(0);
    }
}
/// The text of a buffer and its indirect buffers (GNU's `struct
/// buffer_text`): the characters, their properties and the caches that
/// read them. Each buffer's view of it is a [`Text`].
#[derive(Clone, romacs_snapshot::Snapshot)]
pub struct TextBody {
    rope: ropey_stable::Rope,
    bytes_len: usize,
    chars_len: usize,
    tail: String,
    tail_chars: usize,
    // A copy (`Schema::copy`) makes this and the other caches below anew.
    #[snapshot(fresh)]
    // CELL(Plain)
    flat: std::sync::OnceLock<String>,
    /// Bytes edits have moved in `flat' since it was last read.
    #[snapshot(fresh)]
    // CELL(Plain)
    flat_moved: std::cell::Cell<usize>,
    /// The byte offsets of the placeholders standing for raw bytes
    /// (`internal_to_rope`), sorted; empty for pure Unicode text.
    raw: Vec<u32>,
    /// `bytes()` in GNU's internal form, built once `raw` is non-empty.
    #[snapshot(fresh)]
    // CELL(Plain)
    flat_internal: std::sync::OnceLock<Vec<u8>>,
    /// The text kept contiguous for searches across edits (text_gap.rs).
    #[snapshot(fresh)]
    search: gap::SearchView,
    /// The open edit entry: the revision and the unchanged bounds of the
    /// writes since a command step last took it (typing.rs).
    edits: crate::typing::EditEntry,
    is_ascii: bool,
    // CELL(Plain)
    coordinate: std::cell::Cell<(usize, usize)>,
    #[snapshot(fresh)]
    // CELL(Plain)
    chunk: std::cell::RefCell<ChunkCursor>,
    #[snapshot(fresh)]
    // CELL(Plain)
    cold_chunks: std::cell::RefCell<std::collections::BTreeMap<usize, ChunkCursor>>,
    #[snapshot(fresh)]
    // CELL(Plain)
    cold_order: std::cell::RefCell<std::collections::VecDeque<usize>>,
    // CELL(Plain)
    #[cfg(test)]
    scanned_bytes: std::cell::Cell<usize>,
    pub(crate) properties: crate::properties::BodyProperties,
    // CELL(Plain)
    #[cfg(test)]
    coordinate_steps: std::cell::Cell<usize>,
    #[cfg(test)]
    property_edit_visits: usize,
    /// The tree-sitter parsers of this text (GNU's base buffer
    /// `ts_parser_list'), whose trees every change edits.
    pub(crate) treesit: crate::treesit::Registry,
    /// What redisplay owes this text (`Vm::defer_parse`).
    pub(crate) unshown: Unshown,
    /// The parse-state summaries of this text, which every change edits.
    // CELL(Plain): Parse-state summaries: positions and syntax codes, no Value.
    pub(crate) syntax: std::cell::RefCell<crate::syntax_index::SyntaxIndex>,
    /// The Markdown block index of this text, empty until Markdown is asked
    /// of it (`crate::markdown::Index`), which every change edits.
    // CELL(Plain)
    pub(crate) markdown: std::cell::RefCell<crate::markdown::Index>,
}
impl TextBody {
    /// A body of ROPE, BYTES_LEN bytes and CHARS_LEN characters, its raw
    /// bytes' placeholders at RAW; nothing cached yet.
    fn new(rope: ropey_stable::Rope, bytes_len: usize, chars_len: usize, raw: Vec<u32>, is_ascii: bool) -> Self {
        Self {
            rope,
            bytes_len,
            chars_len,
            tail: String::new(),
            tail_chars: 0,
            flat: std::sync::OnceLock::new(),
            flat_moved: Default::default(),
            raw,
            flat_internal: std::sync::OnceLock::new(),
            search: Default::default(),
            edits: Default::default(),
            is_ascii,
            coordinate: std::cell::Cell::new((0, 0)),
            chunk: std::cell::RefCell::new(ChunkCursor::default()),
            cold_chunks: std::cell::RefCell::new(std::collections::BTreeMap::new()),
            cold_order: std::cell::RefCell::new(std::collections::VecDeque::new()),
            #[cfg(test)]
            scanned_bytes: std::cell::Cell::new(0),
            properties: crate::properties::BodyProperties::new(Properties::new()),
            #[cfg(test)]
            coordinate_steps: std::cell::Cell::new(0),
            #[cfg(test)]
            property_edit_visits: 0,
            treesit: Default::default(),
            unshown: Default::default(),
            syntax: Default::default(),
            markdown: std::cell::RefCell::new(crate::markdown::Index::default()),
        }
    }
    /// An empty body. Its rope is the thread's one empty rope, shared until
    /// a first insertion copies it (ropey's copy on write).
    fn empty() -> Self {
        thread_local! { static EMPTY: ropey_stable::Rope = ropey_stable::Rope::new(); }
        Self::new(EMPTY.with(Clone::clone), 0, 0, Vec::new(), true)
    }
}
// Characters GNU's buffers hold that no Unicode scalar stands for cannot
// be UTF-8, which the rope requires. Each is stored as a placeholder: the
// Unicode character whose UTF-8 is GNU's internal form of it with another
// lead byte, the same width, so every byte position agrees with GNU:
//   raw byte (#x3FFF80..#x3FFFFF, C0/C1 xx)      U+0080..U+00FF, lead +2
//   lone surrogate (#xD800..#xDFFF, ED A0..BF xx) U+E800..U+EFFF, lead +1
//   #x110000..#x1FFFFF (F4 90.. to F7 BF..)       U+10000..U+FFFFF, lead -4
// `TextBody::raw` lists the placeholders: the list, never the scalar, says
// a character is one, as the same scalars are real characters elsewhere;
// a listed placeholder's lead byte says what it stands for. Every write
// converts through `internal_to_rope`, every Lisp-visible read back
// through `rope_to_internal`. GNU's five-byte codes (#x200000..#x3FFF7F)
// have no placeholder of their width: a write of one fails (`Unheld`).

/// The lead byte of the placeholder for a character whose internal form
/// starts with LEAD, one of the three kinds above.
fn placeholder_lead(lead: u8) -> u8 {
    match lead {
        0xc0 | 0xc1 => lead + 2,
        0xed => 0xee,
        _ => lead - 4,
    }
}

/// The internal lead byte of the character a listed placeholder whose
/// UTF-8 starts with LEAD stands for.
#[inline]
pub(crate) fn internal_lead(lead: u8) -> u8 {
    match lead {
        0xc2 | 0xc3 => lead - 2,
        0xee => 0xed,
        _ => lead + 4,
    }
}

/// The character code a listed placeholder CH stands for.
#[inline]
pub(crate) fn placeholder_code(ch: char) -> u32 {
    match u32::from(ch) {
        code @ 0x80..=0xff => code + crate::lstring::BYTE8_OFFSET,
        code @ 0xe800..=0xefff => code - 0x1000,
        code => code + 0x10_0000,
    }
}

/// The UTF-8 width of a listed placeholder whose UTF-8 starts with LEAD.
#[inline]
pub(crate) fn placeholder_len(lead: u8) -> usize {
    match lead {
        0xc2 | 0xc3 => 2,
        0xee => 3,
        _ => 4,
    }
}

/// Stand-ins of a placeholder's width (2, 3 or 4 bytes) for a reader that
/// takes text as Unicode: letters, strong left-to-right as GNU's bidi
/// classes count what placeholders stand for, never punctuation or space.
pub(crate) const LETTER_STAND_INS: [&str; 3] = ["\u{aa}", "\u{3042}", "\u{10000}"];
/// Stand-ins of a placeholder's width whose columns are the character's:
/// a raw byte's `\NNN', four like a C1 control; one for the others.
pub(crate) const COLUMN_STAND_INS: [&str; 3] = ["\u{80}", "\u{20ac}", "\u{10000}"];

/// Whether a placeholder can be the scalar CODE.
#[inline]
fn placeholder_scalar(code: u32) -> bool {
    matches!(code, 0x80..=0xff | 0xe800..=0xefff | 0x1_0000..=0xf_ffff)
}

/// Whether a listed placeholder whose UTF-8 starts with LEAD stands for a
/// raw byte, which unibyte storage makes one byte.
#[inline]
pub(crate) fn raw_byte_lead(lead: u8) -> bool {
    matches!(lead, 0xc2 | 0xc3)
}

/// Text a buffer cannot hold.
#[derive(Debug)]
pub(crate) enum Unheld {
    /// GNU's five-byte CODE, after CHARS characters of the text.
    FiveByte { code: u32, chars: usize },
    /// Bytes that are not GNU's internal form.
    Malformed,
}
impl Unheld {
    /// The error for this, the text inserted at character position AT
    /// (1-based, a Lisp position).
    pub(crate) fn message(&self, at: usize) -> String {
        match self {
            Unheld::FiveByte { code, chars } => format!(
                "Cannot insert character #x{code:x} at position {}: buffers do not hold five-byte characters yet",
                at + chars
            ),
            Unheld::Malformed => "invalid Unicode text".into(),
        }
    }
}

/// Newline scans of text read where it lies, a slice or a buffer's rope:
/// a newline byte is never part of another character.
pub(crate) trait Newlines {
    /// The first newline in FROM..TO.
    fn next_newline(&self, from: usize, to: usize) -> Option<usize>;
    /// The last newline in TO..FROM.
    fn previous_newline(&self, from: usize, to: usize) -> Option<usize>;
    /// Up to COUNT newlines of FROM..TO, from FROM on (GNU `find_newline`):
    /// each piece of text is scanned once, however many lines it holds.
    fn newlines_after(&self, from: usize, to: usize, count: usize) -> Found;
    /// Up to COUNT newlines of TO..FROM, from FROM back.
    fn newlines_before(&self, from: usize, to: usize, count: usize) -> Found;
}

/// A search for newlines: how many it found and where the last of them is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Found {
    pub(crate) count: usize,
    pub(crate) last: Option<usize>,
}

/// N lines of motion, either way, as the newlines to find.
pub(crate) fn newline_count(n: i64) -> usize {
    usize::try_from(n.unsigned_abs()).unwrap_or(usize::MAX)
}

impl Found {
    /// How many it found, as lines.
    pub(crate) fn lines(self) -> i64 {
        i64::try_from(self.count).unwrap_or(i64::MAX)
    }
    /// FOUND with up to COUNT in all of BYTES's newlines, BYTES starting at
    /// byte BASE, first to last: a block holding fewer than are still
    /// wanted is counted, not searched, so lines cost their bytes.
    fn forward(self, bytes: &[u8], base: usize, count: usize) -> Self {
        let (mut found, mut at) = (self, base);
        for block in bytes.chunks(NEWLINE_BLOCK) {
            let wanted = count - found.count;
            if wanted == 0 { break; }
            let (here, last) = if wanted <= FEW_NEWLINES {
                match few(memchr::memchr_iter(b'\n', block), wanted) {
                    Ok(i) => return Found { count, last: Some(at + i) },
                    Err(seen) => seen,
                }
            } else {
                (newlines_in(block), None)
            };
            if here >= wanted {
                let i = memchr::memchr_iter(b'\n', block).nth(wanted - 1).unwrap_or(0);
                return Found { count, last: Some(at + i) };
            }
            if here > 0 { found = Found { count: found.count + here, last: last.or_else(|| memchr::memrchr(b'\n', block)).map(|i| at + i) }; }
            at += block.len();
        }
        found
    }
    /// FOUND with up to COUNT in all of BYTES's newlines, BYTES starting at
    /// byte BASE, last to first.
    fn backward(self, bytes: &[u8], base: usize, count: usize) -> Self {
        let (mut found, mut end) = (self, base + bytes.len());
        for block in bytes.rchunks(NEWLINE_BLOCK) {
            let wanted = count - found.count;
            if wanted == 0 { break; }
            let at = end - block.len();
            let (here, last) = if wanted <= FEW_NEWLINES {
                match few(memchr::memrchr_iter(b'\n', block), wanted) {
                    Ok(i) => return Found { count, last: Some(at + i) },
                    Err(seen) => seen,
                }
            } else {
                (newlines_in(block), None)
            };
            if here >= wanted {
                let i = memchr::memrchr_iter(b'\n', block).nth(wanted - 1).unwrap_or(0);
                return Found { count, last: Some(at + i) };
            }
            if here > 0 { found = Found { count: found.count + here, last: last.or_else(|| memchr::memchr(b'\n', block)).map(|i| at + i) }; }
            end = at;
        }
        found
    }
}

/// The bytes a newline scan counts at a time before it searches them.
const NEWLINE_BLOCK: usize = 1024;

/// Up to this many newlines still wanted are searched for one at a time,
/// stopping at the last wanted, rather than the block's all counted first:
/// a line's motion then costs the bytes to its newline, not to the block's
/// edge.
const FEW_NEWLINES: usize = 8;

/// The WANTED-th of the newlines NEWLINES yields, or how many it yielded
/// and the last, when fewer.
fn few(newlines: impl Iterator<Item = usize>, wanted: usize) -> std::result::Result<usize, (usize, Option<usize>)> {
    let (mut seen, mut last) = (0, None);
    for i in newlines {
        seen += 1;
        if seen == wanted { return Ok(i); }
        last = Some(i);
    }
    Err((seen, last))
}

/// How many newlines BYTES holds: memchr's vector count, a fraction of an
/// instruction a byte (a filtered count compiles to 64-bit lanes, ~3.5).
fn newlines_in(bytes: &[u8]) -> usize {
    memchr::memchr_iter(b'\n', bytes).count()
}

impl Newlines for [u8] {
    fn next_newline(&self, from: usize, to: usize) -> Option<usize> {
        memchr::memchr(b'\n', &self[from..to]).map(|i| from + i)
    }
    fn previous_newline(&self, from: usize, to: usize) -> Option<usize> {
        memchr::memrchr(b'\n', &self[to..from]).map(|i| to + i)
    }
    fn newlines_after(&self, from: usize, to: usize, count: usize) -> Found {
        Found::default().forward(&self[from..to], from, count)
    }
    fn newlines_before(&self, from: usize, to: usize, count: usize) -> Found {
        Found::default().backward(&self[to..from], to, count)
    }
}
impl Newlines for Vec<u8> {
    fn next_newline(&self, from: usize, to: usize) -> Option<usize> {
        self.as_slice().next_newline(from, to)
    }
    fn previous_newline(&self, from: usize, to: usize) -> Option<usize> {
        self.as_slice().previous_newline(from, to)
    }
    fn newlines_after(&self, from: usize, to: usize, count: usize) -> Found {
        self.as_slice().newlines_after(from, to, count)
    }
    fn newlines_before(&self, from: usize, to: usize, count: usize) -> Found {
        self.as_slice().newlines_before(from, to, count)
    }
}
impl Newlines for TextBody {
    fn next_newline(&self, from: usize, to: usize) -> Option<usize> {
        self.newline_after(from, to)
    }
    fn previous_newline(&self, from: usize, to: usize) -> Option<usize> {
        self.newline_before(from, to)
    }
    fn newlines_after(&self, from: usize, to: usize, count: usize) -> Found {
        let (mut found, mut at) = (Found::default(), from);
        for chunk in self.chunks_in(from..to) {
            if found.count == count { break; }
            found = found.forward(chunk, at, count);
            at += chunk.len();
        }
        found
    }
    fn newlines_before(&self, from: usize, to: usize, count: usize) -> Found {
        let (mut found, mut end) = (Found::default(), from.min(self.bytes_len));
        while end > to && found.count < count {
            let (chunk, start) = self.chunk_before(end);
            let start = start.max(to);
            let slice = &chunk[start - (end - chunk.len())..];
            found = found.backward(slice, start, count);
            end = start;
        }
        found
    }
}

/// Rope text and the local offsets of its placeholders for GNU-internal
/// BYTES; borrowed when they are plain UTF-8 (no scan beyond validation).
fn internal_to_rope(bytes: &[u8]) -> std::result::Result<(Cow<'_, str>, Vec<u32>), Unheld> {
    if let Ok(s) = std::str::from_utf8(bytes) {
        return Ok((Cow::Borrowed(s), Vec::new()));
    }
    let mut text = Vec::with_capacity(bytes.len());
    let mut raw = Vec::new();
    let (mut rest, mut chars) = (bytes, 0);
    while !rest.is_empty() {
        let (code, width) = crate::lstring::decode_char(rest).ok_or(Unheld::Malformed)?;
        if char::from_u32(code).is_some() {
            text.extend_from_slice(&rest[..width]);
        } else if code > crate::lstring::MAX_5_BYTE_CHAR || code <= 0x1f_ffff {
            // A raw byte, a lone surrogate or a code below #x200000.
            raw.push(text.len() as u32);
            text.push(placeholder_lead(rest[0]));
            text.extend_from_slice(&rest[1..width]);
        } else {
            return Err(Unheld::FiveByte { code, chars });
        }
        rest = &rest[width..];
        chars += 1;
    }
    let text = String::from_utf8(text).map_err(|_| Unheld::Malformed)?;
    Ok((Cow::Owned(text), raw))
}

/// The error a write of GNU-internal BYTES at Lisp position AT signals,
/// found before anything is written or recorded (`internal_to_rope`'s
/// refusal; plain UTF-8 is only validated).
pub(crate) fn check_held(bytes: &[u8], at: usize) -> Result<()> {
    internal_to_rope(bytes).map(drop).map_err(|unheld| unheld.message(at))
}

/// The byte where the character before END starts, for BYTES that lie at
/// BASE, begin on a character and hold the byte before END.
#[inline]
pub(crate) fn char_start_in(bytes: &[u8], base: usize, end: usize) -> usize {
    let mut i = end - 1 - base;
    while i > 0 && bytes[i] & 0xc0 == 0x80 {
        i -= 1;
    }
    base + i
}

/// The bytes from AT to the end of its chunk of ROPE, or of TAIL after it.
fn chunk_from<'a>(rope: &'a ropey_stable::Rope, tail: &'a str, at: usize) -> &'a [u8] {
    let rope_bytes = rope.len_bytes();
    if at >= rope_bytes {
        return tail.as_bytes().get(at - rope_bytes..).unwrap_or(&[]);
    }
    let (chunk, start, ..) = rope.chunk_at_byte(at);
    &chunk.as_bytes()[at - start..]
}

/// A text as it stood, for a thread of its own: the rope shares its storage
/// with the text it came from.
pub(crate) struct FrozenText {
    rope: ropey_stable::Rope,
    tail: String,
    raw: Vec<u32>,
}
impl crate::treesit::Chunks for FrozenText {
    fn chunk_from(&self, at: usize) -> &[u8] {
        chunk_from(&self.rope, &self.tail, at)
    }
    fn raw_in(&self, r: Range<usize>) -> &[u32] {
        raw_in(&self.raw, r)
    }
}
impl crate::treesit::Chunks for TextBody {
    fn chunk_from(&self, at: usize) -> &[u8] {
        TextBody::chunk_from(self, at)
    }
    fn raw_in(&self, r: Range<usize>) -> &[u32] {
        TextBody::raw_in(self, r)
    }
}

/// The offsets of RAW inside RANGE.
fn raw_in(raw: &[u32], range: Range<usize>) -> &[u32] {
    let start = raw.partition_point(|&p| (p as usize) < range.start);
    let end = raw.partition_point(|&p| (p as usize) < range.end);
    &raw[start..end]
}

/// RANGE of the rope replaced by INSERTED bytes whose raw offsets are LOCAL.
fn raw_splice(raw: &mut Vec<u32>, range: Range<usize>, inserted: usize, local: &[u32]) {
    if raw.is_empty() && local.is_empty() {
        return;
    }
    let start = raw.partition_point(|&p| (p as usize) < range.start);
    let end = raw.partition_point(|&p| (p as usize) < range.end);
    let delta = inserted as i64 - (range.end - range.start) as i64;
    for p in &mut raw[end..] {
        *p = (i64::from(*p) + delta) as u32;
    }
    raw.splice(start..end, local.iter().map(|&p| p + range.start as u32));
}

/// Rope BYTES starting at BASE in GNU's internal form.
fn rope_to_internal(bytes: &[u8], base: usize, raw: &[u32]) -> Vec<u8> {
    let mut out = bytes.to_vec();
    for &p in raw_in(raw, base..base + bytes.len()) {
        let at = p as usize - base;
        out[at] = internal_lead(out[at]);
    }
    out
}

/// Rope text S, whose raw bytes are at LOCAL, in GNU's internal form.
fn internal_of<'a>(s: &'a str, local: &[u32]) -> Cow<'a, [u8]> {
    if local.is_empty() { Cow::Borrowed(s.as_bytes()) } else { Cow::Owned(rope_to_internal(s.as_bytes(), 0, local)) }
}

/// The byte a raw placeholder's UTF-8 LEAD and continuation CONT stand for.
fn raw_byte(lead: u8, cont: u8) -> u8 {
    0x80 | (lead & 1) << 6 | (cont & 0x3f)
}

/// copy_text from unibyte to multibyte (insert_from_string, raw-text
/// decoding): every byte above 127 becomes a raw-byte character.
pub(crate) fn octets_to_multibyte(octets: &[u8]) -> Vec<u8> {
    if octets.is_ascii() { return octets.to_vec(); }
    let mut out = Vec::with_capacity(octets.len());
    append_multibyte_octets(&mut out, octets);
    out
}

/// Append unibyte octets in GNU multibyte storage. The two forms of a
/// raw byte have lead bytes C0 and C1, and its low six bits follow.
pub(crate) fn append_multibyte_octets(out: &mut Vec<u8>, octets: &[u8]) {
    let start = out.len();
    out.resize(start + octets.len() * 2, 0);
    let mut target = &mut out[start..];
    for &byte in octets {
        if byte < 128 {
            let (first, rest) = target.split_first_mut().expect("space for the octet");
            *first = byte;
            target = rest;
        } else {
            let (pair, rest) = target.split_first_chunk_mut::<2>().expect("space for the raw character");
            *pair = [0xc0 | ((byte >> 6) & 1), 0x80 | (byte & 0x3f)];
            target = rest;
        }
    }
    let unused = target.len();
    out.truncate(out.len() - unused);
}

/// Unibyte OCTETS as multibyte text: valid UTF-8 sequences of scalars
/// stay, any other byte above 127 becomes a raw-byte character (a file
/// name's bytes, as utf-8 decodes them). Returns the internal bytes and
/// the octet indices that grew a byte.
pub(crate) fn octets_as_multibyte(octets: &[u8]) -> (Vec<u8>, Vec<usize>) {
    as_multibyte(octets, |code| char::from_u32(code).is_some())
}

/// GNU str_as_multibyte over unibyte OCTETS (string-as-multibyte,
/// set-buffer-multibyte): the internal form of a character a buffer holds
/// stays, a lone surrogate's and a code's below #x200000 too; any other
/// byte above 127 becomes a raw-byte character.
/// Divergence from GNU: GNU makes a five-byte form (#x200000..#x3FFF7F)
/// one character; Romacs's text does not hold those, so its bytes stay
/// raw bytes, one character each.
pub(crate) fn internal_as_multibyte(octets: &[u8]) -> (Vec<u8>, Vec<usize>) {
    as_multibyte(octets, |code| code <= 0x1f_ffff)
}

/// OCTETS as multibyte text, the multibyte forms of the codes KEPT accepts
/// kept, every other byte above 127 a raw-byte character; and the octet
/// indices that grew a byte.
fn as_multibyte(octets: &[u8], kept: impl Fn(u32) -> bool) -> (Vec<u8>, Vec<usize>) {
    let mut out = Vec::with_capacity(octets.len());
    let mut grown = Vec::new();
    let mut at = 0;
    while at < octets.len() {
        let tail = &octets[at..];
        match crate::lstring::decode_char(tail) {
            Some((code, width)) if tail[0] < 0x80 || (tail[0] >= 0xc2 && kept(code)) => {
                out.extend_from_slice(&tail[..width]);
                at += width;
            }
            _ => {
                if tail[0] >= 0x80 {
                    grown.push(at);
                    let mut encoded = [0; 5];
                    let n = crate::lstring::char_string(crate::lstring::BYTE8_OFFSET + u32::from(tail[0]), &mut encoded);
                    out.extend_from_slice(&encoded[..n]);
                } else {
                    out.push(tail[0]);
                }
                at += 1;
            }
        }
    }
    (out, grown)
}

/// One buffer's view of its text: the shared [`TextBody`], and this
/// buffer's own point, narrowing, syntax and category tables and identity.
#[derive(Clone, romacs_snapshot::Snapshot)]
pub struct Text {
    // CELL(Held): Text shared by indirect buffers, its properties among it: `TextBody`'s own write
    // methods.
    body: Shared<TextBody>,
    restriction: Range<ByteOffset>,
    pub(crate) state: crate::bytes::BufferState,
    pub(crate) point: ByteOffset,
    pub(crate) syntax_table: Value,
    /// The buffer's category table; nil means the standard one (category.c).
    pub(crate) category_table: Value,
    /// GNU's `ts_linecol_begv/point/zv' caches; tracking once BEGV's is
    /// set (treesit.c).
    pub(crate) ts_linecols: [crate::treesit::Linecol; 3],
}
impl std::ops::Deref for Text {
    type Target = TextBody;
    #[inline]
    fn deref(&self) -> &TextBody {
        &self.body
    }
}
impl std::ops::DerefMut for Text {
    #[inline]
    fn deref_mut(&mut self) -> &mut TextBody {
        &mut self.body
    }
}
impl Text {
    pub fn new(bytes: &[u8]) -> Result<Self> {
        if bytes.is_empty() { return Ok(Self::empty()); }
        let (s, raw) = internal_to_rope(bytes).map_err(|unheld| unheld.message(1))?;
        let rope = ropey_stable::Rope::from_str(&s);
        let chars_len = rope.len_chars();
        Ok(Self::of(TextBody::new(rope, s.len(), chars_len, raw, s.is_ascii())))
    }
    /// An empty text, a new buffer's.
    pub(crate) fn empty() -> Self {
        Self::of(TextBody::empty())
    }
    fn of(body: TextBody) -> Self {
        let len = body.bytes_len;
        Self {
            body: Shared::new(body),
            restriction: ByteOffset(0)..ByteOffset(len),
            state: Default::default(),
            point: ByteOffset(0),
            syntax_table: Value::NIL,
            category_table: Value::NIL,
            ts_linecols: [crate::treesit::EMPTY_LINECOL; 3],
        }
    }
    /// This view emptied, as a killed buffer's is: its text and all that
    /// reads it dropped, in place when no other buffer shares the body
    /// (an indirect relative keeps the shared one); STATE kept.
    pub(crate) fn clear(&mut self) {
        if self.body.is_unique() { *self.body = TextBody::empty(); } else { self.body = Shared::new(TextBody::empty()); }
        self.restriction = ByteOffset(0)..ByteOffset(0);
        self.point = ByteOffset(0);
        self.syntax_table = Value::NIL;
        self.category_table = Value::NIL;
        self.ts_linecols = [crate::treesit::EMPTY_LINECOL; 3];
    }
    /// A view of this text for a new indirect buffer: the same body and
    /// modification counts, with this view's point and narrowing (GNU
    /// `make-indirect-buffer` starts at its base's) and its own identity.
    pub(crate) fn share(&self) -> Self {
        let mut state = crate::bytes::BufferState::default();
        state.modification = self.state.modification.share();
        Self {
            body: self.body.share(),
            restriction: self.restriction.clone(),
            state,
            point: self.point,
            syntax_table: Value::NIL,
            category_table: Value::NIL,
            ts_linecols: [crate::treesit::EMPTY_LINECOL; 3],
        }
    }
    /// The text this view reads.
    /// Whether byte AT is a newline.
    pub(crate) fn newline_at(&self, at: usize) -> bool {
        self.body().chunk_from(at).first() == Some(&b'\n')
    }
    pub(crate) fn body(&self) -> &TextBody {
        &self.body
    }
    /// The body's open edit entry, which a command step takes (typing.rs).
    pub(crate) fn edit_entry(&mut self) -> &mut crate::typing::EditEntry {
        &mut self.body.edits
    }
    /// Whether THIS and OTHER are views of one body.
    #[cfg(test)]
    pub(crate) fn shares_body(&self, other: &Self) -> bool {
        self.body.same(&other.body)
    }
    /// The unibyte storage of this text (set-buffer-multibyte nil): each
    /// raw-byte character becomes its byte, so positions after one move
    /// back (`raw_byte_offsets`); the caller moves the anchors.
    pub(crate) fn binary(&self) -> crate::bytes::ByteBuffer {
        let text = self.as_str().as_bytes();
        let mut bytes = Vec::with_capacity(text.len());
        let mut last = 0;
        let mut raw_bytes = Vec::new();
        for &p in &self.raw {
            let p = p as usize;
            bytes.extend_from_slice(&text[last..p]);
            if raw_byte_lead(text[p]) {
                bytes.push(raw_byte(text[p], text[p + 1]));
                raw_bytes.push(p);
                last = p + 2;
            } else {
                // Another placeholder is its character's internal bytes.
                bytes.push(internal_lead(text[p]));
                last = p + 1;
            }
        }
        bytes.extend_from_slice(&text[last..]);
        let map = |at: ByteOffset| ByteOffset(at.0 - raw_bytes.partition_point(|&p| p < at.0));
        crate::bytes::ByteBuffer {
            state: self.state.clone(),
            bytes,
            syntax_table: self.syntax_table,
            category_table: self.category_table,
            case_tables: [Value::NIL; 4],
            local_keymap: Value::NIL,
            point: map(self.point),
            restriction: map(self.restriction.start)..map(self.restriction.end),
            anchors: crate::anchors::AnchorTree::new(u32::try_from(self.len_bytes()).expect("buffer exceeds anchor coordinate limit")),
            properties: self
                .properties
                .to_map()
                .into_iter()
                .filter(|(at, _)| self.boundary(*at).is_ok())
                .map(|(at, values)| (map(at), values))
                .collect(),
            had_intervals: self.properties.has_intervals(),
            per_buffer: Default::default(),
            held: None,
            mirror: None,
        }
    }
    /// The multibyte text of unibyte B (set-buffer-multibyte t): valid
    /// UTF-8 stays, other bytes become raw-byte characters, two bytes
    /// each, so positions after one move forward. Returns the text and
    /// the octet indices that grew, for the caller's anchors.
    pub(crate) fn decode_binary(b: &crate::bytes::ByteBuffer) -> Result<(Self, Vec<usize>)> {
        let (internal, grown) = internal_as_multibyte(&b.bytes);
        let map = |at: ByteOffset| ByteOffset(at.0 + grown.partition_point(|&g| g < at.0));
        let mut text = Self::new(&internal)?;
        // Point and the narrowing inside a character move past it, as
        // GNU's advance_to_char_boundary does.
        let past = |at: ByteOffset| {
            let s = text.as_str();
            ByteOffset((map(at).0..s.len()).find(|&i| s.is_char_boundary(i)).unwrap_or(s.len()))
        };
        let (point, restriction) = (past(b.point), past(b.restriction.start)..past(b.restriction.end));
        let properties: std::collections::BTreeMap<ByteOffset, _> = b.properties.iter().map(|(&at, values)| (map(at), values.clone())).collect();
        for &p in properties.keys() {
            text.boundary(p)?;
        }
        text.point = point;
        text.state = b.state.clone();
        text.syntax_table = b.syntax_table;
        text.category_table = b.category_table;
        text.restriction = restriction;
        text.properties = crate::properties::BodyProperties::new(Properties::from_map(&properties));
        for (&at, values) in &properties {
            if at.0 < text.len_bytes() {
                let width = text.as_str()[at.0..].chars().next().unwrap().len_utf8();
                for (key, value) in values {
                    text.properties
                        .put(at..ByteOffset(at.0 + width), *key, *value);
                }
            }
        }
        Ok((text, grown))
    }
    /// The offsets of the placeholders that stand for raw bytes, which
    /// `binary` makes one byte each, in order.
    pub(crate) fn raw_byte_offsets(&self) -> Vec<u32> {
        self.raw.iter().copied().filter(|&p| self.byte_at(p as usize).is_some_and(raw_byte_lead)).collect()
    }
    pub fn accessible(&self) -> Range<ByteOffset> {
        self.restriction.clone()
    }
    pub fn narrow(&mut self, r: Range<ByteOffset>) -> Result<()> {
        self.validate_range(&r)?;
        self.point = self.point.clamp(r.start, r.end);
        self.restriction = r;
        Ok(())
    }
    pub fn widen(&mut self) {
        self.restriction = ByteOffset(0)..ByteOffset(self.len_bytes());
    }
    /// Set this view's narrowing and point, where another view's edit of
    /// the shared body moved them (`Vm::family_fetch`).
    pub(crate) fn set_view(&mut self, restriction: Range<ByteOffset>, point: ByteOffset) {
        debug_assert!(restriction.start <= point && point <= restriction.end && restriction.end.0 <= self.len_bytes());
        self.restriction = restriction;
        self.point = point;
    }
    #[inline(never)]
    pub(crate) fn append_utf8(&mut self, s: &str) -> bool {
        if s.len() > 512 || self.point.0 != self.len_bytes() {
            return false;
        }
        let chars = s.chars().count();
        if chars > 128 {
            return false;
        }
        if s.is_empty() {
            return true;
        }
        let at = self.point.0;
        let linecols = self.ts_linecols_before(at..at);
        self.body.append_body(s, chars);
        self.point.0 += s.len();
        self.restriction.end.0 += s.len();
        self.state.record_text_change(chars);
        self.ts_record(at..at, s.len(), linecols, s.len());
        true
    }
    pub fn replace(&mut self, r: Range<ByteOffset>, inserted: &[u8]) -> Result<()> {
        self.validate_range(&r)?;
        let (s, local) = internal_to_rope(inserted).map_err(|unheld| self.body.unheld(r.start, unheld))?;
        if r.is_empty() && s.is_empty() {
            return Ok(());
        }
        // All retained state is byte-canonical. Conversion is only for index ranks.
        let shift = |p: ByteOffset| {
            ByteOffset(if p < r.start {
                p.0
            } else if p <= r.end {
                r.start.0 + s.len()
            } else {
                p.0 - (r.end.0 - r.start.0) + s.len()
            })
        };
        let linecols = self.ts_linecols_before(r.start.0..r.end.0);
        let changed = self.body.replace_body(&r, &s, &local);
        self.ts_record(r.start.0..r.end.0, s.len(), linecols, r.end.0 - r.start.0 + s.len());
        self.point = shift(self.point);
        let old = self.restriction.clone();
        self.restriction = (if old.start <= r.start {
            old.start
        } else {
            shift(old.start)
        })..shift(old.end);
        self.state.record_text_change(changed);
        Ok(())
    }
    /// Rewrite the one character of R as REPLACEMENT, of another byte
    /// length, its properties stretched over the new text and point and
    /// the restriction kept at their characters. The caller records the
    /// change and moves the anchors (`AnnotatedBuffer::rewrite_character').
    pub(crate) fn rewrite_unanchored(&mut self, r: Range<ByteOffset>, replacement: &[u8]) -> Result<()> {
        self.validate_range(&r)?;
        let (s, local) = internal_to_rope(replacement).map_err(|unheld| self.body.unheld(r.start, unheld))?;
        let shift = |p: ByteOffset| if p < r.end { p } else { ByteOffset(p.0 - (r.end.0 - r.start.0) + s.len()) };
        self.point = shift(self.point);
        self.restriction = shift(self.restriction.start)..shift(self.restriction.end);
        let linecols = self.ts_linecols_before(r.start.0..r.end.0);
        let start = r.start.0;
        let old = r.end.0;
        self.body.rewrite_body(r, &s, &local);
        self.ts_record(start..old, s.len(), linecols, old - start + s.len());
        Ok(())
    }
    /// `TextBody::overwrite' of R by REPLACEMENT, character for character
    /// (casing, subst-char-in-region, translate-region), recorded for
    /// tree-sitter: editfns.c records each changed character, one record of
    /// the run is the same edit. Redisplay's budget is charged as those
    /// records would charge it, each changed character's old and new width,
    /// so a few changes far apart still show before their parse.
    pub(crate) fn overwrite(&mut self, r: Range<ByteOffset>, replacement: &[u8]) -> Result<()> {
        let charge = if self.body.treesit.is_empty() { 0 } else { self.body.changed_characters_width(r.clone(), replacement)? };
        self.overwrite_charged(r, replacement, charge)
    }
    /// `overwrite' of R where characters move (transpose-regions): the
    /// budget is charged the whole span, old and new.
    pub(crate) fn overwrite_moving(&mut self, r: Range<ByteOffset>, replacement: &[u8]) -> Result<()> {
        let charge = 2 * (r.end.0 - r.start.0);
        self.overwrite_charged(r, replacement, charge)
    }
    fn overwrite_charged(&mut self, r: Range<ByteOffset>, replacement: &[u8], charge: usize) -> Result<()> {
        let linecols = self.ts_linecols_before(r.start.0..r.end.0);
        self.body.overwrite(r.clone(), replacement)?;
        self.ts_record(r.start.0..r.end.0, r.end.0 - r.start.0, linecols, charge);
        Ok(())
    }
    /// The linecols of a change's start and old end in a buffer tracking
    /// them (treesit_linecol_maybe), from the point cache.
    fn ts_linecols_before(&self, r: Range<usize>) -> Option<(crate::treesit::Linecol, crate::treesit::Linecol)> {
        if self.body.treesit.is_empty() || self.ts_linecols[0].bytepos == 0 {
            return None;
        }
        let start = crate::treesit::linecol_of_pos(&self.body, r.start as i64 + 1, self.ts_linecols[1]);
        Some((start, crate::treesit::linecol_of_pos(&self.body, r.end as i64 + 1, start)))
    }
    /// treesit_record_change of the change of OLD to INSERTED bytes, made:
    /// every parser's tree edited, CHARGE bytes against redisplay's budget
    /// (`Unshown`), the linecol caches moved, and the body's open edit
    /// entry told (typing.rs): every body write comes here.
    fn ts_record(&mut self, old: Range<usize>, inserted: usize, linecols: Option<(crate::treesit::Linecol, crate::treesit::Linecol)>, charge: usize) {
        let len = self.len_bytes();
        self.body.edits.record(old.start, inserted, len);
        self.body.unshown.charge(charge);
        if self.body.treesit.is_empty() {
            return;
        }
        let (start, old_end, new_end) = (old.start as i64 + 1, old.end as i64 + 1, (old.start + inserted) as i64 + 1);
        let linecols = linecols.map(|(s, o)| (s, o, crate::treesit::linecol_of_pos(&self.body, new_end, s)));
        self.body.treesit.record(crate::treesit::Change { start, old_end, new_end, linecols }, &self.body);
        if let Some(change) = linecols {
            let (begv, zv) = (self.restriction.start.0 as i64 + 1, self.restriction.end.0 as i64 + 1);
            let body = &*self.body;
            self.ts_linecols = [
                crate::treesit::linecol_by_change(body, self.ts_linecols[0], change, begv),
                change.2,
                crate::treesit::linecol_by_change(body, self.ts_linecols[2], change, zv),
            ];
        }
    }
    /// This view's own values; the body's are its owner's to visit.
    pub(crate) fn visit_view_values(&mut self, visit: &mut impl FnMut(&mut Value)) {
        visit(&mut self.syntax_table);
        visit(&mut self.category_table);
    }
}
const TAIL_BYTES: usize = 1024;

impl TextBody {
    /// The revision of this text (typing.rs `EditEntry`).
    pub(crate) fn edits_revision(&self) -> u64 {
        self.edits.revision()
    }
    /// Characters START..END replaced by INSERTED ones: the caches derived
    /// from the text follow.
    fn edit_derived(&mut self, start: usize, end: usize, inserted: usize) {
        self.syntax.get_mut().edit(start, end, inserted);
        self.markdown.get_mut().edit(start, end, inserted);
    }
    /// `Text::append_utf8`'s edit of the body: S, of CHARS characters,
    /// after its end.
    fn append_body(&mut self, s: &str, chars: usize) {
        self.sync_syntax_properties();
        let end = self.bytes_len;
        self.invalidate_reads_for(end..end, s);
        self.search.replace(end..end, || Cow::Borrowed(s.as_bytes()));
        if self.tail.len() + s.len() > TAIL_BYTES {
            self.flush_tail();
        }
        self.edit_derived(self.chars_len, self.chars_len, chars);
        self.tail.push_str(s);
        self.tail_chars += chars;
        self.bytes_len += s.len();
        self.chars_len += chars;
        self.is_ascii &= s.is_ascii();
    }
    /// `Text::replace`'s edit of the body: R replaced by S. Returns the
    /// characters changed, deleted and inserted.
    fn replace_body(&mut self, r: &Range<ByteOffset>, s: &str, local: &[u32]) -> usize {
        let removed_bytes = r.end.0 - r.start.0;
        let bytes = self.bytes_len - removed_bytes + s.len();
        let prefix = self.bytes_len - self.tail.len();
        // Keep small text in the tail, or keep it alongside an indexed
        // prefix. Splitting medium text leaves a single Ropey leaf whose
        // line and character counts must be rescanned at each lookup.
        let keep_tail = bytes <= TAIL_BYTES || prefix >= TAIL_BYTES;
        let in_tail = keep_tail
            && r.start.0 >= prefix
            && local.is_empty()
            && self.tail.len() - removed_bytes + s.len() <= TAIL_BYTES;
        // A prefix edit can leave the pending append in place. Flush only
        // when an edit reaches the tail and cannot stay in it.
        if !keep_tail || (!in_tail && r.end.0 > prefix) {
            self.flush_tail();
        }
        self.sync_syntax_properties();
        raw_splice(&mut self.raw, r.start.0..r.end.0, s.len(), local);
        self.search.replace(r.start.0..r.end.0, || internal_of(s, local));
        let property_work = self.properties.replace(r.clone(), s.len());
        #[cfg(test)]
        {
            self.property_edit_visits = property_work;
        }
        #[cfg(not(test))]
        let _ = property_work;
        self.invalidate_reads_for(r.start.0..r.end.0, s);

        let (start, end, inserted) = if in_tail {
            let from = r.start.0 - prefix;
            let to = r.end.0 - prefix;
            let (start, removed) = if self.is_ascii {
                (r.start.0, removed_bytes)
            } else {
                let start = self.chars_len - self.tail_chars + self.tail[..from].chars().count();
                (start, self.tail[from..to].chars().count())
            };
            let inserted = s.chars().count();
            self.tail.replace_range(from..to, s);
            self.tail_chars = self.tail_chars - removed + inserted;
            (start, start + removed, inserted)
        } else {
            // The edit API already validated the UTF-8 boundaries. The
            // indexed byte ranks don't disturb the read-coordinate cursor.
            let (start, end) = if self.is_ascii {
                (r.start.0, r.end.0)
            } else {
                (self.rope.byte_to_char(r.start.0), self.rope.byte_to_char(r.end.0))
            };
            if start != end {
                self.rope.remove(start..end);
            }
            if !s.is_empty() {
                self.rope.insert(start, s);
            }
            let inserted = self.rope.len_chars() + self.tail_chars + (end - start) - self.chars_len;
            (start, end, inserted)
        };
        self.bytes_len = bytes;
        self.chars_len = self.chars_len - (end - start) + inserted;
        self.is_ascii = self.bytes_len == self.chars_len;
        self.edit_derived(start, end, inserted);
        end - start + inserted
    }
    /// `Text::rewrite_unanchored`'s edit of the body.
    fn rewrite_body(&mut self, r: Range<ByteOffset>, replacement: &str, local: &[u32]) {
        self.flush_tail();
        self.sync_syntax_properties();
        raw_splice(&mut self.raw, r.start.0..r.end.0, replacement.len(), local);
        self.search.replace(r.start.0..r.end.0, || internal_of(replacement, local));
        let start = if self.is_ascii { r.start.0 } else { self.rope.byte_to_char(r.start.0) };
        let end = if self.is_ascii { r.end.0 } else { self.rope.byte_to_char(r.end.0) };
        self.invalidate_reads_for(r.start.0..r.end.0, replacement);
        self.properties.resize_character(r, replacement.len());
        self.edit_derived(start, end, replacement.chars().count());
        self.rope.remove(start..end);
        self.rope.insert(start, replacement);
        self.bytes_len = self.rope.len_bytes();
        self.chars_len = self.rope.len_chars();
        self.is_ascii = self.bytes_len == self.chars_len;
    }
    /// Give the parse-state summaries the `syntax-table' property changes
    /// made since they last read them, while the byte ranges still mean
    /// what they did.
    pub(crate) fn sync_syntax_properties(&mut self) {
        let changes = self.properties.take_syntax_changes();
        if changes.all {
            self.syntax.get_mut().forget();
        }
        self.syntax.get_mut().stats.log_overflows += u64::from(changes.hull);
        for range in changes.ranges {
            let char_of = |byte: usize| self.char_of_byte(ByteOffset(byte.min(self.bytes_len))).map_or(self.chars_len, |c| c.0);
            let (start, end) = (char_of(range.start), char_of(range.end));
            self.syntax.get_mut().touch(start, end);
        }
    }
    pub(crate) fn visit_values(&mut self, reading: crate::properties::Reading, visit: &mut impl FnMut(&mut Value)) {
        self.properties.visit_values(reading, visit);
        self.treesit.visit_values(visit);
    }
    /// The bytes from AT to the end of its rope chunk (or the tail), for a
    /// parse's reader; empty at the end.
    #[inline]
    pub(crate) fn chunk_from(&self, at: usize) -> &[u8] {
        chunk_from(&self.rope, &self.tail, at)
    }
    /// What a parse on another thread reads of this text.
    pub(crate) fn frozen(&self) -> FrozenText {
        FrozenText { rope: self.rope.clone(), tail: self.tail.clone(), raw: self.raw.clone() }
    }
    /// The first newline in FROM..LIMIT (0-based bytes).
    pub(crate) fn newline_after(&self, from: usize, limit: usize) -> Option<usize> {
        let mut at = from;
        while at < limit {
            let chunk = self.chunk_from(at);
            let chunk = &chunk[..chunk.len().min(limit - at)];
            if chunk.is_empty() { return None; }
            if let Some(i) = memchr::memchr(b'\n', chunk) { return Some(at + i); }
            at += chunk.len();
        }
        None
    }
    /// The last newline in LIMIT..FROM (0-based bytes).
    pub(crate) fn newline_before(&self, from: usize, limit: usize) -> Option<usize> {
        let mut end = from.min(self.bytes_len);
        while end > limit {
            let (chunk, start) = self.chunk_before(end);
            let start = start.max(limit);
            let slice = &chunk[start - (end - chunk.len())..];
            if let Some(i) = memchr::memrchr(b'\n', slice) { return Some(start + i); }
            end = start;
        }
        None
    }
    /// The bytes of R, chunk by chunk, read where they lie.
    pub(crate) fn chunks_in(&self, r: Range<usize>) -> impl Iterator<Item = &[u8]> + '_ {
        let mut at = r.start;
        std::iter::from_fn(move || {
            let chunk = self.chunk_from(at);
            let chunk = &chunk[..chunk.len().min(r.end.saturating_sub(at))];
            at += chunk.len();
            (!chunk.is_empty()).then_some(chunk)
        })
    }
    /// The UTF-8 text of R, chunk by chunk, without re-validating UTF-8.
    pub(crate) fn str_chunks_in(&self, r: Range<usize>) -> impl Iterator<Item = &str> + '_ {
        let mut at = r.start;
        let rope_bytes = self.rope.len_bytes();
        std::iter::from_fn(move || {
            if at >= r.end { return None; }
            let chunk: &str = if at >= rope_bytes {
                self.tail.get(at - rope_bytes..)?
            } else {
                let (c, start, ..) = self.rope.chunk_at_byte(at);
                c.get(at - start..)?
            };
            let slice = chunk.get(..chunk.len().min(r.end - at))?;
            at += slice.len();
            (!slice.is_empty()).then_some(slice)
        })
    }
    /// The byte where the character before byte AT starts; 0 at the start.
    pub(crate) fn char_start_before(&self, at: usize) -> usize {
        // A chunk never splits a character: scan back within the one
        // holding the byte before AT.
        let start = |bytes: &[u8], base: usize| char_start_in(bytes, base, at);
        let rope_bytes = self.bytes_len - self.tail.len();
        match self.flat.get() {
            _ if at == 0 => 0,
            Some(flat) => start(flat.as_bytes(), 0),
            None if at > rope_bytes => start(self.tail.as_bytes(), rope_bytes),
            None => {
                let cursor = self.chunk_for_byte(at - 1);
                start(cursor.text.as_bytes(), cursor.byte)
            }
        }
    }
    /// The bytes of the chunk holding the byte before END, up to END, and
    /// where that chunk starts.
    pub(crate) fn chunk_before(&self, end: usize) -> (&[u8], usize) {
        let rope_bytes = self.bytes_len - self.tail.len();
        if end > rope_bytes {
            return (&self.tail.as_bytes()[..end - rope_bytes], rope_bytes);
        }
        let (chunk, start, ..) = self.rope.chunk_at_byte(end - 1);
        (&chunk.as_bytes()[..end - start], start)
    }
    pub fn as_str(&self) -> &str {
        self.flat_moved.set(0);
        self.flat.get_or_init(|| {
            count_copied(self.bytes_len);
            let mut text = self.rope.to_string();
            text.push_str(&self.tail);
            text
        })
    }
    /// Raw stored annotations, including explicit nil; no visual defaults.
    #[cfg(test)]
    pub(crate) fn property(&self, at: ByteOffset, key: &str) -> Result<Option<Value>> {
        self.boundary(at)?;
        Ok(self.properties.get_property(at, Key::test(key)))
    }
    #[cfg(test)]
    pub(crate) fn put_property(
        &mut self,
        range: Range<ByteOffset>,
        key: &str,
        value: Value,
    ) -> Result<()> {
        self.validate_range(&range)?;
        self.properties.put(range, Key::test(key), value);
        Ok(())
    }
    pub fn next_property_change(&self, at: ByteOffset, limit: ByteOffset) -> Result<ByteOffset> {
        self.validate_range(&(at..limit))?;
        Ok(self.properties.next_change(at, limit))
    }
    /// The text in GNU's internal form (raw bytes as C0/C1 forms).
    pub fn bytes(&self) -> &[u8] {
        if self.raw.is_empty() {
            return self.as_str().as_bytes();
        }
        self.flat_internal.get_or_init(|| { count_copied(self.bytes_len); rope_to_internal(self.as_str().as_bytes(), 0, &self.raw) })
    }
    /// A run of the text that holds NEED and lies within BOUNDS (byte
    /// ranges) and that [`Self::search_bytes`] reads contiguously, in GNU's
    /// internal form, for a search: the flat text when it is current;
    /// otherwise the search view, built once and then kept up to date by
    /// each edit, so a search after an edit costs what it reads
    /// (text_gap.rs).
    pub(crate) fn search_window(&mut self, need: Range<usize>, bounds: Range<usize>) -> Range<usize> {
        if let Some(window) = self.flat_search_window(&bounds) {
            return window;
        }
        let view = match &mut self.search.0 {
            Some(view) => view,
            empty => empty.insert(gap::GapText::new(
                self.rope.chunks().chain(std::iter::once(self.tail.as_str())).map(str::as_bytes),
                self.bytes_len,
                &self.raw,
            )),
        };
        view.window(need, bounds)
    }
    /// The window [`Self::search_window`] gives without building or moving
    /// the search view: BOUNDS while the flat text is current, else None.
    pub(crate) fn flat_search_window(&self, bounds: &Range<usize>) -> Option<Range<usize>> {
        self.flat_current().then(|| bounds.clone())
    }
    /// The bytes of WINDOW, a run [`Self::search_window`] gave since the
    /// last edit.
    pub(crate) fn search_bytes(&self, window: Range<usize>) -> &[u8] {
        if let Some(flat) = self.current_flat_bytes() {
            return &flat[window];
        }
        match &self.search.0 {
            Some(view) => view.slice(window),
            None => &self.bytes()[window],
        }
    }
    /// [`Self::bytes`] while it is built and current, borrowed as it is: a
    /// search reads it without renewing the flat text's move budget, which
    /// only whole-text readers renew, so a loop of searches and edits drops
    /// it once the edits have moved as much as it holds.
    fn current_flat_bytes(&self) -> Option<&[u8]> {
        if self.raw.is_empty() { self.flat.get().map(String::as_bytes) } else { self.flat_internal.get().map(Vec::as_slice) }
    }
    /// Whether [`Self::bytes`] is built and current.
    fn flat_current(&self) -> bool {
        self.current_flat_bytes().is_some()
    }
    /// R of the text in GNU's internal form; borrowed unless a raw byte
    /// is in it.
    pub fn internal(&self, r: Range<ByteOffset>) -> Result<Cow<'_, [u8]>> {
        let text = self.slice(r.clone())?;
        if raw_in(&self.raw, r.start.0..r.end.0).is_empty() {
            return Ok(match text {
                Cow::Borrowed(s) => Cow::Borrowed(s.as_bytes()),
                Cow::Owned(s) => Cow::Owned(s.into_bytes()),
            });
        }
        Ok(Cow::Owned(rope_to_internal(text.as_bytes(), r.start.0, &self.raw)))
    }
    /// The old and new widths, in internal form, of each character of R
    /// that REPLACEMENT, internal and character for character, changes; when
    /// the two do not pair up, both whole.
    pub(crate) fn changed_characters_width(&self, r: Range<ByteOffset>, replacement: &[u8]) -> Result<usize> {
        // A character's width in internal form, from its lead byte.
        let width = |s: &[u8]| match s[0] { 0..=0x7f => 1, 0xc0..=0xdf => 2, 0xe0..=0xef => 3, 0xf0..=0xf7 => 4, 0xf8 => 5, _ => 0 };
        let old = self.internal(r)?;
        let (mut a, mut b, mut changed) = (&old[..], replacement, 0);
        // NOPOLL: the overwrite's span, walked once beside the overwrite's own copy of it, only in a buffer
        // with parsers, inside an edit whose hooks ran and which a quit must not cut (a3 REPORT C8, row 1 parsed).
        while !a.is_empty() && !b.is_empty() {
            let (m, n) = (width(a), width(b));
            if m == 0 || n == 0 || m > a.len() || n > b.len() { break; }
            if a[..m] != b[..n] { changed += m + n; }
            (a, b) = (&a[m..], &b[n..]);
        }
        Ok(if a.is_empty() && b.is_empty() { changed } else { old.len() + replacement.len() })
    }
    /// R of the text as a multibyte Lisp string with its properties, raw
    /// bytes kept.
    pub(crate) fn lisp_string(&self, r: Range<ByteOffset>) -> Result<crate::data::LispString> {
        use crate::data::LispString;
        let mut s = if self.is_ascii {
            self.validate_range(&r)?;
            let start = r.start.0;
            let end = r.end.0;
            let bytes = if let Some(flat) = self.flat.get() {
                crate::data::StrBytes::from_slice(&flat.as_bytes()[start..end])
            } else {
                let mut bytes = crate::data::StrBytes::with_capacity(end - start);
                let mut at = start;
                while at < end {
                    let chunk = self.chunk_from(at);
                    let part = &chunk[..chunk.len().min(end - at)];
                    bytes.extend_from_slice(part);
                    at += part.len();
                }
                bytes
            };
            LispString::from_ascii(bytes, true)
        } else {
            LispString::from_bytes(crate::data::StrBytes::from_slice(&self.internal(r.clone())?), true)
        };
        if self.properties.has_intervals() { s.properties.set(self.properties.slice(r)); }
        Ok(s)
    }
    /// R of the text with each placeholder in it replaced by the stand-in of
    /// its width from STAND_INS: a reader that takes the text as Unicode
    /// sees no character a placeholder borrows, at the same offsets.
    pub(crate) fn slice_standing_in(&self, r: Range<ByteOffset>, stand_ins: &[&str; 3]) -> Result<Cow<'_, str>> {
        let text = self.slice(r.clone())?;
        let listed = raw_in(&self.raw, r.start.0..r.end.0);
        if listed.is_empty() {
            return Ok(text);
        }
        let mut text = text.into_owned();
        for &p in listed {
            let at = p as usize - r.start.0;
            let len = placeholder_len(text.as_bytes()[at]);
            text.replace_range(at..at + len, stand_ins[len - 2]);
        }
        Ok(Cow::Owned(text))
    }
    /// The error for UNHELD, text written at byte AT.
    fn unheld(&self, at: ByteOffset, unheld: Unheld) -> String {
        unheld.message(self.char_of_byte(at).map_or(0, |c| c.0) + 1)
    }
    /// Whether any raw byte is in the text.
    #[inline]
    pub fn has_raw(&self) -> bool {
        !self.raw.is_empty()
    }
    /// Whether the character starting at byte B is a raw byte.
    #[inline]
    pub fn is_raw_at(&self, b: usize) -> bool {
        !self.raw.is_empty() && self.raw.binary_search(&(b as u32)).is_ok()
    }
    /// The raw-byte offsets inside R.
    pub fn raw_in(&self, r: Range<usize>) -> &[u32] {
        raw_in(&self.raw, r)
    }
    /// The character code of the scalar CH read at byte B: a placeholder
    /// listed in `raw` is the character it stands for.
    #[inline]
    pub fn code_at(&self, b: usize, ch: char) -> u32 {
        let code = u32::from(ch);
        if !self.raw.is_empty() && placeholder_scalar(code) && self.is_raw_at(b) { placeholder_code(ch) } else { code }
    }
    /// The code the width rule counts for the scalar CH read at byte B: a
    /// raw byte's placeholder shows as `\NNN', four columns like a C1
    /// control; another placeholder as the character it stands for.
    #[inline]
    pub(crate) fn column_code(&self, b: usize, ch: char) -> u32 {
        match self.code_at(b, ch) {
            code if code > crate::lstring::MAX_5_BYTE_CHAR => 0x80,
            code => code,
        }
    }
    pub fn len_chars(&self) -> usize {
        self.chars_len
    }
    #[inline]
    pub fn len_bytes(&self) -> usize {
        self.bytes_len
    }
    pub fn is_ascii(&self) -> bool {
        self.is_ascii
    }
    #[inline]
    pub fn byte_of_char(&self, c: CharOffset) -> Result<ByteOffset> {
        if c.0 > self.len_chars() {
            return Err("index out of range".into());
        }
        // The ends need no chunk: a restriction's edges are read on every
        // field and property check, and fetching them evicts the chunk
        // point's reads are using.
        if self.is_ascii || c.0 == 0 {
            return Ok(ByteOffset(c.0));
        }
        if c.0 == self.chars_len {
            return Ok(ByteOffset(self.bytes_len));
        }
        let prefix_chars = self.chars_len - self.tail_chars;
        if c.0 >= prefix_chars {
            return Ok(ByteOffset(
                self.bytes_len - self.tail.len()
                    + str_indices::chars::to_byte_idx(&self.tail, c.0 - prefix_chars),
            ));
        }
        let (prior_char, prior_byte) = self.coordinate.get();
        if c.0 == prior_char {
            return Ok(ByteOffset(prior_byte));
        }
        if c.0.abs_diff(prior_char) <= NEAR_CHARS {
            let chunk = self.chunk.borrow();
            if chunk.holds(prior_byte)
                && let Some(at) = chunk.step(prior_byte - chunk.byte, c.0 as i64 - prior_char as i64)
            {
                let at = chunk.byte + at;
                self.coordinate.set((c.0, at));
                return Ok(ByteOffset(at));
            }
        }
        let chunk = self.chunk_for_char(c.0);
        let at = chunk.byte_of_char(c.0 - chunk.scalar);
        self.coordinate.set((c.0, chunk.byte + at));
        Ok(ByteOffset(chunk.byte + at))
    }
    /// The byte N characters from byte FROM, when the cached chunk holds
    /// both and N is short; None leaves the move to the conversions. A
    /// step from the cached pair keeps it.
    pub fn step_chars(&self, from: ByteOffset, n: i64) -> Option<ByteOffset> {
        if self.is_ascii || n.unsigned_abs() as usize > NEAR_CHARS || from.0 >= self.bytes_len - self.tail.len() {
            return None;
        }
        let chunk = self.chunk.borrow();
        if !chunk.holds(from.0) {
            return None;
        }
        let at = chunk.byte + chunk.step(from.0 - chunk.byte, n)?;
        let (prior_char, prior_byte) = self.coordinate.get();
        if prior_byte == from.0 {
            self.coordinate.set(((prior_char as i64 + n) as usize, at));
        }
        Some(ByteOffset(at))
    }
    pub fn char_of_byte(&self, b: ByteOffset) -> Result<CharOffset> {
        #[cfg(test)]
        CHAR_CONVERSIONS.with(|c| c.set(c.get() + 1));
        if b.0 > self.bytes_len {
            return Err("index out of range".into());
        }
        if self.is_ascii || b.0 == 0 {
            return Ok(CharOffset(b.0));
        }
        if b.0 == self.bytes_len {
            return Ok(CharOffset(self.chars_len));
        }
        let (prior_char, prior_byte) = self.coordinate.get();
        if b.0 == prior_byte {
            return Ok(CharOffset(prior_char));
        }
        self.boundary(b)?;
        let prefix_bytes = self.bytes_len - self.tail.len();
        if b.0 >= prefix_bytes {
            return Ok(CharOffset(
                self.chars_len - self.tail_chars
                    + str_indices::chars::from_byte_idx(&self.tail, b.0 - prefix_bytes),
            ));
        }
        if b.0.abs_diff(prior_byte) <= NEAR_BYTES {
            let chunk = self.chunk.borrow();
            if chunk.holds(prior_byte) && chunk.holds(b.0) {
                let (low, high) = (prior_byte.min(b.0) - chunk.byte, prior_byte.max(b.0) - chunk.byte);
                let between = chunk.starts(low, high);
                let at = if b.0 > prior_byte { prior_char + between } else { prior_char - between };
                self.coordinate.set((at, b.0));
                return Ok(CharOffset(at));
            }
        }
        let chunk = self.chunk_for_byte(b.0);
        let at = chunk.scalar + chunk.char_of_byte(b.0 - chunk.byte);
        self.coordinate.set((at, b.0));
        Ok(CharOffset(at))
    }
    fn promote_chunk(&self, c: usize) -> bool {
        let mut cold = self.cold_chunks.borrow_mut();
        let Some((&key, cached)) = cold.range(..=c).next_back() else {
            return false;
        };
        if c >= cached.scalar + cached.chars {
            return false;
        }
        let cached = cold.remove(&key).unwrap();
        let mut order = self.cold_order.borrow_mut();
        let index = order
            .iter()
            .position(|&k| k == key)
            .expect("cached chunk queued");
        order.remove(index);
        let previous = self.chunk.replace(cached);
        if !previous.text.is_empty() {
            order.push_back(previous.scalar);
            cold.insert(previous.scalar, previous);
        }
        true
    }
    fn retain_chunk(&self) {
        let previous = self.chunk.take();
        if !previous.text.is_empty() {
            let mut cold = self.cold_chunks.borrow_mut();
            let mut order = self.cold_order.borrow_mut();
            if cold.len() == 31 {
                *self.chunk.borrow_mut() = cold.remove(&order.pop_front().unwrap()).unwrap();
            }
            order.push_back(previous.scalar);
            cold.insert(previous.scalar, previous);
        }
    }
    fn cache_chunk(&self, text: &str, byte: usize, scalar: usize) {
        self.chunk.borrow_mut().fill(text, byte, scalar);
        #[cfg(test)]
        self.coordinate_steps.set(self.coordinate_steps.get() + 2);
    }
    fn chunk_for_char(&self, c: usize) -> std::cell::Ref<'_, ChunkCursor> {
        let hit = {
            let cur = self.chunk.borrow();
            c >= cur.scalar && c < cur.scalar + cur.chars
        };
        if !hit && !self.promote_chunk(c) {
            self.retain_chunk();
            let (s, b, c, _) = self.rope.chunk_at_char(c);
            self.cache_chunk(s, b, c);
        }
        self.chunk.borrow()
    }
    fn chunk_for_byte(&self, b: usize) -> std::cell::Ref<'_, ChunkCursor> {
        let hit = {
            let cur = self.chunk.borrow();
            b >= cur.byte && b < cur.byte + cur.text.len()
        };
        if !hit {
            let cached = self
                .cold_chunks
                .borrow()
                .values()
                .find(|cur| b >= cur.byte && b < cur.byte + cur.text.len())
                .map(|cur| cur.scalar);
            if !cached.is_some_and(|c| self.promote_chunk(c)) {
                self.retain_chunk();
                let (s, b, c, _) = self.rope.chunk_at_byte(b);
                self.cache_chunk(s, b, c);
            }
        }
        self.chunk.borrow()
    }
    /// `invalidate_reads' for R of the text replaced by S: the flat text
    /// stays, changed in place, for redisplay reads it after every key and
    /// building it costs the whole text. Edits that have moved more of it
    /// than it holds since a whole-text read (searches borrow it without
    /// renewing, `search_bytes') drop it, as a loop of edits would
    /// otherwise pay its length each time (text_gap.rs's rule). An edit
    /// that keeps the length moves nothing after it, so it costs its own
    /// bytes only.
    fn invalidate_reads_for(&mut self, r: Range<usize>, s: &str) {
        let flat = self.flat.take().filter(|flat| {
            let moved = if s.len() == r.len() { 0 } else { flat.len() - r.end };
            self.flat_moved.set(self.flat_moved.get() + moved);
            self.flat_moved.get() <= flat.len()
        });
        self.invalidate_reads();
        if let Some(mut flat) = flat {
            count_copied(if s.len() == r.len() { s.len() } else { flat.len() - r.end });
            flat.replace_range(r, s);
            self.flat = flat.into();
        }
    }
    /// A terminal batch can trim at the front and append at the tail.
    /// Rebuild contiguous views when a reader asks, rather than moving
    /// the entire retained text between these edits.
    pub(crate) fn discard_contiguous_views(&mut self) {
        self.flat.take();
        self.search.0 = None;
    }

    fn invalidate_reads(&mut self) {
        self.flat.take();
        self.flat_internal.take();
        self.cold_chunks.get_mut().clear();
        self.cold_order.get_mut().clear();
        self.coordinate.set((0, 0));
        let cur = self.chunk.get_mut();
        cur.text.clear();
        cur.byte = 0;
        cur.scalar = 0;
        cur.chars = 0;
    }
    fn boundary(&self, b: ByteOffset) -> Result<()> {
        if b.0 > self.len_bytes() {
            return Err("index out of range".into());
        }
        if self.is_ascii || b.0 == self.len_bytes() {
            return Ok(());
        }
        if b.0 >= self.bytes_len - self.tail.len() {
            return if self
                .tail
                .is_char_boundary(b.0 - (self.bytes_len - self.tail.len()))
            {
                Ok(())
            } else {
                Err("index out of range".into())
            };
        }
        let cursor = self.chunk.borrow();
        let valid = if b.0 >= cursor.byte && b.0 < cursor.byte + cursor.text.len() {
            cursor.text.is_char_boundary(b.0 - cursor.byte)
        } else {
            let (chunk, start, _, _) = self.rope.chunk_at_byte(b.0);
            chunk.is_char_boundary(b.0 - start)
        };
        if valid {
            Ok(())
        } else {
            Err("index out of range".into())
        }
    }
    /// Byte AT of the text, None at or past its end: read where
    /// `character_at` reads, in the tail or the cached chunk.
    #[inline]
    pub(crate) fn byte_at(&self, at: usize) -> Option<u8> {
        let prefix = self.bytes_len - self.tail.len();
        if at >= prefix {
            return self.tail.as_bytes().get(at - prefix).copied();
        }
        let chunk = self.chunk_for_byte(at);
        chunk.text.as_bytes().get(at - chunk.byte).copied()
    }
    #[inline]
    pub fn character_at(&self, b: ByteOffset) -> Result<Option<i64>> {
        if b.0 > self.len_bytes() {
            return Err("index out of range".into());
        }
        if b.0 == self.len_bytes() {
            return Ok(None);
        }
        // The cached chunk, read in place: point's chunk, on every read at point.
        {
            let chunk = self.chunk.borrow();
            if let Some(rest) = b.0.checked_sub(chunk.byte).and_then(|local| chunk.text.get(local..))
                && let Some(ch) = rest.chars().next()
            {
                let (scalar, byte) = self.coordinate.get();
                if byte == b.0 {
                    self.coordinate.set((scalar + 1, byte + ch.len_utf8()));
                }
                return Ok(Some(i64::from(self.code_at(b.0, ch))));
            }
        }
        if b.0 >= self.bytes_len - self.tail.len() {
            return self
                .tail
                .get(b.0 - (self.bytes_len - self.tail.len())..)
                .map(|s| s.chars().next().map(|c| i64::from(self.code_at(b.0, c))))
                .ok_or_else(|| "index out of range".into());
        }
        let chunk = self.chunk_for_byte(b.0);
        let ch = chunk
            .text
            .get(b.0 - chunk.byte..)
            .ok_or_else(|| "index out of range".to_owned())?
            .chars()
            .next()
            .unwrap();
        let (scalar, byte) = self.coordinate.get();
        if byte == b.0 {
            self.coordinate.set((scalar + 1, byte + ch.len_utf8()));
        }
        Ok(Some(i64::from(self.code_at(b.0, ch))))
    }
    /// The character code at character C. Scalar lookup keeps conversion
    /// and decoding in one chunk borrow.
    #[inline(always)]
    pub(crate) fn character_of_char(&self, c: CharOffset) -> Result<Option<u32>> {
        if c.0 > self.chars_len {
            return Err("index out of range".into());
        }
        if c.0 == self.chars_len {
            return Ok(None);
        }
        if c.0 >= self.chars_len - self.tail_chars {
            let prefix = self.bytes_len - self.tail.len();
            let at = str_indices::chars::to_byte_idx(
                &self.tail,
                c.0 - (self.chars_len - self.tail_chars),
            );
            return Ok(self.tail[at..].chars().next().map(|ch| self.code_at(prefix + at, ch)));
        }
        let chunk = self.chunk_for_char(c.0);
        if chunk.chars == chunk.text.len() {
            return Ok(Some(u32::from(chunk.text.as_bytes()[c.0 - chunk.scalar])));
        }
        let (prior_char, prior_byte) = self.coordinate.get();
        let at = if c.0 == prior_char
            && prior_byte >= chunk.byte
            && prior_byte < chunk.byte + chunk.text.len()
        {
            prior_byte - chunk.byte
        } else {
            chunk.byte_of_char(c.0 - chunk.scalar)
        };
        let ch = chunk.text[at..].chars().next().unwrap();
        self.coordinate
            .set((c.0 + 1, chunk.byte + at + ch.len_utf8()));
        Ok(Some(self.code_at(chunk.byte + at, ch)))
    }
    /// R of the text: borrowed from the flat text when it is current or
    /// from the one chunk that holds R, else copied from its chunks, so a
    /// read after an edit costs R's length, not the text's.
    pub fn slice(&self, r: Range<ByteOffset>) -> Result<Cow<'_, str>> {
        self.validate_range(&r)?;
        let (start, end) = (r.start.0, r.end.0);
        if let Some(flat) = self.flat.get() {
            return Ok(Cow::Borrowed(&flat[start..end]));
        }
        let first = self.chunk_from(start);
        let bytes = if first.len() >= end - start {
            Cow::Borrowed(&first[..end - start])
        } else {
            Cow::Owned(self.chunks_in(start..end).collect::<Vec<_>>().concat())
        };
        // Both ends are character boundaries (validate_range).
        Ok(match bytes {
            Cow::Borrowed(b) => Cow::Borrowed(std::str::from_utf8(b).map_err(|e| e.to_string())?),
            Cow::Owned(b) => Cow::Owned(String::from_utf8(b).map_err(|e| e.to_string())?),
        })
    }
    #[cfg(test)]
    pub(crate) fn find_character(
        &self,
        ch: u32,
        from: ByteOffset,
        to: ByteOffset,
    ) -> Option<ByteOffset> {
        // A raw byte is found at its placeholder, which also stands for
        // the scalar of the same code elsewhere: the listing decides.
        let raw = ch > crate::lstring::MAX_5_BYTE_CHAR;
        let needle = char::from_u32(if raw { ch - crate::lstring::BYTE8_OFFSET } else { ch })?;
        let text = self.slice(from..to).ok()?;
        let mut at = text.find(needle)?;
        while (0x80..=0xff).contains(&u32::from(needle)) && self.is_raw_at(from.0 + at) != raw {
            let next = at + needle.len_utf8();
            at = next + text[next..].find(needle)?;
        }
        let (scalar, byte) = self.coordinate.get();
        if byte == from.0 {
            self.coordinate.set((
                scalar + text[..at + needle.len_utf8()].chars().count(),
                from.0 + at + needle.len_utf8(),
            ));
        }
        Some(ByteOffset(from.0 + at))
    }
    fn validate_range(&self, r: &Range<ByteOffset>) -> Result<()> {
        if r.start > r.end {
            return Err("index out of range".into());
        }
        self.boundary(r.start)?;
        self.boundary(r.end)
    }
    /// LF-based byte coordinates; CR is ordinary text.
    pub fn line_of_byte(&self, b: ByteOffset) -> Result<usize> {
        self.boundary(b)?;
        let prefix_bytes = self.bytes_len - self.tail.len();
        if b.0 >= prefix_bytes {
            Ok(self.rope.len_lines() - 1
                + newlines_in(&self.tail.as_bytes()[..b.0 - prefix_bytes]))
        } else {
            Ok(self.rope.byte_to_line(b.0))
        }
    }
    pub fn byte_of_line(&self, line: usize) -> Result<ByteOffset> {
        let prefix_lines = self.rope.len_lines() - 1;
        if line <= prefix_lines {
            return self
                .rope
                .try_line_to_byte(line)
                .map(ByteOffset)
                .map_err(|_| "index out of range".into());
        }
        let at = memchr::memchr_iter(b'\n', self.tail.as_bytes())
            .nth(line - prefix_lines - 1)
            .map(|b| ByteOffset(self.bytes_len - self.tail.len() + b + 1));
        at.ok_or_else(|| "index out of range".into())
    }
    pub fn chunks(&self) -> impl Iterator<Item = &str> {
        self.rope
            .chunks()
            .chain((!self.tail.is_empty()).then_some(self.tail.as_str()))
    }
    fn flush_tail(&mut self) {
        if !self.tail.is_empty() {
            self.rope
                .insert(self.chars_len - self.tail_chars, &self.tail);
            self.tail.clear();
            self.tail_chars = 0;
        }
    }
    /// Overwrite the characters of R with as many characters of the same
    /// total byte length, keeping text properties, point and markers, as
    /// GNU's subst-char-in-region does. The caller records the change.
    pub(crate) fn overwrite(&mut self, r: Range<ByteOffset>, replacement: &[u8]) -> Result<()> {
        self.validate_range(&r)?;
        let (replacement, local) = internal_to_rope(replacement).map_err(|unheld| self.unheld(r.start, unheld))?;
        if replacement.len() != r.end.0 - r.start.0 { return Err("overwrite length differs".into()); }
        self.flush_tail();
        self.sync_syntax_properties();
        raw_splice(&mut self.raw, r.start.0..r.end.0, replacement.len(), &local);
        self.search.replace(r.start.0..r.end.0, || internal_of(&replacement, &local));
        let start = if self.is_ascii { r.start.0 } else { self.rope.byte_to_char(r.start.0) };
        let end = if self.is_ascii { r.end.0 } else { self.rope.byte_to_char(r.end.0) };
        self.invalidate_reads_for(r.start.0..r.end.0, &replacement);
        self.edit_derived(start, end, replacement.chars().count());
        self.rope.remove(start..end);
        self.rope.insert(start, &replacement);
        self.chars_len = self.rope.len_chars();
        self.is_ascii = self.bytes_len == self.chars_len;
        Ok(())
    }
    /// Cursor movement is grapheme based, independently of Lisp scalar indexing.
    pub fn next_grapheme(&self, at: ByteOffset) -> Result<ByteOffset> {
        self.boundary(at)?;
        // Segment the whole text: a scalar boundary can be inside a cluster.
        Ok(self
            .as_str()
            .grapheme_indices(true)
            .map(|(b, g)| b + g.len())
            .find(|&b| b > at.0)
            .map(ByteOffset)
            .unwrap_or_else(|| ByteOffset(self.len_bytes())))
    }
    pub fn previous_grapheme(&self, at: ByteOffset) -> Result<ByteOffset> {
        self.boundary(at)?;
        Ok(ByteOffset(
            self.as_str()
                .grapheme_indices(true)
                .map(|(b, _)| b)
                .take_while(|&b| b < at.0)
                .last()
                .unwrap_or(0),
        ))
    }
    pub fn grapheme_offset(&self, at: ByteOffset) -> Result<GraphemeOffset> {
        self.boundary(at)?;
        if at.0 != self.len_bytes() && !self.as_str().grapheme_indices(true).any(|(b, _)| b == at.0)
        {
            return Err("not a grapheme boundary".into());
        }
        Ok(GraphemeOffset(
            self.as_str()[..at.0].graphemes(true).count(),
        ))
    }
    pub(crate) fn storage_bytes(&self, capacity: bool) -> usize {
        let properties = self.properties.storage_bytes();
        // Pinned Ropey 1.6.1 allocates exactly 1024 bytes per Arc<Node>
        // (its tree/mod.rs has a compile-time assertion). Its public capacity()
        // counts only text slots, not branch nodes. With L leaves, a tree whose
        // branches have at least two children has at most 2L-1 total nodes.
        // Charge that conservative upper bound, including shared nodes in each
        // clone, rather than silently dropping branch/Arc storage from GC stats.
        // Allocator bookkeeping is excluded, as it was for String/AVL storage.
        let leaves = self.rope.chunks().count().max(1);
        let rope_storage_bound = (2 * leaves - 1) * 1024;
        properties
            + self
                .cold_chunks
                .borrow()
                .values()
                .map(|c| c.text.capacity() + std::mem::size_of::<ChunkCursor>() + 64)
                .sum::<usize>()
            + self.cold_order.borrow().capacity() * std::mem::size_of::<usize>()
            + self.tail.capacity()
            + self.chunk.borrow().text.capacity()
            + rope_storage_bound
            + self.raw.capacity() * std::mem::size_of::<u32>()
            + self.search.storage_bytes(capacity)
            + self.flat_internal.get().map_or(0, |b| if capacity { b.capacity() } else { b.len() })
            + self
                .flat
                .get()
                .map_or(0, |s| if capacity { s.capacity() } else { s.len() })
    }
}

#[cfg(test)]
#[path = "text_contract_tests.rs"]
mod contract;

#[cfg(test)]
mod tests {
    use super::*;
    use super::contract::{self, *};
    #[test]
    fn modification_tracks_edits_noops_failures_and_representation_changes() {
        let mut text = crate::text::Text::new(b"").unwrap();
        let initial = *text.state.modification;
        assert!(text.append_utf8(""));
        text.replace(ByteOffset(0)..ByteOffset(0), b"").unwrap();
        assert_eq!(*text.state.modification, initial);
        assert!(text.replace(ByteOffset(0)..ByteOffset(0), &[0xff]).is_err());
        assert_eq!(*text.state.modification, initial);
        assert!(text.append_utf8("λ"));
        assert_eq!(text.state.modification.modiff, 2);
        assert_eq!(text.state.modification.chars_modiff, 2);
        // Replacing identical bytes is still a delete/insert operation.
        text.replace(ByteOffset(0)..ByteOffset(2), "λ".as_bytes()).unwrap();
        assert_eq!(text.state.modification.modiff, 4);
        let before = *text.state.modification;
        assert!(text.replace(ByteOffset(1)..ByteOffset(2), b"").is_err());
        assert_eq!(*text.state.modification, before);
        let mut binary = text.binary();
        assert_eq!(*binary.state.modification, before);
        binary.replace(ByteOffset(0)..ByteOffset(0), b"").unwrap();
        assert_eq!(*binary.state.modification, before);
        binary.replace(ByteOffset(0)..ByteOffset(2), b"abcd").unwrap();
        assert_eq!(binary.state.modification.modiff, 7);
        assert_eq!(binary.state.modification.chars_modiff, 7);
        binary.state.modification.set_modified(false);
        binary.state.modification.autosave_modiff = 8;
        let (decoded, _) = crate::text::Text::decode_binary(&binary).unwrap();
        assert_eq!(*decoded.state.modification, *binary.state.modification);
        let wrapped: crate::annotations::AnnotatedBuffer = decoded.into();
        assert_eq!(*wrapped.state.modification, *binary.state.modification);
        assert_eq!(*wrapped.clone().state.modification, *binary.state.modification);
    }
    // Adapt the legacy untyped acceptance seam at one explicit boundary.
    struct Text(crate::text::Text);
    impl std::ops::Deref for Text {
        type Target = crate::text::Text;
        fn deref(&self) -> &Self::Target {
            &self.0
        }
    }
    impl std::ops::DerefMut for Text {
        fn deref_mut(&mut self) -> &mut Self::Target {
            &mut self.0
        }
    }
    impl Text {
        fn new(bytes: &[u8]) -> Result<Self> {
            crate::text::Text::new(bytes).map(Self)
        }
        fn len_bytes(&self) -> usize {
            self.0.len_bytes()
        }
        fn len_chars(&self) -> usize {
            self.0.len_chars()
        }
        fn widen(&mut self) {
            self.0.widen()
        }
        fn byte_of_char(&self, c: usize) -> Result<usize> {
            self.0.byte_of_char(CharOffset(c)).map(|b| b.0)
        }
        fn char_of_byte(&self, b: usize) -> Result<usize> {
            self.0.char_of_byte(ByteOffset(b)).map(|c| c.0)
        }
        fn character_at(&self, c: usize) -> Result<Option<i64>> {
            self.0.character_at(self.0.byte_of_char(CharOffset(c))?)
        }
        fn slice(&self, r: Range<usize>) -> Result<Vec<u8>> {
            self.0
                .slice(
                    self.0.byte_of_char(CharOffset(r.start))?
                        ..self.0.byte_of_char(CharOffset(r.end))?,
                )
                .map(|s| s.as_bytes().to_vec())
        }
        fn replace(&mut self, r: Range<usize>, b: &[u8]) -> Result<()> {
            self.0.replace(ByteOffset(r.start)..ByteOffset(r.end), b)
        }
        fn narrow(&mut self, r: Range<usize>) -> Result<()> {
            let a = self.0.byte_of_char(CharOffset(r.start))?;
            let b = self.0.byte_of_char(CharOffset(r.end))?;
            self.0.narrow(a..b)
        }
        fn accessible(&self) -> Range<usize> {
            let r = self.0.accessible();
            self.char_of_byte(r.start.0).unwrap()..self.char_of_byte(r.end.0).unwrap()
        }
        fn append_chars(&mut self, chars: &[char]) -> bool {
            self.0.append_utf8(&chars.iter().collect::<String>())
        }
    }

    fn bad<T>(r: Result<T>) -> std::result::Result<T, InvalidPosition> {
        r.map_err(|_| InvalidPosition)
    }
    impl Coordinates for Text {
        fn len_bytes(&self) -> usize {
            Text::len_bytes(self)
        }
        fn len_chars(&self) -> usize {
            Text::len_chars(self)
        }
        fn byte_of_char(&self, c: usize) -> std::result::Result<usize, InvalidPosition> {
            bad(Text::byte_of_char(self, c))
        }
        fn char_of_byte(&self, b: usize) -> std::result::Result<usize, InvalidPosition> {
            bad(Text::char_of_byte(self, b))
        }
        fn replace(
            &mut self,
            r: Range<usize>,
            b: &[u8],
        ) -> std::result::Result<(), InvalidPosition> {
            bad(Text::replace(self, r, b))
        }
    }
    impl RestrictedCoordinates for Text {
        fn narrow(&mut self, r: Range<usize>) -> std::result::Result<(), InvalidPosition> {
            bad(Text::narrow(self, r))
        }
        fn widen(&mut self) {
            Text::widen(self)
        }
        fn accessible_chars(&self) -> Range<usize> {
            self.accessible()
        }
    }
    impl EditorCoordinates for Text {
        fn mode(&self) -> Mode {
            Mode::Multibyte
        }
        fn character_at(&self, c: usize) -> std::result::Result<Option<i64>, InvalidPosition> {
            bad(Text::character_at(self, c))
        }
        fn slice_chars(&self, r: Range<usize>) -> std::result::Result<Vec<u8>, InvalidPosition> {
            bad(self.slice(r).map(Vec::from))
        }
        fn put_property(
            &mut self,
            r: Range<usize>,
            k: &str,
            v: i64,
        ) -> std::result::Result<(), InvalidPosition> {
            bad(self.slice(r.clone()))?;
            for p in r {
                let b = ByteOffset(self.byte_of_char(p).unwrap());
                let end = ByteOffset(self.byte_of_char(p + 1).unwrap());
                self.properties.put(b..end, Key::test(k), Value::integer(v).unwrap());
            }
            Ok(())
        }
        fn property_at(
            &self,
            p: usize,
            k: &str,
        ) -> std::result::Result<Option<i64>, InvalidPosition> {
            bad(Text::character_at(self, p))?;
            Ok(self
                .properties
                .get_property(ByteOffset(self.byte_of_char(p).unwrap()), Key::test(k))
                .map(|v| v.as_integer().unwrap()))
        }
    }
    impl MeasuredCoordinates for Text {
        fn coordinate_work(&self) -> CoordinateWork {
            CoordinateWork {
                scanned_bytes: self.scanned_bytes.get(),
                tree_steps: self.coordinate_steps.get(),
            }
        }
    }
    fn make(b: &[u8], _m: Mode) -> Text {
        Text::new(b).unwrap()
    }
    #[test]
    fn bounded_chunk_cursor_is_invalidated_by_mutation_and_copy_is_independent() {
        let source = "aλЖ🙂z\n".repeat(4096);
        let mut text = crate::text::Text::new(source.as_bytes()).unwrap();
        for (c, (b, ch)) in source.char_indices().enumerate() {
            assert_eq!(text.byte_of_char(CharOffset(c)), Ok(ByteOffset(b)));
            assert_eq!(text.character_at(ByteOffset(b)), Ok(Some(ch as i64)));
        }
        assert!(
            text.chunk.borrow().text.capacity() <= 2048,
            "read cursor grew beyond one rope chunk"
        );
        let copy = text.clone();
        text.replace(ByteOffset(0)..ByteOffset(1), "🙂".as_bytes())
            .unwrap();
        assert!(text.chunk.borrow().text.is_empty());
        assert_eq!(copy.as_str(), source);
        assert_eq!(text.character_at(ByteOffset(0)), Ok(Some('🙂' as i64)));
        assert_eq!(text.byte_of_char(CharOffset(1)), Ok(ByteOffset(4)));
        assert_eq!(copy.byte_of_char(CharOffset(1)), Ok(ByteOffset(1)));
    }
    /// Conversions near the cached pair (a step), far from it (the rank
    /// index) and short moves from any byte agree with a scan, in a random
    /// order over mostly-ASCII text with characters of every width.
    #[test]
    fn near_and_far_conversions_agree_with_a_scan() {
        let source = "mostly ascii é text Ж with 🙂 and \u{f0080}, ".repeat(600);
        let text = crate::text::Text::new(source.as_bytes()).unwrap();
        let bytes: Vec<usize> = source.char_indices().map(|(b, _)| b).chain([source.len()]).collect();
        let mut seed = 0x853c_49e6_748f_ea9bu64;
        let mut c = 1000usize;
        for _ in 0..20_000 {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            c = match seed % 4 {
                0 => (seed >> 8) as usize % bytes.len(),
                _ => (c as i64 + (seed >> 8) as i64 % 41 - 20).clamp(0, bytes.len() as i64 - 1) as usize,
            };
            assert_eq!(text.byte_of_char(CharOffset(c)), Ok(ByteOffset(bytes[c])), "char {c}");
            let b = bytes[(c + (seed >> 20) as usize % 9).min(bytes.len() - 1)];
            assert_eq!(text.char_of_byte(ByteOffset(b)).unwrap().0, bytes.binary_search(&b).unwrap(), "byte {b}");
            let n = (seed >> 32) as i64 % 33 - 16;
            if let Some(at) = text.step_chars(ByteOffset(bytes[c]), n) {
                assert_eq!(at.0, bytes[(c as i64 + n) as usize], "step {n} from char {c}");
            }
        }
    }
    #[test]
    fn sparse_property_insertion_does_not_rewrite_the_suffix() {
        let mut text = crate::text::Text::new(&vec![b'a'; 8192]).unwrap();
        for at in (0..8192).step_by(8) {
            text.properties
                .put(ByteOffset(at)..ByteOffset(at + 1), Key::test("x"), Value::TRUE);
        }
        text.replace(ByteOffset(0)..ByteOffset(0), b"prefix")
            .unwrap();
        assert!(
            text.property_edit_visits < 64,
            "property insertion rewrote the sparse suffix: {} visits",
            text.property_edit_visits
        );
        for at in (0..8192).step_by(8) {
            assert_eq!(
                text.properties.get_property(ByteOffset(at + 6), Key::test("x")),
                Some(Value::TRUE)
            );
        }
    }
    #[test]
    fn rope_edits_do_not_materialize_the_compatibility_view() {
        let mut text = crate::text::Text::new("aλЖ🙂\n".repeat(4096).as_bytes()).unwrap();
        for _ in 0..100 {
            text.replace(ByteOffset(1)..ByteOffset(3), "λ".as_bytes())
                .unwrap();
            text.narrow(ByteOffset(0)..ByteOffset(10)).unwrap();
            assert!(
                text.flat.get().is_none(),
                "editing/narrowing flattened the rope"
            );
            text.widen();
        }
        let old = text.as_str().to_owned();
        assert!(text.flat.get().is_some());
        text.replace(ByteOffset(0)..ByteOffset(1), "🙂".as_bytes())
            .unwrap();
        assert_eq!(text.flat.get().map(String::as_str), Some(format!("🙂{}", &old[1..]).as_str()), "an edit changes the flat text in place");
        for at in 0..64 {
            text.replace(ByteOffset(at)..ByteOffset(at), b"x").unwrap();
        }
        assert!(text.flat.get().is_none(), "edits with no read between stop paying for it");
        assert_eq!(&text.as_str()[..64], "x".repeat(64));
    }
    #[test]
    fn an_append_keeps_the_flat_text_current() {
        let mut text = crate::text::Text::new("aλЖ🙂\n".repeat(4096).as_bytes()).unwrap();
        let mut expected = text.as_str().to_owned();
        let copied = crate::text::copied_bytes();
        for _ in 0..64 {
            let end = ByteOffset(text.len_bytes());
            text.replace(end..end, "λ\n".repeat(600).as_bytes()).unwrap();
            expected.push_str(&"λ\n".repeat(600));
            assert!(text.flat.get().is_some(), "an append dropped the flat text");
        }
        assert_eq!(crate::text::copied_bytes(), copied, "an append copied the text whole");
        assert_eq!(text.as_str(), expected);
    }
    #[test]
    fn rope_line_summaries_use_lf_and_survive_width_changing_edits() {
        let mut text = crate::text::Text::new("a\rλ\nЖ🙂\r\nlast\n".as_bytes()).unwrap();
        for inserted in ["", "🙂\nλ", "x\r\ny"] {
            text.replace(ByteOffset(0)..ByteOffset(0), inserted.as_bytes())
                .unwrap();
            let expected = text.as_str();
            for (b, _) in expected
                .char_indices()
                .chain(std::iter::once((expected.len(), '\0')))
            {
                let prefix = &expected[..b];
                let line = prefix.bytes().filter(|&x| x == b'\n').count();
                assert_eq!(text.line_of_byte(ByteOffset(b)), Ok(line));
                let start = prefix.rfind('\n').map_or(0, |i| i + 1);
                assert_eq!(text.byte_of_line(line), Ok(ByteOffset(start)));
            }
            assert!(text.line_of_byte(ByteOffset(text.len_bytes() + 1)).is_err());
        }
    }
    #[test]
    fn text_storage_does_not_duplicate_a_dense_scalar_directory() {
        let input = "aλЖ🙂z\n".repeat(100_000);
        let text = crate::text::Text::new(input.as_bytes()).unwrap();
        assert!(
            text.storage_bytes(true) < input.len() * 5,
            "text storage capacity exceeds five times UTF-8 input"
        );
    }
    #[test]
    fn large_index_edits_preserve_avl_summaries_and_relative_offsets() {
        let mut t = Text::new("aλЖ🙂z".repeat(4096).as_bytes()).unwrap();
        let mut chars: Vec<char> = "aλЖ🙂z".repeat(4096).chars().collect();
        let mut seed = 1u64;
        let long = "λЖ".repeat(100);
        for i in 0..1000 {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
            let at = seed as usize % (chars.len() + 1);
            let end = (at + ((seed >> 16) as usize % 200)).min(chars.len());
            let added = ["", "a", "ΩΩ🙂", "ascii", long.as_str()][(seed >> 32) as usize % 5];
            let a = t.byte_of_char(at).unwrap();
            let b = t.byte_of_char(end).unwrap();
            t.replace(a..b, added.as_bytes()).unwrap();
            chars.splice(at..end, added.chars());
            assert_eq!(t.len_chars(), chars.len());
            if i % 25 == 0 {
                let text: String = chars.iter().collect();
                assert_eq!(t.bytes(), text.as_bytes());
                for (c, (b, _)) in text.char_indices().enumerate() {
                    assert_eq!(t.byte_of_char(c), Ok(b));
                    assert_eq!(t.char_of_byte(b), Ok(c));
                }
            }
        }
    }
    #[test]
    fn random_edits_match_character_oracle_and_invalid_bytes_are_atomic() {
        let mut t = Text::new(b"").unwrap();
        let mut expected = String::new();
        let mut state = 1u64;
        for _ in 0..1000 {
            state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
            let len = expected.chars().count();
            let at = state as usize % (len + 1);
            let end = (at + ((state >> 16) as usize % 4)).min(len);
            let s = ["", "a", "λЖ", "🙂", "abcdef"][(state >> 32) as usize % 5];
            let mut offsets: Vec<_> = expected.char_indices().map(|(b, _)| b).collect();
            offsets.push(expected.len());
            let range = offsets[at]..offsets[end];
            t.replace(range.clone(), s.as_bytes()).unwrap();
            expected.replace_range(range, s);
            assert_eq!(t.bytes(), expected.as_bytes());
            contract::assert_coordinates(&t, expected.as_bytes(), Mode::Multibyte);
        }
        let before = t.bytes().to_vec();
        for bad in [
            &[0x80][..],
            &[0xc2],
            &[0xe0, 0x80, 0x80],
            &[0xff],
            &[0xf8, 0xbf, 0xbf, 0xbf, 0xbf],
        ] {
            assert!(t.replace(0..0, bad).is_err());
            assert_eq!(t.bytes(), before);
            assert!(Text::new(bad).is_err());
        }
        assert!(Text::new(&[0xff]).is_err());
        // GNU's raw-byte forms are text: the bytes 0x80 and 0xff.
        let raw = crate::text::Text::new(&[0xc0, 0x80, 0xc1, 0xbf]).unwrap();
        assert_eq!(raw.len_chars(), 2);
        assert_eq!(raw.bytes(), &[0xc0, 0x80, 0xc1, 0xbf]);
    }

    #[test]
    fn raw_bytes_keep_gnu_positions_and_round_trip() {
        // "a" raw-E9 "é" "b": GNU's internal bytes, placeholders in the rope.
        let internal: &[u8] = &[b'a', 0xc1, 0xa9, 0xc3, 0xa9, b'b'];
        let mut t = crate::text::Text::new(internal).unwrap();
        assert_eq!(t.as_str(), "aééb");
        assert_eq!(t.bytes(), internal);
        assert_eq!(t.len_chars(), 4);
        assert!(t.has_raw() && t.is_raw_at(1) && !t.is_raw_at(3));
        assert_eq!(t.character_at(ByteOffset(1)), Ok(Some(0x3fffe9)));
        assert_eq!(t.character_at(ByteOffset(3)), Ok(Some(0xe9)));
        assert_eq!(t.character_of_char(CharOffset(1)), Ok(Some(0x3fffe9)));
        assert_eq!(t.character_of_char(CharOffset(2)), Ok(Some(0xe9)));
        assert_eq!(t.byte_of_char(CharOffset(3)), Ok(ByteOffset(5)));
        assert_eq!(&*t.internal(ByteOffset(1)..ByteOffset(3)).unwrap(), &[0xc1, 0xa9]);
        assert_eq!(&*t.internal(ByteOffset(3)..ByteOffset(5)).unwrap(), &[0xc3, 0xa9]);
        // Searches tell the raw byte and the scalar of its code apart.
        assert_eq!(t.find_character(0x3fffe9, ByteOffset(0), ByteOffset(6)), Some(ByteOffset(1)));
        assert_eq!(t.find_character(0xe9, ByteOffset(0), ByteOffset(6)), Some(ByteOffset(3)));
        assert_eq!(t.find_character(0xe9, ByteOffset(0), ByteOffset(3)), None);
        // Edits before a raw byte move its offset; deleting it drops it.
        t.replace(ByteOffset(0)..ByteOffset(0), "xyz".as_bytes()).unwrap();
        assert!(t.is_raw_at(4) && !t.is_raw_at(1));
        assert_eq!(t.bytes(), &[b'x', b'y', b'z', b'a', 0xc1, 0xa9, 0xc3, 0xa9, b'b']);
        t.replace(ByteOffset(4)..ByteOffset(6), &[0xc0, 0x80]).unwrap();
        assert_eq!(t.character_at(ByteOffset(4)), Ok(Some(0x3fff80)));
        t.replace(ByteOffset(3)..ByteOffset(6), b"").unwrap();
        assert!(!t.has_raw());
        assert_eq!(t.as_str(), "xyzéb");
        // Overwriting swaps the listing both ways (subst-char-in-region).
        t.overwrite(ByteOffset(3)..ByteOffset(5), &[0xc1, 0xa9]).unwrap();
        assert_eq!(t.character_at(ByteOffset(3)), Ok(Some(0x3fffe9)));
        t.overwrite(ByteOffset(3)..ByteOffset(5), "é".as_bytes()).unwrap();
        assert!(!t.has_raw());
        // A raw byte at the tail fast path's seam and across chunks.
        let mut big = crate::text::Text::new("a".repeat(5000).as_bytes()).unwrap();
        big.replace(ByteOffset(2500)..ByteOffset(2500), &[0xc1, 0xbf]).unwrap();
        big.point = ByteOffset(big.len_bytes());
        assert!(big.append_utf8("tail"));
        assert_eq!(big.character_at(ByteOffset(2500)), Ok(Some(0x3fffff)));
        assert_eq!(big.bytes()[2500..2502], [0xc1, 0xbf]);
        assert_eq!(big.len_chars(), 5005);
    }

    #[test]
    fn raw_bytes_convert_with_unibyte_storage() {
        let mut t = crate::text::Text::new(&[b'A', 0xc1, 0xa9, b'B']).unwrap();
        t.point = ByteOffset(3);
        t.narrow(ByteOffset(1)..ByteOffset(4)).unwrap();
        t.put_property(ByteOffset(3)..ByteOffset(4), "p", Value::TRUE).unwrap();
        let binary = t.binary();
        assert_eq!(binary.bytes, [b'A', 0xe9, b'B']);
        assert_eq!(binary.point, ByteOffset(2));
        assert_eq!(binary.restriction, ByteOffset(1)..ByteOffset(3));
        assert_eq!(binary.properties.keys().copied().collect::<Vec<_>>(), [ByteOffset(2)]);
        let (back, grown) = crate::text::Text::decode_binary(&binary).unwrap();
        assert_eq!(grown, [1]);
        assert_eq!(back.bytes(), &[b'A', 0xc1, 0xa9, b'B']);
        assert_eq!(back.point, ByteOffset(3));
        assert_eq!(back.accessible(), ByteOffset(1)..ByteOffset(4));
        assert_eq!(back.property(ByteOffset(3), "p"), Ok(Some(Value::TRUE)));
        // str_as_multibyte: a valid sequence stays a character.
        let (out, grown) = octets_as_multibyte(&[0xe9, b'x', 0xc3, 0xa9, 0xff]);
        assert_eq!(out, [0xc1, 0xa9, b'x', 0xc3, 0xa9, 0xc1, 0xbf]);
        assert_eq!(grown, [0, 4]);
    }

    /// Each kind of placeholder beside the Unicode character it borrows:
    /// read back as itself, and as a stand-in of its width where a reader
    /// takes the text as Unicode.
    #[test]
    fn placeholders_read_as_what_they_stand_for() {
        // a, raw byte #xE9, #xD800, #x11F600, then é, U+E800, U+1F600.
        let internal = [b"a\xc1\xa9\xed\xa0\x80\xf4\x9f\x98\x80".as_slice(), "é\u{e800}\u{1f600}".as_bytes()].concat();
        let t = Text::new(&internal).unwrap();
        assert_eq!(t.raw_in(0..t.len_bytes()), [1, 3, 6]);
        let codes: Vec<i64> = (0..7).map(|c| TextBody::character_at(&t, TextBody::byte_of_char(&t, CharOffset(c)).unwrap()).unwrap().unwrap()).collect();
        assert_eq!(codes, [0x61, 0x3f_ffe9, 0xd800, 0x11_f600, 0xe9, 0xe800, 0x1_f600]);
        assert_eq!(t.internal(ByteOffset(0)..ByteOffset(t.len_bytes())).unwrap(), internal.as_slice());
        let whole = ByteOffset(0)..ByteOffset(t.len_bytes());
        assert_eq!(t.slice_standing_in(whole.clone(), &LETTER_STAND_INS).unwrap(), "a\u{aa}\u{3042}\u{10000}é\u{e800}\u{1f600}");
        assert_eq!(t.slice_standing_in(whole, &COLUMN_STAND_INS).unwrap(), "a\u{80}\u{20ac}\u{10000}é\u{e800}\u{1f600}");
        // Unibyte storage shrinks the raw byte only.
        assert_eq!(t.binary().bytes, internal.iter().copied().enumerate().filter(|&(i, _)| i != 2).map(|(i, b)| if i == 1 { 0xe9 } else { b }).collect::<Vec<_>>());
        // A five-byte code is refused with its position.
        let mut t = Text::new(b"ab").unwrap();
        let err = t.replace(2..2, b"c\xf8\x88\x80\x80\x80").unwrap_err();
        assert!(err.starts_with("Cannot insert character #x200000 at position 4"), "{err}");
        assert_eq!(t.as_str(), "ab");
    }

    #[test]
    fn append_fast_path_updates_all_directory_boundaries() {
        let mut t = Text::new(b"").unwrap();
        let mut expected = String::new();
        for i in 0..3000 {
            let block = if i % 3 == 0 {
                "abcdefghij\n"
            } else {
                "aλ中🙂é\n"
            };
            assert!(t.append_chars(&block.chars().collect::<Vec<_>>()));
            expected.push_str(block);
        }
        for (c, (b, _)) in expected.char_indices().enumerate() {
            assert_eq!(t.byte_of_char(c), Ok(b));
            assert_eq!(t.char_of_byte(b), Ok(c));
        }
        assert_eq!(t.bytes(), expected.as_bytes());
        assert_eq!(t.point, ByteOffset(t.len_bytes()));
        assert_eq!(t.accessible(), 0..t.len_chars());
    }
    #[test]
    fn ascii_uses_the_same_directory_and_character_storage() {
        let t = Text::new(b"abc").unwrap();
        assert_eq!(t.bytes(), b"abc", "canonical UTF-8 storage");
        assert_eq!(t.rope.len_bytes(), 3);
    }
    #[test]
    fn width_changing_replace_updates_every_coordinate() {
        let mut t = Text::new("aλβЖ🙂z".as_bytes()).unwrap();
        assert_eq!(t.byte_of_char(2), Ok(3));
        t.replace(0..1, "🙂".as_bytes()).unwrap();
        assert_eq!(
            t.byte_of_char(2),
            Ok(6),
            "coordinate after width-changing replacement"
        );
    }
    #[test]
    fn boundaries() {
        contract::unicode_boundaries(make)
    }
    #[test]
    fn edits() {
        contract::edits(make)
    }
    #[test]
    fn invalidation() {
        contract::edit_invalidation(make)
    }
    #[test]
    #[should_panic(expected = "char-to-byte at 3")]
    fn the_contract_catches_a_stale_coordinate() {
        contract::edits(|bytes, mode| contract::Stale::new(make(bytes, mode)))
    }
    #[test]
    fn rejected() {
        contract::rejected_edits(make)
    }
    #[test]
    fn modes() {
        // Text has no reinterpretation operation. Invalid encodings are not
        // text, nor are GNU's five-byte codes; a lone surrogate's or a code's
        // above U+10FFFF is, as a placeholder.
        for bytes in [
            &[0xff][..],
            &[0xf8, 0x88, 0x80, 0x80, 0x80],
        ] {
            assert!(Text::new(bytes).is_err(), "non-scalar encoding accepted");
        }
    }
    #[test]
    fn narrowing() {
        contract::narrowing(make)
    }
    #[test]
    fn semantics() {
        contract::unicode_editor_semantics(make)
    }
    #[test]
    fn read_cache_thrashing_tail_seams_and_edits_match_flat_text() {
        let mut expected = format!(
            "{}{}{}",
            "a".repeat(4000),
            "λ中🙂\n".repeat(4000),
            "z".repeat(4000)
        );
        let mut t = crate::text::Text::new(expected.as_bytes()).unwrap();
        let check = |t: &crate::text::Text, expected: &str| {
            let offsets: Vec<_> = expected.char_indices().collect();
            for i in 0..200 {
                for c in [i, offsets.len() - i - 1, (i * 131) % offsets.len()] {
                    let (b, ch) = offsets[c];
                    assert_eq!(t.character_of_char(CharOffset(c)), Ok(Some(u32::from(ch))));
                    assert_eq!(t.byte_of_char(CharOffset(c)), Ok(ByteOffset(b)));
                    assert_eq!(t.char_of_byte(ByteOffset(b)), Ok(CharOffset(c)));
                    assert_eq!(t.character_at(ByteOffset(b)), Ok(Some(ch as i64)));
                }
            }
            assert_eq!(t.chunks().collect::<String>(), expected);
            assert!(t.cold_chunks.borrow().len() <= 31);
            assert!(t.tail.len() <= 1024);
            for (line, b) in std::iter::once(0)
                .chain(expected.match_indices('\n').map(|(b, _)| b + 1))
                .enumerate()
            {
                assert_eq!(t.byte_of_line(line), Ok(ByteOffset(b)));
                assert_eq!(t.line_of_byte(ByteOffset(b)), Ok(line));
            }
        };
        check(&t, &expected);
        let copied = t.clone();
        t.replace(ByteOffset(1)..ByteOffset(2), "🙂".as_bytes())
            .unwrap();
        expected.replace_range(1..2, "🙂");
        check(&t, &expected);
        assert_ne!(copied.as_str(), t.as_str());
        t.point = ByteOffset(t.len_bytes());
        for _ in 0..300 {
            assert!(t.append_utf8("λ🙂\n"));
            expected.push_str("λ🙂\n");
        }
        check(&t, &expected);
        let end = t.len_bytes();
        t.replace(ByteOffset(end - 1)..ByteOffset(end), b"!")
            .unwrap();
        expected.replace_range(end - 1..end, "!");
        check(&t, &expected);
        assert_eq!(t.as_str(), expected);
        let mut empty = crate::text::Text::new(b"").unwrap();
        assert!(empty.append_utf8("🙂\n"));
        assert!(empty.storage_bytes(true) >= 1024 + empty.tail.capacity());
        assert_eq!(empty.byte_of_line(1), Ok(ByteOffset(5)));
        assert_eq!(
            empty.character_at(ByteOffset(1)),
            Err("index out of range".into())
        );
    }
    #[test]
    fn editing_prefix_and_tail_keeps_the_tail_until_an_edit_crosses_it() {
        let mut text = crate::text::Text::new("one\nα\n".as_bytes()).unwrap();
        let end = ByteOffset(text.len_bytes());
        text.replace(end..end, "λ\n".as_bytes()).unwrap();
        text.replace(ByteOffset(0)..ByteOffset(4), b"").unwrap();
        assert_eq!(text.tail, "λ\n");
        assert_eq!(text.byte_of_line(1), Ok(ByteOffset(3)));

        text.replace(ByteOffset(3)..ByteOffset(5), "🙂".as_bytes()).unwrap();
        assert_eq!(text.tail, "🙂\n");
        assert_eq!(text.char_of_byte(ByteOffset(7)), Ok(CharOffset(3)));
        assert_eq!(text.byte_of_line(2), Ok(ByteOffset(8)));

        text.replace(ByteOffset(2)..ByteOffset(7), b"/").unwrap();
        assert!(text.tail.is_empty());
        assert_eq!(text.as_str(), "α/\n");
        assert_eq!(text.len_chars(), 3);
    }

    #[test]
    fn bounded_work() {
        contract::bounded_unicode_conversion_work(make)
    }
}
