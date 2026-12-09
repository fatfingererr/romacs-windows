//! A plan's deletions after its first, made natively: what replace.el's
//! `replace--delete-line-spans` loop does, `goto-char` and `delete-region`
//! span by span, when no Lisp would run between them. Each deletion goes
//! through the kernel `delete-region` uses (`Vm::delete_change`), so its
//! undo records, marker adjustments and modification ticks are the loop's;
//! what is left out is the per-deletion bracket that would find nothing to
//! run, decided once for the spans' cover.
use crate::prim::Fault;

type Faulty<T> = std::result::Result<T, Fault>;

/// Whether SPANS from index FROM lie, one after another as each deletion
/// leaves the text, within the accessible BEGV..ZV with their points, and
/// each deletes something: the cover of what they delete, else None.
fn spans_cover(spans: &[usize], from: usize, begv: usize, zv: usize) -> Option<(usize, usize)> {
    let mut end = zv;
    for span in spans.chunks_exact(3).skip(from) {
        let (start, stop, point) = (span[0], span[1], span[2]);
        if start < begv || start >= stop || stop > end || point < begv || point > end { return None; }
        end -= stop - start;
    }
    let mut placed = super::placed_spans(spans, from);
    let first = placed.next()?;
    Some(placed.fold(first, |(a, b), (start, end)| (a.min(start), b.max(end))))
}

impl crate::Vm {
    /// Whether SPANS from index FROM may be deleted with no Lisp run between
    /// them: they lie in the accessible text, and a change of their cover
    /// would run no hook, no undo notice, no lock and no region save, nor
    /// defer or drain an after-change call. Claims the buffer for writing
    /// and deactivates the mark as a change does; else nothing done.
    pub(crate) fn line_spans_quiet(&mut self, spans: &[usize], from: usize) -> Faulty<bool> {
        let (_, begv, zv) = self.point_extent()?;
        let natural = |n: i64| usize::try_from(n).unwrap_or(0);
        let Some((start, end)) = spans_cover(spans, from, natural(begv), natural(zv)) else { return Ok(false) };
        let (start, end) = (i64::try_from(start).unwrap_or(i64::MAX), i64::try_from(end).unwrap_or(i64::MAX));
        let prepared = self.prepare_change(start, end)?;
        if prepared.before || prepared.after {
            return Ok(false);
        }
        if !prepared.inhibited {
            if self.after_change_deferred()? || self.after_changes_pending()? { return Ok(false); }
            self.mark_deactivated()?;
        }
        Ok(true)
    }

    /// `(goto-char POINT)` and `(delete-region START END)` for SPAN, its
    /// start, end and point, by the deletion kernel alone.
    pub(crate) fn line_span_delete(&mut self, span: &[usize]) -> Faulty<()> {
        let index = self.buffer_index().map_err(Fault::Error)?;
        let position = |n: usize| i64::try_from(n).map_err(|error| Fault::Error(error.to_string()));
        let point = self.line_byte(index, position(span[2])?)?;
        self.text_at_mut(index).map_err(Fault::Error)?.set_point(crate::coordinates::ByteOffset(point));
        self.delete_change(position(span[0])?, position(span[1])?, false)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::spans_cover;

    #[test]
    fn a_cover_spans_the_text_before_its_first_deletion() {
        // Two lines deleted at 3: the second lies at 5..7 before the first goes.
        assert_eq!(spans_cover(&[3, 5, 5, 3, 5, 5], 0, 1, 20), Some((3, 7)));
        assert_eq!(spans_cover(&[9, 10, 10, 3, 5, 5], 1, 1, 20), Some((3, 5)));
    }

    #[test]
    fn a_span_outside_the_shrinking_text_is_refused() {
        assert_eq!(spans_cover(&[3, 5, 5, 3, 20, 20], 0, 1, 20), None);
        assert_eq!(spans_cover(&[3, 3, 3], 0, 1, 20), None);
        assert_eq!(spans_cover(&[3, 5, 0], 0, 1, 20), None);
        assert_eq!(spans_cover(&[], 0, 1, 20), None);
    }
}
