//! Whole lines of a byte range of a file, read from either end, each read
//! counted where it happens and bounded by what the caller allows.
//!
//! A range's end may fall inside a line (a log still being written, or an
//! end given mid-line): that line comes back unended, for the caller to
//! pass over.  Reads are positional (`read_exact_at`): readers of one file
//! share it.

use std::fs::File;
use std::io;
use std::os::unix::fs::FileExt;

/// How much a reader asks the file for at once; a longer line doubles it,
/// up to what the caller allows.
const CHUNK: u64 = 256 * 1024;

/// A line of the file: where it starts, its bytes without the newline, and
/// whether a newline ends it within the range.
pub(crate) struct RawLine {
    pub start: u64,
    pub bytes: Vec<u8>,
    pub ended: bool,
}

impl RawLine {
    /// The offset just past the line and its newline.
    pub fn end(&self) -> u64 {
        self.start + self.bytes.len() as u64 + u64::from(self.ended)
    }
}

pub(crate) enum Next {
    Line(RawLine),
    /// Framing the line takes more reading than allowed: nothing consumed.
    TooLong,
    /// No line is left in the range.
    End,
}

/// Read LEN bytes of FILE at AT, counting them in READ.
fn read_at(file: &File, at: u64, len: u64, read: &mut u64) -> io::Result<Vec<u8>> {
    let mut bytes = vec![0; usize::try_from(len).map_err(|_| io::Error::from(io::ErrorKind::OutOfMemory))?];
    // HOST(pure): a positional read of a harness log the caller opened
    file.read_exact_at(&mut bytes, at)?;
    *read += len;
    Ok(bytes)
}

/// Whether the byte just before END in FILE is a newline, counted in READ.
pub(crate) fn ends_line(file: &File, end: u64, read: &mut u64) -> io::Result<bool> {
    Ok(end == 0 || read_at(file, end - 1, 1, read)? == b"\n")
}

/// FILE's lines in [LO, HI), last first.
pub(crate) struct Backward<'f> {
    file: &'f File,
    lo: u64,
    /// The start of the line returned last, or HI.
    end: u64,
    /// Whether the line just before `end` has its newline at `end - 1`.
    ended: bool,
    /// The bytes just before `end`.
    buf: Vec<u8>,
    /// Bytes read from the file.
    pub read: u64,
}

impl<'f> Backward<'f> {
    /// The lines of [LO, HI); ENDED, whether HI is just past a newline.
    pub fn new(file: &'f File, lo: u64, hi: u64, ended: bool) -> Self {
        Backward { file, lo, end: hi, ended, buf: Vec::new(), read: 0 }
    }

    /// The lowest offset read and not yet returned: after `TooLong`, every
    /// byte from it to the line's end is the line's.
    pub fn low(&self) -> u64 {
        self.end - self.buf.len() as u64
    }

    /// The line before those returned, reading at most ALLOW more bytes.
    pub fn next_line(&mut self, mut allow: u64) -> io::Result<Next> {
        if self.end <= self.lo {
            return Ok(Next::End);
        }
        let newline = usize::from(self.ended);
        loop {
            if let Some(body) = self.buf.len().checked_sub(newline) {
                let low = self.low();
                let start = memchr::memrchr(b'\n', &self.buf[..body]).map(|i| i + 1);
                if start.is_some() || low <= self.lo {
                    let from = start.unwrap_or(0);
                    let line = RawLine { start: low + from as u64, bytes: self.buf[from..body].to_vec(), ended: self.ended };
                    self.buf.truncate(from);
                    self.end = line.start;
                    self.ended = true;
                    return Ok(Next::Line(line));
                }
            }
            let low = self.low();
            let want = CHUNK.max(self.buf.len() as u64).min(low - self.lo).min(allow);
            if want == 0 {
                return Ok(Next::TooLong);
            }
            allow -= want;
            let mut more = read_at(self.file, low - want, want, &mut self.read)?;
            more.extend_from_slice(&self.buf);
            self.buf = more;
        }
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
    /// Bytes read from the file.
    pub read: u64,
}

impl<'f> Forward<'f> {
    pub fn new(file: &'f File, lo: u64, hi: u64) -> Self {
        Forward { file, hi, base: lo, at: 0, buf: Vec::new(), read: 0 }
    }

