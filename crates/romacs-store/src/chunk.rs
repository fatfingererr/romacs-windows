//! Immutable shared text chunks and their SIMD-friendly metric scans.
//!
//! Each chunk slices an immutable `Arc`-backed allocation (`String` or
//! `Vec<u8>`, transferred with zero copy) and caches its character, newline
//! and high-byte counts so tree aggregates and `set-buffer-multibyte`
//! stay fast without rescanning bytes.

use crate::internal::{self, BYTE8_OFFSET, Unheld};
use crate::tree::{Item, Summary};
use std::ops::Range;
use std::sync::Arc;

/// Target raw-byte size when cutting an inserted buffer into chunks.
pub(crate) const CHUNK_BYTES: usize = 32 * 1024;

/// Maximum combined raw bytes for coalescing adjacent small typed chunks.
pub(crate) const SMALL_MERGE: usize = 512;

/// Immutable shared byte backing: owns a `String` or `Vec<u8>` with zero copy.
#[derive(Clone)]
pub(crate) enum SharedBuf {
    Str(Arc<String>),
    Bytes(Arc<Vec<u8>>),
}

impl SharedBuf {
    pub(crate) fn from_string(s: String) -> Self {
        Self::Str(Arc::new(s))
    }

    pub(crate) fn from_vec(v: Vec<u8>) -> Self {
        Self::Bytes(Arc::new(v))
    }

    pub(crate) fn as_bytes(&self) -> &[u8] {
        match self {
            Self::Str(s) => s.as_bytes(),
            Self::Bytes(v) => v.as_slice(),
        }
    }

    pub(crate) fn ptr_eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Str(a), Self::Str(b)) => Arc::ptr_eq(a, b),
            (Self::Bytes(a), Self::Bytes(b)) => Arc::ptr_eq(a, b),
            _ => false,
        }
    }

    fn as_str_range(&self, range: Range<usize>) -> Option<&str> {
        match self {
            Self::Str(s) => s.get(range),
            Self::Bytes(v) => simdutf8::basic::from_utf8(v.get(range)?).ok(),
        }
    }
}

/// A borrowed slice of a text's bytes, tagged by its kind.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Slice<'a> {
    /// Valid UTF-8 (equal to GNU's internal bytes).
    Utf8(&'a str),
    /// Raw bytes: width 1 (code `b`) in a unibyte buffer; in a multibyte
    /// buffer `< 0x80` has width 1 and `>= 0x80` has width 2 (`0x3FFF00 + b`).
    Raw(&'a [u8]),
    /// Verbatim GNU internal multibyte bytes for non-Unicode characters
    /// (lone surrogates `#xD800..=#xDFFF` or `#x110000..=#x1FFFFF`).
    Verbatim(&'a [u8]),
}

impl<'a> Slice<'a> {
    /// Borrow as `&str` when this slice is `Utf8`.
    #[must_use]
    pub fn as_str(&self) -> Option<&'a str> {
        match self {
            Self::Utf8(s) => Some(s),
            Self::Raw(_) | Self::Verbatim(_) => None,
        }
    }

    /// Underlying raw bytes of the slice.
    #[must_use]
    pub fn as_bytes(&self) -> &'a [u8] {
        match self {
            Self::Utf8(s) => s.as_bytes(),
            Self::Raw(b) | Self::Verbatim(b) => b,
        }
    }

    /// Whether the slice has no bytes.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.as_bytes().is_empty()
    }
}

/// The storage kind of a [`Chunk`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ChunkKind {
    Utf8,
    RawUnibyte,
    RawMultibyte,
    Verbatim,
}

/// Monoidal aggregate cached on each treap node of a [`crate::Text`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct TextSummary {
    pub(crate) bytes: usize,
    pub(crate) chars: usize,
    pub(crate) newlines: usize,
    pub(crate) non_ascii: bool,
    pub(crate) has_raw: bool,
}

impl Summary for TextSummary {
    fn add(self, other: Self) -> Self {
        Self {
            bytes: self.bytes + other.bytes,
            chars: self.chars + other.chars,
            newlines: self.newlines + other.newlines,
            non_ascii: self.non_ascii || other.non_ascii,
            has_raw: self.has_raw || other.has_raw,
        }
    }

