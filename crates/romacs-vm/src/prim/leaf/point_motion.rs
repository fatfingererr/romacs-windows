//! Point's motion by characters and lines in the current buffer, within
//! its accessible region; no buffer borrow escapes these non-collecting
//! leaves.
use super::*;
use crate::coordinates::{ByteOffset, CharOffset};

impl Leaf<'_> {
    /// cmds.c move_point: point COUNT characters on, stopped at the
    /// accessible region's edge, which signals `beginning-of-buffer' or
    /// `end-of-buffer' with point left there.
    pub fn move_point_chars(&mut self, count: i64) -> std::result::Result<(), Fault> {
        let index = self.vm.buffer_index().map_err(Fault::Error)?;
        let mut text = self.vm.text_at_mut(index).map_err(Fault::Error)?;
        let read = text.read();
        let point = read.pt().map_err(Fault::Error)?;
        let (low, high) = read.bounds().map_err(Fault::Error)?;
        let target = point.saturating_add(count);
        let to = read.byte_of_char(CharOffset((target.clamp(low, high) - 1) as usize)).map_err(Fault::Error)?;
        text.set_point(to);
        match edge(target, low, high) {
            Some(condition) => Err(Fault::Signal(self.intern(condition), Value::NIL)),
            None => Ok(()),
        }
    }

    /// cmds.c Fforward_line: point COUNT lines on (to the start of a line,
    /// point's own for 0), within the accessible region; the lines short.
    pub fn move_point_lines(&mut self, count: i64) -> std::result::Result<i64, Fault> {
        let index = self.vm.buffer_index().map_err(Fault::Error)?;
        Ok(match self.vm.objects.entry_mut(index) {
            data::Object::Buffer(b) => {
                let range = b.accessible();
                let (to, short) = crate::prim::line_motion(b.body(), range.start.0..range.end.0, b.point.0, count);
                b.point = ByteOffset(to);
                short
            }
            data::Object::ByteBuffer(b) => {
                let range = b.restriction.start.0..b.restriction.end.0;
                let (to, short) = crate::prim::line_motion(b.bytes.as_slice(), range, b.point.0, count);
                b.point = ByteOffset(to);
                short
            }
            _ => return Err(Fault::Error("buffer required".into())),
        })
    }
}

/// The condition a motion to TARGET signals past LOW..HIGH.
fn edge(target: i64, low: i64, high: i64) -> Option<&'static str> {
    if target < low { Some("beginning-of-buffer") } else if target > high { Some("end-of-buffer") } else { None }
}
