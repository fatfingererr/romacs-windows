//! `set-buffer-multibyte`: a text read again under the other flag, and
//! where each of its positions goes (buffer.c's `Fset_buffer_multibyte`).
//!
//! To unibyte, each character becomes the bytes of its internal form, a
//! raw byte its one byte. To multibyte, each byte above 127 becomes a raw
//! byte (`Recode::Raw`, O(chunks) from cached high-byte counts), unless
//! (`Recode::Decode`, flag `t`) it starts a character's internal form, which
//! becomes that character. A position inside a character the change joins
//! goes to its end, as GNU's `advance_to_char_boundary`.

use crate::chunk::{CHUNK_BYTES, Chunk, ChunkKind, SharedBuf};
use crate::internal::{self, Unheld};
use crate::text::Text;
use crate::tree::Tree;

/// How `set-buffer-multibyte` reads its flag.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Recode {
    /// nil: unibyte.
    Unibyte,
    /// t: multibyte, internal-form sequences read as their characters.
    Decode,
    /// Any other value: multibyte, every byte above 127 a raw byte.
    Raw,
}

impl Recode {
    /// Whether the text is multibyte after it.
    #[must_use]
    pub fn multibyte(self) -> bool {
        self != Recode::Unibyte
    }
}

/// Where sorted positions go as a walk replaces the text unit by unit.
struct Mapper<'a> {
    wanted: &'a [usize],
    out: Vec<usize>,
    old: usize,
    new: usize,
}

impl Mapper<'_> {
    /// OLD bytes became NEW: a position at their start stays at the
    /// start, one inside goes to the end.
    fn unit(&mut self, old: usize, new: usize) {
        let end = self.old + old;
        while let Some(&p) = self.wanted.get(self.out.len())
            && p < end
        {
            self.out.push(if p <= self.old {
                self.new
            } else {
                self.new + new
            });
        }
        (self.old, self.new) = (end, self.new + new);
    }

    /// LEN bytes stayed 1-to-1 with unchanged byte offsets.
    fn skip(&mut self, len: usize) {
        let end = self.old + len;
        while let Some(&p) = self.wanted.get(self.out.len())
            && p < end
        {
            self.out.push(self.new + (p - self.old));
        }
        (self.old, self.new) = (end, self.new + len);
    }

    fn finish(mut self) -> Vec<usize> {
        let (old, new) = (self.old, self.new);
        let rest = self.wanted[self.out.len()..]
            .iter()
            .map(|p| new + (p - old));
        self.out.extend(rest);
        self.out
    }
}

/// TEXT read under HOW, and where each of WANTED (sorted byte positions)
/// goes in it.
///
/// # Errors
/// `Unheld` for a five-byte character decoding would make; nothing
/// changes then.
pub(crate) fn recode(
    text: &Text,
    how: Recode,
    wanted: &[usize],
) -> Result<(Text, Vec<usize>), Unheld> {
    match how {
        Recode::Raw => Ok(recode_raw(text, wanted)),
        Recode::Unibyte => Ok(recode_unibyte(text, wanted)),
        Recode::Decode => recode_decode(text, wanted),
    }
}

/// Unibyte -> multibyte raw (`'to`): O(chunks) from each chunk's cached high-byte count.
fn recode_raw(text: &Text, wanted: &[usize]) -> (Text, Vec<usize>) {
    let chunks = text.tree().items().map(|c| c.with_raw_multibyte(true));
    let new = Text::from_tree(Tree::from_items(chunks), true);
    let moved = wanted.iter().map(|&p| new.byte_of_char(p)).collect();
    (new, moved)
}

/// Multibyte -> unibyte (`nil`): shares bytes, O(chunks) for ASCII and raw chunks.
fn recode_unibyte(text: &Text, wanted: &[usize]) -> (Text, Vec<usize>) {
    let mut chunks = Vec::with_capacity(text.tree().count());
    let mut moved = Vec::with_capacity(wanted.len());
    let (mut old_base, mut new_base) = (0usize, 0usize);
    for chunk in text.tree().items() {
        let old_len = chunk.gnu_len();
        let uni = chunk.to_unibyte();
        let new_len = uni.gnu_len();
        while let Some(&p) = wanted.get(moved.len())
            && p < old_base + old_len
        {
            let local = p - old_base;
            let mapped = if chunk.kind == ChunkKind::RawMultibyte {
                chunk.raw_multibyte_pos(local).0
            } else {
                local
            };
            moved.push(new_base + mapped);
        }
        old_base += old_len;
        new_base += new_len;
        chunks.push(uni);
    }
    for &p in &wanted[moved.len()..] {
        moved.push(new_base + (p - old_base));
    }
    (Text::from_tree(Tree::from_items(chunks), false), moved)
}