    fn len(self) -> usize {
        self.bytes
    }
}

/// One non-empty slice of a shared byte allocation, with cached metrics.
#[derive(Clone)]
pub(crate) struct Chunk {
    pub(crate) buf: SharedBuf,
    pub(crate) start: usize,
    pub(crate) end: usize,
    pub(crate) kind: ChunkKind,
    pub(crate) chars: usize,
    pub(crate) newlines: usize,
    pub(crate) high_bytes: usize,
}

#[inline]
fn count_with_nl(bytes: &[u8], pred: impl Fn(u8) -> bool) -> (usize, usize) {
    let (mut hit, mut nl) = (0usize, 0usize);
    let mut blocks = bytes.chunks_exact(240);
    for block in &mut blocks {
        let (mut h, mut n) = ([0u8; 16], [0u8; 16]);
        for lane in block.chunks_exact(16) {
            for i in 0..16 {
                h[i] += u8::from(pred(lane[i]));
                n[i] += u8::from(lane[i] == b'\n');
            }
        }
        hit += h.iter().map(|&x| usize::from(x)).sum::<usize>();
        nl += n.iter().map(|&x| usize::from(x)).sum::<usize>();
    }
    for &b in blocks.remainder() {
        hit += usize::from(pred(b));
        nl += usize::from(b == b'\n');
    }
    (hit, nl)
}

#[inline]
fn count_pred(bytes: &[u8], pred: impl Fn(u8) -> bool) -> usize {
    let mut hit = 0usize;
    let mut blocks = bytes.chunks_exact(240);
    for block in &mut blocks {
        let mut h = [0u8; 16];
        for lane in block.chunks_exact(16) {
            for i in 0..16 {
                h[i] += u8::from(pred(lane[i]));
            }
        }
        hit += h.iter().map(|&x| usize::from(x)).sum::<usize>();
    }
    for &b in blocks.remainder() {
        hit += usize::from(pred(b));
    }
    hit
}

pub(crate) fn count_raw_metrics(bytes: &[u8]) -> (usize, usize) {
    count_with_nl(bytes, |b| b.cast_signed() < 0)
}

pub(crate) fn count_utf8_metrics(bytes: &[u8]) -> (usize, usize) {
    let (cont, nl) = count_with_nl(bytes, |b| b.cast_signed() < -64);
    (bytes.len() - cont, nl)
}

pub(crate) fn count_high_bytes(bytes: &[u8]) -> usize {
    count_pred(bytes, |b| b.cast_signed() < 0)
}

pub(crate) fn count_utf8_chars(bytes: &[u8]) -> usize {
    bytes.len() - count_pred(bytes, |b| b.cast_signed() < -64)
}

fn boundary_cut(bytes: &[u8], limit: usize) -> usize {
    if bytes.len() <= limit {
        return bytes.len();
    }
    let mut cut = limit;
    while cut > 0 && (bytes[cut] & 0xC0) == 0x80 {
        cut -= 1;
    }
    if cut == 0 { limit } else { cut }
}

impl Chunk {
    pub(crate) fn new_utf8(buf: SharedBuf, start: usize, end: usize) -> Self {
        let (chars, newlines) = count_utf8_metrics(&buf.as_bytes()[start..end]);
        Self {
            buf,
            start,
            end,
            kind: ChunkKind::Utf8,
            chars,
            newlines,
            high_bytes: 0,
        }
    }

    pub(crate) fn new_raw(buf: SharedBuf, start: usize, end: usize, multibyte: bool) -> Self {
        let (high_bytes, newlines) = count_raw_metrics(&buf.as_bytes()[start..end]);
        let kind = if high_bytes == 0 {
            ChunkKind::Utf8
        } else if multibyte {
            ChunkKind::RawMultibyte
        } else {
            ChunkKind::RawUnibyte
        };
        Self {
            buf,
            start,
            end,
            kind,
            chars: end - start,
            newlines,
            high_bytes,
        }
    }

    pub(crate) fn new_verbatim(buf: SharedBuf, start: usize, end: usize) -> Self {
        let (chars, newlines) = count_utf8_metrics(&buf.as_bytes()[start..end]);
        Self {
            buf,
            start,
            end,
            kind: ChunkKind::Verbatim,
            chars,
            newlines,
            high_bytes: 0,
        }
    }

