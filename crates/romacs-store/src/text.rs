//! A buffer's characters: a rope of UTF-8 and where its placeholders are.
//!
//! Positions here are bytes of the rope, which equal GNU's internal byte
//! positions (`crate::internal`). A unibyte buffer keeps each byte above 127
//! as a raw-byte placeholder; its GNU positions are character positions.

use crate::internal::{self, Unheld};
use crate::runs::Runs;
use ropey::Rope;
use std::borrow::Cow;
use std::ops::Range;
use std::sync::Arc;

/// Rope text and the offsets of its placeholders within it: what an
/// insertion carries and a deletion gives back.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Piece {
    pub text: Arc<str>,
    pub raw: Arc<[usize]>,
}

impl Piece {
    /// Plain Unicode text.
    #[must_use]
    pub fn plain(text: &str) -> Self {
        Self {
            text: Arc::from(text),
            raw: Arc::from([]),
        }
    }

    /// GNU internal BYTES.
    ///
    /// # Errors
    /// `Unheld` for text a buffer cannot hold.
    pub fn internal(bytes: &[u8]) -> Result<Self, Unheld> {
        let (text, raw) = internal::to_rope(bytes)?;
        Ok(Self {
            text: Arc::from(text.as_ref()),
            raw: Arc::from(raw),
        })
    }

    /// Unibyte OCTETS: bytes above 127 are raw bytes.
    #[must_use]
    pub fn octets(octets: &[u8]) -> Self {
        let (text, raw) = internal::octets_to_rope(octets);
        Self {
            text: Arc::from(text),
            raw: Arc::from(raw),
        }
    }

    /// The bytes of the piece.
    #[must_use]
    pub fn len(&self) -> usize {
        self.text.len()
    }

    /// The characters of the piece.
    #[must_use]
    pub fn len_chars(&self) -> usize {
        self.text.chars().count()
    }

    /// Whether the piece holds nothing.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.text.is_empty()
    }

    /// GNU's internal form of the piece.
    #[must_use]
    pub fn to_internal(&self) -> Cow<'_, [u8]> {
        internal::to_internal(&self.text, &self.raw)
    }

    /// The placeholder runs of the piece: true over placeholder bytes.
    fn raw_runs(&self) -> Runs<bool> {
        let mut runs = Runs::new(0, false);
        let mut at = 0;
        for &start in self.raw.iter() {
            let width = self.text[start..].chars().next().map_or(1, char::len_utf8);
            runs.insert(at, start - at, false);
            runs.insert(start, width, true);
            at = start + width;
        }
        runs.insert(at, self.text.len() - at, false);
        runs
    }
}

/// The characters of a buffer.
#[derive(Clone)]
pub struct Text {
    rope: Rope,
    raw: Runs<bool>,
    multibyte: bool,
}

impl Default for Text {
    fn default() -> Self {
        Self {
            rope: Rope::new(),
            raw: Runs::new(0, false),
            multibyte: true,
        }
    }
}

impl Text {
    /// A text of PIECE, multibyte or not.
    #[must_use]
    pub fn new(piece: &Piece, multibyte: bool) -> Self {
        let mut text = Self {
            multibyte,
            ..Self::default()
        };
        text.insert(0, 0, piece);
        text
    }

    #[must_use]
    pub fn len_bytes(&self) -> usize {
        self.rope.len_bytes()
    }

    #[must_use]
    pub fn len_chars(&self) -> usize {
        self.rope.len_chars()
    }

    /// Lines: newlines plus one.
    #[must_use]
    pub fn len_lines(&self) -> usize {
        self.rope.len_lines()
    }

    /// Whether characters above 255 may be held (GNU's
    /// `enable-multibyte-characters`).
    #[must_use]
    pub fn is_multibyte(&self) -> bool {
        self.multibyte
    }

    /// Whether byte B starts a character (the end included).
    #[must_use]
    pub fn is_boundary(&self, b: usize) -> bool {
        b == self.len_bytes() || self.rope.get_byte(b).is_some_and(|x| x & 0xC0 != 0x80)
    }

    /// The character holding byte B (the count at the end).
    #[must_use]
    pub fn char_of_byte(&self, b: usize) -> usize {
        self.rope
            .try_byte_to_char(b.min(self.len_bytes()))
            .unwrap_or(0)
    }

    /// The byte where character C starts (the length at the end).
    #[must_use]
    pub fn byte_of_char(&self, c: usize) -> usize {
        self.rope
            .try_char_to_byte(c.min(self.len_chars()))
            .unwrap_or(0)
    }

    /// The line holding byte B, from 0.
    #[must_use]
    pub fn line_of_byte(&self, b: usize) -> usize {
        self.rope
            .try_byte_to_line(b.min(self.len_bytes()))
            .unwrap_or(0)
    }

