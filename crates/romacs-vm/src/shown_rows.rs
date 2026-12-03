//! A window's text converted from its buffer once a redisplay (`Walk`).
//!
//! Redisplay asks for a window's text up to three times a cycle: point
//! visibility lays the window out from its old start, a scroll measures
//! the rows above point, and the publication converts it from its new
//! start. Each asks for rows the others converted. The rows the first
//! question needs are converted and kept while the window is redisplayed,
//! and no longer, under what the conversion read (`WalkKey`), and dropped
//! when redisplay's own Lisp runs, whatever that touched: an iterator reads
//! variables and tables no key holds. A later question whose text starts where
//! the walk started or at one of its row starts reads its rows from the
//! walk, and only what lies past the walk's end is converted, and added;
//! one that starts above it, at a row start, converts only the rows above.
//!
//! A row start is the byte after a newline the walk showed as itself,
//! neither hidden nor replaced. GNU's iterator stops there as it stops at
//! the start of a walk, finding nothing new where no property or overlay
//! changes (handle_stop), so a walk from a row start delivers what the
//! longer walk delivered from there. What a walk shows up to a byte never
//! depends on where it goes on to stop, so any end of a question slices.
//!
//! The walk is the window's text in the form a snapshot publishes, before
//! what the question's own start and point decide: where the display
//! starts and point shows, the row at ZV extending the default face, and
//! the line numbers (a window showing them is converted for each question,
//! as their width depends on point).
use super::*;
use romacs_layout_input::{Extend, InlineImage, Stretch};

/// What converting a window's rows reads besides the rows: its key with
/// what chooses the rows cleared (start, height, scroll), the region it
/// highlights, and whether it shows display elements or characters.
#[derive(Clone, PartialEq, romacs_snapshot::Snapshot)]
pub(super) struct WalkKey {
    shown: ShownKey,
    region: Option<(usize, usize)>,
    elements: bool,
    /// The evaluator entries the bands made: no row outlives Lisp that
    /// redisplay runs, as fontification's drops them (`fontify_range').
    evals: u64,
}

/// One display element of an element walk: the display byte it starts
/// at, its buffer position, and what it is (the flags below).
#[derive(Clone, Copy, romacs_snapshot::Snapshot)]
struct Mark {
    display: usize,
    charpos: i64,
    flags: u8,
}
/// The buffer's own character, which shows as itself.
const OWN: u8 = 1;
/// It replaces the buffer's text there: point can show on it.
const REPLACES: u8 = 2;
/// A string asking for point there (its `cursor' property).
const CURSOR: u8 = 4;
const NEWLINE: u8 = 8;

/// A `:relative-width' space at DISPLAY, as wide as FACTOR times C's glyph.
#[derive(Clone, Copy, romacs_snapshot::Snapshot)]
struct Relative {
    display: usize,
    face: FaceHandle,
    c: char,
    factor: f64,
}

/// A window's text converted from buffer byte FROM up to TO, in the
/// elements GNU's iterator delivers (ELEMENTS) or as the buffer's
/// characters, at display offsets from FROM's.
#[derive(romacs_snapshot::Snapshot)]
pub(super) struct Walk {
    key: Option<WalkKey>,
    /// The table its faces' handles index, which filling starts over: a
    /// publication goes through this one, as the conversion did.
    table: TableRef,
    elements: bool,
    from: usize,
    to: usize,
    /// TO is a row start: a walk from TO continues this one.
    open: bool,
    /// The text, without the extension of the row at ZV.
    text: TextSlice,
    /// Which buffer bytes the elements show, without the end's.
    segments: Vec<mini_window::Segment>,
    stretches: Vec<Stretch>,
    images: Vec<InlineImage>,
    wrap_flips: Vec<u32>,
    relative: Vec<Relative>,
    marks: Vec<Mark>,
    /// Each row start past FROM: its display byte and buffer byte.
    rows: Vec<(usize, usize)>,
    /// Where each line's first element is, display byte and the buffer
    /// byte it shows (an element walk's line numbers label them).
    starts: Vec<(usize, usize)>,
    /// The merged faces the conversion realized, by `face' value.
    merged: Vec<(u64, FaceHandle)>,
    /// The `face' values it realized, lists and symbols: the lists are what
    /// the window reads of them (Gnus changes one in place).
    faces: Vec<u64>,
}

/// Which marks of a walk a question's text is the elements of: their
/// range, and the display byte the text starts at.
#[derive(Clone, Copy)]
pub(super) struct Published {
    first: usize,
    last: usize,
    from: usize,
}

/// The marks of the elements a window last published, at display offsets
/// from its text's start: where point shows on them.
#[derive(Clone, romacs_snapshot::Snapshot)]
pub(super) struct Elements {
    marks: Vec<Mark>,
}
impl Elements {
    /// The display byte an element at POINT itself shows at, as
    /// `shown_from' places point; None where only a later one shows it.
    pub(super) fn at_point(&self, point: i64) -> Option<usize> {
        point_mark(&self.marks, point).filter(|mark| mark.charpos == point).map(|mark| mark.display)
    }
}

/// The element of MARKS the cursor is on with point at POINT: a string
/// there asking for it, else the first at or after POINT that shows the
/// buffer's text.
fn point_mark(marks: &[Mark], point: i64) -> Option<&Mark> {
    marks.iter().find(|m| m.charpos == point && m.flags & CURSOR != 0)
        .or_else(|| marks.iter().find(|m| m.charpos >= point && m.flags & REPLACES != 0))
}

/// What one question asks of a window's text: the buffer bytes SHOWN,
/// where its display starts (START_BYTE, START) and point (POINT_BYTE,
/// POINT), whether SHOWN reaches ZV, and its line labels.
pub(super) struct Question {
    pub shown: std::ops::Range<usize>,
    pub start_byte: usize,
    pub start: i64,
    pub point_byte: usize,
    pub point: i64,
    pub at_zv: bool,
    pub labels: Option<crate::prim::LineLabels>,
}

/// The faces a window's text shows in: its table's, with a terminal's
/// default colours where its buffer shows a terminal.
fn window_faces(vm: &Vm, ft: &FaceTable, buffer: Value) -> WindowFaces {
    let mut faces = WindowFaces::new(ft);
    if let Some(binding) = vm.terminal_bindings.iter().find(|binding| binding.contains_buffer(buffer)) {
        if let Some(color) = binding.default_colors[0] { faces.default.foreground = color; }
        if let Some(color) = binding.default_colors[1] { faces.default.background = color; }
    }
    faces
}

/// RUNS that cover display bytes FROM..TO, cut there and counted from FROM.
fn runs_in(runs: &[FaceRun], from: usize, to: usize) -> Vec<FaceRun> {
    runs.iter().filter(|run| run.bytes.end > from && run.bytes.start < to)
        .map(|run| FaceRun { bytes: run.bytes.start.max(from) - from..run.bytes.end.min(to) - from, face: run.face }).collect()
}