    /// The line after those returned, reading at most ALLOW more bytes.
    pub fn next_line(&mut self, mut allow: u64) -> io::Result<Next> {
        loop {
            let start = self.base + self.at as u64;
            if start >= self.hi {
                return Ok(Next::End);
            }
            if let Some(i) = memchr::memchr(b'\n', &self.buf[self.at..]) {
                let bytes = self.buf[self.at..self.at + i].to_vec();
                self.at += i + 1;
                return Ok(Next::Line(RawLine { start, bytes, ended: true }));
            }
            let read_end = self.base + self.buf.len() as u64;
            if read_end >= self.hi {
                // No newline before HI: the rest is a line being written.
                let bytes = self.buf[self.at..].to_vec();
                self.at = self.buf.len();
                return Ok(Next::Line(RawLine { start, bytes, ended: false }));
            }
            self.buf.drain(..self.at);
            self.base += self.at as u64;
            self.at = 0;
            let want = CHUNK.max(self.buf.len() as u64).min(self.hi - read_end).min(allow);
            if want == 0 {
                return Ok(Next::TooLong);
            }
            allow -= want;
            let more = read_at(self.file, read_end, want, &mut self.read)?;
            self.buf.extend_from_slice(&more);
        }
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

    fn backward(file: &File, lo: u64, hi: u64, ended: bool) -> Vec<(u64, Vec<u8>, bool)> {
        let mut lines = Backward::new(file, lo, hi, ended);
        let mut out = Vec::new();
        while let Next::Line(line) = lines.next_line(u64::MAX).unwrap() {
            out.push((line.start, line.bytes, line.ended));
        }
        out
    }

    fn forward(file: &File, lo: u64, hi: u64) -> Vec<(u64, Vec<u8>, bool)> {
        let mut lines = Forward::new(file, lo, hi);
        let mut out = Vec::new();
        while let Next::Line(line) = lines.next_line(u64::MAX).unwrap() {
            out.push((line.start, line.bytes, line.ended));
        }
        out
    }

    #[test]
    fn both_ways_give_the_same_lines() {
        let file = file_of(b"a\n\nccc\ndd\n");
        let mut back = backward(&file, 0, 10, true);
        back.reverse();
        assert_eq!(back, forward(&file, 0, 10));
        let line = |start, text: &[u8]| (start, text.to_vec(), true);
        assert_eq!(back, vec![line(0, b"a"), line(2, b""), line(3, b"ccc"), line(7, b"dd")]);
        assert_eq!(backward(&file, 3, 7, true), vec![line(3, b"ccc")]);
    }

    #[test]
    fn lines_longer_than_a_chunk_come_whole() {
        let long = vec![b'x'; usize::try_from(CHUNK).unwrap() * 3 + 17];
        let mut text = b"head\n".to_vec();
        text.extend_from_slice(&long);
        text.extend_from_slice(b"\ntail\n");
        let file = file_of(&text);
        let size = text.len() as u64;
        let back = backward(&file, 0, size, true);
        assert_eq!(back.len(), 3);
        assert_eq!(back[1], (5, long.clone(), true));
        let fwd = forward(&file, 0, size);
        assert_eq!(fwd[1], (5, long, true));
        assert_eq!(fwd[2].1, b"tail");
    }

    #[test]
    fn a_line_being_written_comes_unended() {
        let file = file_of(b"one\ntwo\npart");
        assert!(!ends_line(&file, 12, &mut 0).unwrap());
        assert!(ends_line(&file, 8, &mut 0).unwrap());
        let back = backward(&file, 0, 12, false);
        assert_eq!((back[0].1.as_slice(), back[0].2), (&b"part"[..], false));
        assert_eq!((back[1].1.as_slice(), back[1].2), (&b"two"[..], true));
        assert_eq!(forward(&file, 0, 12)[2], (8, b"part".to_vec(), false));
    }

    #[test]
    fn reading_stops_at_what_is_allowed() {
        let mut text = vec![b'x'; 1 << 20];
        text.extend_from_slice(b"\nend\n");
        let file = file_of(&text);
        let size = text.len() as u64;
        let mut back = Backward::new(&file, 0, size, true);
        assert!(matches!(back.next_line(u64::MAX).unwrap(), Next::Line(line) if line.bytes == b"end"));
        let before = back.read;
        assert!(matches!(back.next_line(1000).unwrap(), Next::TooLong));
        assert!(back.read - before <= 1000);
        assert!(back.low() > 0, "what was read stays read");
        let mut fwd = Forward::new(&file, 0, size);
        assert!(matches!(fwd.next_line(4096).unwrap(), Next::TooLong));
        assert_eq!(fwd.read, 4096);
    }
}
