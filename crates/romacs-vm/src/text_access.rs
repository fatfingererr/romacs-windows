//! The one way into a buffer's text: `Vm::text` reads it, `Vm::text_mut`
//! changes it. A multibyte buffer (`AnnotatedBuffer`) and a unibyte one
//! (`ByteBuffer`, whose bytes are its characters) answer the same questions
//! here, so a caller never matches on the two kinds. This path is where the
//! buffer store (`romacs-store`) will go in: callers that go through it do not
//! change when the storage underneath does.
use crate::{
    Result, Value, Vm,
    annotations::AnnotatedBuffer,
    bytes::{BufferState, ByteBuffer},
    coordinates::{ByteOffset, CharOffset},
    data::Object,
};
use std::ops::Range;

/// A buffer's text, read.
#[derive(Clone, Copy)]
pub(crate) enum TextRef<'a> {
    Multibyte(&'a AnnotatedBuffer),
    Unibyte(&'a ByteBuffer),
}

/// A buffer's text, to change.
pub(crate) enum TextMut<'a> {
    Multibyte(&'a mut AnnotatedBuffer),
    Unibyte(&'a mut ByteBuffer),
}

impl<'a> TextRef<'a> {
    /// OBJECT's text, when it is a buffer.
    pub(crate) fn of(object: &'a Object) -> Result<Self> {
        match object {
            Object::Buffer(b) => Ok(Self::Multibyte(b)),
            Object::ByteBuffer(b) => Ok(Self::Unibyte(b)),
            _ => Err("buffer required".into()),
        }
    }
    /// Whether the buffer holds multibyte text.
    pub(crate) fn multibyte(self) -> bool {
        matches!(self, Self::Multibyte(_))
    }
    /// Point, as a byte offset.
    pub(crate) fn point(self) -> ByteOffset {
        match self {
            Self::Multibyte(b) => b.point,
            Self::Unibyte(b) => b.point,
        }
    }
    /// The accessible text (BEGV..ZV), as byte offsets.
    pub(crate) fn accessible(self) -> Range<ByteOffset> {
        match self {
            Self::Multibyte(b) => b.accessible(),
            Self::Unibyte(b) => b.restriction.clone(),
        }
    }
    /// The text's length in bytes (`Z_BYTE` - 1).
    pub(crate) fn len_bytes(self) -> usize {
        match self {
            Self::Multibyte(b) => b.len_bytes(),
            Self::Unibyte(b) => b.bytes.len(),
        }
    }
    /// The text's length in characters (Z - 1).
    pub(crate) fn len_chars(self) -> usize {
        match self {
            Self::Multibyte(b) => b.len_chars(),
            Self::Unibyte(b) => b.bytes.len(),
        }
    }
    /// The character offset of byte offset AT.
    pub(crate) fn char_of_byte(self, at: ByteOffset) -> Result<CharOffset> {
        match self {
            Self::Multibyte(b) => b.char_of_byte(at),
            Self::Unibyte(_) => Ok(CharOffset(at.0)),
        }
    }
    /// The byte offset of character offset AT.
    pub(crate) fn byte_of_char(self, at: CharOffset) -> Result<ByteOffset> {
        match self {
            Self::Multibyte(b) => b.byte_of_char(at),
            Self::Unibyte(_) => Ok(ByteOffset(at.0)),
        }
    }
    /// The Lisp position (a character position from 1) of byte offset AT.
    pub(crate) fn position(self, at: ByteOffset) -> Result<i64> {
        i64::try_from(self.char_of_byte(at)?.0)
            .map(|c| c + 1)
            .map_err(|_| "buffer too large".into())
    }
    /// PT: point as a Lisp position.
    pub(crate) fn pt(self) -> Result<i64> {
        self.position(self.point())
    }
    /// BEGV and ZV: the accessible text's bounds as Lisp positions.
    pub(crate) fn bounds(self) -> Result<(i64, i64)> {
        let r = self.accessible();
        Ok((self.position(r.start)?, self.position(r.end)?))
    }
    /// Z: the end of the whole text as a Lisp position.
    pub(crate) fn z(self) -> Result<i64> {
        i64::try_from(self.len_chars())
            .map(|n| n + 1)
            .map_err(|_| "buffer too large".into())
    }

    /// The buffer's identity and modification counts.
    pub(crate) fn state(self) -> &'a BufferState {
        match self {
            Self::Multibyte(b) => &b.state,
            Self::Unibyte(b) => &b.state,
        }
    }
}

impl<'a> TextMut<'a> {
    /// OBJECT's text, to change, when it is a buffer.
    pub(crate) fn of(object: &'a mut Object) -> Result<Self> {
        match object {
            Object::Buffer(b) => Ok(Self::Multibyte(b)),
            Object::ByteBuffer(b) => Ok(Self::Unibyte(b)),
            _ => Err("buffer required".into()),
        }
    }
    /// The same text, read.
    pub(crate) fn read(&self) -> TextRef<'_> {
        match self {
            Self::Multibyte(b) => TextRef::Multibyte(b),
            Self::Unibyte(b) => TextRef::Unibyte(b),
        }
    }
    /// Put point at byte offset AT, which the caller has checked.
    pub(crate) fn set_point(&mut self, at: ByteOffset) {
        match self {
            Self::Multibyte(b) => b.point = at,
            Self::Unibyte(b) => b.point = at,
        }
    }
    /// Put point at AT, clipped to the accessible text, as `goto-char` does.
    pub(crate) fn set_point_clipped(&mut self, at: ByteOffset) {
        let r = self.read().accessible();
        self.set_point(at.clamp(r.start, r.end));
    }
    /// Narrow to R, byte offsets within the text, clipping point to it.
    pub(crate) fn narrow(&mut self, r: Range<ByteOffset>) -> Result<()> {
        match self {
            Self::Multibyte(b) => b.narrow(r),
            Self::Unibyte(b) if r.start > r.end || r.end.0 > b.bytes.len() => Err("index out of range".into()),
            Self::Unibyte(b) => {
                b.point = b.point.clamp(r.start, r.end);
                b.restriction = r;
                Ok(())
            }
        }
    }
    /// Remove the narrowing: the whole text is accessible.
    pub(crate) fn widen(&mut self) {
        match self {
            Self::Multibyte(b) => b.widen(),
            Self::Unibyte(b) => b.restriction = ByteOffset(0)..ByteOffset(b.bytes.len()),
        }
    }
}