/// The segments covering display bytes FROM..TO, cut there and counted
/// from FROM: a run of the buffer's text cut keeps the bytes it shows.
fn segments_in(segments: &[mini_window::Segment], from: usize, to: usize) -> Vec<mini_window::Segment> {
    segments.iter().filter(|s| s.display + s.len > from && s.display < to).map(|s| {
        let (start, end) = (s.display.max(from), (s.display + s.len).min(to));
        let buffer = if s.string { s.buffer } else { s.buffer + (start - s.display) };
        mini_window::Segment { display: start - from, buffer, len: end - start, string: s.string }
    }).collect()
}

/// The items of ITEMS at display bytes FROM..TO, by AT, moved to start at FROM.
fn within<T: Copy>(items: &[T], from: usize, to: usize, at: impl Fn(&T) -> usize, moved: impl Fn(T, usize) -> T) -> Vec<T> {
    items.iter().filter(|item| (from..to).contains(&at(item))).map(|&item| moved(item, at(&item) - from)).collect()
}

impl Walk {
    /// Its faces' handles index TABLE.
    pub(super) fn shows_in(&self, table: &TableRef) -> bool { self.table.id() == table.id() }
    /// A walk can answer a question whose text starts at FROM.
    fn starts_row(&self, from: usize) -> bool {
        from == self.from || self.rows.binary_search_by_key(&from, |&(_, buffer)| buffer).is_ok()
    }
    /// The display byte FROM, a row start, shows at.
    fn display_of(&self, from: usize) -> usize {
        if from == self.from { return 0; }
        self.rows.binary_search_by_key(&from, |&(_, buffer)| buffer).map_or(0, |at| self.rows[at].0)
    }

    /// MORE, the walk from this one's end, added to it.
    fn extend(&mut self, more: Walk) {
        let shift = self.text.utf8.len();
        self.text.utf8.push_str(&more.text.utf8);
        let mut runs = more.text.face_runs.into_iter().map(|run| FaceRun { bytes: run.bytes.start + shift..run.bytes.end + shift, face: run.face });
        if let (Some(last), Some(first)) = (self.text.face_runs.last_mut(), runs.next()) {
            if last.face == first.face && last.bytes.end == first.bytes.start { last.bytes.end = first.bytes.end; } else { self.text.face_runs.push(first); }
        }
        self.text.face_runs.extend(runs);
        self.text.raw.extend(more.text.raw.iter().map(|&r| r + shift as u32));
        self.text.extends.extend(more.text.extends.iter().map(|e| Extend { byte: e.byte + shift as u32, face: e.face }));
        let mut segments = more.segments.into_iter().map(|s| mini_window::Segment { display: s.display + shift, ..s });
        if let (Some(last), Some(first)) = (self.segments.last_mut(), segments.next()) {
            let joins = !last.string && !first.string && last.buffer + last.len == first.buffer && last.display + last.len == first.display;
            if joins { last.len += first.len; } else { self.segments.push(first); }
        }
        self.segments.extend(segments);
        self.stretches.extend(more.stretches.iter().map(|s| Stretch { byte: s.byte + shift, ..*s }));
        self.images.extend(more.images.iter().map(|i| InlineImage { byte: i.byte + shift, ..*i }));
        self.wrap_flips.extend(more.wrap_flips.iter().map(|&w| w + shift as u32));
        self.relative.extend(more.relative.iter().map(|r| Relative { display: r.display + shift, ..*r }));
        self.marks.extend(more.marks.iter().map(|m| Mark { display: m.display + shift, ..*m }));
        self.rows.extend(more.rows.iter().map(|&(d, b)| (d + shift, b)));
        self.starts.extend(more.starts.iter().map(|&(d, b)| (d + shift, b)));
        self.merged.extend(more.merged);
        self.faces.extend(more.faces);
        (self.to, self.open) = (more.to, more.open);
    }

    /// The display bytes and marks of the question's text, which ends
    /// before the first element at or past TO (position), unless TO is
    /// ZV, where the walk ends too: (first mark, end mark, from, to).
    fn span_of(&self, question: &Question, to: i64, zv: bool) -> (usize, usize, usize, usize) {
        let from = self.display_of(question.shown.start);
        if !self.elements {
            return (0, 0, from, question.shown.end - self.from);
        }
        let first = self.marks.partition_point(|m| m.display < from);
        let last = if zv { self.marks.len() } else { self.marks[first..].iter().position(|m| m.charpos >= to).map_or(self.marks.len(), |at| first + at) };
        (first, last, from, self.marks.get(last).map_or(self.text.utf8.len(), |m| m.display))
    }

    /// The elements PUBLISHED of this walk, kept past it.
    pub(super) fn elements_of(&self, published: Published) -> Elements {
        Elements { marks: self.marks[published.first..published.last].iter().map(|m| Mark { display: m.display - published.from, ..*m }).collect() }
    }

    /// How many elements of the question's text are newlines.
    pub(super) fn newlines(&self, question: &Question, to: i64, zv: bool) -> usize {
        let (first, last, ..) = self.span_of(question, to, zv);
        self.marks[first..last].iter().filter(|m| m.flags & NEWLINE != 0).count()
    }
}

impl Vm {
    /// What converting WINDOW's rows reads now, highlighting REGION and
    /// showing ELEMENTS or not.
    pub(super) fn walk_key(&mut self, window: Value, region: Option<&std::ops::Range<usize>>, elements: bool) -> Result<WalkKey> {
        let width = self.window_body_size(window)?.0;
        let mut shown = self.shown_key(window, width, 0)?;
        (shown.start, shown.geometry, shown.min_hscroll, shown.suspended) = (0, (0, width, 0, 0, 0), 0, false);
        Ok(WalkKey { shown, region: region.map(|r| (r.start, r.end)), elements, evals: self.display_state.mode_line_evals })
    }

    /// WINDOW's rows over buffer bytes SHOWN of BUFFER as one walk: kept
    /// under KEY when it holds them from SHOWN's start, converted past its
    /// end when it ends short at a row start, else converted from SHOWN's
    /// start. Its elements when ELEMENTS, else its characters; none where
    /// GNU's iterator refuses them. The walk is the caller's to keep.
    pub(super) fn walk_over(&mut self, window: Value, shown: std::ops::Range<usize>, elements: bool, region: Option<&std::ops::Range<usize>>, key: Option<WalkKey>)
        -> Result<Option<Walk>> {
        let w = self.window(window)?;
        let (id, buffer) = (w.id, w.buffer);
        let kept = key.as_ref().and_then(|key| self.display_state.walks.remove(&id).filter(|walk| walk.key.as_ref() == Some(key)));
        // Rows above the walk's, as a scroll measures them: converted, and
        // the walk added after them where they end at its start's row.
        let kept = match kept {
            Some(walk) if shown.start < walk.from && shown.end >= walk.from => {
                match self.convert_rows(window, shown.start..walk.from, elements, region, &walk.table)? {
                    Some(mut above) if above.open => { above.extend(walk); Some(above) }
                    _ => None,
                }
            }
            kept => kept,
        };
        let walk = match kept {
            Some(walk) if walk.starts_row(shown.start) && walk.to >= shown.end => Some(walk),
            Some(mut walk) if walk.starts_row(shown.start) && walk.open => {
                let more = self.convert_rows(window, walk.to..shown.end, elements, region, &walk.table)?;
                more.map(|more| { walk.extend(more); walk })
            }
            _ => {
                self.display_state.stats.texts += 1;
                let table = self.display_faces_for(window, buffer)?;
                self.convert_rows(window, shown, elements, region, &table)?
            }
        };
        Ok(walk.map(|walk| Walk { key, ..walk }))
    }

