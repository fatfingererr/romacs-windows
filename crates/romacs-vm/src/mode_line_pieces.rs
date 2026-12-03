//! The status bar's line in pieces: each top-level element of its format
//! as last expanded, with what it read (its read set, plain data). A
//! rebuild expands again only the elements whose reads moved and splices
//! the rest in; an element that ran Lisp (`:eval', `%s', `%@') reads what
//! no set covers, and is expanded every time.
use super::{Band, Head, SpecState, Target};
use crate::*;

/// What an element read as it expanded: a variable's value (its slot,
/// and the value's bits), the text a `%'-spec gave (with its field
/// width), or something no read set covers.
#[derive(Clone)]
pub(super) enum Read {
    Var(usize, u64),
    Spec(char, i64, String),
    Untracked,
}

/// One top-level element of the bar's format as last expanded, and what
/// its expansion read.
#[derive(Clone)]
pub(in super::super) struct Piece {
    band: Band,
    reads: Vec<Read>,
}

impl Band {
    /// PIECE's text and ranges after this band's.
    fn append(&mut self, piece: &Band) {
        let at = self.text.len();
        self.text.push_str(&piece.text);
        let shift = |range: &std::ops::Range<usize>| range.start + at..range.end + at;
        self.runs.extend(piece.runs.iter().map(|(range, face)| (shift(range), face.clone())));
        self.props.extend(piece.props.iter().map(|(range, projected)| (shift(range), projected.clone())));
        self.segments.extend(piece.segments.iter().map(|(range, projected)| (shift(range), projected.clone())));
        self.element_starts.extend(piece.element_starts.iter().map(|start| start + at));
        self.width += piece.width;
        self.clipped |= piece.clipped;
    }
}

impl Vm {
    /// FORMAT, the status bar's, expanded for the state STATE describes,
    /// reusing LAST, the pieces of its last expansion under the same
    /// window, buffer, format, faces and columns (`status_bar::BarKey'):
    /// the band, and its pieces now. A format that is no list of elements,
    /// or a band cut at its columns, is expanded whole and leaves no
    /// pieces: each piece is expanded from no columns, which only an
    /// uncut band allows.
    pub(in super::super) fn mode_line_spliced(&mut self, format: &Form, state: &SpecState, last: Vec<Piece>) -> Result<(Band, Vec<Piece>)> {
        let items = match format {
            Form::List(items) if matches!(self.ml_head(format)?, Head::Each) => items,
            _ => return Ok((self.mode_line_band(format, state)?, vec![])),
        };
        self.display_state.stats.bands += 1;
        let rule = self.width_rule()?;
        let max_cols = 4 * state.clip.unwrap_or(state.frame_cols);
        let projected: &'static [&'static str] = if state.marks { &super::PROJECTED } else { &super::BAND };
        let mut band = Band::new(Target::Display, projected, max_cols, rule.clone());
        let mut last = last.into_iter();
        let mut pieces = Vec::with_capacity(items.len());
        for item in items {
            let piece = match last.next() {
                Some(piece) if self.piece_holds(&piece, state)? => {
                    self.display_state.stats.pieces_reused += 1;
                    piece
                }
                _ => {
                    let mut fresh = Band::new(Target::Display, projected, max_cols, rule.clone());
                    fresh.reads = Some(vec![]);
                    // As the list's own walk enters it (`Head::Each'): at depth 1,
                    // no field width or precision, nor any properties.
                    self.mode_line_element(&mut fresh, state, 1, 0, 0, item.clone(), None, false)?;
                    let reads = fresh.reads.take().unwrap_or_default();
                    Piece { band: fresh, reads }
                }
            };
            band.append(&piece.band);
            pieces.push(piece);
        }
        if band.clipped || band.width > max_cols {
            return Ok((self.mode_line_expand(format, state, Target::Display)?, vec![]));
        }
        Ok((band, pieces))
    }

    /// Whether everything PIECE read is as it was: its variables hold the
    /// same values, and its `%'-specs give the same text for STATE.
    fn piece_holds(&mut self, piece: &Piece, state: &SpecState) -> Result<bool> {
        for read in &piece.reads {
            let same = match read {
                Read::Var(slot, value) => self.variable_value(*slot)?.0 == *value,
                Read::Spec(c, field, text) => self.decode_mode_spec(state, *c, *field, Target::Display)? == *text,
                Read::Untracked => false,
            };
            if !same { return Ok(false); }
        }
        Ok(true)
    }

    /// Under `romacs-display-check', whether SPLICED, the bar's band as its
    /// pieces made it, is the one FORMAT expands to whole for STATE: text,
    /// faces, properties, segments and element starts. A difference is
    /// counted and told as a display diagnostic.
    pub(in super::super) fn check_splice(&mut self, spliced: &Band, format: &Form, state: &SpecState) -> Result<()> {
        let whole = self.mode_line_expand(format, state, Target::Display)?;
        let names = |band: &Band| -> Vec<(std::ops::Range<usize>, Vec<&'static str>)> {
            band.props.iter().chain(&band.segments).map(|(range, projected)| (range.clone(), projected.iter().map(|(name, _)| *name).collect())).collect()
        };
        let same = spliced.text == whole.text && spliced.runs == whole.runs && names(spliced) == names(&whole)
            && spliced.element_starts == whole.element_starts;
        if !same {
            self.display_state.stats.mismatches += 1;
            self.display_diagnostic(format!("display-check: status bar: spliced {:?}, whole {:?}", spliced.text, whole.text));
        }
        Ok(())
    }
}
