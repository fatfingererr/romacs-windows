//! The regexp reader of the line plans (`line_events.rs`): GNU's
//! `keep-lines` and `flush-lines` loops run over the unchanged buffer text,
//! their deletions recorded rather than made. Each search is
//! `re-search-forward`'s, on the buffer's accessible text with its pattern
//! cache and `case-fold-search`. Flush searches the text its own
//! deletions leave: once everything before its next search is deleted,
//! that search starts the accessible text, as `` \` `` sees it, and the
//! rest reads as it lies, every deletion having ended at a line start.
//! Keep's deletions lie behind its searches, so it reads the text as is.
//!
//! Only a pattern whose matches lie within a line and read nothing but
//! characters is planned (`romacs_regex::pattern_is_line_local`): its
//! matches cannot depend on a deleted newline's properties or syntax.
use super::{Fault, SearchResult};
use crate::line_events::{Budget, Lines, Planned, Registers, POLL_BYTES};
use crate::{Value, Vm};
use romacs_regex as regex;

/// Which loop a line plan runs.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum LineKind { Keep, Flush }

/// GNU's keep or flush loop as data: where it stands, and what it found.
pub(crate) struct LineScan {
    kind: LineKind,
    /// Where the loop has point, and its bound (rend).
    at: usize,
    end: usize,
    /// Where the search under way has read to.
    cursor: usize,
    /// The end of the window searches read to, while the cursor is in it.
    limit: Option<usize>,
    /// Keep: the first byte no match has kept.
    start: usize,
    /// Flush: where the text its deletions leave starts.
    begv: usize,
    /// Keep: whether a kept line's later matches may be skipped, and
    /// whether the search under way skips them.
    skip: bool,
    skipping: bool,
    done: bool,
    pub(crate) plan: Planned,
}

/// The scan stopped short, its matcher having overflowed.
pub(crate) struct Declined;

/// What one window of a search found.
enum Seek { Found((usize, usize), Registers), Absent, More }

impl LineScan {
    pub(crate) fn new(kind: LineKind, lines: Lines<'_>, at: usize, start: usize, end: usize) -> Self {
        Self { kind, at, end, cursor: at, limit: None, start, begv: lines.low, skip: kind == LineKind::Keep, skipping: false,
               done: at >= end, plan: Planned::default() }
    }