    /// Keep WALK for its window's next question, under the key it holds,
    /// while that window is redisplayed.
    pub(super) fn keep_walk(&mut self, window: Value, walk: Walk) -> Result<()> {
        let id = self.window(window)?.id;
        if walk.key.is_some() && self.display_state.converting == Some(id) { self.display_state.walks.insert(id, walk); }
        Ok(())
    }

    /// WINDOW's rows over buffer bytes SHOWN converted: its elements when
    /// ELEMENTS (none when the iterator refuses them), else its characters;
    /// in TABLE's faces.
    fn convert_rows(&mut self, window: Value, shown: std::ops::Range<usize>, elements: bool, region: Option<&std::ops::Range<usize>>, table: &TableRef) -> Result<Option<Walk>> {
        self.display_state.stats.text_bytes += shown.len() as u64;
        let buffer = self.window(window)?.buffer;
        let elements = if elements {
            let Ok(b) = self.shown_text(buffer) else { return Err("Unicode display buffer required".into()) };
            let pos = |byte: usize| b.char_of_byte(ByteOffset(byte)).map(|c| c.0 as i64 + 1);
            let (from, to) = (pos(shown.start)?, pos(shown.end)?);
            match crate::prim::window_shown_elements(self, window, from, to) {
                Ok(elements) => Some(elements),
                Err(fault) => return self.iterator_refused(&fault).map(|()| None),
            }
        } else { None };
        let region_face = self.known_symbol(crate::known::Known::Region);
        let mut sources = ElementFaces::new(self, window, buffer, shown.clone())?;
        if let Some(range) = region { sources.add_region(range.clone(), region_face); }
        let walk = self.rows_in(buffer, table, shown, elements, region, sources)?;
        // Only the lists are kept (`note_read'): a named face is free.
        for &face in &walk.faces { self.note_read(Value(face)); }
        Ok(Some(walk))
    }

    /// The display iterator's FAULT: Ok where it only refused the text,
    /// which then shows as characters. Under a question Lisp asked, a quit its
    /// poll took (C-g, `debug-on-event') and an escape leave the question,
    /// behind [`crate::quit::ESCAPED`] (`Leaf::rows_fault` raises them
    /// again); redisplay's polls quit nothing.
    fn iterator_refused(&mut self, fault: &crate::prim::Fault) -> Result<()> {
        if !self.mutator.native_quit { return Ok(()); }
        match fault {
            crate::prim::Fault::Escape => {}
            &crate::prim::Fault::Signal(condition, data) if condition == self.intern("quit") =>
                self.mutator.propagated_escape = Some(crate::threaded::Escape::Signal(condition, data)),
            _ => return Ok(()),
        }
        Err(crate::quit::ESCAPED.into())
    }

    /// BUFFER's bytes SHOWN in TABLE's faces from SOURCES: as ELEMENTS,
    /// else as its characters.
    fn rows_in(&self, buffer: Value, table: &TableRef, shown: std::ops::Range<usize>, elements: Option<(Vec<crate::prim::Shown>, Vec<InlineImage>)>,
               region: Option<&std::ops::Range<usize>>, mut sources: ElementFaces) -> Result<Walk> {
        let ft = self.face_table(table);
        let faces = window_faces(self, ft, buffer);
        let terminal = self.terminal_bindings.iter().find(|binding| binding.contains_buffer(buffer));
        let visible_styles = terminal.and_then(|binding| binding.styles_for(buffer)).map_or_else(Vec::new, |styles| styles.in_range(shown.clone()));
        let styles = visible_styles.as_slice();
        let Ok(b) = self.shown_text(buffer) else { return Err("Unicode display buffer required".into()) };
        let mut rows = Rows { vm: self, b, table, ft, region, styles, palette: terminal.map_or(&[], |binding| binding.palette.as_ref()), style_index: styles.partition_point(|run| run.bytes.end <= shown.start),
            ansi: if styles.is_empty() { crate::terminal_host::DEFAULT_ANSI } else { self.terminal_ansi() },
            region_background: self.named(ft, "region").map(|i| faces.get(ft, i).background),
            // A control character other than TAB and newline shows as an escape.
            escape: self.named(ft, "escape-glyph"), terminal_faces: Default::default(), region_faces: Default::default(), faces };
        let mut walk = match elements {
            None => rows.characters(shown, region.is_none() && styles.is_empty(), &mut sources)?,
            Some((elements, images)) => rows.elements(shown, &elements, &images, &mut sources)?,
        };
        walk.faces = sources.merged.keys().copied().chain(sources.layered.keys().flatten().copied()).collect();
        walk.merged = sources.merged.into_iter().collect();
        Ok(walk)
    }

