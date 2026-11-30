//! Token reads borrow the input only until the next Lisp allocation.
use super::plain_len;
use crate::Value;

type Read<T> = Result<T, &'static str>;

pub(super) enum Number {
    Fixnum(Value),
    Integer(num_bigint::BigInt),
    Float(f64),
}

pub(super) struct Cursor<'a> {
    pub(super) input: &'a [u8],
    pub(super) at: usize,
}

impl Cursor<'_> {
    /// json_input_get: end of input signals json-end-of-file.
    pub(super) fn get(&mut self) -> Read<u8> {
        let Some(&c) = self.input.get(self.at) else {
            return Err("json-end-of-file");
        };
        self.at += 1;
        Ok(c)
    }
    pub(super) fn get_if_possible(&mut self) -> Option<u8> {
        let c = *self.input.get(self.at)?;
        self.at += 1;
        Some(c)
    }
    pub(super) fn skip_whitespace(&mut self) -> Read<u8> {
        loop {
            let c = self.get()?;
            if !matches!(c, b' ' | b'\t' | b'\r' | b'\n') {
                return Ok(c);
            }
        }
    }
    pub(super) fn skip_whitespace_if_possible(&mut self) -> Option<u8> {
        loop {
            let c = self.get_if_possible()?;
            if !matches!(c, b' ' | b'\t' | b'\r' | b'\n') {
                return Some(c);
            }
        }
    }
    /// json_parse_unicode: the CCCC of 쳌.
    fn unicode(&mut self) -> Read<u32> {
        let mut v = 0;
        for _ in 0..4 {
            let digit = (self.get()? as char).to_digit(16);
            v = v << 4 | digit.ok_or_else(|| "json-escape-sequence-error")?;
        }
        Ok(v)
    }
    /// json_parse_string, after the opening quote: the UTF-8 contents.
    pub(super) fn string(&mut self) -> Read<Vec<u8>> {
        let mut out = Vec::new();
        // NOPOLL: one string's bytes, each copied once.
        loop {
            let end = self.at + plain_len(&self.input[self.at..]);
            out.extend_from_slice(&self.input[self.at..end]);
            self.at = end;
            let c = self.get()?;
            if c == b'"' {
                return Ok(out);
            }
            if c & 0x80 != 0 {
                self.utf8(c, &mut out)?;
            } else if c == b'\\' {
                self.escape(&mut out)?;
            } else {
                return Err("json-parse-error");
            }
        }
    }

    fn utf8(&mut self, c: u8, out: &mut Vec<u8>) -> Read<()> {
        // Strict UTF-8, whether the input is unibyte or multibyte.
        out.push(c);
        let c1 = self.get()?;
        if c1 & 0xc0 != 0x80 {
            return Err("json-utf8-decode-error");
        }
        out.push(c1);
        match c {
            ..=0xc1 => return Err("json-utf8-decode-error"),
            ..=0xdf => {}
            ..=0xef => {
                let c2 = self.get()?;
                if c2 & 0xc0 != 0x80 {
                    return Err("json-utf8-decode-error");
                }
                let v = (u32::from(c & 0x0f) << 12)
                    + (u32::from(c1 & 0x3f) << 6)
                    + u32::from(c2 & 0x3f);
                if v < 0x800 || (0xd800..=0xdfff).contains(&v) {
                    return Err("json-utf8-decode-error");
                }
                out.push(c2);
            }
            ..=0xf7 => {
                let (c2, c3) = (self.get()?, self.get()?);
                if c2 & 0xc0 != 0x80 || c3 & 0xc0 != 0x80 {
                    return Err("json-utf8-decode-error");
                }
                let v = (u32::from(c & 0x07) << 18)
                    + (u32::from(c1 & 0x3f) << 12)
                    + (u32::from(c2 & 0x3f) << 6)
                    + u32::from(c3 & 0x3f);
                if !(0x10000..=0x10ffff).contains(&v) {
                    return Err("json-utf8-decode-error");
                }
                out.extend_from_slice(&[c2, c3]);
            }
            _ => return Err("json-utf8-decode-error"),
        }
        Ok(())
    }

    fn escape(&mut self, out: &mut Vec<u8>) -> Read<()> {
        let escaped = match self.get()? {
            c @ (b'"' | b'\\' | b'/') => c,
            b'b' => 0x08,
            b'f' => 0x0c,
            b'n' => b'\n',
            b'r' => b'\r',
            b't' => b'\t',
            b'u' => {
                let mut num = self.unicode()?;
                if (0xd800..0xdc00).contains(&num) {
                    if self.get()? != b'\\' || self.get()? != b'u' {
                        return Err("json-invalid-surrogate-error");
                    }
                    let low = self.unicode()?;
                    if !(0xdc00..0xe000).contains(&low) {
                        return Err("json-invalid-surrogate-error");
                    }
                    num = 0x10000 + ((num - 0xd800) << 10 | (low - 0xdc00));
                } else if (0xdc00..0xe000).contains(&num) {
                    return Err("json-invalid-surrogate-error");
                }
                let mut encoded = [0; 4];
                out.extend_from_slice(
                    char::from_u32(num)
                        .expect("scalar value")
                        .encode_utf8(&mut encoded)
                        .as_bytes(),
                );
                return Ok(());
            }
            _ => return Err("json-escape-sequence-error"),
        };
        out.push(escaped);
        Ok(())
    }

    fn peek(&self) -> Option<u8> {
        self.input.get(self.at).copied()
    }

    fn digits(&mut self) {
        while self.peek().is_some_and(|c| c.is_ascii_digit()) {
            self.at += 1;
        }
    }

    fn fraction(&mut self) -> Read<bool> {
        if self.peek() != Some(b'.') {
            return Ok(false);
        }
        self.at += 1;
        if !self.get()?.is_ascii_digit() {
            return Err("json-parse-error");
        }
        self.digits();
        Ok(true)
    }

    fn exponent(&mut self) -> Read<bool> {
        if !matches!(self.peek(), Some(b'e' | b'E')) {
            return Ok(false);
        }
        self.at += 1;
        if matches!(self.peek(), Some(b'+' | b'-')) {
            self.at += 1;
        }
        if !self.get()?.is_ascii_digit() {
            return Err("json-parse-error");
        }
        self.digits();
        Ok(true)
    }

    pub(super) fn number(&mut self, first: u8) -> Read<Number> {
        let start = self.at - 1;
        let negative = first == b'-';
        let digit = if negative { self.get()? } else { first };
        if !digit.is_ascii_digit() {
            return Err("json-parse-error");
        }
        let mut magnitude = Some(u64::from(digit - b'0'));
        if digit != b'0' {
            while let Some(c @ b'0'..=b'9') = self.peek() {
                self.at += 1;
                magnitude =
                    magnitude.and_then(|n| n.checked_mul(10)?.checked_add(u64::from(c - b'0')));
            }
        }
        let fraction = self.fraction()?;
        let exponent = self.exponent()?;
        let text = &self.input[start..self.at];
        if fraction || exponent {
            return float(text);
        }
        let fixnum = magnitude
            .and_then(|n| i64::try_from(n).ok())
            .and_then(|n| Value::fixnum(if negative { -n } else { n }));
        if let Some(value) = fixnum {
            return Ok(Number::Fixnum(value));
        }
        num_bigint::BigInt::parse_bytes(text, 10)
            .map(Number::Integer)
            .ok_or("json-parse-error")
    }
}

fn float(text: &[u8]) -> Read<Number> {
    let value: f64 = std::str::from_utf8(text)
        .ok()
        .and_then(|s| s.parse().ok())
        .ok_or("json-parse-error")?;
    if value.is_infinite() {
        return Err("json-number-out-of-range-error");
    }
    Ok(Number::Float(value))
}
