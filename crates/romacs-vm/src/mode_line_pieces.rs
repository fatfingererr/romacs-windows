//! The default status bar's Lisp parts (`status_bar_parts'): each part as
//! last expanded, with what it read (its read set, plain data), so a bar
//! expands again only the parts whose reads moved.
use super::{Band, Head, SpecState, Target};
use crate::*;

/// What a part read as it expanded: a variable's value (its slot, and the
/// value's bits), the text a `%'-spec gave (with its field width), or
/// something no read set covers (`:eval', `%s', `%@').
#[derive(Clone)]
pub(super) enum Read {
    Var(usize, u64),
    Spec(char, i64, String),
    Untracked,
}

/// One Lisp part of the bar as last expanded, and what its expansion read.
#[derive(Clone)]
pub(in super::super) struct Piece {
    pub(in super::super) band: Band,
    reads: Vec<Read>,
}

impl Piece {
    /// Whether it read something no read set covers.
    pub(in super::super) fn untracked(&self) -> bool {
        self.reads.iter().any(|read| matches!(read, Read::Untracked))
    }
}

impl Band {
    /// PIECE's text and ranges after this band's.
    pub(in super::super) fn append(&mut self, piece: &Band) {
        let at = self.text.len();
        self.text.push_str(&piece.text);
        let shift = |range: &std::ops::Range<usize>| range.start + at..range.end + at;
        self.runs.extend(piece.runs.iter().map(|(range, face)| (shift(range), face.clone())));
        self.props.extend(piece.props.iter().map(|(range, projected)| (shift(range), projected.clone())));
        self.element_starts.extend(piece.element_starts.iter().map(|start| start + at));
        self.width += piece.width;
        self.clipped |= piece.clipped;
    }
    /// TEXT as a band of its own, with no face or property.
    pub(in super::super) fn plain(text: &str, rule: crate::width_rule::WidthRule) -> Band {
        let mut band = Band::new(Target::Display, &super::PROJECTED, usize::MAX, rule);
        band.text.push_str(text);
        band
    }
}

impl Vm {
    /// ITEM, a part of the bar, expanded for STATE, with what it read.
    pub(in super::super) fn bar_piece(&mut self, item: &Form, state: &SpecState) -> Result<Piece> {
        self.display_state.stats.bands += 1;
        let max_cols = 4 * state.clip.unwrap_or(state.frame_cols);
        let mut band = Band::new(Target::Display, &super::PROJECTED, max_cols, self.width_rule()?);
        band.reads = Some(vec![]);
        // As a list's own walk enters it (`Head::Each'): at depth 1, no
        // field width or precision, nor any properties.
        self.mode_line_element(&mut band, state, 1, 0, 0, item.clone(), None, false)?;
        let reads = band.reads.take().unwrap_or_default();
        Ok(Piece { band, reads })
    }

    /// Whether everything PIECE read is as it was: its variables hold the
    /// same values, and its `%'-specs give the same text for STATE. What
    /// no read set covers holds while UNTRACKED says it does.
    pub(in super::super) fn piece_holds(&mut self, piece: &Piece, state: &SpecState, untracked: bool) -> Result<bool> {
        for read in &piece.reads {
            let same = match read {
                Read::Var(slot, value) => self.variable_value(*slot)?.0 == *value,
                Read::Spec(c, field, text) => self.decode_mode_spec(state, *c, *field, Target::Display)? == *text,
                Read::Untracked => untracked,
            };
            if !same { return Ok(false); }
        }
        Ok(true)
    }

    /// FORM's elements when it is a list whose walk enters each in turn,
    /// else FORM alone.
    pub(in super::super) fn ml_elements(&self, form: &Form) -> Result<Vec<Form>> {
        Ok(match form {
            Form::List(items) if matches!(self.ml_head(form)?, Head::Each) => items.clone(),
            _ => vec![form.clone()],
        })
    }
}
