//! A buffer's text: a persistent treap of immutable shared chunks.
//!
//! Positions are GNU internal byte offsets (`crate::internal`). In a unibyte
//! buffer every byte has GNU width 1; in a multibyte buffer raw bytes above
//! 127 have GNU width 2 (`#x3FFF00 + b`).

use crate::chunk::{
    Chunk, ChunkKind, Slice, TextSummary, chunks_from_internal, chunks_from_mixed, chunks_from_raw,
    chunks_from_string, count_high_bytes, decode_raw_multibyte,
};
use crate::internal::{self, Unheld};
use crate::tree::{Iter, Tree};
use std::borrow::Cow;
use std::fmt;
use std::ops::Range;

/// An immutable slice of shared chunks: what an insertion carries and a
/// deletion gives back. Cloning is O(1) and shares the underlying bytes.
#[derive(Clone)]
pub struct Piece {
    pub(crate) tree: Tree<Chunk, TextSummary>,
    pub(crate) multibyte: bool,
}

impl Default for Piece {
    fn default() -> Self {
        Self {
            tree: Tree::default(),
            multibyte: true,
        }
    }
}

impl fmt::Debug for Piece {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Piece")
            .field("len", &self.len())
            .field("chars", &self.len_chars())
            .field("multibyte", &self.multibyte)
            .finish_non_exhaustive()
    }
}

impl PartialEq for Piece {
    fn eq(&self, other: &Self) -> bool {
        self.multibyte == other.multibyte
            && self.len() == other.len()
            && self.len_chars() == other.len_chars()
            && self.to_internal().as_ref() == other.to_internal().as_ref()
    }
}

impl Eq for Piece {}

impl Piece {
    fn from_chunks(chunks: Vec<Chunk>, multibyte: bool) -> Self {
        Self {
            tree: Tree::from_items(chunks),
            multibyte,
        }
    }

    /// Plain Unicode text (copied into an owned allocation).
    #[must_use]
    pub fn plain(text: &str) -> Self {
        Self::from_string(text.to_owned())
    }

    /// Owned UTF-8 text, transferred without copying its bytes.
    #[must_use]
    pub fn from_string(text: String) -> Self {
        Self::from_chunks(chunks_from_string(text), true)
    }

    /// Owned raw bytes, transferred without copying: width 1 per byte when
    /// `!multibyte`, width 2 for bytes `>= 0x80` when `multibyte`.
    #[must_use]
    pub fn from_raw(bytes: Vec<u8>, multibyte: bool) -> Self {
        Self::from_chunks(chunks_from_raw(bytes, multibyte), multibyte)
    }

    /// Owned bytes, transferred without copying: in a multibyte buffer, valid
    /// UTF-8 runs become `Utf8` chunks and invalid sequences become `Raw`
    /// chunks; in a unibyte buffer every byte is raw (or `Utf8` if all-ASCII).
    #[must_use]
    pub fn from_bytes(bytes: Vec<u8>, multibyte: bool) -> Self {
        if multibyte {
            Self::from_chunks(chunks_from_mixed(bytes), true)
        } else {
            Self::from_raw(bytes, false)
        }
    }

    /// Owned GNU internal multibyte BYTES, transferred without copying on the
    /// valid UTF-8 path.
    ///
    /// # Errors
    /// `Unheld` for a five-byte character or bytes that are not internal form.
    pub fn from_internal(bytes: Vec<u8>) -> Result<Self, Unheld> {
        Ok(Self::from_chunks(chunks_from_internal(bytes)?, true))
    }

    /// GNU internal multibyte BYTES.
    ///
    /// # Errors
    /// `Unheld` for text a buffer cannot hold.
    pub fn internal(bytes: &[u8]) -> Result<Self, Unheld> {
        Self::from_internal(bytes.to_vec())
    }

    /// Unibyte OCTETS: every byte has GNU width 1.
    #[must_use]
    pub fn octets(octets: &[u8]) -> Self {
        Self::from_raw(octets.to_vec(), false)
    }

    /// Multibyte raw OCTETS: bytes `>= 0x80` have GNU width 2 (`#x3FFF00 + b`).
    #[must_use]
    pub fn raw_multibyte(octets: &[u8]) -> Self {
        Self::from_raw(octets.to_vec(), true)
    }

