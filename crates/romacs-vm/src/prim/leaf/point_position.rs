//! The point primitives' general case (prims/point.rs): what their in-place
//! case (`crate::point_reads`) leaves, a unibyte buffer, a marker or a
//! bignum argument, and the first buffer made.
use super::*;
use crate::coordinates::{ByteOffset, CharOffset};
use crate::point_reads::InPlace;
use crate::prim::Out;

impl Leaf<'_> {
    /// F's in-place case with argument X, None for the general one.
    #[inline(always)]
    pub fn in_place(&mut self, f: InPlace, x: Value) -> Option<Value> {
        f(self.vm, x)
    }

    /// Point, the accessible beginning and end of the current buffer, as
    /// positions.
    pub fn point_positions(&mut self) -> std::result::Result<[i64; 3], Fault> {
        let index = self.vm.buffer_index().map_err(Fault::Error)?;
        match &self.vm.objects[index] {
            data::Object::Buffer(t) => {
                let accessible = t.accessible();
                let at = |b: ByteOffset| t.char_of_byte(b).map(|c| c.0 as i64 + 1).map_err(Fault::Error);
                Ok([at(t.point)?, at(accessible.start)?, at(accessible.end)?])
            }
            data::Object::ByteBuffer(b) => {
                let r = &b.restriction;
                Ok([b.point.0 as i64 + 1, r.start.0 as i64 + 1, r.end.0 as i64 + 1])
            }
            _ => Err(Fault::Error("buffer required".into())),
        }
    }

    /// Fbuffer_size of BUFFER, nil for the current one.
    pub fn buffer_size_of(&mut self, buffer: Value) -> Out {
        let buffer = self.decode_buffer(buffer)?;
        let size = match self.vm.object_if(buffer) {
            Some(data::Object::Buffer(t)) => t.len_chars(),
            Some(data::Object::ByteBuffer(b)) => b.bytes.len(),
            _ => return Err(Fault::Wrong("bufferp", buffer)),
        };
        Value::integer(size as i64).map_err(Fault::Error)
    }

    /// POSITION's character position in the current buffer, a marker's
    /// included; a bignum as far as any buffer could be.
    fn integer_or_marker(&mut self, position: Value) -> std::result::Result<i64, Fault> {
        if let Some(n) = position.integer_value() {
            return Ok(n);
        }
        if let Some(n) = self.bigint_value(position) {
            return Ok(if n.sign() == num_bigint::Sign::Minus { i64::MIN } else { i64::MAX });
        }
        if !matches!(self.vm.object_if(position), Some(data::Object::Marker(_))) {
            return Err(Fault::Wrong("integer-or-marker-p", position));
        }
        let at = self.vm.marker_position_value(position).map_err(Fault::Error)?;
        at.integer_value().ok_or_else(|| Fault::Error("Marker does not point anywhere".into()))
    }

    /// Fgoto_char: point to POSITION, within the accessible region.
    pub fn goto_position(&mut self, position: Value) -> Out {
        let c = self.integer_or_marker(position)?.saturating_sub(1).max(0);
        let index = self.vm.buffer_index().map_err(Fault::Error)?;
        match self.vm.objects.entry_mut(index) {
            data::Object::Buffer(t) => {
                let accessible = t.accessible();
                let c = (c as usize).min(t.len_chars());
                t.point = t.byte_of_char(CharOffset(c)).map_err(Fault::Error)?.clamp(accessible.start, accessible.end);
            }
            data::Object::ByteBuffer(b) => {
                b.point = ByteOffset(c as usize).clamp(b.restriction.start, b.restriction.end);
            }
            _ => return Err(Fault::Error("buffer required".into())),
        }
        Ok(position)
    }

    /// Fchar_after of POSITION, nil for point: a marker's byte position,
    /// from the marker's own buffer, is read against this buffer's
    /// accessible region.
    pub fn character_after(&mut self, position: Value) -> Out {
        let index = self.vm.buffer_index().map_err(Fault::Error)?;
        let marker_byte = match self.vm.object_if(position) {
            Some(data::Object::Marker(marker)) => {
                let gone = || Fault::Error("Marker does not point anywhere".into());
                let anchor = marker.anchor.ok_or_else(gone)?;
                let owner = self.vm.marker_anchors(marker.buffer).map_err(|_| gone())?;
                Some(owner.resolve(anchor).ok_or_else(gone)? as usize)
            }
            _ => None,
        };
        let scalar = if position == Value::NIL || marker_byte.is_some() {
            None
        } else if let Some(n) = position.integer_value() {
            Some(n)
        } else if self.bigint_value(position).is_some() {
            return Ok(Value::NIL);
        } else {
            return Err(Fault::Wrong("integer-or-marker-p", position));
        };
        let character = match &self.vm.objects[index] {
            data::Object::Buffer(t) => {
                let at = match scalar {
                    Some(c) if c < 1 || (c - 1) as usize > t.len_chars() => return Ok(Value::NIL),
                    Some(c) => t.byte_of_char(CharOffset((c - 1) as usize)).map_err(Fault::Error)?,
                    None => ByteOffset(marker_byte.unwrap_or(t.point.0)),
                };
                if !t.accessible().contains(&at) {
                    return Ok(Value::NIL);
                }
                t.character_at(at).map_err(Fault::Error)?
            }
            data::Object::ByteBuffer(b) => {
                let at = match scalar {
                    Some(c) if c < 1 => return Ok(Value::NIL),
                    Some(c) => (c - 1) as usize,
                    None => marker_byte.unwrap_or(b.point.0),
                };
                if !(b.restriction.start.0..b.restriction.end.0).contains(&at) {
                    return Ok(Value::NIL);
                }
                Some(i64::from(b.bytes[at]))
            }
            _ => return Err(Fault::Error("buffer required".into())),
        };
        Ok(character.map_or(Value::NIL, |c| Value::integer(c).expect("a character is a fixnum")))
    }
}
