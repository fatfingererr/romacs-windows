//! Native plans for the line commands: the deletions `keep-lines`,
//! `flush-lines` and `delete-duplicate-lines` would make, found in one
//! forward pass over the unchanged text, with no Lisp run and nothing
//! written. The regexp reader is `regexp_lines.rs`; the
//! duplicate-line producer and the read-only check of a plan's spans
//! against the text they will lie in are here. replace.el's
//! `replace--apply-line-plan` applies a plan.
//!
//! A plan holds GNU's loop's own events: each deletion in the order and at
//! the place `delete-region` makes it, the command's count, the match data
//! GNU's searches leave, and the loop's state after the first deletion,
//! from which the Lisp loop or another plan resumes.
use crate::prim::Fault;
use crate::coordinates::{ByteOffset, CharOffset};
use crate::Value;
use std::ops::Range;

/// Registers as byte spans of the planned text; None for a group that took
/// no part.
pub(crate) type Registers = Vec<Option<(usize, usize)>>;

/// Bytes scanned between polls for quit.
pub(crate) const POLL_BYTES: usize = 64 * 1024;
/// Matches or lines between polls for quit.
pub(crate) const POLL_MATCHES: usize = 4096;

/// The work a pass does between two polls.
#[derive(Default)]
pub(crate) struct Budget {
    bytes: usize,
    steps: usize,
}

impl Budget {
    /// Count STEP, which read BYTES: whether the pass should poll now.
    pub(crate) fn spent(&mut self, bytes: usize) -> bool {
        self.bytes += bytes;
        self.steps += 1;
        self.bytes >= POLL_BYTES || self.steps >= POLL_MATCHES
    }
}

/// A plan as it is found, in bytes of the planned text.
#[derive(Default)]
pub(crate) struct Planned {
    /// Each deletion, and where GNU's loop has point as it makes it.
    spans: Vec<(Range<usize>, usize)>,
    /// The command's count: flush's matches, dedup's deletions.
    pub(crate) count: usize,
    /// The match data at the first deletion and at the end, each with the
    /// number of deletions made before its search.
    first: Option<(Registers, usize)>,
    last: Option<(Registers, usize)>,
    /// Whether the last search came after the last deletion.
    late: bool,
    /// The loop's positions after the first deletion.
    resume: Vec<usize>,
    /// Whether each deletion lies before the one made before it.
    pub(crate) descending: bool,
}

impl Planned {
    /// A search found REGISTERS.
    pub(crate) fn found(&mut self, registers: Registers) {
        self.last = Some((registers, self.spans.len()));
        self.late = true;
    }

    /// The loop deletes SPAN with point at POINT; an empty one changes
    /// nothing and runs nothing.
    pub(crate) fn delete(&mut self, span: Range<usize>, point: usize) {
        if span.is_empty() {
            return;
        }
        if self.spans.is_empty() {
            self.first.clone_from(&self.last);
        }
        self.spans.push((span, point));
        self.late = false;
    }

    /// Whether the first deletion is the one just made.
    pub(crate) fn first_just_made(&self) -> bool {
        self.spans.len() == 1 && self.resume.is_empty()
    }

    /// After the first deletion the loop stands at POSITIONS.
    pub(crate) fn resume_at(&mut self, positions: &[usize]) {
        self.resume = positions.to_vec();
    }

    /// The bytes from the first deletion's start to the last one's end.
    pub(crate) fn cover(&self) -> Option<Range<usize>> {
        let starts = self.spans.iter().map(|(span, _)| span.start);
        let ends = self.spans.iter().map(|(span, _)| span.end);
        Some(starts.min()?..ends.max()?)
    }