    /// GNU byte length of the piece.
    #[must_use]
    pub fn len(&self) -> usize {
        self.tree.len()
    }

    /// Character count of the piece.
    #[must_use]
    pub fn len_chars(&self) -> usize {
        self.tree.summary().chars
    }

    /// Whether the piece holds nothing.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.tree.is_empty()
    }

    /// Whether the piece carries any raw (non-UTF-8) bytes.
    #[must_use]
    pub fn has_raw(&self) -> bool {
        self.tree.summary().has_raw
    }

    /// GNU's internal byte form of the piece.
    #[must_use]
    pub fn to_internal(&self) -> Cow<'_, [u8]> {
        if self.is_empty() {
            return Cow::Borrowed(&[]);
        }
        if self.tree.count() == 1
            && let Some(c) = self.tree.first()
            && c.kind != ChunkKind::RawMultibyte
        {
            return Cow::Borrowed(c.raw_slice());
        }
        let mut out = Vec::with_capacity(self.len());
        for c in self.tree.items() {
            c.append_internal(0..c.gnu_len(), &mut out);
        }
        Cow::Owned(out)
    }

    pub(crate) fn tree_for(&self, multibyte: bool) -> Tree<Chunk, TextSummary> {
        if self.multibyte == multibyte || !self.tree.summary().has_raw {
            self.tree.clone()
        } else {
            Tree::from_items(self.tree.items().map(|c| c.with_raw_multibyte(multibyte)))
        }
    }
}

/// Append `right` to `left`, coalescing a tiny boundary pair when compatible.
fn append_coalescing(left: &mut Tree<Chunk, TextSummary>, mut right: Tree<Chunk, TextSummary>) {
    if let (Some(a), Some(b)) = (left.last(), right.first())
        && let Some(merged) = Chunk::try_merge(a, b)
    {
        let _ = left.pop_last();
        let _ = right.pop_first();
        left.push(merged);
    }
    left.append(right);
}

/// The characters of a buffer, backed by a persistent treap of chunks.
#[derive(Clone)]
pub struct Text {
    tree: Tree<Chunk, TextSummary>,
    multibyte: bool,
}

impl Default for Text {
    fn default() -> Self {
        Self {
            tree: Tree::default(),
            multibyte: true,
        }
    }
}

impl Text {
    /// A text of PIECE, multibyte or not.
    #[must_use]
    pub fn new(piece: &Piece, multibyte: bool) -> Self {
        Self {
            tree: piece.tree_for(multibyte),
            multibyte,
        }
    }

    pub(crate) fn from_tree(tree: Tree<Chunk, TextSummary>, multibyte: bool) -> Self {
        Self { tree, multibyte }
    }

    pub(crate) fn tree(&self) -> &Tree<Chunk, TextSummary> {
        &self.tree
    }

    #[must_use]
    pub fn len_bytes(&self) -> usize {
        self.tree.len()
    }

    #[must_use]
    pub fn len_chars(&self) -> usize {
        self.tree.summary().chars
    }

    /// Lines: newlines plus one.
    #[must_use]
    pub fn len_lines(&self) -> usize {
        self.tree.summary().newlines + 1
    }

    /// Whether characters above 255 may be held (GNU's
    /// `enable-multibyte-characters`).
    #[must_use]
    pub fn is_multibyte(&self) -> bool {
        self.multibyte
    }

    /// Whether every character is ASCII (`< 0x80`).
    #[must_use]
    pub fn is_ascii(&self) -> bool {
        !self.tree.summary().non_ascii
    }

    /// Whether any chunk holds raw bytes (`>= 0x80`).
    #[must_use]
    pub fn has_raw(&self) -> bool {
        self.tree.summary().has_raw
    }

    /// Whether byte B starts a character (the end included).
    #[must_use]
    pub fn is_boundary(&self, b: usize) -> bool {
        let len = self.len_bytes();
        if b == len {
            return true;
        }
        if b > len {
            return false;
        }
        self.tree
            .seek(b)
            .is_some_and(|(chunk, start)| chunk.is_boundary(b - start))
    }

    /// The character holding byte B (the count at the end).
    #[must_use]
    pub fn char_of_byte(&self, b: usize) -> usize {
        let b = b.min(self.len_bytes());
        if b == self.len_bytes() {
            return self.len_chars();
        }
        self.tree.seek_by(|s| b < s.bytes).map_or(0, |(c, before)| {
            before.chars + c.char_of_byte(b - before.bytes)
        })
    }