    /// Run the loop with PATTERN until done or BUDGET is spent: whether it
    /// is done.
    pub(crate) fn advance(&mut self, lines: Lines<'_>, pattern: &regex::CompiledPattern, budget: &mut Budget)
        -> Result<bool, Declined> {
        while !self.done {
            let from = self.cursor;
            match (self.seek(lines, pattern)?, self.kind) {
                (Seek::More, _) => {}
                (Seek::Found(span, registers), LineKind::Keep) => self.keep(lines, span, registers),
                (Seek::Found(span, registers), LineKind::Flush) => self.flush(lines, span, registers),
                (Seek::Absent, _) => self.absent(),
            }
            if budget.spent(self.cursor.abs_diff(from)) { break; }
        }
        Ok(self.done)
    }

    /// The search under way, from the cursor over at most one window: to
    /// the bound, or to the end of the line POLL_BYTES on. A match holds no
    /// newline, so one that starts at or before that line's end ends by
    /// it, and the window changes no answer. Searches share the window
    /// until one passes it: a line's end is found once, however many
    /// matches lie before it. The matcher's own quit probe stays unarmed:
    /// a match it abandoned would read as none here, and keep's loop
    /// deletes what has no match.
    fn seek(&mut self, lines: Lines<'_>, pattern: &regex::CompiledPattern) -> Result<Seek, Declined> {
        let limit = match self.limit {
            Some(limit) if self.cursor <= limit => limit,
            _ => {
                let far = self.cursor + POLL_BYTES;
                if far < self.end { lines.eol(far).min(self.end) } else { self.end }
            }
        };
        self.limit = Some(limit);
        let text = &lines.text[self.begv - lines.low..];
        let range = (limit - self.cursor).cast_signed();
        let found = regex::re_search(pattern, text, self.cursor - self.begv, range, &regex::DefaultSyntaxLookup, 0);
        if regex::take_matcher_overflow() { return Err(Declined); }
        let base = self.begv;
        let byte = |offset: i64| usize::try_from(offset).ok().map(|offset| base + offset);
        Ok(match found {
            Some((_, registers)) => {
                let registers: Registers = registers.start.iter().zip(&registers.end)
                    .map(|(&a, &b)| byte(a).zip(byte(b))).collect();
                // A match has its whole span.
                let Some(&Some(span)) = registers.first() else { return Err(Declined) };
                Seek::Found(span, registers)
            }
            None if limit == self.end => Seek::Absent,
            None => { self.cursor = limit + 1; Seek::More }
        })
    }

    /// Keep's loop after a search found FROM..TO, with REGISTERS.
    fn keep(&mut self, lines: Lines<'_>, (from, to): (usize, usize), registers: Registers) {
        self.plan.found(registers);
        // A later match on the line the last one kept deletes nothing and
        // keeps nothing more.
        if to >= self.start {
            self.plan.delete(self.start..lines.bol(from), to);
            self.start = lines.next_bol(to);
        }
        self.at = if to < self.end && from == to { lines.next_char(to) } else { to };
        // A line-local pattern's later matches on this line keep nothing
        // more: the next that matters starts on a later line.
        self.skipping = self.skip && self.start > self.at && self.start < self.end;
        self.cursor = if self.skipping { self.start } else { self.at };
        self.done = self.at >= self.end;
    }

    /// Flush's loop after a search found FROM..TO, with REGISTERS.
    fn flush(&mut self, lines: Lines<'_>, (from, to): (usize, usize), registers: Registers) {
        let (start, end) = (lines.bol(from).max(self.begv), lines.next_bol(to));
        self.plan.found(registers);
        self.plan.count += 1;
        self.plan.delete(start..end, end);
        if start == self.begv { self.begv = end; }
        (self.at, self.cursor) = (end, end);
        self.done = self.at >= self.end;
    }

    /// The loop after a search found nothing. One that skipped leaves
    /// GNU's last searches, on the line it skipped, to set the match data:
    /// the rest of the loop runs search by search.
    fn absent(&mut self) {
        if self.skipping {
            (self.skip, self.skipping, self.cursor, self.limit) = (false, false, self.at, None);
            return;
        }
        if self.kind == LineKind::Keep { self.plan.delete(self.start..self.end, self.end); }
        self.done = true;
    }
}

impl Vm {
    /// The compiled PATTERN for a line plan of the current buffer, at
    /// object INDEX, with `re-search-forward`'s cache and folding; None
    /// when it does not compile, or matches beyond a line or by more than
    /// characters, or when the search would not set the match data.
    pub(crate) fn line_pattern(&mut self, index: usize, pattern: Value) -> Result<Option<super::PatternId>, crate::prim::Fault> {
        self.line_pattern_found(index, pattern).map_err(|fault| self.regexp_fault(fault))
    }

    fn line_pattern_found(&mut self, index: usize, pattern: Value) -> SearchResult<Option<super::PatternId>> {
        if !self.regexp_stringp(pattern) || self.regexp_preserve() {
            return Ok(None);
        }
        let spaces = self.slot("search-spaces-regexp");
        if !matches!(self.var(spaces), Value::NIL | Value::UNBOUND) {
            return Ok(None);
        }
        let folded = self.regexp_case_fold()?;
        let source = self.regexp_syntax_of(index, None)?;
        let id = match self.regexp_compiled_string(pattern, true, false, folded, &source) {
            Ok(id) => id,
            Err(Fault::Signal(..) | Fault::Text(..)) => return Ok(None),
            Err(fault) => return Err(fault),
        };
        Ok(regex::pattern_is_line_local(self.regexp_cached(id)?).then_some(id))
    }

    /// The whole accessible text of the buffer at object INDEX, readable in
    /// place until the next edit, as bytes from where it starts.
    pub(crate) fn line_text_window(&mut self, index: usize) -> Option<std::ops::Range<usize>> {
        let crate::data::Object::Buffer(text) = &self.objects[index] else { return None };
        let accessible = text.accessible();
        let bounds = accessible.start.0..accessible.end.0;
        Some(self.regexp_buffer_window(index, bounds))
    }

    /// The lines of WINDOW, a run `line_text_window` gave, of the buffer
    /// at object INDEX.
    pub(crate) fn line_view(&self, index: usize, window: std::ops::Range<usize>) -> Lines<'_> {
        let crate::data::Object::Buffer(text) = &self.objects[index] else { unreachable!("line_text_window checked") };
        Lines { text: text.search_bytes(window.clone()), low: window.start }
    }

    /// The compiled pattern ID, for a scan that borrows the VM.
    pub(crate) fn line_compiled(&self, id: super::PatternId) -> Option<&regex::CompiledPattern> {
        self.regexp_cached(id).ok()
    }
}