    /// The plan in character positions, CHAR giving a byte's position.
    pub(crate) fn positions(self, char: impl Fn(usize) -> crate::Result<usize>) -> crate::Result<LinePlan> {
        // The characters deleted before each deletion, and after the last.
        let (mut deleted, mut gone) = (vec![0], 0);
        let mut spans = Vec::with_capacity(self.spans.len() * 3);
        for (span, point) in &self.spans {
            let (start, end) = (char(span.start)?, char(span.end)?);
            let before = if self.descending { 0 } else { gone };
            spans.extend([start - before, end - before, char(*point)? - before]);
            gone += end - start;
            deleted.push(gone);
        }
        let registers = |found: Option<(Registers, usize)>| -> crate::Result<Option<Vec<Option<(usize, usize)>>>> {
            let Some((registers, before)) = found else { return Ok(None) };
            let shift = deleted[before];
            registers.into_iter()
                .map(|group| group.map(|(a, b)| Ok((char(a)? - shift, char(b)? - shift))).transpose())
                .collect::<crate::Result<_>>().map(Some)
        };
        let resume = match self.spans.first().map(|(span, _)| span) {
            Some(first) if !self.resume.is_empty() => Some(self.resume.iter().map(|&at| {
                Ok(char(at)? - if at >= first.end { deleted[1] } else { 0 })
            }).collect::<crate::Result<_>>()?),
            _ => None,
        };
        Ok(LinePlan { spans, count: self.count, first: registers(self.first)?, last: registers(self.last)?, late: self.late, resume })
    }
}

/// A plan as Lisp is given it: `[SPANS COUNT FIRST FINAL LATE RESUME]`.
pub(crate) struct LinePlan {
    /// Each deletion's start, end and point where `delete-region` takes them.
    pub(crate) spans: Vec<usize>,
    pub(crate) count: usize,
    pub(crate) first: Option<Vec<Option<(usize, usize)>>>,
    pub(crate) last: Option<Vec<Option<(usize, usize)>>>,
    pub(crate) late: bool,
    pub(crate) resume: Option<Vec<usize>>,
}

/// The lines of TEXT, the accessible bytes from LOW, as `forward-line`
/// and `line-beginning-position` find them.
#[derive(Clone, Copy)]
pub(crate) struct Lines<'a> {
    pub(crate) text: &'a [u8],
    pub(crate) low: usize,
}

impl Lines<'_> {
    pub(crate) fn high(&self) -> usize {
        self.low + self.text.len()
    }
    /// The start of the line holding AT.
    pub(crate) fn bol(&self, at: usize) -> usize {
        memchr::memrchr(b'\n', &self.text[..at - self.low]).map_or(self.low, |i| self.low + i + 1)
    }
    /// The end of the line holding AT, before its newline.
    pub(crate) fn eol(&self, at: usize) -> usize {
        memchr::memchr(b'\n', &self.text[at - self.low..]).map_or(self.high(), |i| at + i)
    }
    /// Where `(forward-line 1)` from AT goes.
    pub(crate) fn next_bol(&self, at: usize) -> usize {
        memchr::memchr(b'\n', &self.text[at - self.low..]).map_or(self.high(), |i| at + i + 1)
    }
    /// Where `(forward-char 1)` from AT, before the end, goes.
    pub(crate) fn next_char(&self, at: usize) -> usize {
        let width = match self.text[at - self.low] { 0xc0..=0xdf => 2, 0xe0..=0xef => 3, 0xf0..=0xf7 => 4, 0xf8 => 5, _ => 1 };
        (at + width).min(self.high())
    }
    /// The bytes of the line holding AT, without its newline.
    pub(crate) fn line(&self, at: usize) -> Range<usize> {
        self.bol(at)..self.eol(at)
    }
    pub(crate) fn bytes(&self, span: &Range<usize>) -> &[u8] {
        &self.text[span.start - self.low..span.end - self.low]
    }
}

/// How `delete-duplicate-lines` was asked to compare.
#[derive(Clone, Copy)]
pub(crate) struct Dedup {
    pub(crate) reverse: bool,
    pub(crate) adjacent: bool,
    pub(crate) keep_blanks: bool,
}

/// The lines a duplicate-line pass has kept, by their bytes.
#[derive(Default)]
struct Seen {
    heads: crate::HashMap<u64, usize>,
    /// Each kept line and the earlier one with its hash.
    lines: Vec<(Range<usize>, usize)>,
    previous: Option<Range<usize>>,
}