    /// The byte where character C starts (the length at the end).
    #[must_use]
    pub fn byte_of_char(&self, c: usize) -> usize {
        let c = c.min(self.len_chars());
        if c == self.len_chars() {
            return self.len_bytes();
        }
        self.tree
            .seek_by(|s| c < s.chars)
            .map_or(0, |(chunk, before)| {
                before.bytes + chunk.byte_of_char(c - before.chars)
            })
    }

    /// The line holding byte B, from 0.
    #[must_use]
    pub fn line_of_byte(&self, b: usize) -> usize {
        let b = b.min(self.len_bytes());
        if b == self.len_bytes() {
            return self.tree.summary().newlines;
        }
        self.tree.seek_by(|s| b < s.bytes).map_or(0, |(c, before)| {
            before.newlines + c.line_of_byte(b - before.bytes)
        })
    }

    /// Where line LINE starts; past the last line, the end.
    #[must_use]
    pub fn byte_of_line(&self, line: usize) -> usize {
        if line == 0 {
            return 0;
        }
        if line > self.tree.summary().newlines {
            return self.len_bytes();
        }
        let k = line - 1;
        self.tree
            .seek_by(|s| k < s.newlines)
            .map_or(self.len_bytes(), |(c, before)| {
                before.bytes + c.byte_after_newline(k - before.newlines)
            })
    }

    /// GNU's code of the character at B, None at the end or inside a char.
    #[must_use]
    pub fn code_at(&self, b: usize) -> Option<u32> {
        if b >= self.len_bytes() {
            return None;
        }
        let (chunk, start) = self.tree.seek(b)?;
        chunk.char_at(b - start).map(|(code, _)| code)
    }

    /// The chunks of RANGE, each clipped to it, tagged by kind, with start byte.
    pub fn chunks(&self, range: Range<usize>) -> impl Iterator<Item = (Slice<'_>, usize)> {
        let end = range.end.min(self.len_bytes());
        let start = range.start.min(end);
        self.tree.iter_from(start).map_while(move |(chunk, at)| {
            if at >= end {
                return None;
            }
            let lo = start.saturating_sub(at);
            let hi = chunk.gnu_len().min(end - at);
            Some((chunk.slice_gnu(lo..hi), at + lo))
        })
    }

