//! Whole lines of a byte range of a file, read from either end.
//!
//! A range always runs from a line's start to just past a newline, so every
//! line in it ends in one (`complete_end` makes a file's end such a place).
//! Reads are positional (`read_exact_at`): readers of one file share it.

use std::fs::File;
use std::io;
use std::os::unix::fs::FileExt;

/// How much a reader asks the file for at once; a longer line doubles it.
const CHUNK: usize = 256 * 1024;

/// A line of the file: where it starts, and its bytes without the newline.
pub(crate) struct RawLine {
    pub start: u64,
    pub bytes: Vec<u8>,
}

impl RawLine {
    /// The offset just past the line's newline.
    pub fn end(&self) -> u64 {
        self.start + self.bytes.len() as u64 + 1
    }
}

/// The offset just past the last newline at or before END in FILE: where
/// its whole lines end, a line still being written left out.
pub(crate) fn complete_end(file: &File, end: u64) -> io::Result<u64> {
    let mut hi = end;
    let mut chunk = vec![0; CHUNK];
    while hi > 0 {
        let lo = hi.saturating_sub(CHUNK as u64);
        let part = &mut chunk[..usize::try_from(hi - lo).unwrap_or(CHUNK)];
        file.read_exact_at(part, lo)?;
        if let Some(i) = memchr::memrchr(b'\n', part) {
            return Ok(lo + i as u64 + 1);
        }
        hi = lo;
    }
    Ok(0)
}

/// FILE's lines in [LO, HI), last first.
pub(crate) struct Backward<'f> {
    file: &'f File,
    lo: u64,
    /// The start of the line returned last: the next one's newline is the
    /// byte before.
    end: u64,
    /// The bytes just before `end`.
    buf: Vec<u8>,
}

impl<'f> Backward<'f> {
    pub fn new(file: &'f File, lo: u64, hi: u64) -> Self {
        Backward { file, lo, end: hi, buf: Vec::new() }
    }

    /// The line before those returned, or None at LO.
    pub fn next_line(&mut self) -> io::Result<Option<RawLine>> {
        if self.end <= self.lo {
            return Ok(None);
        }
        loop {
            // The line's own newline is the buffer's last byte.
            let body = self.buf.len().saturating_sub(1);
            let buf_start = self.end - self.buf.len() as u64;
            if let Some(i) = memchr::memrchr(b'\n', &self.buf[..body]) {
                let line = RawLine { start: buf_start + i as u64 + 1, bytes: self.buf[i + 1..body].to_vec() };
                self.buf.truncate(i + 1);
                self.end = line.start;
                return Ok(Some(line));
            }
            if !self.buf.is_empty() && buf_start <= self.lo {
                let line = RawLine { start: self.lo, bytes: self.buf[..body].to_vec() };
                self.buf.clear();
                self.end = self.lo;
                return Ok(Some(line));
            }
            self.grow(buf_start)?;
        }
    }

    /// Read the bytes before `buf_start` into the buffer: a chunk, or as many
    /// again as it holds.
    fn grow(&mut self, buf_start: u64) -> io::Result<()> {
        let want = CHUNK.max(self.buf.len()) as u64;
        let from = buf_start.saturating_sub(want).max(self.lo);
        let mut more = vec![0; usize::try_from(buf_start - from).unwrap_or(0)];
        self.file.read_exact_at(&mut more, from)?;
        more.extend_from_slice(&self.buf);
        self.buf = more;
        Ok(())
    }
}

/// FILE's lines in [LO, HI), first first.
pub(crate) struct Forward<'f> {
    file: &'f File,
    hi: u64,
    /// The file offset of the buffer's first byte.
    base: u64,
    /// Where in the buffer the next line starts.
    at: usize,
    buf: Vec<u8>,
}

impl<'f> Forward<'f> {
    pub fn new(file: &'f File, lo: u64, hi: u64) -> Self {
        Forward { file, hi, base: lo, at: 0, buf: Vec::new() }
    }

    /// The line after those returned, or None at HI.
    pub fn next_line(&mut self) -> io::Result<Option<RawLine>> {
        loop {
            let start = self.base + self.at as u64;
            if start >= self.hi {
                return Ok(None);
            }
            if let Some(i) = memchr::memchr(b'\n', &self.buf[self.at..]) {
                let bytes = self.buf[self.at..self.at + i].to_vec();
                self.at += i + 1;
                return Ok(Some(RawLine { start, bytes }));
            }
            let read_end = self.base + self.buf.len() as u64;
            if read_end >= self.hi {
                // No newline before HI: the rest is the last line.
                let bytes = self.buf[self.at..].to_vec();
                self.at = self.buf.len();
                return Ok(Some(RawLine { start, bytes }));
            }
            self.grow(read_end)?;
        }
    }

    /// Drop the lines returned, then read on from `read_end`: a chunk, or as
    /// many again as the buffer holds.
    fn grow(&mut self, read_end: u64) -> io::Result<()> {
        self.buf.drain(..self.at);
        self.base += self.at as u64;
        self.at = 0;
        let want = CHUNK.max(self.buf.len()) as u64;
        let to = (read_end + want).min(self.hi);
        let old = self.buf.len();
        self.buf.resize(old + usize::try_from(to - read_end).unwrap_or(0), 0);
        self.file.read_exact_at(&mut self.buf[old..], read_end)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn file_of(text: &[u8]) -> File {
        let mut file = tempfile::tempfile().unwrap();
        file.write_all(text).unwrap();
        file
    }

    fn backward(file: &File, lo: u64, hi: u64) -> Vec<(u64, Vec<u8>)> {
        let mut lines = Backward::new(file, lo, hi);
        let mut out = Vec::new();
        while let Some(line) = lines.next_line().unwrap() {
            out.push((line.start, line.bytes));
        }
        out
    }

    fn forward(file: &File, lo: u64, hi: u64) -> Vec<(u64, Vec<u8>)> {
        let mut lines = Forward::new(file, lo, hi);
        let mut out = Vec::new();
        while let Some(line) = lines.next_line().unwrap() {
            out.push((line.start, line.bytes));
        }
        out
    }

    #[test]
    fn both_ways_give_the_same_lines() {
        let file = file_of(b"a\n\nccc\ndd\n");
        let mut back = backward(&file, 0, 10);
        back.reverse();
        assert_eq!(back, forward(&file, 0, 10));
        assert_eq!(back, vec![(0, b"a".to_vec()), (2, vec![]), (3, b"ccc".to_vec()), (7, b"dd".to_vec())]);
        assert_eq!(backward(&file, 3, 7), vec![(3, b"ccc".to_vec())]);
    }

    #[test]
    fn lines_longer_than_a_chunk_come_whole() {
        let long = vec![b'x'; CHUNK * 3 + 17];
        let mut text = b"head\n".to_vec();
        text.extend_from_slice(&long);
        text.extend_from_slice(b"\ntail\n");
        let file = file_of(&text);
        let size = text.len() as u64;
        let back = backward(&file, 0, size);
        assert_eq!(back.len(), 3);
        assert_eq!(back[1], (5, long.clone()));
        let fwd = forward(&file, 0, size);
        assert_eq!(fwd[1], (5, long));
        assert_eq!(fwd[2].1, b"tail");
    }

    #[test]
    fn a_line_being_written_is_left_out() {
        let file = file_of(b"one\ntwo\npart");
        assert_eq!(complete_end(&file, 12).unwrap(), 8);
        assert_eq!(complete_end(&file_of(b"no newline"), 10).unwrap(), 0);
        assert_eq!(complete_end(&file, 6).unwrap(), 4);
    }
}