    pub(crate) fn raw_slice(&self) -> &[u8] {
        &self.buf.as_bytes()[self.start..self.end]
    }

    pub(crate) fn raw_len(&self) -> usize {
        self.end - self.start
    }

    pub(crate) fn gnu_len(&self) -> usize {
        match self.kind {
            ChunkKind::RawMultibyte => self.raw_len() + self.high_bytes,
            ChunkKind::Utf8 | ChunkKind::RawUnibyte | ChunkKind::Verbatim => self.raw_len(),
        }
    }

    pub(crate) fn is_ascii(&self) -> bool {
        !self.summary().non_ascii
    }

    pub(crate) fn with_raw_multibyte(&self, multibyte: bool) -> Self {
        let kind = match self.kind {
            ChunkKind::RawUnibyte if multibyte => ChunkKind::RawMultibyte,
            ChunkKind::RawMultibyte if !multibyte => ChunkKind::RawUnibyte,
            other => other,
        };
        Self {
            kind,
            ..self.clone()
        }
    }

    pub(crate) fn into_unibyte(&self) -> Self {
        match self.kind {
            ChunkKind::Utf8 if self.is_ascii() => self.clone(),
            ChunkKind::RawUnibyte => self.clone(),
            ChunkKind::RawMultibyte => Self {
                kind: ChunkKind::RawUnibyte,
                ..self.clone()
            },
            ChunkKind::Utf8 | ChunkKind::Verbatim => Self {
                buf: self.buf.clone(),
                start: self.start,
                end: self.end,
                kind: ChunkKind::RawUnibyte,
                chars: self.raw_len(),
                newlines: self.newlines,
                high_bytes: count_high_bytes(self.raw_slice()),
            },
        }
    }

    pub(crate) fn try_merge(a: &Self, b: &Self) -> Option<Self> {
        let total = a.raw_len() + b.raw_len();
        if a.kind != b.kind || total > SMALL_MERGE || a.kind == ChunkKind::Verbatim {
            return None;
        }
        let buf = if a.kind == ChunkKind::Utf8 {
            let mut s = String::with_capacity(total);
            s.push_str(a.buf.as_str_range(a.start..a.end)?);
            s.push_str(b.buf.as_str_range(b.start..b.end)?);
            SharedBuf::from_string(s)
        } else {
            let mut v = Vec::with_capacity(total);
            v.extend_from_slice(a.raw_slice());
            v.extend_from_slice(b.raw_slice());
            SharedBuf::from_vec(v)
        };
        Some(Self {
            buf,
            start: 0,
            end: total,
            kind: a.kind,
            chars: a.chars + b.chars,
            newlines: a.newlines + b.newlines,
            high_bytes: a.high_bytes + b.high_bytes,
        })
    }