    /// RANGE as one UTF-8 string when every chunk in RANGE is `Utf8`;
    /// borrowed when one chunk holds it, `None` when any chunk is non-UTF-8.
    #[must_use]
    pub fn contiguous(&self, range: Range<usize>) -> Option<Cow<'_, str>> {
        let end = range.end.min(self.len_bytes());
        let start = range.start.min(end);
        if start == end {
            return Some(Cow::Borrowed(""));
        }
        let mut chunks = self.chunks(start..end);
        let Slice::Utf8(first) = chunks.next()?.0 else {
            return None;
        };
        if first.len() == end - start {
            return Some(Cow::Borrowed(first));
        }
        let mut out = String::with_capacity(end - start);
        out.push_str(first);
        for (slice, _) in chunks {
            let Slice::Utf8(s) = slice else {
                return None;
            };
            out.push_str(s);
        }
        Some(Cow::Owned(out))
    }

    /// RANGE in GNU's internal bytes, borrowed when one non-expanded chunk holds it.
    #[must_use]
    pub fn bytes(&self, range: Range<usize>) -> Cow<'_, [u8]> {
        let end = range.end.min(self.len_bytes());
        let start = range.start.min(end);
        if start == end {
            return Cow::Borrowed(&[]);
        }
        if let Some((chunk, at)) = self.tree.seek(start)
            && at + chunk.gnu_len() >= end
            && chunk.kind != ChunkKind::RawMultibyte
        {
            let (lo, hi) = chunk.raw_range_of_gnu(start - at..end - at);
            return Cow::Borrowed(&chunk.raw_slice()[lo..hi]);
        }
        Cow::Owned(self.internal(start..end))
    }

    /// RANGE in GNU's internal form.
    #[must_use]
    pub fn internal(&self, range: Range<usize>) -> Vec<u8> {
        let end = range.end.min(self.len_bytes());
        let start = range.start.min(end);
        let mut out = Vec::with_capacity(end - start);
        for (chunk, at) in self.tree.iter_from(start) {
            if at >= end {
                break;
            }
            let lo = start.saturating_sub(at);
            let hi = chunk.gnu_len().min(end - at);
            chunk.append_internal(lo..hi, &mut out);
        }
        out
    }

    /// RANGE as a shared piece, O(log n) without copying bytes.
    #[must_use]
    pub fn piece(&self, range: Range<usize>) -> Piece {
        let end = range.end.min(self.len_bytes());
        let start = range.start.min(end);
        if start == end {
            return Piece {
                tree: Tree::default(),
                multibyte: self.multibyte,
            };
        }
        let mut tree = self.tree.clone();
        let mut mid = tree.split_off(start);
        let _ = mid.split_off(end - start);
        Piece {
            tree: mid,
            multibyte: self.multibyte,
        }
    }

    /// GNU character codes of RANGE, decoding `Raw` as the byte value in
    /// unibyte or `0x3FFF00 + byte` above 127 in multibyte.
    #[must_use]
    pub fn chars(&self, range: Range<usize>) -> Chars<'_> {
        let end = range.end.min(self.len_bytes());
        let start = range.start.min(end);
        Chars {
            iter: self.tree.iter_from(start),
            start,
            end,
            chunk: None,
            pos: 0,
            chunk_end: 0,
        }
    }

    /// The first newline at or after AT and before LIMIT.
    #[must_use]
    pub fn newline_after(&self, at: usize, limit: usize) -> Option<usize> {
        let mb = self.multibyte;
        self.chunks(at..limit).find_map(|(slice, start)| {
            let bytes = slice.as_bytes();
            let raw_i = memchr::memchr(b'\n', bytes)?;
            let delta = match slice {
                Slice::Raw(_) if mb => raw_i + count_high_bytes(&bytes[..raw_i]),
                _ => raw_i,
            };
            Some(start + delta)
        })
    }

    /// The last newline before AT and at or after LIMIT.
    #[must_use]
    pub fn newline_before(&self, at: usize, limit: usize) -> Option<usize> {
        if at <= limit || at == 0 {
            return None;
        }
        let prev = at - 1;
        if self
            .tree
            .seek(prev)
            .is_some_and(|(chunk, start)| chunk.is_newline_at(prev - start))
        {
            return Some(prev);
        }
        let start = self.byte_of_line(self.line_of_byte(prev));
        (start > limit).then(|| start - 1)
    }

    /// A reader's cursor over the text.
    #[must_use]
    pub fn cursor(&self) -> Cursor<'_> {
        Cursor {
            text: self,
            chunk: None,
            start: usize::MAX,
            end: 0,
        }
    }

    /// Flip the multibyte flag on an all-ASCII text (no positions change).
    pub(crate) fn set_multibyte(&mut self, on: bool) {
        self.multibyte = on;
    }

    /// Insert PIECE at byte AT (a character boundary).
    pub(crate) fn insert(&mut self, at: usize, piece: &Piece) {
        if piece.is_empty() {
            return;
        }
        let rest = self.tree.split_off(at);
        let mid = piece.tree_for(self.multibyte);
        append_coalescing(&mut self.tree, mid);
        append_coalescing(&mut self.tree, rest);
    }

    /// Remove RANGE (on character boundaries), returning it when KEEP.
    pub(crate) fn remove(&mut self, range: Range<usize>, keep: bool) -> Option<Piece> {
        let mut mid = self.tree.split_off(range.start);
        let rest = mid.split_off(range.end - range.start);
        append_coalescing(&mut self.tree, rest);
        keep.then_some(Piece {
            tree: mid,
            multibyte: self.multibyte,
        })
    }
}

/// Iterator over GNU character codes (`u32`) in a byte range.
pub struct Chars<'a> {
    iter: Iter<'a, Chunk, TextSummary>,
    start: usize,
    end: usize,
    chunk: Option<&'a Chunk>,
    pos: usize,
    chunk_end: usize,
}