    /// Where line LINE starts; past the last line, the end.
    #[must_use]
    pub fn byte_of_line(&self, line: usize) -> usize {
        self.rope
            .try_line_to_byte(line.min(self.len_lines()))
            .unwrap_or(0)
    }

    /// Whether every character is ASCII, which either flag reads alike.
    #[must_use]
    pub fn is_ascii(&self) -> bool {
        self.len_chars() == self.len_bytes()
    }

    /// Whether any placeholder is held.
    #[must_use]
    pub fn has_raw(&self) -> bool {
        self.raw.count() > 1 || self.raw.at(0).is_some_and(|(raw, _)| *raw)
    }

    /// Whether the character at B is a placeholder.
    #[must_use]
    pub fn is_raw(&self, b: usize) -> bool {
        self.has_raw() && self.raw.at(b).is_some_and(|(raw, _)| *raw)
    }

    /// The placeholders starting in RANGE, as byte offsets.
    #[must_use]
    pub fn raw_in(&self, range: Range<usize>) -> Vec<usize> {
        if !self.has_raw() {
            return Vec::new();
        }
        let mut out = Vec::new();
        for (run, raw) in self.raw.iter(range.clone()) {
            if *raw {
                let mut at = run.start;
                while at < run.end {
                    out.push(at);
                    at += self.width_at(at);
                }
            }
        }
        out
    }

    fn width_at(&self, b: usize) -> usize {
        match self.rope.get_byte(b) {
            Some(0..0x80) | None => 1,
            Some(0x80..0xE0) => 2,
            Some(0xE0..0xF0) => 3,
            Some(_) => 4,
        }
    }

    /// GNU's code of the character at B, None at the end.
    #[must_use]
    pub fn code_at(&self, b: usize) -> Option<u32> {
        let (chunk, start, _, _) = self.rope.get_chunk_at_byte(b)?;
        let ch = chunk.get(b - start..)?.chars().next()?;
        Some(if self.is_raw(b) {
            internal::placeholder_code(ch)
        } else {
            u32::from(ch)
        })
    }

    /// The chunks of RANGE, each clipped to it, with where it starts.
    pub fn chunks(&self, range: Range<usize>) -> impl Iterator<Item = (&str, usize)> {
        let end = range.end.min(self.len_bytes());
        let start = range.start.min(end);
        let (chunks, first, _, _) = self.rope.chunks_at_byte(start);
        let mut at = first;
        chunks.map_while(move |chunk| {
            let chunk_start = at;
            at += chunk.len();
            if chunk_start >= end {
                return None;
            }
            let lo = start.saturating_sub(chunk_start);
            let hi = chunk.len().min(end - chunk_start);
            Some((chunk.get(lo..hi).unwrap_or(""), chunk_start + lo))
        })
    }

    /// RANGE as one string: borrowed when one chunk holds it.
    #[must_use]
    pub fn contiguous(&self, range: Range<usize>) -> Cow<'_, str> {
        let mut chunks = self.chunks(range.clone());
        match chunks.next() {
            None => Cow::Borrowed(""),
            Some((first, _)) if first.len() == range.len() => Cow::Borrowed(first),
            Some((first, _)) => {
                let mut out = String::with_capacity(range.len());
                out.push_str(first);
                chunks.for_each(|(chunk, _)| out.push_str(chunk));
                Cow::Owned(out)
            }
        }
    }

    /// RANGE as a piece of rope text and its placeholders.
    #[must_use]
    pub fn piece(&self, range: Range<usize>) -> Piece {
        let raw: Vec<usize> = self
            .raw_in(range.clone())
            .into_iter()
            .map(|at| at - range.start)
            .collect();
        Piece {
            text: Arc::from(self.contiguous(range).as_ref()),
            raw: Arc::from(raw),
        }
    }

    /// RANGE in GNU's internal form.
    #[must_use]
    pub fn internal(&self, range: Range<usize>) -> Vec<u8> {
        self.piece(range).to_internal().into_owned()
    }

    /// The first newline at or after AT and before LIMIT.
    #[must_use]
    pub fn newline_after(&self, at: usize, limit: usize) -> Option<usize> {
        self.chunks(at..limit)
            .find_map(|(chunk, start)| chunk.bytes().position(|b| b == b'\n').map(|i| start + i))
    }

    /// The last newline before AT and at or after LIMIT.
    #[must_use]
    pub fn newline_before(&self, at: usize, limit: usize) -> Option<usize> {
        if at <= limit {
            return None;
        }
        if self.rope.get_byte(at - 1) == Some(b'\n') {
            return Some(at - 1);
        }
        let start = self.byte_of_line(self.line_of_byte(at - 1));
        (start > limit).then(|| start - 1)
    }

    /// A reader's cursor over the text.
    #[must_use]
    pub fn cursor(&self) -> Cursor<'_> {
        Cursor {
            text: self,
            chunk: "",
            start: usize::MAX,
        }
    }

    /// The same characters under the other flag, which reads them alike
    /// (a unibyte text's bytes above 127 are raw bytes either way).
    pub(crate) fn set_multibyte(&mut self, on: bool) {
        self.multibyte = on;
    }

    /// The characters of the rope, placeholders as their scalars.
    pub(crate) fn chars(&self) -> impl Iterator<Item = char> + '_ {
        self.rope.chars()
    }

    /// Insert PIECE at byte AT, a character boundary, which is character C.
    pub(crate) fn insert(&mut self, at: usize, c: usize, piece: &Piece) {
        if piece.is_empty() {
            return;
        }
        self.rope.insert(c, &piece.text);
        if piece.raw.is_empty() {
            self.raw.insert(at, piece.len(), false);
        } else {
            self.raw.insert_runs(at, piece.raw_runs());
        }
    }

    /// Remove RANGE, on character boundaries and the characters CHARS, and
    /// give it back when KEEP (nothing is copied otherwise).
    pub(crate) fn remove(
        &mut self,
        range: Range<usize>,
        chars: Range<usize>,
        keep: bool,
    ) -> Option<Piece> {
        let piece = keep.then(|| self.piece(range.clone()));
        self.rope.remove(chars);
        let _ = self.raw.remove(range);
        piece
    }
}