    pub(crate) fn as_slice(&self) -> Slice<'_> {
        self.slice_gnu(0..self.gnu_len())
    }

    pub(crate) fn slice_gnu(&self, local: Range<usize>) -> Slice<'_> {
        let (lo, hi) = self.raw_range_of_gnu(local);
        let abs = self.start + lo..self.start + hi;
        match self.kind {
            ChunkKind::Utf8 => Slice::Utf8(self.buf.as_str_range(abs).unwrap_or("")),
            ChunkKind::RawUnibyte | ChunkKind::RawMultibyte => {
                Slice::Raw(&self.buf.as_bytes()[abs])
            }
            ChunkKind::Verbatim => Slice::Verbatim(&self.buf.as_bytes()[abs]),
        }
    }

    pub(crate) fn raw_range_of_gnu(&self, local: Range<usize>) -> (usize, usize) {
        let end = local.end.min(self.gnu_len());
        let start = local.start.min(end);
        match self.kind {
            ChunkKind::RawMultibyte => (
                self.raw_multibyte_pos(start).0,
                self.raw_multibyte_pos(end).0,
            ),
            ChunkKind::Utf8 | ChunkKind::RawUnibyte | ChunkKind::Verbatim => (start, end),
        }
    }

    pub(crate) fn raw_multibyte_pos(&self, local: usize) -> (usize, bool) {
        if local == 0 {
            return (0, true);
        }
        if local >= self.gnu_len() {
            return (self.raw_len(), local == self.gnu_len());
        }
        let mut gnu = 0usize;
        for (i, &b) in self.raw_slice().iter().enumerate() {
            if gnu == local {
                return (i, true);
            }
            let w = 1 + usize::from(b >= 0x80);
            if gnu + w > local {
                return (i, false);
            }
            gnu += w;
        }
        (self.raw_len(), gnu == local)
    }

    pub(crate) fn is_boundary(&self, local: usize) -> bool {
        if local == self.gnu_len() {
            return true;
        }
        if local > self.gnu_len() {
            return false;
        }
        match self.kind {
            ChunkKind::Utf8 | ChunkKind::Verbatim => (self.raw_slice()[local] & 0xC0) != 0x80,
            ChunkKind::RawUnibyte => true,
            ChunkKind::RawMultibyte => self.raw_multibyte_pos(local).1,
        }
    }

    pub(crate) fn is_newline_at(&self, local: usize) -> bool {
        if local >= self.gnu_len() {
            return false;
        }
        match self.kind {
            ChunkKind::RawMultibyte => {
                let (idx, is_b) = self.raw_multibyte_pos(local);
                is_b && self.raw_slice().get(idx) == Some(&b'\n')
            }
            _ => self.raw_slice().get(local) == Some(&b'\n'),
        }
    }

    pub(crate) fn char_of_byte(&self, local: usize) -> usize {
        let local = local.min(self.gnu_len());
        if local == self.gnu_len() {
            return self.chars;
        }
        match self.kind {
            ChunkKind::Utf8 | ChunkKind::Verbatim => {
                let mut idx = local;
                while idx > 0 && (self.raw_slice()[idx] & 0xC0) == 0x80 {
                    idx -= 1;
                }
                count_utf8_chars(&self.raw_slice()[..idx])
            }
            ChunkKind::RawUnibyte => local,
            ChunkKind::RawMultibyte => self.raw_multibyte_pos(local).0,
        }
    }

    pub(crate) fn byte_of_char(&self, c: usize) -> usize {
        if c == 0 {
            return 0;
        }
        if c >= self.chars {
            return self.gnu_len();
        }
        let bytes = self.raw_slice();
        match self.kind {
            ChunkKind::RawUnibyte => c,
            ChunkKind::RawMultibyte => c + count_high_bytes(&bytes[..c]),
            ChunkKind::Utf8 if self.is_ascii() => c,
            ChunkKind::Utf8 | ChunkKind::Verbatim => {
                let mut seen = 0usize;
                for (i, &b) in bytes.iter().enumerate() {
                    if (b & 0xC0) != 0x80 {
                        if seen == c {
                            return i;
                        }
                        seen += 1;
                    }
                }
                bytes.len()
            }
        }
    }

    pub(crate) fn line_of_byte(&self, local: usize) -> usize {
        let local = local.min(self.gnu_len());
        if local == self.gnu_len() {
            return self.newlines;
        }
        let raw_end = match self.kind {
            ChunkKind::RawMultibyte => self.raw_multibyte_pos(local).0,
            _ => local,
        };
        memchr::memchr_iter(b'\n', &self.raw_slice()[..raw_end]).count()
    }

    pub(crate) fn byte_after_newline(&self, k: usize) -> usize {
        let bytes = self.raw_slice();
        let Some(raw_nl) = memchr::memchr_iter(b'\n', bytes).nth(k) else {
            return self.gnu_len();
        };
        match self.kind {
            ChunkKind::RawMultibyte => raw_nl + 1 + count_high_bytes(&bytes[..raw_nl]),
            _ => raw_nl + 1,
        }
    }

    pub(crate) fn char_at(&self, local: usize) -> Option<(u32, usize)> {
        if local >= self.gnu_len() {
            return None;
        }
        let bytes = self.raw_slice();
        match self.kind {
            ChunkKind::Utf8 | ChunkKind::Verbatim if (bytes[local] & 0xC0) != 0x80 => {
                internal::decode(&bytes[local..])
            }
            ChunkKind::Utf8 | ChunkKind::Verbatim => None,
            ChunkKind::RawUnibyte => Some((u32::from(bytes[local]), 1)),
            ChunkKind::RawMultibyte => {
                let (idx, true) = self.raw_multibyte_pos(local) else {
                    return None;
                };
                Some(decode_raw_multibyte(*bytes.get(idx)?))
            }
        }
    }

    pub(crate) fn char_before(&self, local: usize) -> Option<(u32, usize)> {
        if local == 0 || local > self.gnu_len() {
            return None;
        }
        let bytes = self.raw_slice();
        match self.kind {
            ChunkKind::Utf8 | ChunkKind::Verbatim => {
                if local < bytes.len() && (bytes[local] & 0xC0) == 0x80 {
                    return None;
                }
                let mut pos = local - 1;
                while pos > 0 && (bytes[pos] & 0xC0) == 0x80 {
                    pos -= 1;
                }
                let (code, w) = internal::decode(&bytes[pos..local])?;
                (pos + w == local).then_some((code, w))
            }
            ChunkKind::RawUnibyte => Some((u32::from(bytes[local - 1]), 1)),
            ChunkKind::RawMultibyte => {
                let (idx, true) = self.raw_multibyte_pos(local) else {
                    return None;
                };
                (idx > 0).then(|| decode_raw_multibyte(bytes[idx - 1]))
            }
        }
    }

    pub(crate) fn append_internal(&self, local: Range<usize>, out: &mut Vec<u8>) {
        let (lo, hi) = self.raw_range_of_gnu(local);
        let slice = &self.raw_slice()[lo..hi];
        if self.kind == ChunkKind::RawMultibyte {
            for &b in slice {
                if b < 0x80 {
                    out.push(b);
                } else {
                    out.push(0xC0 | ((b >> 6) & 1));
                    out.push(0x80 | (b & 0x3F));
                }
            }
        } else {
            out.extend_from_slice(slice);
        }
    }

    fn split_at_raw(&self, mid: usize) -> (Self, Self) {
        let small_left = mid <= self.raw_len() - mid;
        let small = if small_left {
            &self.raw_slice()[..mid]
        } else {
            &self.raw_slice()[mid..]
        };
        let (l_chars, l_nl, l_high) = match self.kind {
            ChunkKind::RawUnibyte | ChunkKind::RawMultibyte => {
                let (h, n) = count_raw_metrics(small);
                if small_left {
                    (mid, n, h)
                } else {
                    (mid, self.newlines - n, self.high_bytes - h)
                }
            }
            ChunkKind::Utf8 | ChunkKind::Verbatim => {
                let (c, n) = count_utf8_metrics(small);
                if small_left {
                    (c, n, 0)
                } else {
                    (self.chars - c, self.newlines - n, 0)
                }
            }
        };
        let kind_for = |high: usize| match self.kind {
            ChunkKind::RawUnibyte | ChunkKind::RawMultibyte if high == 0 => ChunkKind::Utf8,
            other => other,
        };
        let abs_mid = self.start + mid;
        (
            Self {
                buf: self.buf.clone(),
                start: self.start,
                end: abs_mid,
                kind: kind_for(l_high),
                chars: l_chars,
                newlines: l_nl,
                high_bytes: l_high,
            },
            Self {
                buf: self.buf.clone(),
                start: abs_mid,
                end: self.end,
                kind: kind_for(self.high_bytes - l_high),
                chars: self.chars - l_chars,
                newlines: self.newlines - l_nl,
                high_bytes: self.high_bytes - l_high,
            },
        )
    }
}