impl Vm {
    /// BUFFER's text, read.
    pub(crate) fn text(&self, buffer: Value) -> Result<TextRef<'_>> {
        TextRef::of(self.object(buffer)?)
    }
    /// BUFFER's text, to change.
    pub(crate) fn text_mut(&mut self, buffer: Value) -> Result<TextMut<'_>> {
        TextMut::of(self.object_mut(buffer)?)
    }
    /// The text of the buffer at INDEX in the object table.
    pub(crate) fn text_at(&self, index: usize) -> Result<TextRef<'_>> {
        TextRef::of(&self.objects[index])
    }
    /// The text of the buffer at INDEX in the object table, to change.
    pub(crate) fn text_at_mut(&mut self, index: usize) -> Result<TextMut<'_>> {
        TextMut::of(self.objects.entry_mut(index))
    }
    /// The current buffer's text, read.
    pub(crate) fn current_text(&mut self) -> Result<TextRef<'_>> {
        let index = self.buffer_index()?;
        self.text_at(index)
    }
}

#[cfg(test)]
mod tests {
    use crate::Vm;

    fn eval(form: &str) -> String {
        let mut vm = Vm::new();
        vm.install_lisp_prelude().unwrap();
        let value = vm.eval_source_raw(form).unwrap();
        vm.display(value).unwrap()
    }

    /// `set-window-buffer` takes the buffer's point, and `widen` restores
    /// the whole text, the same in a multibyte and a unibyte buffer.
    #[test]
    fn window_point_and_widen_agree_across_kinds() {
        let form = "(mapcar (lambda (multi)
          (with-temp-buffer
            (set-buffer-multibyte multi)
            (insert (if multi \"aéλz\" (unibyte-string 97 233 255 122)))
            (narrow-to-region 2 4)
            (goto-char 3)
            (set-window-buffer (selected-window) (current-buffer))
            (let ((p (window-point)))
              (widen)
              (list enable-multibyte-characters p (point) (point-min) (point-max)))))
        '(t nil))";
        assert_eq!(eval(form), "((t 3 3 1 5) (nil 3 3 1 5))");
    }

    /// Narrowing, point clipping, the motion edges, `save-restriction`,
    /// skipping and searching move point the same in both kinds.
    #[test]
    fn narrowing_and_motion_agree_across_kinds() {
        let form = "(mapcar (lambda (multi)
          (with-temp-buffer
            (set-buffer-multibyte multi)
            (insert (if multi \"aéλz\" (unibyte-string 97 233 255 122)))
            (list enable-multibyte-characters
                  (progn (narrow-to-region 4 2) (list (point) (point-min) (point-max)))
                  (progn (goto-char 1) (point))
                  (condition-case e (forward-char 5) (error (car e))) (point)
                  (save-restriction (widen) (list (point-min) (point-max)))
                  (list (point-min) (point-max))
                  (progn (goto-char 2) (skip-chars-forward \"^z\") (point))
                  (progn (widen) (goto-char 1) (re-search-forward \"z\" nil t) (point)))))
        '(t nil))";
        assert_eq!(eval(form), "((t (4 2 4) 2 end-of-buffer 4 (1 5) (2 4) 4 5) (nil (4 2 4) 2 end-of-buffer 4 (1 5) (2 4) 4 5))");
    }

    /// Point, markers and narrowing through `save-excursion`, the motion
    /// edges and `widen`, in a multibyte buffer.
    #[test]
    fn point_and_narrowing_round_trip() {
        let form = "(with-temp-buffer
          (insert \"aéλz\")
          (goto-char 2)
          (let ((m (copy-marker 4)))
            (save-excursion (goto-char 1) (insert \"Q\") (narrow-to-region 4 6))
            (list (point) (marker-position m)
                  (condition-case e (backward-char) (error (car e))) (point)
                  (condition-case e (forward-char 3) (error (car e))) (point)
                  (progn (widen) (list (point-min) (point-max))))))";
        assert_eq!(eval(form), "(4 5 beginning-of-buffer 4 end-of-buffer 6 (1 6))");
    }
}