/// Unibyte -> multibyte decoded (`t`): skips all-ASCII chunks, decodes raw runs.
fn recode_decode(text: &Text, wanted: &[usize]) -> Result<(Text, Vec<usize>), Unheld> {
    let mut map = Mapper {
        wanted,
        out: Vec::with_capacity(wanted.len()),
        old: 0,
        new: 0,
    };
    let mut out = Vec::with_capacity(text.tree().count());
    let mut pending: Vec<&Chunk> = Vec::new();
    let mut chars = 0usize;
    for chunk in text.tree().items() {
        if chunk.kind == ChunkKind::Utf8 {
            flush_raw_run(&mut pending, &mut chars, &mut map, &mut out)?;
            map.skip(chunk.gnu_len());
            chars += chunk.chars;
            out.push(chunk.clone());
        } else {
            pending.push(chunk);
        }
    }
    flush_raw_run(&mut pending, &mut chars, &mut map, &mut out)?;
    Ok((Text::from_tree(Tree::from_items(out), true), map.finish()))
}

fn flush_raw_run(
    pending: &mut Vec<&Chunk>,
    chars: &mut usize,
    map: &mut Mapper,
    out: &mut Vec<Chunk>,
) -> Result<(), Unheld> {
    if pending.is_empty() {
        return Ok(());
    }
    let contiguous = pending.windows(2).all(|w| {
        w[0].buf.ptr_eq(&w[1].buf) && w[0].end == w[1].start
    });
    if contiguous {
        let buf = pending[0].buf.clone();
        let base = pending[0].start;
        let end = pending[pending.len() - 1].end;
        pending.clear();
        decode_slice(&buf, base, end - base, chars, map, out)
    } else {
        let total: usize = pending.iter().map(|c| c.raw_len()).sum();
        let mut bytes = Vec::with_capacity(total);
        for c in pending.drain(..) {
            bytes.extend_from_slice(c.raw_slice());
        }
        let buf = SharedBuf::from_vec(bytes);
        decode_slice(&buf, 0, total, chars, map, out)
    }
}

fn flush_decoded(
    buf: &SharedBuf,
    kind: ChunkKind,
    start: usize,
    end: usize,
    out: &mut Vec<Chunk>,
) {
    if start >= end {
        return;
    }
    let chunk = match kind {
        ChunkKind::Utf8 => Chunk::new_utf8(buf.clone(), start, end),
        ChunkKind::RawMultibyte => Chunk::new_raw(buf.clone(), start, end, true),
        ChunkKind::Verbatim => Chunk::new_verbatim(buf.clone(), start, end),
        ChunkKind::RawUnibyte => Chunk::new_raw(buf.clone(), start, end, false),
    };
    out.push(chunk);
}

fn decode_slice(
    buf: &SharedBuf,
    base: usize,
    len: usize,
    chars: &mut usize,
    map: &mut Mapper,
    out: &mut Vec<Chunk>,
) -> Result<(), Unheld> {
    let slice = &buf.as_bytes()[base..base + len];
    let (mut i, mut run_kind, mut run_start) = (0usize, None, 0usize);
    while i < len {
        let sl = internal::sequence_len(&slice[i..]);
        if sl == 5 {
            let code = internal::decode(&slice[i..]).map_or(0, |(c, _)| c);
            return Err(Unheld::FiveByte { code, chars: *chars });
        }
        let (kind, old_w, new_w) = if sl >= 1 {
            let k = if sl == 1
                || internal::decode(&slice[i..]).is_some_and(|(c, _)| char::from_u32(c).is_some())
            {
                ChunkKind::Utf8
            } else {
                ChunkKind::Verbatim
            };
            (k, sl, sl)
        } else {
            (ChunkKind::RawMultibyte, 1, 2)
        };
        if run_kind.is_some_and(|k| k != kind || i - run_start >= CHUNK_BYTES) {
            if let Some(k) = run_kind {
                flush_decoded(buf, k, base + run_start, base + i, out);
            }
            (run_kind, run_start) = (Some(kind), i);
        } else if run_kind.is_none() {
            (run_kind, run_start) = (Some(kind), i);
        }
        map.unit(old_w, new_w);
        i += old_w;
        *chars += 1;
    }
    if let Some(k) = run_kind {
        flush_decoded(buf, k, base + run_start, base + len, out);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use crate::buffer::{Buffer, Error, MAX_LEN, TEST_MAX_LEN};
    use crate::ops::Op;
    use crate::props::tests::V;
    use crate::recode::Recode;
    use crate::text::Piece;

    #[test]
    fn a_recode_past_the_limit_is_refused_and_changes_nothing() {
        TEST_MAX_LEN.with(|l| l.set(12));
        let mut b: Buffer<V> = Buffer::new(&Piece::octets(&[0xFF; 8]), false);
        let mut place = b.whole();
        let refused = b.apply(Op::SetMultibyte(Recode::Raw), &mut place).err();
        TEST_MAX_LEN.with(|l| l.set(MAX_LEN));
        assert_eq!(refused, Some(Error::TooLong(16)));
        assert!(!b.text().is_multibyte());
        assert_eq!(
            (b.text().len_bytes(), b.version(), place),
            (8, 0, b.whole())
        );
    }
}