impl Item for Chunk {
    type Summary = TextSummary;

    fn summary(&self) -> TextSummary {
        TextSummary {
            bytes: self.gnu_len(),
            chars: self.chars,
            newlines: self.newlines,
            non_ascii: match self.kind {
                ChunkKind::Utf8 => self.chars != self.raw_len(),
                ChunkKind::RawUnibyte | ChunkKind::RawMultibyte => self.high_bytes > 0,
                ChunkKind::Verbatim => true,
            },
            has_raw: matches!(self.kind, ChunkKind::RawUnibyte | ChunkKind::RawMultibyte)
                && self.high_bytes > 0,
        }
    }

    fn split(&self, at: usize) -> (Self, Self) {
        let mid = match self.kind {
            ChunkKind::RawMultibyte => self.raw_multibyte_pos(at).0,
            _ => at,
        };
        self.split_at_raw(mid.clamp(1, self.raw_len() - 1))
    }

    fn grow(&mut self, _by: usize) {}
}

pub(crate) fn decode_raw_multibyte(b: u8) -> (u32, usize) {
    if b < 0x80 {
        (u32::from(b), 1)
    } else {
        (BYTE8_OFFSET + u32::from(b), 2)
    }
}

pub(crate) fn chunks_from_string(s: String) -> Vec<Chunk> {
    let len = s.len();
    if len == 0 {
        return Vec::new();
    }
    let buf = SharedBuf::from_string(s);
    let mut out = Vec::with_capacity(len.div_ceil(CHUNK_BYTES));
    let mut at = 0;
    while at < len {
        let cut = at + boundary_cut(&buf.as_bytes()[at..], CHUNK_BYTES);
        out.push(Chunk::new_utf8(buf.clone(), at, cut));
        at = cut;
    }
    out
}