impl Iterator for Chars<'_> {
    type Item = u32;

    fn next(&mut self) -> Option<u32> {
        loop {
            if let Some(chunk) = self.chunk
                && self.pos < self.chunk_end
            {
                let bytes = chunk.raw_slice();
                let code = match chunk.kind {
                    ChunkKind::RawUnibyte => {
                        let b = bytes[self.pos];
                        self.pos += 1;
                        u32::from(b)
                    }
                    ChunkKind::RawMultibyte => {
                        let b = bytes[self.pos];
                        self.pos += 1;
                        decode_raw_multibyte(b).0
                    }
                    ChunkKind::Utf8 | ChunkKind::Verbatim => {
                        let (code, w) = internal::decode(&bytes[self.pos..self.chunk_end])?;
                        self.pos += w;
                        code
                    }
                };
                return Some(code);
            }
            let (chunk, at) = self.iter.next()?;
            if at >= self.end {
                return None;
            }
            let lo = self.start.saturating_sub(at);
            let hi = chunk.gnu_len().min(self.end - at);
            let (raw_lo, raw_hi) = chunk.raw_range_of_gnu(lo..hi);
            self.chunk = Some(chunk);
            self.pos = raw_lo;
            self.chunk_end = raw_hi;
        }
    }
}

/// A position cursor a reader holds: sequential reads stay in one chunk,
/// and nothing in the text is written.
pub struct Cursor<'a> {
    text: &'a Text,
    chunk: Option<&'a Chunk>,
    start: usize,
    end: usize,
}

impl<'a> Cursor<'a> {
    fn seek(&mut self, b: usize) -> bool {
        if b < self.start || b >= self.end {
            let Some((chunk, start)) = self.text.tree.seek(b) else {
                return false;
            };
            let end = start + chunk.gnu_len();
            if b >= end {
                return false;
            }
            self.chunk = Some(chunk);
            self.start = start;
            self.end = end;
        }
        true
    }

    /// Borrow the chunk holding byte B as a tagged [`Slice`] with its start offset.
    pub fn slice_at(&mut self, b: usize) -> Option<(Slice<'a>, usize)> {
        if !self.seek(b) {
            return None;
        }
        Some((self.chunk?.as_slice(), self.start))
    }

    /// GNU's code of the character at B and its width; None at the end.
    pub fn char_at(&mut self, b: usize) -> Option<(u32, usize)> {
        if b >= self.text.len_bytes() || !self.seek(b) {
            return None;
        }
        self.chunk?.char_at(b - self.start)
    }