/// A position cursor a reader holds: sequential reads stay in one chunk,
/// and nothing in the text is written.
pub struct Cursor<'a> {
    text: &'a Text,
    chunk: &'a str,
    start: usize,
}

impl Cursor<'_> {
    fn seek(&mut self, b: usize) -> bool {
        if b < self.start || b >= self.start.saturating_add(self.chunk.len()) {
            let Some((chunk, start, _, _)) = self.text.rope.get_chunk_at_byte(b) else {
                return false;
            };
            self.chunk = chunk;
            self.start = start;
        }
        true
    }

    fn code(&self, b: usize, ch: char) -> u32 {
        if self.text.is_raw(b) {
            internal::placeholder_code(ch)
        } else {
            u32::from(ch)
        }
    }

    /// GNU's code of the character at B and its width; None at the end.
    pub fn char_at(&mut self, b: usize) -> Option<(u32, usize)> {
        if b >= self.text.len_bytes() || !self.seek(b) {
            return None;
        }
        let ch = self.chunk.get(b - self.start..)?.chars().next()?;
        Some((self.code(b, ch), ch.len_utf8()))
    }

    /// GNU's code of the character before B and its width; None at 0.
    pub fn char_before(&mut self, b: usize) -> Option<(u32, usize)> {
        if b == 0 || !self.seek(b - 1) {
            return None;
        }
        let local = b - self.start;
        let ch = match self.chunk.get(..local).and_then(|s| s.chars().next_back()) {
            Some(ch) => ch,
            None => self
                .text
                .contiguous(b.saturating_sub(4)..b)
                .chars()
                .next_back()?,
        };
        let width = ch.len_utf8();
        Some((self.code(b - width, ch), width))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn positions_lines_and_placeholders() {
        let mut bytes = b"ab\n".to_vec();
        bytes.extend(internal::encode(0x3F_FF80).expect("raw"));
        bytes.extend("é\nz".as_bytes());
        let text = Text::new(&Piece::internal(&bytes).expect("held"), true);
        assert_eq!(text.len_bytes(), bytes.len());
        assert_eq!(text.len_chars(), 7);
        assert_eq!(text.code_at(3), Some(0x3F_FF80));
        assert_eq!(text.code_at(5), Some(0xE9));
        assert_eq!(text.raw_in(0..text.len_bytes()), vec![3]);
        assert_eq!(text.internal(0..text.len_bytes()), bytes);
        assert_eq!(text.line_of_byte(4), 1);
        assert_eq!(text.byte_of_line(2), 8);
        assert_eq!(text.newline_after(0, 9), Some(2));
        assert_eq!(text.newline_before(8, 0), Some(7));
        assert_eq!(text.newline_before(3, 0), Some(2));
        assert_eq!(text.newline_before(2, 0), None);
    }

    #[test]
    fn edits_keep_placeholders_in_place() {
        let mut text = Text::new(&Piece::plain("hello"), true);
        text.insert(2, 2, &Piece::octets(b"\xff"));
        assert_eq!(text.code_at(2), Some(0x3F_FFFF));
        assert_eq!(text.code_at(4), Some(u32::from('l')));
        let gone = text.remove(1..4, 1..3, true).expect("kept");
        assert_eq!(gone.raw.as_ref(), &[1]);
        assert!(!text.has_raw());
        assert_eq!(text.contiguous(0..text.len_bytes()), "hllo");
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
}
