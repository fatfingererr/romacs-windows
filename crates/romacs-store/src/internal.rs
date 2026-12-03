//! GNU's internal text form and the rope's UTF-8.
//!
//! GNU's buffers hold characters no Unicode scalar stands for. Each is kept
//! in the rope as a placeholder: the scalar whose UTF-8 is GNU's internal
//! form of it with another lead byte, of the same width, so every byte
//! position equals GNU's (as `crates/romacs-vm/src/text.rs` does today):
//!
//! | GNU character | internal form | placeholder |
//! |---|---|---|
//! | raw byte #x3FFF80..#x3FFFFF | C0/C1 xx | U+0080..U+00FF (lead + 2) |
//! | lone surrogate #xD800..#xDFFF | ED A0..BF xx | U+E800..U+EFFF (lead + 1) |
//! | #x110000..#x1FFFFF | F4 90.. to F7 BF.. | U+10000..U+FFFFF (lead - 4) |
//!
//! Those scalars are also real characters, so the text keeps where its
//! placeholders are (`Text`'s raw runs); the lead byte says which kind a
//! listed one is. GNU's five-byte codes (#x200000..#x3FFF7F) have no
//! placeholder of their width and are refused.

use std::borrow::Cow;

/// GNU's code for raw byte B is `BYTE8_OFFSET + B` (B in #x80..#xFF).
pub const BYTE8_OFFSET: u32 = 0x3F_FF00;

/// Text a buffer cannot hold.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Unheld {
    /// GNU's five-byte CODE, after CHARS characters of the text.
    FiveByte { code: u32, chars: usize },
    /// Bytes that are not GNU's internal form.
    Malformed,
}

fn continuation(bytes: &[u8], n: usize) -> Option<u32> {
    let tail = bytes.get(1..n)?;
    tail.iter().try_fold(0u32, |acc, &b| {
        (b & 0xC0 == 0x80).then_some((acc << 6) | u32::from(b & 0x3F))
    })
}

/// The character at the start of internal BYTES and its width.
#[must_use]
pub fn decode(bytes: &[u8]) -> Option<(u32, usize)> {
    let lead = *bytes.first()?;
    let (width, bits) = match lead {
        0..0x80 => return Some((u32::from(lead), 1)),
        0xC0 | 0xC1 => {
            let tail = continuation(bytes, 2)?;
            return Some((BYTE8_OFFSET + 0x80 + ((u32::from(lead) & 1) << 6) + tail, 2));
        }
        0xC2..0xE0 => (2, u32::from(lead & 0x1F)),
        0xE0..0xF0 => (3, u32::from(lead & 0x0F)),
        0xF0..0xF8 => (4, u32::from(lead & 0x07)),
        0xF8 => (5, 0),
        _ => return None,
    };
    let tail = continuation(bytes, width)?;
    let shift = 6 * (u32::try_from(width).ok()? - 1);
    Some(((bits << shift) | tail, width))
}

/// The width of the character whose internal form starts BYTES, as GNU's
/// `multibyte_length` checks it without raw-byte heads (C0, C1): 0 when
/// BYTES start none. What `set-buffer-multibyte` t reads as one character.
#[must_use]
pub fn sequence_len(bytes: &[u8]) -> usize {
    let cont = |n: usize| {
        bytes
            .get(1..n)
            .is_some_and(|t| t.iter().all(|b| b & 0xC0 == 0x80))
    };
    let second = bytes.get(1).copied().unwrap_or(0);
    match bytes.first().copied() {
        Some(0..0x80) => 1,
        Some(0xC2..0xE0) if cont(2) => 2,
        Some(lead @ 0xE0..0xF0) if (lead > 0xE0 || second >= 0xA0) && cont(3) => 3,
        Some(lead @ 0xF0..0xF8) if (lead > 0xF0 || second >= 0x90) && cont(4) => 4,
        Some(0xF8) if second >= 0x88 && cont(5) => {
            let code = decode(bytes).map_or(u32::MAX, |(code, _)| code);
            if code <= 0x3F_FF7F { 5 } else { 0 }
        }
        _ => 0,
    }
}

/// The lead byte of the placeholder for a character whose internal form
/// starts with LEAD.
fn placeholder_lead(lead: u8) -> u8 {
    match lead {
        0xC0 | 0xC1 => lead + 2,
        0xED => 0xEE,
        _ => lead - 4,
    }
}

/// The internal lead byte of the character a placeholder whose UTF-8
/// starts with LEAD stands for.
#[must_use]
pub fn internal_lead(lead: u8) -> u8 {
    match lead {
        0xC2 | 0xC3 => lead - 2,
        0xEE => 0xED,
        _ => lead + 4,
    }
}

/// The GNU character code a listed placeholder CH stands for.
#[must_use]
pub fn placeholder_code(ch: char) -> u32 {
    match u32::from(ch) {
        code @ 0x80..=0xFF => code + BYTE8_OFFSET,
        code @ 0xE800..=0xEFFF => code - 0x1000,
        code => code + 0x10_0000,
    }
}