pub(crate) fn chunks_from_raw(bytes: Vec<u8>, multibyte: bool) -> Vec<Chunk> {
    let len = bytes.len();
    if len == 0 {
        return Vec::new();
    }
    let buf = SharedBuf::from_vec(bytes);
    let mut out = Vec::with_capacity(len.div_ceil(CHUNK_BYTES));
    let mut at = 0;
    while at < len {
        let cut = (at + CHUNK_BYTES).min(len);
        out.push(Chunk::new_raw(buf.clone(), at, cut, multibyte));
        at = cut;
    }
    out
}

pub(crate) fn chunks_from_mixed(bytes: Vec<u8>) -> Vec<Chunk> {
    let len = bytes.len();
    if len == 0 {
        return Vec::new();
    }
    let buf = SharedBuf::from_vec(bytes);
    let mut out = Vec::with_capacity(len.div_ceil(CHUNK_BYTES));
    let mut at = 0;
    while at < len {
        let limit = (at + CHUNK_BYTES).min(len);
        let cut = if limit == len {
            len
        } else {
            at + boundary_cut(&buf.as_bytes()[at..], CHUNK_BYTES)
        };
        if simdutf8::basic::from_utf8(&buf.as_bytes()[at..cut]).is_ok() {
            out.push(Chunk::new_utf8(buf.clone(), at, cut));
            at = cut;
        } else {
            at = push_mixed_window(&buf, at, limit, &mut out);
        }
    }
    out
}

fn push_mixed_window(buf: &SharedBuf, start: usize, limit: usize, out: &mut Vec<Chunk>) -> usize {
    let all = buf.as_bytes();
    let mut at = start;
    while at < limit {
        match simdutf8::compat::from_utf8(&all[at..limit]) {
            Ok(_) => {
                out.push(Chunk::new_utf8(buf.clone(), at, limit));
                return limit;
            }
            Err(err) => {
                if err.valid_up_to() > 0 {
                    out.push(Chunk::new_utf8(buf.clone(), at, at + err.valid_up_to()));
                    at += err.valid_up_to();
                }
                if err.error_len().is_none() && limit < all.len() && at > start {
                    return at;
                }
                let raw_start = at;
                while at < limit {
                    match simdutf8::compat::from_utf8(&all[at..limit]) {
                        Ok(_) => break,
                        Err(e) if e.valid_up_to() > 0 => break,
                        Err(e) if e.error_len().is_none() && limit < all.len() => break,
                        Err(e) => at += e.error_len().unwrap_or(limit - at).max(1),
                    }
                }
                out.push(Chunk::new_raw(buf.clone(), raw_start, at, true));
            }
        }
    }
    at
}

pub(crate) fn chunks_from_internal(bytes: Vec<u8>) -> Result<Vec<Chunk>, Unheld> {
    let len = bytes.len();
    if len == 0 {
        return Ok(Vec::new());
    }
    let buf = SharedBuf::from_vec(bytes);
    let mut out = Vec::with_capacity(len.div_ceil(CHUNK_BYTES));
    let (mut at, mut chars) = (0, 0);
    while at < len {
        let cut = at + boundary_cut(&buf.as_bytes()[at..], CHUNK_BYTES);
        if simdutf8::basic::from_utf8(&buf.as_bytes()[at..cut]).is_ok() {
            let chunk = Chunk::new_utf8(buf.clone(), at, cut);
            chars += chunk.chars;
            out.push(chunk);
        } else {
            chars = push_internal_window(&buf, at, cut, chars, &mut out)?;
        }
        at = cut;
    }
    Ok(out)
}