    /// The text QUESTION asks of WALK, a walk of WINDOW's rows through
    /// its end, in the form a snapshot publishes.
    pub(super) fn shown_from(&mut self, window: Value, walk: &Walk, question: Question) -> Result<ShownText> {
        let buffer = self.window(window)?.buffer;
        let table = walk.table.clone();
        let Ok(b) = self.shown_text(buffer) else { return Err("Unicode display buffer required".into()) };
        let to = b.char_of_byte(ByteOffset(question.shown.end))?.0 as i64 + 1;
        let (first, last, from, end) = walk.span_of(&question, to, question.shown.end >= b.accessible().end.0);
        let ft = self.face_table(&table);
        let faces = window_faces(self, ft, buffer);
        let mut text = TextSlice { utf8: walk.text.utf8[from..end].to_owned(), face_runs: runs_in(&walk.text.face_runs, from, end),
            raw: walk.text.raw.iter().filter(|&&r| (from..end).contains(&(r as usize))).map(|&r| r - from as u32).collect(),
            extends: within(&walk.text.extends, from, end, |e| e.byte as usize, |e, at| Extend { byte: at as u32, ..e }) };
        let len = text.utf8.len();
        // The row ending at point-max extends the default face.
        if question.at_zv && decorated(&faces.default) { text.extends.push(Extend { byte: len as u32, face: FaceHandle(0) }); }
        if !walk.elements {
            let base = question.shown.start;
            let line_numbers = question.labels.map(|labels| {
                let starts = std::iter::once(0).chain(text.utf8.match_indices('\n').map(|(at, _)| at + 1)).map(|at| (at, base + at)).collect();
                line_numbers(self, ft, b.body(), b.accessible().start.0, &labels, starts, len, question.at_zv)
            });
            let start_byte = question.start_byte.clamp(question.shown.start, question.shown.end) - base;
            // Point outside the published bytes is not shown: no glyph is at it.
            let point_byte = question.point_byte.checked_sub(base).filter(|&p| p <= len).unwrap_or(len);
            return Ok(ShownText { text, start_byte, point_byte, faces, base, at_zv: question.at_zv, table: table.clone(), merged: walk.merged.iter().copied().collect(),
                segments: None, stretches: vec![], images: vec![], wrap_flips: vec![], line_numbers, marks: None });
        }
        let marks = &walk.marks[first..last];
        let start_byte = marks.iter().find(|m| m.charpos >= question.start).map_or(len, |m| m.display - from);
        let point_byte = point_mark(marks, question.point).map_or(len, |m| m.display - from);
        let mut segments = segments_in(&walk.segments, from, end);
        // Past the last element: the end of the text published.
        segments.push(mini_window::Segment { display: len, buffer: question.shown.end, len: 1, string: false });
        let line_numbers = question.labels.map(|labels| {
            let mut starts = within(&walk.starts, from, end, |s| s.0, |s, at| (at, s.1));
            if marks.last().is_none_or(|m| m.flags & (OWN | NEWLINE) == OWN | NEWLINE) { starts.push((len, question.shown.end)); }
            line_numbers(self, ft, b.body(), b.accessible().start.0, &labels, starts, len, question.at_zv)
        });
        let mut stretches = within(&walk.stretches, from, end, |s| s.byte, |s, at| Stretch { byte: at, ..s });
        let relative: Vec<_> = within(&walk.relative, from, end, |r| r.display, |r, at| Relative { display: at, ..r }).into_iter().map(|r| (r.display, r.face, r.c, r.factor)).collect();
        let (images, wrap_flips) = (within(&walk.images, from, end, |i| i.byte, |i, at| InlineImage { byte: at, ..i }),
                                    within(&walk.wrap_flips, from, end, |&w| w as usize, |_, at| at as u32));
        if !relative.is_empty() {
            let published = faces.published(ft);
            self.relative_stretches(relative, published, &mut stretches)?;
        }
        Ok(ShownText { text, start_byte, point_byte, faces, base: 0, at_zv: question.at_zv, table, merged: walk.merged.iter().copied().collect(),
            segments: Some(segments), stretches, images, wrap_flips, line_numbers, marks: walk.key.is_some().then_some(Published { first, last, from }) })
    }
}

/// Where A and B, a window's text as kept rows and as converted afresh,
/// differ: the first field that does.
fn rows_differ(a: &ShownText, b: &ShownText) -> Option<String> {
    let fields = [
        ("text", a.text.utf8 != b.text.utf8), ("face runs", a.text.face_runs != b.text.face_runs), ("raw bytes", a.text.raw != b.text.raw),
        ("line ends", a.text.extends != b.text.extends), ("start", a.start_byte != b.start_byte), ("point", a.point_byte != b.point_byte),
        ("base", a.base != b.base), ("end", a.at_zv != b.at_zv), ("segments", a.segments != b.segments), ("stretches", a.stretches != b.stretches),
        ("images", a.images != b.images), ("wraps", a.wrap_flips != b.wrap_flips), ("line numbers", a.line_numbers != b.line_numbers),
    ];
    fields.iter().find(|(_, differ)| *differ).map(|(name, _)| (*name).to_owned())
}

impl Vm {
    /// Under `romacs-display-check`, compare SHOWN, WINDOW's text as its
    /// kept rows answered for HEIGHT and SPAN, with the text converted
    /// afresh: a difference is counted and told.
    pub(super) fn check_rows(&mut self, window: Value, height: u32, span: Option<std::ops::Range<usize>>, shown: &ShownText) -> Result<()> {
        let fresh = self.window_text_kept(window, height, span.clone(), false)?;
        let Some(field) = rows_differ(shown, &fresh) else { return Ok(()) };
        self.display_state.stats.mismatches += 1;
        let id = self.window(window)?.id;
        self.display_diagnostic(format!("display-check: window {id} rows for {span:?} differ from a fresh conversion: {field}"));
        Ok(())
    }
}

/// What converting a walk's rows reads: the VM, the buffer's text, the
/// window's face table and faces, the region it highlights, the styles
/// of a terminal it shows (the next one's index) and their faces, and the
/// faces made for the escape glyph and for the region over a style.
struct Rows<'v> {
    vm: &'v Vm,
    b: &'v crate::annotations::AnnotatedBuffer,
    table: &'v TableRef,
    ft: &'v FaceTable,
    faces: WindowFaces,
    region: Option<&'v std::ops::Range<usize>>,
    styles: &'v [crate::terminal_host::TerminalStyleRun],
    style_index: usize,
    palette: &'v [(u16, [u8; 3])],
    ansi: [[u8; 3]; 16],
    region_background: Option<[u8; 3]>,
    escape: Option<FaceHandle>,
    terminal_faces: std::collections::HashMap<crate::terminal_host::TerminalStyle, FaceHandle>,
    region_faces: std::collections::HashMap<u32, FaceHandle>,
}