impl Seen {
    /// Whether LINE was kept before, by DEDUP's rule; it is kept now if not.
    fn repeats(&mut self, lines: Lines<'_>, line: Range<usize>, dedup: Dedup) -> bool {
        let bytes = lines.bytes(&line);
        if dedup.adjacent {
            let same = self.previous.as_ref().is_some_and(|previous| lines.bytes(previous) == bytes);
            if !same { self.previous = Some(line); }
            return same;
        }
        let hash = { use std::hash::{BuildHasher, Hasher}; let mut h = rustc_hash::FxBuildHasher.build_hasher(); h.write(bytes); h.finish() };
        let mut at = self.heads.get(&hash).copied().unwrap_or(usize::MAX);
        while at != usize::MAX {
            if lines.bytes(&self.lines[at].0) == bytes { return true; }
            at = self.lines[at].1;
        }
        let next = self.heads.insert(hash, self.lines.len()).unwrap_or(usize::MAX);
        self.lines.push((line, next));
        false
    }
}

/// GNU's `delete-duplicate-lines` loop, from BEG to END (bytes), as data.
pub(crate) struct DuplicateScan {
    dedup: Dedup,
    beg: usize,
    end: usize,
    at: usize,
    seen: Seen,
    done: bool,
    pub(crate) plan: Planned,
}

impl DuplicateScan {
    /// The scan, or None where GNU's loop does what no plan says: backward
    /// with KEEP-BLANKS (it steps forward over a blank line, and loops on
    /// one at the end), from the start of an empty text (an error), or
    /// from the first line on, which it reads twice.
    pub(crate) fn new(lines: Lines<'_>, beg: usize, end: usize, dedup: Dedup) -> Option<Self> {
        let mut at = if dedup.reverse { end } else { beg };
        if dedup.reverse {
            if dedup.keep_blanks || at == lines.low { return None; }
            if lines.bol(at) == at { at -= 1; }
            if lines.bol(at) == lines.low && at > lines.low && at > beg { return None; }
        }
        let plan = Planned { descending: dedup.reverse, ..Planned::default() };
        Some(Self { dedup, beg, end, at, seen: Seen::default(), done: false, plan })
    }

    /// The scan resumed at FROM, a line start where the loop stood after a
    /// deletion: the lines it read before are seen again, in its order.
    pub(crate) fn resume(mut self, lines: Lines<'_>, from: usize) -> Self {
        if self.dedup.reverse {
            let mut at = self.at;
            while at > from {
                let line = lines.line(at);
                self.seen.repeats(lines, line.clone(), self.dedup);
                at = if line.start > lines.low { lines.bol(line.start - 1) } else { lines.low };
            }
        } else {
            let mut at = lines.bol(self.at);
            while at < from {
                let line = lines.line(at);
                if !(self.dedup.keep_blanks && line.is_empty()) { self.seen.repeats(lines, line, self.dedup); }
                at = lines.next_bol(at);
            }
        }
        self.at = from;
        self
    }

    /// Run the loop until done or BUDGET is spent; whether it is done.
    pub(crate) fn advance(&mut self, lines: Lines<'_>, budget: &mut Budget) -> bool {
        while !self.done && !budget.spent(lines.eol(self.at) - self.at + 1) {
            self.done = if self.dedup.reverse { self.step_back(lines) } else { self.step(lines) };
        }
        self.done
    }

    /// One forward iteration; whether the loop ends.
    fn step(&mut self, lines: Lines<'_>) -> bool {
        if self.at >= self.end || self.at >= lines.high() { return true; }
        let line = lines.line(self.at);
        let next = lines.next_bol(self.at);
        if !(self.dedup.keep_blanks && line.is_empty()) && self.seen.repeats(lines, line.clone(), self.dedup) {
            self.plan.delete(line.start..next, next);
            self.plan.count += 1;
            if self.plan.first_just_made() { self.plan.resume_at(&[line.start]); }
        }
        self.at = next;
        false
    }

    /// One backward iteration; whether the loop ends.
    fn step_back(&mut self, lines: Lines<'_>) -> bool {
        let first = self.at <= self.beg || self.at == lines.low;
        let line = lines.line(self.at);
        let previous = if line.start > lines.low { lines.bol(line.start - 1) } else { lines.low };
        if self.seen.repeats(lines, line.clone(), self.dedup) {
            let next = lines.next_bol(self.at);
            self.plan.delete(line.start..next, next);
            self.plan.count += 1;
            if self.plan.first_just_made() && !first { self.plan.resume_at(&[previous]); }
        }
        self.at = previous;
        first
    }
}

