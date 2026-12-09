//! Removing text: one range, or many in one pass. A pass over many spans
//! rebuilds only the chunks they meet, from what those chunks keep, packed
//! into chunks of at most `CHUNK_BYTES`, and shares every other chunk: one
//! walk over the spans' cover, where a range at a time splits and merges
//! the tree twice for each.
use super::{Piece, Text};
use crate::chunk::{CHUNK_BYTES, Chunk, Encoding};
use crate::tree::Tree;
use std::ops::Range;
use std::sync::Arc;

impl Text {
    /// Remove RANGE (on checked character boundaries), returning it when KEEP.
    pub(crate) fn remove(&mut self, range: Range<usize>, keep: bool) -> Option<Piece> {
        let mut mid = self.tree.split_off(range.start);
        let rest = mid.split_off(range.end - range.start);
        self.tree.append(rest);
        keep.then(|| Piece::from_chunks(mid.items().cloned().collect(), self.multibyte))
    }

    /// Remove SPANS, ascending, disjoint and non-empty ranges on checked
    /// character boundaries of the text as it is: what removing each in
    /// turn, from the last, leaves.
    pub(crate) fn remove_spans(&mut self, spans: &[Range<usize>]) {
        let (Some(first), Some(last)) = (spans.first(), spans.last()) else { return };
        let mut cover = self.tree.split_off(first.start);
        let rest = cover.split_off(last.end - first.start);
        let mut packer = Packer::default();
        let mut gaps = Gaps { spans, next: 0 };
        let mut at = first.start;
        for chunk in cover.items() {
            let end = at + chunk.gnu_len();
            match gaps.kept(at..end) {
                None => packer.share(chunk),
                Some(kept) => kept.into_iter().for_each(|range| packer.take(chunk, range.start - at..range.end - at)),
            }
            at = end;
        }
        self.tree.append(Tree::from_items(packer.finish()));
        self.tree.append(rest);
    }
}

/// The spans a pass has still to meet, in order.
struct Gaps<'a> {
    spans: &'a [Range<usize>],
    next: usize,
}

impl Gaps<'_> {
    /// What CHUNK, a chunk's range, keeps of itself, or None when no span
    /// meets it.
    fn kept(&mut self, chunk: Range<usize>) -> Option<Vec<Range<usize>>> {
        while self.spans.get(self.next).is_some_and(|span| span.end <= chunk.start) {
            self.next += 1;
        }
        if self.spans.get(self.next).is_none_or(|span| span.start >= chunk.end) {
            return None;
        }
        let (mut kept, mut from) = (Vec::new(), chunk.start);
        while let Some(span) = self.spans.get(self.next).filter(|span| span.start < chunk.end) {
            if span.start > from { kept.push(from..span.start); }
            from = from.max(span.end);
            if span.end > chunk.end { break; }
            self.next += 1;
        }
        if from < chunk.end { kept.push(from..chunk.end); }
        Some(kept)
    }
}

/// Chunks made from kept bytes, packed while their encodings agree.
#[derive(Default)]
struct Packer {
    bytes: Vec<u8>,
    enc: Option<Encoding>,
    out: Vec<Chunk>,
}

impl Packer {
    /// A chunk no span met, as it is.
    fn share(&mut self, chunk: &Chunk) {
        self.flush();
        self.out.push(chunk.clone());
    }

    /// LOCAL, a character-boundary range of CHUNK, kept.
    fn take(&mut self, chunk: &Chunk, local: Range<usize>) {
        let (lo, hi) = chunk.raw_range_of_gnu(local);
        let raw = &chunk.raw_slice()[lo..hi];
        if raw.is_empty() { return; }
        let joined = match (self.enc, chunk.enc) {
            (Some(Encoding::Internal { utf8: a }), Encoding::Internal { utf8: b }) => Some(Encoding::Internal { utf8: a && b }),
            (Some(held), enc) if held == enc => Some(enc),
            _ => None,
        };
        let joined = joined.filter(|_| self.bytes.len() + raw.len() <= CHUNK_BYTES);
        if joined.is_none() { self.flush(); }
        self.enc = Some(joined.unwrap_or(chunk.enc));
        self.bytes.extend_from_slice(raw);
    }

    /// The bytes taken so far as a chunk.
    fn flush(&mut self) {
        let Some(enc) = self.enc.take() else { return };
        let bytes = Arc::new(std::mem::take(&mut self.bytes));
        let len = bytes.len();
        self.out.push(match enc {
            Encoding::Internal { utf8 } => Chunk::new_internal(bytes, 0, len, utf8),
            Encoding::Raw { multibyte } => Chunk::new_raw(bytes, 0, len, multibyte),
        });
    }

    fn finish(mut self) -> Vec<Chunk> {
        self.flush();
        self.out
    }
}
