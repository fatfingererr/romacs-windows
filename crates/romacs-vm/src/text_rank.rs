//! A rank index over a short UTF-8 text (a cached rope chunk): which
//! bytes start a character, 64 bytes a word, with the characters before
//! each word, so a byte offset's character and a character's byte are
//! found in constant time rather than by scanning (Zed's chunk bitmaps).

/// The character starts of a text, a word for each 64 bytes.
#[derive(Clone, Default, romacs_snapshot::Snapshot)]
pub(super) struct CharRank {
    /// Bit i of word w set when byte 64w+i starts a character.
    starts: Vec<u64>,
    /// The characters before word w.
    before: Vec<u32>,
    /// The text's bytes and characters.
    len: usize,
    chars: usize,
}

impl CharRank {
    /// Index TEXT, in place of what was indexed; its character count.
    pub(super) fn build(&mut self, text: &[u8]) -> usize {
        self.starts.clear();
        self.before.clear();
        let mut chars = 0usize;
        for block in text.chunks(64) {
            let mut word = 0u64;
            for (i, &b) in block.iter().enumerate() {
                word |= u64::from(b & 0xC0 != 0x80) << i;
            }
            self.starts.push(word);
            self.before.push(chars as u32);
            chars += word.count_ones() as usize;
        }
        self.len = text.len();
        self.chars = chars;
        chars
    }

    /// The character at byte B, a character boundary at most the length.
    #[inline]
    pub(super) fn char_of_byte(&self, b: usize) -> usize {
        if b >= self.len {
            return self.chars;
        }
        let (w, i) = (b / 64, b % 64);
        self.before[w] as usize + ones(self.starts[w] & ((1u64 << i) - 1)) as usize
    }

    /// The byte of character C, the length for C at or past the end.
    #[inline]
    pub(super) fn byte_of_char(&self, c: usize) -> usize {
        if c >= self.chars {
            return self.len;
        }
        // The last word with at most C characters before it holds C.
        let w = self.before.partition_point(|&n| n as usize <= c) - 1;
        w * 64 + select(self.starts[w], (c - self.before[w] as usize) as u32) as usize
    }
}

const ONES: u64 = 0x0101_0101_0101_0101;

/// Each byte of V's count of set bits. Builds for baseline x86-64 have no
/// popcnt instruction, and `count_ones` there is a call-sized sequence.
#[inline(always)]
fn byte_counts(v: u64) -> u64 {
    let s = v - ((v >> 1) & 0x5555_5555_5555_5555);
    let s = (s & 0x3333_3333_3333_3333) + ((s >> 2) & 0x3333_3333_3333_3333);
    (s + (s >> 4)) & 0x0F0F_0F0F_0F0F_0F0F
}

/// V's set bits.
#[inline(always)]
fn ones(v: u64) -> u32 {
    (byte_counts(v).wrapping_mul(ONES) >> 56) as u32
}

/// The bit index of V's Nth set bit (from 0); V has more than N. Broadword
/// (Vigna): each byte's running count, compared with N at once, names the
/// byte; at most seven steps find the bit within it.
#[inline]
fn select(v: u64, n: u32) -> u32 {
    const HIGH: u64 = 0x8080_8080_8080_8080;
    // Byte i: the set bits of bytes 0..=i, at most 64, so no borrow below.
    let running = byte_counts(v).wrapping_mul(ONES);
    // High bit of byte i set when that count is at most N: the bytes before N's.
    let below = (((u64::from(n) * ONES) | HIGH) - running) & HIGH;
    let shift = (((below >> 7).wrapping_mul(ONES) >> 56) * 8) as u32;
    let before = ((running << 8) >> shift) as u32 & 0xff;
    let mut byte = (v >> shift) as u32 & 0xff;
    for _ in before..n {
        byte &= byte - 1;
    }
    shift + byte.trailing_zeros()
}

#[cfg(test)]
mod tests {
    use super::{CharRank, select};

    /// Select names each set bit of words dense and sparse.
    #[test]
    fn select_names_every_set_bit() {
        let mut seed = 0x2545_f491_4f6c_dd1du64;
        for round in 0..4000 {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            let v = match round % 4 { 0 => seed, 1 => seed & seed.rotate_left(17), 2 => !0, _ => seed | 1 << 63 };
            let bits: Vec<u32> = (0..64).filter(|i| v >> i & 1 == 1).collect();
            for (n, &bit) in bits.iter().enumerate() {
                assert_eq!(select(v, n as u32), bit, "{v:#x} bit {n}");
            }
        }
    }

    /// Every offset of texts of 1 to 4-byte characters, raw-byte
    /// placeholders among them, across word edges: the index answers as
    /// a scan does.
    #[test]
    fn the_index_answers_as_a_scan() {
        let pieces = ["a", "é", "Ж", "🙂", "\u{f0080}", "\n", "€"];
        let mut seed = 0x9e37_79b9_7f4a_7c15u64;
        let mut rank = CharRank::default();
        for len in [0, 1, 7, 63, 64, 65, 200, 700, 1100] {
            let mut text = String::new();
            while text.chars().count() < len {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                text.push_str(pieces.get((seed % 7) as usize).copied().unwrap_or("a"));
            }
            let chars = rank.build(text.as_bytes());
            assert_eq!(chars, text.chars().count());
            let mut c = 0;
            for (b, _) in text.char_indices().chain(std::iter::once((text.len(), ' '))) {
                assert_eq!(rank.char_of_byte(b), c, "{len}: byte {b}");
                assert_eq!(rank.byte_of_char(c), b, "{len}: char {c}");
                c += 1;
            }
        }
    }
}
