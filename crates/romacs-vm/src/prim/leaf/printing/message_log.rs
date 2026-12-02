//! The byte edits of xdisp.c's message_dolog, after Lisp chose the log buffer.
use super::super::{Fault, Leaf, Result, Value, data::Object};
use crate::{coordinates::ByteOffset, text::Newlines};
use std::ops::Range;

impl Leaf<'_> {
    /// Append without properties or change hooks, preserving point and narrowing.
    pub(crate) fn append_message_log(
        &mut self,
        text: Value,
        part: bool,
        max: Option<usize>,
    ) -> std::result::Result<(), Fault> {
        let index = self.vm.buffer_index().map_err(Fault::Error)?;
        let (point, bounds, end) = match &self.vm.objects[index] {
            Object::Buffer(b) => (b.point, b.accessible(), b.len_bytes()),
            Object::ByteBuffer(b) => (b.point, b.restriction.clone(), b.bytes.len()),
            _ => unreachable!("buffer_index validates"),
        };
        let buffer = self.vm.buffer_cell();
        let marker = if point.0 == end {
            None
        } else {
            let position = self.vm.char_position(buffer, point)?;
            Some(self.vm.watch_marker(buffer, position, false)?)
        };
        let restriction = if bounds.start.0 == 0 && bounds.end.0 == end {
            None
        } else {
            let saved = self.save_restriction_data()?;
            // Widen even under a labeled restriction. Its markers still
            // follow the edits, and its label stays in force after this call.
            match self.vm.objects.entry_mut(index) {
                Object::Buffer(b) => b.widen(),
                Object::ByteBuffer(b) => b.restriction = ByteOffset(0)..ByteOffset(end),
                _ => unreachable!("buffer_index validates"),
            }
            Some(saved)
        };
        let edited = self.edit_message_log(index, text, part, max, end);
        if let Some(restriction) = restriction {
            self.restore_restriction_data(restriction)?;
        }
        if let Some(marker) = marker {
            let position = self.vm.release_marker(marker)?;
            let (_, low, high) = self.point_extent()?;
            self.goto_char_position(position.clamp(low, high))?;
        }
        edited
    }

    fn edit_message_log(
        &mut self,
        index: usize,
        text: Value,
        part: bool,
        max: Option<usize>,
        end: usize,
    ) -> std::result::Result<(), Fault> {
        let view = self.string_view_from(text, 0)?;
        let mut bytes = Vec::with_capacity(view.bytes.len() + usize::from(!part));
        bytes.extend_from_slice(view.bytes);
        let multibyte = view.multibyte;
        if !part {
            bytes.push(b'\n');
        }
        let text = self.make_string(bytes, multibyte);
        self.set_point_byte(end)?;
        self.insert_change(text, false, false)?;
        if part {
            return Ok(());
        }

        let end = self.message_log_end(index);
        let duplicate = match &self.vm.objects[index] {
            Object::Buffer(b) => {
                let text: &crate::text::TextBody = b;
                duplicate_lines(text, end, |r| {
                    b.internal(ByteOffset(r.start)..ByteOffset(r.end))
                })
            }
            Object::ByteBuffer(b) => duplicate_lines(&b.bytes, end, |r| Ok((&b.bytes[r]).into())),
            _ => unreachable!("buffer_index validates"),
        }
        .map_err(Fault::Error)?;
        if let Some((old, count)) = duplicate {
            self.delete_message_log(old)?;
            if count > 1 {
                let suffix = self.string(&format!(" [{count} times]"));
                self.set_point_byte(self.message_log_end(index) - 1)?;
                self.insert_change(suffix, false, true)?;
                self.set_point_byte(self.message_log_end(index))?;
            }
        }

        if let Some(max) = max {
            let end = self.message_log_end(index);
            let keep = match &self.vm.objects[index] {
                Object::Buffer(b) => {
                    let lines = b.line_of_byte(ByteOffset(end)).map_err(Fault::Error)?;
                    if lines <= max {
                        0
                    } else {
                        b.byte_of_line(lines - max).map_err(Fault::Error)?.0
                    }
                }
                Object::ByteBuffer(b) => {
                    let wanted = max.saturating_add(1);
                    let found = b.bytes.newlines_before(end, 0, wanted);
                    found
                        .last
                        .filter(|_| found.count == wanted)
                        .map_or(0, |at| at + 1)
                }
                _ => unreachable!("buffer_index validates"),
            };
            self.delete_message_log(0..keep)?;
        }
        Ok(())
    }

    fn message_log_end(&self, index: usize) -> usize {
        match &self.vm.objects[index] {
            Object::Buffer(b) => b.len_bytes(),
            Object::ByteBuffer(b) => b.bytes.len(),
            _ => unreachable!("buffer_index validates"),
        }
    }

    fn delete_message_log(&mut self, r: Range<usize>) -> std::result::Result<(), Fault> {
        if r.is_empty() {
            return Ok(());
        }
        let buffer = self.vm.buffer_cell();
        let from = self.vm.char_position(buffer, ByteOffset(r.start))?;
        let to = self.vm.char_position(buffer, ByteOffset(r.end))?;
        self.delete_change(from, to, false)?;
        Ok(())
    }
}

/// Read the last two LF-terminated lines, excluding their newlines.
fn duplicate_lines<'a>(
    text: &impl Newlines,
    end: usize,
    bytes: impl Fn(Range<usize>) -> Result<std::borrow::Cow<'a, [u8]>>,
) -> Result<Option<(Range<usize>, i64)>> {
    let line_end = end - 1;
    let Some(previous_end) = text.previous_newline(line_end, 0) else {
        return Ok(None);
    };
    let previous_start = text
        .previous_newline(previous_end, 0)
        .map_or(0, |at| at + 1);
    let previous = bytes(previous_start..previous_end)?;
    let line = bytes(previous_end + 1..line_end)?;
    Ok(duplicates(&previous, &line).map(|count| (previous_start..previous_end + 1, count)))
}

fn duplicates(previous: &[u8], line: &[u8]) -> Option<i64> {
    match previous.strip_prefix(line) {
        Some(b"") => Some(2),
        Some(suffix) => {
            let number = suffix.strip_prefix(b" [")?.strip_suffix(b" times]")?;
            // strtoimax accepts leading C whitespace and a sign.
            let number = std::str::from_utf8(number)
                .ok()?
                .trim_start_matches([' ', '\t', '\n', '\x0b', '\x0c', '\r'])
                .parse::<i64>()
                .ok()?;
            (number > 0).then_some(number)?.checked_add(1)
        }
        None => {
            let common = previous
                .iter()
                .zip(line)
                .take_while(|(a, b)| a == b)
                .count();
            previous[..common]
                .windows(3)
                .any(|s| s == b"...")
                .then_some(1)
        }
    }
}