/// Internal BYTES as rope text, with the byte offsets of its placeholders.
///
/// # Errors
/// `Unheld` for a five-byte character or bytes that are not internal form.
pub fn to_rope(bytes: &[u8]) -> Result<(Cow<'_, str>, Vec<usize>), Unheld> {
    if let Ok(s) = std::str::from_utf8(bytes) {
        return Ok((Cow::Borrowed(s), Vec::new()));
    }
    let mut text = Vec::with_capacity(bytes.len());
    let mut raw = Vec::new();
    let (mut rest, mut chars) = (bytes, 0);
    while !rest.is_empty() {
        let (code, width) = decode(rest).ok_or(Unheld::Malformed)?;
        if char::from_u32(code).is_some() {
            text.extend_from_slice(&rest[..width]);
        } else if code > 0x3F_FF7F || code <= 0x1F_FFFF {
            raw.push(text.len());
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

/// Unibyte OCTETS as rope text: each byte above 127 is a raw byte.
#[must_use]
pub fn octets_to_rope(octets: &[u8]) -> (String, Vec<usize>) {
    let mut text = String::with_capacity(octets.len());
    let mut raw = Vec::new();
    for &b in octets {
        if b < 0x80 {
            text.push(char::from(b));
        } else {
            raw.push(text.len());
            text.push(char::from(b));
        }
    }
    (text, raw)
}

/// Rope text S, whose placeholders start at RAW (offsets in S), in GNU's
/// internal form.
#[must_use]
pub fn to_internal<'a>(s: &'a str, raw: &[usize]) -> Cow<'a, [u8]> {
    if raw.is_empty() {
        return Cow::Borrowed(s.as_bytes());
    }
    let mut out = s.as_bytes().to_vec();
    for &at in raw {
        out[at] = internal_lead(out[at]);
    }
    Cow::Owned(out)
}

/// GNU's internal form of character CODE, or None past #x3FFFFF.
#[must_use]
pub fn encode(code: u32) -> Option<Vec<u8>> {
    if let Some(c) = char::from_u32(code) {
        return Some(c.to_string().into_bytes());
    }
    let byte = |shift: u32| u8::try_from(0x80 | ((code >> shift) & 0x3F)).ok();
    match code {
        0x3F_FF80..=0x3F_FFFF => {
            let b = code - BYTE8_OFFSET;
            Some(vec![0xC0 | u8::try_from((b >> 6) & 1).ok()?, byte(0)?])
        }
        0xD800..=0xDFFF => Some(vec![0xED, byte(6)?, byte(0)?]),
        0x11_0000..=0x1F_FFFF => Some(vec![
            0xF0 | u8::try_from(code >> 18).ok()?,
            byte(12)?,
            byte(6)?,
            byte(0)?,
        ]),
        0x20_0000..=0x3F_FF7F => Some(vec![0xF8, byte(18)?, byte(12)?, byte(6)?, byte(0)?]),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_kind_round_trips_with_gnu_widths() {
        for code in [
            0x41, 0xE9, 0x3042, 0x1F600, 0x3F_FF80, 0x3F_FFFF, 0xD800, 0x11_0000, 0x1F_FFFF,
        ] {
            let internal = encode(code).expect("encodable");
            assert_eq!(decode(&internal), Some((code, internal.len())), "{code:x}");
            let (rope, raw) = to_rope(&internal).expect("held");
            assert_eq!(rope.len(), internal.len(), "same width for {code:x}");
            assert_eq!(to_internal(&rope, &raw).as_ref(), internal.as_slice());
            if !raw.is_empty() {
                let ch = rope.chars().next().expect("a char");
                assert_eq!(placeholder_code(ch), code);
            }
        }
    }

    #[test]
    fn five_byte_codes_are_refused() {
        let internal = encode(0x20_0000).expect("encodable");
        assert_eq!(
            to_rope(&internal).err(),
            Some(Unheld::FiveByte {
                code: 0x20_0000,
                chars: 0
            })
        );
        assert_eq!(to_rope(&[0xFF]).err(), Some(Unheld::Malformed));
    }

    #[test]
    fn sequences_are_read_as_gnu_reads_them() {
        let cases: [(&[u8], usize); 12] = [
            (b"a", 1),
            (b"\xc3\xa9", 2),
            (b"\xc0\x80", 0),
            (b"\xc3", 0),
            (b"\xe0\x80\x80", 0),
            (b"\xe0\xa0\x80", 3),
            (b"\xed\xa0\x80", 3),
            (b"\xf0\x80\x80\x80", 0),
            (b"\xf7\xbf\xbf\xbf", 4),
            (b"\xf8\x88\x80\x80\x80", 5),
            (b"\xf8\x8f\xbf\xbe\x80", 0),
            (b"\xf8\x87\xbf\xbf\xbf", 0),
        ];
        for (bytes, len) in cases {
            assert_eq!(sequence_len(bytes), len, "{bytes:x?}");
        }
    }

    #[test]
    fn octets_become_raw_bytes() {
        let (rope, raw) = octets_to_rope(b"a\x80\xff");
        assert_eq!(raw, vec![1, 3]);
        assert_eq!(
            placeholder_code(rope.chars().nth(2).expect("a char")),
            0x3F_FFFF
        );
    }
}
