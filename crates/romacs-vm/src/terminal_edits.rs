//! Byte edits that keep surviving terminal text in the annotated buffer.

use std::collections::VecDeque;
use std::ops::Range;

use crate::annotations::AnnotatedBuffer;
use crate::coordinates::ByteOffset;
use crate::{TerminalSnapshot, TerminalStyleRun};

pub enum TerminalPublication {
    /// The helper has not sent another revision yet.
    Pending,
    /// The helper is gone. Keep the last text and repaint its mode line.
    Disconnected,
    /// A publication from a helper speaking the original protocol.
    Snapshot(TerminalSnapshot),
    Delta(TerminalBatch),
}

/// Both grid updates are committed under one conversation revision.
#[derive(Clone, Debug)]
pub struct TerminalBatch {
    pub base: u64,
    pub revision: u64,
    pub alternate_screen: bool,
    pub default_colors: [Option<[u8; 3]>; 2],
    pub palette: crate::TerminalPalette,
    pub grids: Vec<TerminalDelta>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TerminalEdit {
    /// In the previous transcript.
    pub bytes: Range<usize>,
    pub text: String,
}

#[derive(Clone, Debug)]
pub struct TerminalDelta {
    pub edits: Vec<TerminalEdit>,
    /// Retain old styles in this range. The range becomes the new prefix.
    pub keep_styles: Range<usize>,
    /// Changed styles in the new transcript's coordinates.
    pub styles: Vec<TerminalStyleRun>,
    pub cursor_byte: usize,
    pub screen_start_byte: usize,
    pub alternate_screen: bool,
}

impl TerminalDelta {
    pub(crate) fn validate(&self, text: &AnnotatedBuffer) -> Result<usize, String> {
        let old_len = text.len_bytes();
        let mut len = old_len;
        let mut end = 0;
        for edit in &self.edits {
            if edit.bytes.start < end || edit.bytes.start > edit.bytes.end {
                return Err("Overlapping terminal edits".into());
            }
            text.char_of_byte(ByteOffset(edit.bytes.start))?;
            text.char_of_byte(ByteOffset(edit.bytes.end))?;
            len = len.checked_sub(edit.bytes.len()).and_then(|n| n.checked_add(edit.text.len()))
                .ok_or("Invalid terminal edit length")?;
            end = edit.bytes.end;
        }
        let mut intermediate = old_len;
        for edit in self.edits.iter().rev() {
            intermediate = intermediate - edit.bytes.len() + edit.text.len();
            u32::try_from(intermediate).map_err(|_| "Terminal edit exceeds the buffer byte limit")?;
        }
        if u32::try_from(len).is_err() || self.screen_start_byte > self.cursor_byte || self.cursor_byte > len
            || self.keep_styles.start > self.keep_styles.end || self.keep_styles.end > old_len
        {
            return Err("Invalid terminal coordinates".into());
        }
        self.validate_positions(text)?;
        Ok(len)
    }

    fn validate_positions(&self, text: &AnnotatedBuffer) -> Result<(), String> {
        let mut positions = Positions::new(&self.edits, text);
        positions.check(self.screen_start_byte)?;
        positions.check(self.cursor_byte)?;
        positions = Positions::new(&self.edits, text);
        let mut end = self.keep_styles.len();
        for run in &self.styles {
            if end > run.bytes.start || run.bytes.start >= run.bytes.end {
                return Err("Invalid terminal style range".into());
            }
            positions.check(run.bytes.start)?;
            positions.check(run.bytes.end)?;
            end = run.bytes.end;
        }
        Ok(())
    }
}

/// Monotone boundary queries in the new text before any edit is applied.
struct Positions<'a> {
    text: &'a AnnotatedBuffer,
    edits: std::slice::Iter<'a, TerminalEdit>,
    next: Option<&'a TerminalEdit>,
    old: usize,
    new: usize,
}

impl<'a> Positions<'a> {
    fn new(edits: &'a [TerminalEdit], text: &'a AnnotatedBuffer) -> Self {
        let mut edits = edits.iter();
        let next = edits.next();
        Self { text, edits, next, old: 0, new: 0 }
    }

    fn check(&mut self, at: usize) -> Result<(), String> {
        while let Some(edit) = self.next {
            let start = self.new + edit.bytes.start - self.old;
            if at < start {
                break;
            }
            let end = start + edit.text.len();
            if at <= end {
                return edit.text.is_char_boundary(at - start).then_some(())
                    .ok_or_else(|| "Terminal coordinate splits a character".into());
            }
            (self.old, self.new) = (edit.bytes.end, end);
            self.next = self.edits.next();
        }
        self.text.char_of_byte(ByteOffset(self.old + at - self.new)).map(drop)
    }
}

#[derive(Default, romacs_snapshot::Snapshot)]
pub(crate) struct TerminalStyles {
    origin: usize,
    runs: VecDeque<TerminalStyleRun>,
}

impl TerminalStyles {
    pub(crate) fn reset(&mut self, runs: &[TerminalStyleRun]) {
        self.origin = 0;
        self.runs = runs.iter().cloned().collect();
    }

    pub(crate) fn replace(&mut self, keep: Range<usize>, added: Vec<TerminalStyleRun>) {
        let head = self.origin + keep.start;
        let tail = self.origin + keep.end;
        while self.runs.front().is_some_and(|run| run.bytes.end <= head) {
            self.runs.pop_front();
        }
        while self.runs.back().is_some_and(|run| run.bytes.start >= tail) {
            self.runs.pop_back();
        }
        if keep.is_empty() {
            self.runs.clear();
            self.origin = 0;
        } else {
            self.origin = head;
            if let Some(first) = self.runs.front_mut() {
                first.bytes.start = first.bytes.start.max(head);
            }
            if let Some(last) = self.runs.back_mut() {
                last.bytes.end = last.bytes.end.min(tail);
            }
        }
        self.runs.extend(added.into_iter().map(|mut run| {
            run.bytes.start += self.origin;
            run.bytes.end += self.origin;
            run
        }));
    }

    pub(crate) fn in_range(&self, bytes: Range<usize>) -> Vec<TerminalStyleRun> {
        let (from, to) = (self.origin + bytes.start, self.origin + bytes.end);
        let start = self.runs.partition_point(|run| run.bytes.end <= from);
        (start..self.runs.len()).map_while(|index| {
            let run = &self.runs[index];
            (run.bytes.start < to).then(|| TerminalStyleRun {
                bytes: run.bytes.start - self.origin..run.bytes.end - self.origin,
                style: run.style,
            })
        }).collect()
    }
}