impl Rows<'_> {
    /// The face the buffer's character CH at byte AT shows in, and for a
    /// newline the face its row paints past the text in (`extend_face').
    fn buffer_face(&mut self, sources: &mut ElementFaces, at: usize, ch: char) -> Result<(FaceHandle, Option<FaceHandle>)> {
        let ft = self.ft;
        // Within the last run of one face, that face.
        let mut face = if (sources.run.0..sources.run.1).contains(&at) { sources.run.2 }
            else { self.vm.element_face(ft, sources, crate::prim::FaceKey::Buffer(0), Some(at))? };
        // Whether the faces merged at AT (`sources.run') alone make its face.
        let mut layered = true;
        if ((ch.is_control() && ch != '\n' && ch != '\t') || self.b.is_raw_at(at)) && let Some(escape) = self.escape { face = escape; layered = false; }
        while self.styles.get(self.style_index).is_some_and(|run| run.bytes.end <= at) { self.style_index += 1; }
        if let Some(run) = self.styles.get(self.style_index).filter(|run| run.bytes.contains(&at)) {
            layered = false;
            let (default, ansi) = (&self.faces.default, &self.ansi);
            face = *self.terminal_faces.entry(run.style).or_insert_with(|| {
                let resolved = run.style.with_palette(self.palette).face(default, ansi);
                if resolved == *default { return FaceHandle(0); }
                ft.add(resolved)
            });
        }
        // The region is one of the overlays (`ElementFaces::add_region'),
        // merged at its priority; where an escape or a terminal's style
        // makes the face instead, it lends its background.
        if !layered && self.region.is_some_and(|range| range.contains(&at)) && let Some(background) = self.region_background {
            let faces = &self.faces;
            face = *self.region_faces.entry(face.0).or_insert_with(|| {
                let mut selected = faces.get(ft, face);
                selected.background = background;
                ft.add(selected)
            });
        }
        // xdisp.c extend_face_to_end_of_line: a newline in the default
        // face extends the default, which paints only lines; any other
        // the filtered merge of the faces there.
        let extend = if ch != '\n' { None }
            else if face == FaceHandle(0) { decorated(&self.faces.default).then_some(FaceHandle(0)) }
            else if layered { let layers = sources.run.3.clone(); self.vm.extend_face(ft, sources, &layers) }
            else { None };
        Ok((face, extend))
    }

    /// The buffer's characters SHOWN, each in its face (BUFFER_FACE).
    /// PLAIN, no region or terminal style: a face holds through its
    /// property run but on an escaped control character.
    fn characters(&mut self, shown: std::ops::Range<usize>, plain: bool, sources: &mut ElementFaces) -> Result<Walk> {
        let (b, base) = (self.b, shown.start);
        let utf8 = b.slice(ByteOffset(shown.start)..ByteOffset(shown.end))?.into_owned();
        // The raw bytes shown, as offsets into the published text; an
        // element path publishes a raw byte as its escape's characters.
        let raw: Vec<u32> = b.raw_in(shown.clone()).iter().map(|&p| p - base as u32).collect();
        let (mut face_runs, mut extends, mut rows): (Vec<FaceRun>, Vec<Extend>, Vec<(usize, usize)>) = (vec![], vec![], vec![]);
        let mut run = (base, FaceHandle(0));
        let default_lines = decorated(&self.faces.default);
        let bytes = utf8.as_bytes();
        let mut offset = 0;
        while offset < bytes.len() {
            let at = base + offset;
            // Within a face's run, the printable ASCII characters, tabs and
            // newlines it shows as itself go at once in the run's face.
            if plain && at < run.0 {
                let newlines = run.1 == FaceHandle(0) && !default_lines;
                let limit = (run.0 - base).min(bytes.len());
                let stop = offset + bytes[offset..limit].iter()
                    .position(|&c| !((0x20..0x7f).contains(&c) || c == b'\t' || (c == b'\n' && newlines))).unwrap_or(limit - offset);
                if stop > offset {
                    match face_runs.last_mut() {
                        Some(last) if last.face == run.1 => last.bytes.end = stop,
                        _ => face_runs.push(FaceRun { bytes: offset..stop, face: run.1 }),
                    }
                    if newlines {
                        rows.extend(memchr::memchr_iter(b'\n', &bytes[offset..stop]).map(|i| (offset + i + 1, base + offset + i + 1)));
                    }
                    offset = stop;
                    continue;
                }
            }
            let Some(ch) = utf8[offset..].chars().next() else { break };
            let escaped = (ch.is_control() && ch != '\n' && ch != '\t') || b.is_raw_at(at);
            let face = if plain && at < run.0 && !escaped && (ch != '\n' || (run.1 == FaceHandle(0) && !default_lines)) { run.1 } else {
                let (face, extend) = self.buffer_face(sources, at, ch)?;
                if let Some(face) = extend { extends.push(Extend { byte: offset as u32, face }); }
                if plain && !escaped { run = (sources.run.1, face); }
                face
            };
            let end = offset + ch.len_utf8();
            match face_runs.last_mut() {
                Some(last) if last.face == face => last.bytes.end = end,
                _ => face_runs.push(FaceRun { bytes: offset..end, face }),
            }
            if ch == '\n' { rows.push((end, base + end)); }
            offset = end;
        }
        let open = utf8.ends_with('\n');
        Ok(Walk { key: None, table: self.table.clone(), elements: false, from: shown.start, to: shown.end, open, text: TextSlice { utf8, face_runs, raw, extends },
            segments: vec![], stretches: vec![], images: vec![], wrap_flips: vec![], relative: vec![], marks: vec![], rows, starts: vec![], merged: vec![], faces: vec![] })
    }

    /// ELEMENTS, the display elements of the buffer's bytes SHOWN with the
    /// IMAGES they show, each in its face: each element's character, its
    /// face, and the buffer byte it shows, its own for the buffer's
    /// character, its position's for the rest; and its relative spaces.
    fn elements(&mut self, shown: std::ops::Range<usize>, elements: &[crate::prim::Shown], images: &[InlineImage], sources: &mut ElementFaces) -> Result<Walk> {
        let mut walk = Walk { key: None, table: self.table.clone(), elements: true, from: shown.start, to: shown.end, open: false,
            text: TextSlice { utf8: String::new(), face_runs: vec![], raw: vec![], extends: vec![] },
            segments: vec![], stretches: vec![], images: vec![], wrap_flips: vec![], relative: vec![], marks: vec![], rows: vec![], starts: vec![], merged: vec![], faces: vec![] };
        // The display bytes rows of a new buffer line start at, and the
        // buffer bytes their first elements show, past any text hidden.
        let mut pending = Some(0);
        for e in elements {
            if let crate::prim::ShownKind::Run { byte, len } = e.kind {
                self.run(&mut walk, e.charpos, byte..byte + len, sources, &mut pending)?;
                continue;
            }
            let at = self.b.byte_of_char(crate::coordinates::CharOffset((e.charpos - 1).max(0) as usize))?.0;
            if let Some(display) = pending.take() { walk.starts.push((display, at)); }
            let own = e.kind == crate::prim::ShownKind::Buffer;
            self.element(&mut walk, e, at, images, sources)?;
            if own && e.c == '\n' {
                pending = Some(walk.text.utf8.len());
                walk.rows.push((walk.text.utf8.len(), at + 1));
            }
        }
        // A walk that ends after a newline shown as itself ends at a row start.
        walk.open = walk.marks.last().is_some_and(|m| m.flags & (OWN | NEWLINE) == OWN | NEWLINE) && walk.rows.last().is_some_and(|r| r.1 == shown.end);
        Ok(walk)
    }

    /// Add to WALK the buffer's characters at BYTES from position CHARPOS,
    /// each an element that shows as itself (`ShownKind::Run'), as one
    /// element each would add; PENDING, a line's first display byte
    /// waiting for its first element.
    fn run(&mut self, walk: &mut Walk, charpos: i64, bytes: std::ops::Range<usize>, sources: &mut ElementFaces, pending: &mut Option<usize>) -> Result<()> {
        let text = self.b.slice(ByteOffset(bytes.start)..ByteOffset(bytes.end))?;
        for (offset, ch) in text.char_indices() {
            let at = bytes.start + offset;
            if let Some(display) = pending.take() { walk.starts.push((display, at)); }
            let display = walk.text.utf8.len();
            let (face, extend) = self.buffer_face(sources, at, ch)?;
            if let Some(face) = extend { walk.text.extends.push(Extend { byte: display as u32, face }); }
            walk.text.utf8.push(ch);
            match walk.text.face_runs.last_mut() {
                Some(last) if last.face == face => last.bytes.end = display + 1,
                _ => walk.text.face_runs.push(FaceRun { bytes: display..display + 1, face }),
            }
            match walk.segments.last_mut() {
                Some(s) if !s.string && s.buffer + s.len == at && s.display + s.len == display => s.len += 1,
                _ => walk.segments.push(mini_window::Segment { display, buffer: at, len: 1, string: false }),
            }
            let newline = ch == '\n';
            walk.marks.push(Mark { display, charpos: charpos + offset as i64, flags: OWN | REPLACES | u8::from(newline) * NEWLINE });
            if newline {
                *pending = Some(display + 1);
                walk.rows.push((display + 1, at + 1));
            }
        }
        Ok(())
    }

    /// Add element E, at buffer byte AT, to WALK.
    fn element(&mut self, walk: &mut Walk, e: &crate::prim::Shown, at: usize, images: &[InlineImage], sources: &mut ElementFaces) -> Result<()> {
        let display = walk.text.utf8.len();
        let own = e.kind == crate::prim::ShownKind::Buffer;
        let face = if own {
            let (face, extend) = self.buffer_face(sources, at, e.c)?;
            if let Some(face) = extend { walk.text.extends.push(Extend { byte: display as u32, face }); }
            face
        } else {
            let face = self.vm.element_face(self.ft, sources, e.face, None)?;
            // A string's newline extends the string's face itself
            // (extend_face_to_end_of_line's `it->s').
            if e.c == '\n' && (face != FaceHandle(0) || decorated(&self.faces.default)) {
                walk.text.extends.push(Extend { byte: display as u32, face });
            }
            if e.c.is_control() && e.c != '\n' && e.c != '\t' && let Some(escape) = self.escape { escape } else { face }
        };
        if let crate::prim::ShownKind::Stretch(width) = e.kind { walk.stretches.push(Stretch { byte: display, width }); }
        if let crate::prim::ShownKind::Image(k) = e.kind { walk.images.push(InlineImage { byte: display, ..images[k as usize] }); }
        // A relative space's width waits for the host's glyph of C.
        let shown = if let crate::prim::ShownKind::Relative { factor, c } = e.kind {
            walk.relative.push(Relative { display, face, c, factor });
            ' '
        } else { e.c };
        walk.text.utf8.push(shown);
        match walk.text.face_runs.last_mut() {
            Some(last) if last.face == face => last.bytes.end = walk.text.utf8.len(),
            _ => walk.text.face_runs.push(FaceRun { bytes: display..walk.text.utf8.len(), face }),
        }
        if e.whitespace != matches!(shown, ' ' | '\t') { walk.wrap_flips.push(display as u32); }
        let len = walk.text.utf8.len() - display;
        match walk.segments.last_mut() {
            Some(s) if !s.string && own && s.buffer + s.len == at && s.display + s.len == display => s.len += len,
            Some(s) if s.string && !own && s.buffer == at && s.display + s.len == display => s.len += len,
            _ => walk.segments.push(mini_window::Segment { display, buffer: at, len, string: !own }),
        }
        let cursor = matches!(e.kind, crate::prim::ShownKind::Other { cursor: true, .. });
        let flags = u8::from(own) * OWN | u8::from(e.replaces) * REPLACES | u8::from(cursor) * CURSOR | u8::from(e.c == '\n') * NEWLINE;
        walk.marks.push(Mark { display, charpos: e.charpos, flags });
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use crate::Vm;

    /// Lines with hidden delimiters, a face, an overlay's strings and
    /// face, a display string, TABs, a control character, multibyte text
    /// and a joined emoji: the forms that make them, positions counted
    /// in characters from 1.
    fn forms() -> Vec<String> {
        let line = "line NN with **bold**\tand\u{1} caf\u{e9} \u{2764}\u{200d}\u{1F525} words\n";
        let text: String = (0..12).map(|i| line.replace("NN", &format!("{i:02}"))).collect();
        let quoted = text.replace('\\', "\\\\").replace('"', "\\\"");
        let mut forms = vec![format!("(insert \"{quoted}\")")];
        let chars: Vec<char> = text.chars().collect();
        for at in (0..chars.len() - 1).filter(|&i| chars[i] == '*' && chars[i + 1] == '*') {
            forms.push(format!("(put-text-property {} {} 'invisible t)", at + 1, at + 3));
        }
        forms.extend(["(put-text-property 30 40 'face 'bold)".into(), "(setq ov (make-overlay 60 75))".into(),
            "(overlay-put ov 'before-string \"<<\")".into(), "(overlay-put ov 'after-string \">>\")".into(),
            "(overlay-put ov 'face 'italic)".into(), "(put-text-property 100 104 'display \"DISPLAYED\")".into(), "(goto-char 120)".into()]);
        forms
    }

    /// The window's publication with runs delivered or not, and how many
    /// characters they were.
    fn snapshot(runs: bool) -> (romacs_layout_input::WindowSnapshot, usize) {
        let mut vm = Vm::new();
        vm.set_frame_geometry(800, 280, 20, 10).unwrap();
        for form in forms() { vm.eval_source(&form).unwrap(); }
        crate::prim::NO_RUNS.set(!runs);
        let taken = crate::prim::RUN_CHARS.get();
        let snapshot = vm.frame_snapshot(800, 280);
        crate::prim::NO_RUNS.set(false);
        (snapshot.unwrap().windows[0].snapshot.clone(), crate::prim::RUN_CHARS.get() - taken)
    }

    /// Plain characters taken as runs show as the same characters taken one
    /// element each: text, faces, line ends, start, point, stretches and wraps.
    #[test]
    fn plain_runs_publish_what_one_element_each_does() {
        let ((runs, taken), (elements, none)) = (snapshot(true), snapshot(false));
        assert!(taken > runs.text.utf8.len() / 2 && none == 0, "runs were {taken} of {} bytes, and {none} with them off", runs.text.utf8.len());
        assert!(!runs.text.utf8.contains("**") && runs.text.utf8.contains("DISPLAYED"), "the elements were shown: {:?}", runs.text.utf8);
        assert_eq!(runs, elements);
    }
}