fn is_canonical_verbatim(code: u32, width: usize) -> bool {
    (width == 3 && (0xD800..=0xDFFF).contains(&code))
        || (width == 4 && (0x11_0000..=0x1F_FFFF).contains(&code))
}

fn push_internal_window(
    buf: &SharedBuf,
    start: usize,
    end: usize,
    mut chars: usize,
    out: &mut Vec<Chunk>,
) -> Result<usize, Unheld> {
    let slice = &buf.as_bytes()[start..end];
    let mut at = 0;
    while at < slice.len() {
        let (code, width) = internal::decode(&slice[at..]).ok_or(Unheld::Malformed)?;
        if char::from_u32(code).is_some() {
            let run = at;
            while let Some((c, w)) = internal::decode(&slice[at..])
                && char::from_u32(c).is_some()
            {
                (at, chars) = (at + w, chars + 1);
            }
            simdutf8::basic::from_utf8(&slice[run..at]).map_err(|_| Unheld::Malformed)?;
            out.push(Chunk::new_utf8(buf.clone(), start + run, start + at));
        } else if code > 0x3F_FF7F {
            let mut raw = Vec::new();
            while let Some((c, w)) = internal::decode(&slice[at..])
                && c > 0x3F_FF7F
            {
                raw.push(u8::try_from(c - BYTE8_OFFSET).map_err(|_| Unheld::Malformed)?);
                (at, chars) = (at + w, chars + 1);
            }
            let len = raw.len();
            out.push(Chunk::new_raw(SharedBuf::from_vec(raw), 0, len, true));
        } else if is_canonical_verbatim(code, width) {
            let run = at;
            while let Some((c, w)) = internal::decode(&slice[at..])
                && is_canonical_verbatim(c, w)
            {
                (at, chars) = (at + w, chars + 1);
            }
            out.push(Chunk::new_verbatim(buf.clone(), start + run, start + at));
        } else if (0x20_0000..=0x3F_FF7F).contains(&code) && width == 5 {
            return Err(Unheld::FiveByte { code, chars });
        } else {
            return Err(Unheld::Malformed);
        }
    }
    Ok(chars)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_inside_raw_multibyte_chunk_at_gnu_positions() {
        let c = Chunk::new_raw(SharedBuf::from_vec(b"a\x80\n\xffz".to_vec()), 0, 5, true);
        assert_eq!((c.gnu_len(), c.chars), (7, 5));
        assert!(c.is_boundary(0) && c.is_boundary(1) && !c.is_boundary(2) && c.is_boundary(3));
        assert!(c.is_boundary(4) && !c.is_boundary(5) && c.is_boundary(6) && c.is_boundary(7));
        assert_eq!(c.char_at(1), Some((0x3F_FF80, 2)));
        assert_eq!(c.char_at(2), None);
        assert_eq!(c.char_before(3), Some((0x3F_FF80, 2)));
        assert_eq!(c.byte_after_newline(0), 4);

        let (left, right) = c.split(4);
        assert_eq!((left.gnu_len(), left.chars, left.raw_slice()), (4, 3, &b"a\x80\n"[..]));
        assert_eq!((right.gnu_len(), right.chars, right.raw_slice()), (3, 2, &b"\xffz"[..]));
        assert_eq!(right.char_at(0), Some((0x3F_FFFF, 2)));
        assert_eq!(right.char_at(2), Some((u32::from('z'), 1)));

        let (r_left, r_right) = right.split(2);
        assert_eq!((r_left.kind, r_right.kind), (ChunkKind::RawMultibyte, ChunkKind::Utf8));
    }

    #[test]
    fn mixed_input_splits_into_utf8_and_raw_chunks() {
        let chunks = chunks_from_mixed(b"hello \xc3\xa9 \xff\xfe world".to_vec());
        let slices: Vec<_> = chunks.iter().map(Chunk::as_slice).collect();
        assert_eq!(
            slices,
            vec![
                Slice::Utf8("hello é "),
                Slice::Raw(b"\xff\xfe"),
                Slice::Utf8(" world"),
            ]
        );
    }
}