/// What a protection check found of a plan's remaining spans.
pub(crate) enum Checked {
    /// Every span may be deleted with no hook: the bounds they cover.
    Clear(usize, usize),
    /// A span is read-only: the error its deletion would signal.
    Protected(Fault),
    /// A span has a `modification-hooks' property or a hooked overlay.
    Hooked,
}

impl crate::Vm {
    /// The spans of SPANS (start, end and point triples, as the plan's deletions
    /// take them) from index FROM on, each where it lies in the current
    /// text once the ones before it from FROM are deleted: whether each
    /// may be deleted without a refusal or a hook.
    pub(crate) fn line_spans_check(&mut self, spans: &[usize], from: usize) -> Result<Checked, Fault> {
        self.buffer_index().map_err(Fault::Error)?;
        let buffer = self.buffer_cell();
        let (mut shift, mut previous, mut cover) = (0, None, None::<(usize, usize)>);
        for pair in spans.chunks_exact(3).skip(from) {
            if let Some((start, length)) = previous && pair[0] >= start { shift += length; }
            previous = Some((pair[0], pair[1] - pair[0]));
            let (start, end) = (pair[0] + shift, pair[1] + shift);
            cover = Some(cover.map_or((start, end), |(a, b)| (a.min(start), b.max(end))));
            let bytes = self.line_span_bytes(buffer, start, end)?;
            if let Err(fault) = self.check_text_property_edit(buffer, bytes.clone()) {
                return Ok(Checked::Protected(fault));
            }
            if !self.modification_hooks_in(buffer, bytes.clone())?.is_empty()
                || !self.overlay_change_hooks(buffer, bytes.start, bytes.end)?.is_empty() {
                return Ok(Checked::Hooked);
            }
        }
        Ok(cover.map_or(Checked::Clear(0, 0), |(a, b)| Checked::Clear(a, b)))
    }

    /// Whether deleting BYTES of the current buffer would run a
    /// `modification-hooks' property or a hooked overlay.
    pub(crate) fn line_bytes_hooked(&mut self, bytes: Range<usize>) -> Result<bool, Fault> {
        self.buffer_index().map_err(Fault::Error)?;
        let buffer = self.buffer_cell();
        let (start, end) = (ByteOffset(bytes.start), ByteOffset(bytes.end));
        Ok(!self.modification_hooks_in(buffer, start..end)?.is_empty()
            || !self.overlay_change_hooks(buffer, start, end)?.is_empty())
    }

    /// The byte of position AT of the buffer at object INDEX.
    pub(crate) fn line_byte(&self, index: usize, at: i64) -> Result<usize, Fault> {
        let crate::data::Object::Buffer(text) = &self.objects[index] else { unreachable!("line plans read multibyte buffers") };
        let at = usize::try_from(at - 1).map_err(|_| Fault::Error("position out of range".into()))?;
        text.byte_of_char(CharOffset(at)).map(|b| b.0).map_err(Fault::Error)
    }

    /// The position of byte AT of the buffer at object INDEX.
    pub(crate) fn line_char(&self, index: usize, at: usize) -> crate::Result<usize> {
        let crate::data::Object::Buffer(text) = &self.objects[index] else { unreachable!("line plans read multibyte buffers") };
        Ok(text.char_of_byte(ByteOffset(at))?.0 + 1)
    }

    /// The bytes of positions START..END of BUFFER, the current one.
    fn line_span_bytes(&self, buffer: Value, start: usize, end: usize) -> Result<Range<ByteOffset>, Fault> {
        let Some(crate::data::Object::Buffer(text)) = self.object_if(buffer) else {
            return Err(Fault::Error("line plans read multibyte buffers".into()));
        };
        let byte = |at: usize| text.byte_of_char(CharOffset(at.saturating_sub(1))).map_err(Fault::Error);
        Ok(byte(start)?..byte(end)?)
    }
}