#[cfg(test)]
mod truncated_tail_tests {
    use crate::prim::{NO_TAILS, TAILS_PASSED};
    use crate::Vm;

    fn eval(vm: &mut Vm, form: &str) -> String {
        vm.eval_source(form).unwrap_or_else(|err| panic!("{form}: {err}"))
            .display().unwrap()
    }

    fn define(vm: &mut Vm, library: &str, name: &str) {
        let head = format!("(defun {name} ");
        let (_, definition) = library.split_once(&head).unwrap();
        let (definition, _) = definition.split_once("\n(").unwrap();
        eval(vm, &format!("{head}{definition}"));
    }

    fn fixture(size: usize, setup: &str) -> Vm {
        let mut vm = Vm::new();
        vm.set_frame_geometry(800, 280, 20, 10).unwrap();
        let window = include_str!("../../../lisp/window.el");
        for name in ["count-screen-lines", "truncated-partial-width-window-p",
                     "window-normalize-window", "window-full-width-p"] {
            define(&mut vm, window, name);
        }
        define(&mut vm, include_str!("../../../lisp/vm/window-scroll.el"), "romacs--screen-position");
        eval(&mut vm, &format!(r#"(progn
          (setq truncate-lines t noninteractive t)
          (insert "above\n")
          (setq start (point))
          (insert (make-string {size} ?x))
          (setq nl (point) mid (+ start 500))
          (insert "\nbelow\nthird\nfourth\n")
          {setup}
          (goto-char (point-min)))"#));
        vm
    }

    fn compare_answer(vm: &mut Vm, form: &str, case: &str) -> (String, usize) {
        let probe = format!("(condition-case e {form} (error (cons 'signal e)))");
        let mut answers = [String::new(), String::new()];
        for (walk, answer) in [true, false].into_iter().zip(&mut answers) {
            NO_TAILS.set(walk);
            TAILS_PASSED.set(0);
            *answer = eval(vm, &probe);
            NO_TAILS.set(false);
            if walk { assert_eq!(TAILS_PASSED.get(), 0, "{case}: {form}"); }
        }
        let [walked, skipped] = answers;
        assert_eq!(skipped, walked, "{case}: {form}");
        (skipped, TAILS_PASSED.get())
    }

    fn compare(vm: &mut Vm, form: &str, case: &str) -> usize {
        let (answer, count) = compare_answer(vm, form, case);
        if case != "(set-buffer-multibyte nil)" {
            assert!(!answer.starts_with("(signal "), "{case}: {form}: {answer}");
        }
        count
    }

    const CROSS: &str = "(save-excursion (goto-char start) (list (vertical-motion 1) (point)))";

    fn check(size: usize, setup: &str, skips: bool) {
        let mut vm = fixture(size, setup);
        let count = compare(&mut vm, CROSS, setup);
        assert_eq!(count > 0, skips, "{setup}: TAILS_PASSED={count}");
        for column in [0, 7, 45] {
            for rows in [-1, 0, 1, 2, 5] {
                compare(&mut vm, &format!("(save-excursion (goto-char (+ start {column}))
                  (list (vertical-motion {rows}) (point)))"), setup);
            }
        }
        for form in [
            "(window-text-pixel-size nil (point-min) (point-max))",
            "(count-screen-lines (point-min) (point-max) t)",
            "(romacs--screen-position (selected-window) (point-min) (point-max))",
        ] {
            let refusal = if form.starts_with("(window-text-pixel-size") {
                if setup.contains("'composition") {
                    Some("VM2 window-text-pixel-size of composed text (the `composition' property) is unsupported")
                } else if setup.contains("setq selective-display") {
                    Some("VM2 window-text-pixel-size with `selective-display' is unsupported")
                } else { None }
            } else { None };
            if let Some(message) = refusal {
                let (answer, count) = compare_answer(&mut vm, form, setup);
                assert_eq!(answer, format!("(signal error \"{message}\")"));
                assert_eq!(count, 0, "{setup}: {form}");
            } else {
                compare(&mut vm, form, setup);
            }
        }
    }

    macro_rules! tail_cases {
        ($($name:ident: $size:expr, $setup:expr, $skips:expr;)*) => {$(
            #[test]
            fn $name() {
                check($size, $setup, $skips);
            }
        )*};
    }

    tail_cases! {
        truncated_tail_plain_1_kib: 1024, "", true;
        truncated_tail_plain_100_kib: 100 * 1024, "", true;
        truncated_tail_text_face: 1024, "(put-text-property mid nl 'face 'bold)", true;
        truncated_tail_overlay_face: 1024, "(overlay-put (make-overlay mid nl) 'face 'bold)", true;
        truncated_tail_under_minimum: 200, "", false;
        truncated_tail_invisible_newline: 1024, "(put-text-property nl (1+ nl) 'invisible t)", false;
        truncated_tail_invisible_text: 1024, "(put-text-property mid nl 'invisible t)", false;
        truncated_tail_invisible_ellipsis: 1024, "(setq buffer-invisibility-spec '((fold . t))) (put-text-property mid nl 'invisible 'fold)", false;
        truncated_tail_display_newline: 1024, r#"(put-text-property nl (1+ nl) 'display "X\nY")"#, false;
        truncated_tail_display_text: 1024, r#"(put-text-property mid (+ mid 2) 'display "X\nY")"#, false;
        truncated_tail_overlay_ends_at_newline: 1024, r#"(overlay-put (make-overlay mid nl) 'after-string "X\nY")"#, false;
        truncated_tail_overlay_starts_at_newline: 1024, r#"(overlay-put (make-overlay nl (1+ nl)) 'before-string "X\nY")"#, false;
        // The 80-column frame uses one column for the truncation glyph.
        truncated_tail_overlay_ends_at_edge: 1024, r#"(overlay-put (make-overlay start (+ start 80)) 'after-string "X\nY")"#, false;
        truncated_tail_composition: 1024, r#"(put-text-property mid (+ mid 2) 'composition '(2 . "xy"))"#, false;
        truncated_tail_category_display: 1024, r#"(put 'tail-category 'display "X\nY") (put-text-property mid nl 'category 'tail-category)"#, false;
        truncated_tail_category_invisible: 1024, "(put 'tail-category 'invisible t) (put-text-property mid nl 'category 'tail-category)", false;
        truncated_tail_alias: 1024, r#"(setq char-property-alias-alist '((display tail-alias))) (put-text-property mid nl 'tail-alias "X\nY")"#, false;
        truncated_tail_default_property: 1024, "(setq default-text-properties '(display tail-default))", false;
        truncated_tail_display_table: 1024, "(put 'display-table 'char-table-extra-slots 18) (setq standard-display-table (make-char-table 'display-table)) (aset standard-display-table ?x [?x])", false;
        truncated_tail_unibyte: 1024, "(set-buffer-multibyte nil)", false;
        truncated_tail_selective_display: 1024, "(setq selective-display t) (subst-char-in-region mid (+ mid 1) ?x ?\\r)", false;
    }

    struct FixedCells;

    impl crate::LayoutHost for FixedCells {
        fn measure(&mut self, input: &romacs_layout_input::MeasureInput, _: &dyn romacs_layout_input::Columns) -> Result<romacs_layout_input::Measured, String> {
            let glyphs: Vec<_> = input.text.utf8.chars().map(|c| (if c == '\n' { 0 } else { 10 }, 20)).collect();
            Ok(romacs_layout_input::Measured {
                ascents: vec![15; glyphs.len()],
                fallback: vec![false; glyphs.len()],
                glyphs,
                face_heights: vec![20; input.faces.len()],
                face_ascents: vec![15; input.faces.len()],
            })
        }

        /// Paint's layout in the fixture's cells, as a batch session's.
        fn lay_out(&mut self, frame: &romacs_layout_input::FrameSnapshot, columns: &dyn romacs_layout_input::Columns) -> Result<Vec<crate::WindowEnd>, String> {
            romacs_layout::LayoutEngine::cells(20, 10).lay_out(frame, columns)
        }
    }

    #[test]
    fn truncated_tail_saved_positions() {
        let mut vm = fixture(1024, "(setq noninteractive nil)");
        for form in [
            "(save-excursion (goto-char start) (list (vertical-motion '(150 . 0)) (point)))",
            "(save-excursion (goto-char mid) (list (vertical-motion '(150 . 0)) (point)))",
            "(save-excursion (goto-char mid) (list (vertical-motion '(150 . 1)) (point)))",
            "(save-excursion (goto-char start) (list (vertical-motion '(150 . 1)) (point)))",
            "(window-text-pixel-size nil start mid 1500)",
            "(save-excursion (goto-char mid) (list (vertical-motion 0) (point)))",
        ] {
            compare(&mut vm, CROSS, "cross before querying saved positions");
            compare(&mut vm, form, "saved positions");
        }
    }

    /// Its passes use the window's limit, then a wider X-LIMIT, and come
    /// back to FROM - 1, on the truncated row.
    #[test]
    fn truncated_tail_pixel_size_revisits_with_a_wider_limit() {
        let mut vm = fixture(1024, "");
        for k in 70..90 {
            compare(&mut vm, &format!("(window-text-pixel-size nil (+ start {k}) (+ nl 3) 1500)"), "wider limit");
            compare(&mut vm, &format!("(window-text-pixel-size nil (+ start {k}) (+ start 400) 1500)"), "wider limit, inside");
        }
        vm.set_layout_host(Some(Box::new(FixedCells)));
        vm.display_apply_layout(&[]).unwrap();
        for k in 70..90 {
            compare_answer(&mut vm, &format!("(window-text-pixel-size nil (+ start {k}) (+ nl 3) 1500)"), "wider limit, hosted");
        }
    }

    fn hosted_tail_fixture() -> Vm {
        let mut vm = fixture(100 * 1024, "(setq noninteractive nil mid (+ start 50000))");
        vm.set_layout_host(Some(Box::new(FixedCells)));
        vm.display_apply_layout(&[]).unwrap();
        vm
    }

    #[test]
    fn truncated_tail_hosted_restored_iterator() {
        let mut vm = hosted_tail_fixture();
        NO_TAILS.set(true);
        TAILS_PASSED.set(0);
        let walked = vm.probe_restored_truncation_iterator();
        NO_TAILS.set(false);
        assert_eq!(TAILS_PASSED.get(), 0);
        let skipped = vm.probe_restored_truncation_iterator();
        assert!(TAILS_PASSED.get() > 0, "restored iterator did not cross a hosted skip");
        assert_eq!(skipped, walked);
    }

    #[test]
    fn truncated_tail_hosted_posn_in_hidden_tail() {
        let mut vm = hosted_tail_fixture();
        let form = "(save-excursion (goto-char mid) (posn-at-point))";
        assert!(compare(&mut vm, form, "hosted position in hidden tail") > 0, "posn-at-point did not skip");
    }

    #[test]
    fn truncated_tail_hosted_goal_columns() {
        let mut vm = hosted_tail_fixture();
        for (form, must_skip) in [
            // Over paint's layout (VM2-VMOTION1), which lays the line out.
            (CROSS, false),
            ("(save-excursion (goto-char start) (list (vertical-motion '(150 . 0)) (point)))", false),
            ("(save-excursion (goto-char start) (list (vertical-motion '(150 . 1)) (point)))", true),
            ("(save-excursion (goto-char mid) (list (vertical-motion '(150 . 0)) (point)))", true),
            ("(save-excursion (goto-char mid) (list (vertical-motion '(150 . 1)) (point)))", true),
            ("(window-text-pixel-size nil start mid 1500)", false),
        ] {
            let count = compare(&mut vm, form, "hosted saved iterator");
            if must_skip { assert!(count > 0, "hosted test did not skip: {form}"); }
        }
    }

    #[test]
    fn truncated_tail_window_and_text_boundaries() {
        for setup in [
            "(narrow-to-region 1 mid)",
            "(narrow-to-region 1 nl)",
            "(delete-region nl (point-max))",
            "(delete-region nl (point-max)) (goto-char (1- nl)) (delete-region (point) (1+ (point))) (insert ?λ)",
            "(delete-region nl (point-max)) (narrow-to-region (+ start 12) mid)",
            "(delete-region nl (point-max)) (narrow-to-region (+ start 12) (point-max))",
            "(setq truncate-lines nil) (set-window-hscroll nil 10)",
            "(let ((w (selected-window))) (set-window-new-pixel w 400) (split-window-internal w 400 t 0.5)) (setq truncate-lines nil truncate-partial-width-windows t)",
            r#"(setq line-prefix ">> " wrap-prefix "-- ")"#,
            "(goto-char (+ start 79)) (delete-region (point) (1+ (point))) (insert ?λ)",
            "(goto-char (1- nl)) (delete-region (point) (1+ (point))) (insert ?λ)",
            "(goto-char mid) (delete-region mid (1+ mid)) (insert #x3fff80)",
        ] {
            let mut vm = fixture(1024, setup);
            for form in [CROSS, "(window-text-pixel-size nil (point-min) (point-max))",
                         "(count-screen-lines (point-min) (point-max) t)"] {
                compare(&mut vm, form, setup);
            }
        }
    }

    #[test]
    fn truncated_tail_last_line_has_no_successor() {
        use crate::{coordinates::ByteOffset, text::Text};
        let text = Text::new(b"above\nlast").unwrap();
        assert_eq!(text.byte_of_line(1).unwrap(), ByteOffset(6));
        assert!(text.byte_of_line(2).is_err());
    }

    #[test]
    fn truncated_tail_face_overlay_cost() {
        let mut vm = fixture(100 * 1024, "(dotimes (i 10000)
          (let ((at (+ mid (* 10 i)))) (overlay-put (make-overlay at (1+ at)) 'face 'bold)))");
        let mut costs = Vec::new();
        for walk in [true, false] {
            NO_TAILS.set(walk);
            TAILS_PASSED.set(0);
            let before = crate::host::instruction_count();
            let answer = eval(&mut vm, CROSS);
            let retired = before.zip(crate::host::instruction_count()).map(|(a, b)| b - a);
            NO_TAILS.set(false);
            assert_eq!(TAILS_PASSED.get(), usize::from(!walk));
            costs.push((answer, retired));
        }
        eprintln!("10,000 face overlays, walk/skip: {costs:?}");
        assert_eq!(costs[0].0, costs[1].0);
        if let (Some(walked), Some(skipped)) = (costs[0].1, costs[1].1) {
            assert!(skipped <= walked, "skip retired {skipped} instructions, walk {walked}");
        }
    }

    #[test]
    fn truncated_tail_skips_two_lines_in_one_walk() {
        let mut vm = fixture(2 << 20, r#"(goto-char (1+ nl)) (insert (make-string (ash 2 20) ?y) "\n")"#);
        let count = compare(&mut vm, "(save-excursion (goto-char start) (list (vertical-motion 2) (point)))", "two long lines");
        assert_eq!(count, 2);
    }
}
