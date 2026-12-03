//! `set-buffer-multibyte`: a text read again under the other flag, and
//! where each of its positions goes (buffer.c's `Fset_buffer_multibyte`).
//!
//! To unibyte, each character becomes the bytes of its internal form, a
//! raw byte its one byte. To multibyte, each byte above 127 becomes a raw
//! byte, unless (flag t) it starts a character's internal form, which
//! becomes that character. A position inside a character the change joins
//! goes to its end, as GNU's `advance_to_char_boundary`. A unibyte text
//! holds characters below 256 (the VM converts what it inserts, as GNU).

use crate::internal::{self, Unheld};
use crate::text::{Piece, Text};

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
    let mut map = Mapper {
        wanted,
        out: Vec::with_capacity(wanted.len()),
        old: 0,
        new: 0,
    };
    let new = match how {
        Recode::Unibyte => Text::new(&Piece::octets(&octets_of(text, &mut map)), false),
        Recode::Decode => Text::new(&decode(&unibyte_octets(text), &mut map)?, true),
        Recode::Raw => {
            map.unit(text.len_bytes(), text.len_bytes());
            let mut same = text.clone();
            same.set_multibyte(true);
            same
        }
    };
    Ok((new, map.finish()))
}

/// Multibyte TEXT's internal form as octets, each character mapped.
fn octets_of(text: &Text, map: &mut Mapper) -> Vec<u8> {
    let mut raw = text.raw_in(0..text.len_bytes()).into_iter().peekable();
    let mut out = Vec::with_capacity(text.len_bytes());
    let mut buf = [0_u8; 4];
    for ch in text.chars() {
        let (at, width, code) = (map.old, ch.len_utf8(), u32::from(ch));
        let listed = raw.next_if_eq(&at).is_some();
        if code < 0x80 || (listed && code <= 0xFF) {
            out.push(u8::try_from(code).unwrap_or_default());
            map.unit(width, width);
            continue;
        }
        let bytes = ch.encode_utf8(&mut buf).as_bytes();
        out.extend_from_slice(bytes);
        if listed {
            let last = out.len() - width;
            out[last] = internal::internal_lead(out[last]);
        }
        map.unit(width, 2 * width);
    }
    out
}

/// Unibyte TEXT's bytes.
fn unibyte_octets(text: &Text) -> Vec<u8> {
    text.chars()
        .map(|ch| u8::try_from(u32::from(ch) & 0xFF).unwrap_or_default())
        .collect()
}

/// OCTETS read as multibyte text (flag t), each byte mapped: a unibyte
/// byte above 127 is two bytes of the rope.
fn decode(octets: &[u8], map: &mut Mapper) -> Result<Piece, Unheld> {
    let mut out = Vec::with_capacity(octets.len() + octets.len() / 4);
    let (mut i, mut chars) = (0, 0);
    while let Some(&b) = octets.get(i) {
        let len = match b {
            0xC0 | 0xC1 => 0,
            _ => internal::sequence_len(&octets[i..]),
        };
        if len == 5 {
            let code = internal::decode(&octets[i..]).map_or(0, |(code, _)| code);
            return Err(Unheld::FiveByte { code, chars });
        }
        if len >= 2 {
            out.extend_from_slice(&octets[i..i + len]);
            map.unit(2 * len, len);
        } else if b < 0x80 {
            out.push(b);
            map.unit(1, 1);
        } else {
            out.extend_from_slice(&[0xC0 | (b >> 6 & 1), 0x80 | (b & 0x3F)]);
            map.unit(2, 2);
        }
        i += len.max(1);
        chars += 1;
    }
    Piece::internal(&out)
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
        let mut b: Buffer<V> = Buffer::new(&Piece::plain("éééé"), true);
        let mut place = b.whole();
        let refused = b.apply(Op::SetMultibyte(Recode::Unibyte), &mut place).err();
        TEST_MAX_LEN.with(|l| l.set(MAX_LEN));
        assert_eq!(refused, Some(Error::TooLong(16)));
        assert!(b.text().is_multibyte());
        assert_eq!(
            (b.text().len_bytes(), b.version(), place),
            (8, 0, b.whole())
        );
    }
}