    /// GNU's code of the character before B and its width; None at 0.
    pub fn char_before(&mut self, b: usize) -> Option<(u32, usize)> {
        if b == 0 || b > self.text.len_bytes() || !self.seek(b - 1) {
            return None;
        }
        self.chunk?.char_before(b - self.start)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn positions_lines_and_raw_bytes() {
        let mut bytes = b"ab\n".to_vec();
        bytes.extend(internal::encode(0x3F_FF80).expect("raw"));
        bytes.extend("é\nz".as_bytes());
        let text = Text::new(&Piece::internal(&bytes).expect("held"), true);
        assert_eq!(text.len_bytes(), bytes.len());
        assert_eq!(text.len_chars(), 7);
        assert_eq!(text.code_at(3), Some(0x3F_FF80));
        assert_eq!(text.code_at(5), Some(0xE9));
        assert!(text.has_raw());
        assert_eq!(text.internal(0..text.len_bytes()), bytes);
        assert_eq!(text.line_of_byte(4), 1);
        assert_eq!(text.byte_of_line(2), 8);
        assert_eq!(text.newline_after(0, 9), Some(2));
        assert_eq!(text.newline_before(8, 0), Some(7));
        assert_eq!(text.newline_before(3, 0), Some(2));
        assert_eq!(text.newline_before(2, 0), None);
        let codes: Vec<u32> = text.chars(0..text.len_bytes()).collect();
        assert_eq!(
            codes,
            vec![
                u32::from('a'),
                u32::from('b'),
                u32::from('\n'),
                0x3F_FF80,
                0xE9,
                u32::from('\n'),
                u32::from('z')
            ]
        );
    }

    #[test]
    fn edits_keep_raw_bytes_in_place() {
        let mut text = Text::new(&Piece::plain("hello"), true);
        text.insert(2, &Piece::raw_multibyte(b"\xff"));
        assert_eq!(text.code_at(2), Some(0x3F_FFFF));
        assert_eq!(text.code_at(4), Some(u32::from('l')));
        assert_eq!(text.contiguous(0..text.len_bytes()), None);
        let gone = text.remove(1..4, true).expect("kept");
        assert!(gone.has_raw());
        assert_eq!(gone.to_internal().as_ref(), b"e\xc1\xbf");
        assert!(!text.has_raw());
        assert_eq!(
            text.contiguous(0..text.len_bytes()).as_deref(),
            Some("hllo")
        );
    }

    #[test]
    fn raw_bytes_in_unibyte_and_multibyte_buffers() {
        let uni = Text::new(&Piece::from_raw(b"a\x80\xffz".to_vec(), false), false);
        assert_eq!((uni.len_bytes(), uni.len_chars()), (4, 4));
        assert_eq!(
            uni.chars(0..4).collect::<Vec<_>>(),
            vec![u32::from('a'), 0x80, 0xFF, u32::from('z')]
        );
        let mut c = uni.cursor();
        assert_eq!(c.char_at(1), Some((0x80, 1)));
        assert_eq!(c.char_before(3), Some((0xFF, 1)));
        assert_eq!(c.slice_at(1), Some((Slice::Raw(b"a\x80\xffz"), 0)));

        let mb = Text::new(&Piece::from_raw(b"a\x80\xffz".to_vec(), true), true);
        assert_eq!((mb.len_bytes(), mb.len_chars()), (6, 4));
        assert!(!mb.is_boundary(2) && !mb.is_boundary(4));
        assert_eq!(
            mb.chars(0..6).collect::<Vec<_>>(),
            vec![u32::from('a'), 0x3F_FF80, 0x3F_FFFF, u32::from('z')]
        );
        let mut mc = mb.cursor();
        assert_eq!(mc.char_at(1), Some((0x3F_FF80, 2)));
        assert_eq!(mc.char_at(2), None);
        assert_eq!(mc.char_before(5), Some((0x3F_FFFF, 2)));
    }

    #[test]
    fn a_cursor_reads_both_ways() {
        let text = Text::new(&Piece::plain("añb"), true);
        let mut cursor = text.cursor();
        assert_eq!(cursor.char_at(1), Some((0xF1, 2)));
        assert_eq!(cursor.char_before(3), Some((0xF1, 2)));
        assert_eq!(cursor.char_before(4), Some((u32::from('b'), 1)));
        assert_eq!(cursor.char_at(4), None);
    }

    #[test]
    fn split_inside_raw_chunk_on_insert_and_delete() {
        let mut text = Text::new(&Piece::from_raw(b"a\x80\xffb".to_vec(), true), true);
        // 'a'(0..1), 0x80(1..3), 0xFF(3..5), 'b'(5..6)
        text.insert(3, &Piece::plain("X"));
        assert_eq!(text.len_bytes(), 7);
        assert_eq!(text.len_chars(), 5);
        assert_eq!(text.code_at(1), Some(0x3F_FF80));
        assert_eq!(text.code_at(3), Some(u32::from('X')));
        assert_eq!(text.code_at(4), Some(0x3F_FFFF));
        let removed = text.remove(3..6, true).expect("removed");
        assert_eq!(removed.len(), 3);
        assert_eq!(text.len_bytes(), 4);
        assert_eq!(
            text.chars(0..4).collect::<Vec<_>>(),
            vec![u32::from('a'), 0x3F_FF80, u32::from('b')]
        );
    }

    #[test]
    fn mixed_piece_inserts_and_reads_slices_by_kind() {
        let text = Text::new(
            &Piece::from_bytes(b"hi \xc3\xa9\xff\xfe!".to_vec(), true),
            true,
        );
        let slices: Vec<_> = text.chunks(0..text.len_bytes()).collect();
        assert_eq!(
            slices,
            vec![
                (Slice::Utf8("hi é"), 0),
                (Slice::Raw(b"\xff\xfe"), 5),
                (Slice::Utf8("!"), 9),
            ]
        );
        assert_eq!(text.contiguous(0..5).as_deref(), Some("hi é"));
        assert_eq!(text.contiguous(0..10), None);
        assert_eq!(text.code_at(5), Some(0x3F_FFFF));
        assert_eq!(text.code_at(7), Some(0x3F_FFFE));
        assert_eq!(text.code_at(9), Some(u32::from('!')));
    }
}
