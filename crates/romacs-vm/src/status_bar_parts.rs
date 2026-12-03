//! The status bar from its parts (V21): `romacs-mode-line-format' read
//! once into segments, and each part either native, computed here from
//! the window and its buffer for every bar (position, selection,
//! narrowing, modified state), or Lisp, expanded again only when what it
//! read moved (`mode_line::Piece'). No format is walked for a key. Another
//! format is read and expanded whole for every bar.
use super::mode_line::{self, Band, Piece, SpecState};
use super::BarKey;
use crate::*;
use romacs_layout_input::{Pill, Segment};
use std::ops::Range;

/// A part the bar computes itself.
#[derive(Clone, Copy)]
enum Native { Position, Selection, Narrow, Modified }

/// The symbols that name the native parts; each holds the construct
/// `format-mode-line' expands in its place (lisp/ui/romacs-mode-line.el).
const NATIVES: [(&str, Native); 4] = [
    ("romacs-mode-line--position", Native::Position),
    ("romacs-mode-line--selection", Native::Selection),
    ("romacs-mode-line--narrow", Native::Narrow),
    ("romacs-mode-line--modified", Native::Modified),
];

/// The variables holding the native parts' icons, as `romacs-icon' gives
/// them (`romacs-mode-line--refresh-glyphs'): narrowing, modified,
/// read-only and the region.
const GLYPHS: [&str; 4] = ["romacs-mode-line--g-narrow", "romacs-mode-line--g-modified", "romacs-mode-line--g-read-only", "romacs-mode-line--g-region"];

/// The corner radius of a segment's pill, in pixels.
const PILL_RADIUS: u32 = 6;

enum Part { Native(Native), Lisp(Form, Option<Piece>) }

/// A top-level element of the format: a segment where a `:propertize'
/// names it (`romacs-segment'), with its face, its pill's faces (pill,
/// text, text while modified) and its priority.
struct Seg { name: Option<String>, face: Option<String>, pill: [Option<String>; 3], priority: Option<i64>, parts: Vec<Part> }

/// The icons the native parts show, by name, as `romacs-icon' gives them.
struct Icons { narrow: String, modified: String, read_only: String, region: String }

/// What the bar last showed of a part, for a click: a native's text, or
/// a segment's Lisp part.
enum Shown { Text(String), Piece(usize, usize) }

/// The default bar's plan and its parts as last expanded.
pub(crate) struct Parts {
    /// What the plan was read from: the format's bits, the collections,
    /// and each variable it read with its value's bits.
    source: (u64, u64, Vec<(usize, u64)>),
    segs: Vec<Seg>,
    icons: Icons,
    /// The key and buffer tick the pieces were expanded under.
    under: Option<(BarKey, u64)>,
    shown: Vec<Shown>,
}

/// A drawn bar: its text, face-name runs over its bytes, and each shown
/// segment's bytes and index.
#[derive(Default)]
pub(super) struct Drawn {
    pub text: String,
    pub runs: Vec<(Range<usize>, String)>,
    pub segments: Vec<(Range<usize>, usize)>,
}

/// FORM's segment: the construct under its `:propertize' and the
/// properties, when they name one.
fn segment_of(form: &Form) -> Option<(&Form, Vec<(&str, &Form)>)> {
    let Form::List(items) = form else { return None };
    if !matches!(items.first(), Some(Form::Sym(head)) if head == ":propertize") || items.len() < 2 { return None; }
    let plist: Vec<(&str, &Form)> = items[2..].chunks(2).filter_map(|pair| match pair {
        [Form::Sym(name), value] => Some((name.as_str(), value)),
        _ => None,
    }).collect();
    plist.iter().any(|(name, _)| *name == "romacs-segment").then_some((&items[1], plist))
}

/// RUNS filled where they leave LEN's bytes bare with FACE, ordered.
fn filled(mut runs: Vec<(Range<usize>, String)>, len: usize, face: Option<&String>) -> Vec<(Range<usize>, String)> {
    runs.sort_by_key(|(range, _)| range.start);
    let Some(face) = face else { return runs };
    let (mut at, mut gaps) = (0, vec![]);
    for (range, _) in &runs {
        if range.start > at { gaps.push(at..range.start); }
        at = at.max(range.end);
    }
    if at < len { gaps.push(at..len); }
    runs.extend(gaps.into_iter().map(|gap| (gap, face.clone())));
    runs.sort_by_key(|(range, _)| range.start);
    runs
}

/// What the native parts show, as plain data (`Vm::bar_facts'): the
/// window's point line and column, its start and end, the buffer's
/// accessible bounds and size (1-based character positions), its state
/// and options, and the active region's lines and characters.
struct Facts {
    line: usize, column: usize, start: usize, end: usize, begv: usize, zv: usize, z: usize,
    modified: bool, read_only: bool, line_numbers: bool, size: bool,
    region: Option<(usize, usize)>,
}

/// NATIVE's text from FACTS, its icons from ICONS.
fn native_text(native: Native, facts: &Facts, icons: &Icons) -> String {
    match native {
        Native::Position => {
            let mut text = if facts.line_numbers { format!("C{}", facts.column) } else { format!("{}:{}", facts.line, facts.column) };
            // GNU's `%p', but for `All', `Top' and `Bottom'.
            text.push(' ');
            if facts.end < facts.zv && facts.start > facts.begv {
                text.push_str(&format!("{:2}%", mode_line::percent99(facts.start - facts.begv, facts.zv - facts.begv)));
            }
            if facts.size {
                text.push(' ');
                text.push_str(&mode_line::pint2hrstr(0, (facts.zv - facts.begv) as i64));
            }
            text
        }
        Native::Selection => facts.region.map_or_else(String::new, |(lines, chars)| format!("  {} {lines}×{chars}", icons.region)),
        Native::Narrow if facts.begv > 1 || facts.zv < facts.z => format!(" {}", icons.narrow),
        Native::Narrow => String::new(),
        Native::Modified if facts.read_only => format!(" {}", icons.read_only),
        Native::Modified if facts.modified => format!(" {}", icons.modified),
        Native::Modified => " ".into(),
    }
}

/// Which of the segments whose PRIORITIES and WIDTHS these are shows at
/// COLUMNS: whole segments with a priority dropped, the lowest first (of
/// equal ones the later), until the rest fits; one without stays.
fn fitted(priorities: &[Option<i64>], widths: &[usize], columns: usize) -> Vec<bool> {
    let mut keep = vec![true; widths.len()];
    let mut width: usize = widths.iter().sum();
    let mut ranked: Vec<(i64, usize)> = priorities.iter().enumerate().filter_map(|(i, p)| Some(((*p)?, i))).collect();
    ranked.sort_by_key(|&(priority, i)| (priority, std::cmp::Reverse(i)));
    for (_, i) in ranked {
        if width <= columns { break; }
        keep[i] = false;
        width -= widths[i];
    }
    keep
}

impl Vm {
    /// The bar FORMAT draws for STATE at COLUMNS. Romacs's own,
    /// `romacs-mode-line-format''s value: its plan read again when what it
    /// was read from moved, its Lisp parts again when STABLE
    /// (`BarKey::stable') moved or what they read did, a part that read
    /// what no set covers only when STABLE or the buffer's tick, MODIFF,
    /// moved. Any other format is read and expanded whole every time, as a
    /// package may change it in place.
    pub(super) fn bar_drawn(&mut self, format: Value, state: &SpecState, columns: usize, stable: BarKey, modiff: u64) -> Result<Drawn> {
        let slot = self.known_slot(Known::RomacsModeLineFormat);
        let own = format != Value::NIL && self.var(slot) == format;
        let mut parts = match self.status_bar_parts.take() {
            Some(super::super::BarParts(parts)) if own && self.plan_holds(&parts, format.0)? => parts,
            _ => self.bar_plan(format)?,
        };
        let (fresh, moved) = match &parts.under {
            Some((key, tick)) if own => (*key != stable, *tick != modiff),
            _ => (true, true),
        };
        let mut drawn = self.bar_draw(&mut parts, state, columns, fresh, moved);
        if !fresh && self.display_check() && let Ok(kept) = &drawn {
            drawn = self.check_parts(&mut parts, kept, state, columns).and(drawn);
        }
        parts.under = Some((stable, modiff));
        self.status_bar_parts = Some(super::super::BarParts(parts));
        drawn
    }

    /// Under `romacs-display-check', whether KEPT, the bar PARTS drew
    /// reusing what held, is the one they draw with every part expanded
    /// again. A difference is counted and told as a display diagnostic.
    fn check_parts(&mut self, parts: &mut Parts, kept: &Drawn, state: &SpecState, columns: usize) -> Result<()> {
        let whole = self.bar_draw(parts, state, columns, true, true)?;
        if whole.text != kept.text || whole.runs != kept.runs || whole.segments != kept.segments {
            self.display_state.stats.mismatches += 1;
            self.display_diagnostic(format!("display-check: status bar: kept {:?}, whole {:?}", kept.text, whole.text));
        }
        Ok(())
    }

    /// Whether PARTS' plan was read from what is there now.
    fn plan_holds(&mut self, parts: &Parts, format: u64) -> Result<bool> {
        let (known, collections, read) = &parts.source;
        if *known != format || *collections != self.gc_stats.collections { return Ok(false); }
        for &(slot, bits) in read {
            if self.variable_value(slot)?.0 != bits { return Ok(false); }
        }
        Ok(true)
    }

    /// The plan of FORMAT: a segment for each of its elements, each part
    /// of a segment a native one where a native's symbol names it, else
    /// Lisp.
    fn bar_plan(&mut self, format: Value) -> Result<Parts> {
        let form = self.band_format_form(format);
        let mut read: Vec<(usize, u64)> = vec![];
        for name in GLYPHS {
            let slot = self.slot(name);
            read.push((slot, self.variable_value(slot)?.0));
        }
        let mut segs = vec![];
        for item in self.ml_elements(&form)? {
            let value = match &item {
                Form::Sym(name) => {
                    let slot = self.slot(name);
                    read.push((slot, self.variable_value(slot)?.0));
                    self.ml_symbol_value(name)?
                }
                other => Some(other.clone()),
            };
            segs.push(match value.as_ref().and_then(segment_of) {
                Some((inner, plist)) => self.plan_segment(inner, &plist)?,
                None => Seg { name: None, face: None, pill: Default::default(), priority: None, parts: vec![Part::Lisp(item, None)] },
            });
        }
        let icons = self.bar_icons()?;
        Ok(Parts { source: (format.0, self.gc_stats.collections, read), segs, icons, under: None, shown: vec![] })
    }

    /// The segment INNER makes with the properties PLIST.
    fn plan_segment(&self, inner: &Form, plist: &[(&str, &Form)]) -> Result<Seg> {
        let value = |key: &str| plist.iter().find(|(name, _)| *name == key).map(|(_, value)| *value);
        let name = |key: &str| match value(key) { Some(Form::Sym(name)) if name != "nil" => Some(name.clone()), _ => None };
        let parts = self.ml_elements(inner)?.into_iter().map(|part| match &part {
            Form::Sym(symbol) => match NATIVES.iter().find(|(name, _)| name == symbol) {
                Some(&(_, native)) => Part::Native(native),
                None => Part::Lisp(part, None),
            },
            _ => Part::Lisp(part, None),
        }).collect();
        Ok(Seg { name: name("romacs-segment"), face: name("face"),
                 pill: [name("romacs-pill"), name("romacs-pill-text"), name("romacs-pill-modified")],
                 priority: match value("romacs-priority") { Some(Form::Int(n)) => Some(*n), _ => None }, parts })
    }

    /// PARTS drawn for STATE at COLUMNS: every Lisp part expanded again
    /// when FRESH, one that read what no set covers when MOVED; then whole
    /// segments with a priority dropped, the lowest first (of equal ones
    /// the later), until the rest fits.
    fn bar_draw(&mut self, parts: &mut Parts, state: &SpecState, columns: usize, fresh: bool, moved: bool) -> Result<Drawn> {
        let facts = self.bar_facts(state)?;
        let Parts { segs, icons, shown, .. } = parts;
        let mut drawn: Vec<(String, Vec<(Range<usize>, String)>, Vec<Shown>)> = Vec::with_capacity(segs.len());
        for (i, seg) in segs.iter_mut().enumerate() {
            let (mut text, mut runs, mut seen) = (String::new(), vec![], vec![]);
            for (j, part) in seg.parts.iter_mut().enumerate() {
                match part {
                    Part::Native(native) => {
                        let shown = native_text(*native, &facts, icons);
                        text.push_str(&shown);
                        seen.push(Shown::Text(shown));
                    }
                    Part::Lisp(form, piece) => {
                        let band = self.lisp_part(form, piece, state, fresh, moved)?;
                        let at = text.len();
                        text.push_str(&band.text);
                        runs.extend(band.runs.iter().map(|(range, face)| (range.start + at..range.end + at, face.clone())));
                        seen.push(Shown::Piece(i, j));
                    }
                }
            }
            let runs = filled(runs, text.len(), seg.face.as_ref());
            drawn.push((text, runs, seen));
        }
        let rule = self.width_rule()?;
        let cells = |c: char| if ('\u{FE000}'..='\u{FE0FF}').contains(&c) { 1 } else { rule.width(c as u32) };
        let widths: Vec<usize> = drawn.iter().map(|(text, _, _)| text.chars().map(cells).sum()).collect();
        let keep = fitted(&segs.iter().map(|seg| seg.priority).collect::<Vec<_>>(), &widths, columns);
        let mut out = Drawn::default();
        shown.clear();
        for (i, (text, runs, seen)) in drawn.into_iter().enumerate().filter(|(i, _)| keep[*i]) {
            let at = out.text.len();
            out.text.push_str(&text);
            out.runs.extend(runs.into_iter().map(|(range, face)| (range.start + at..range.end + at, face)));
            if segs[i].name.is_some() && !text.is_empty() { out.segments.push((at..out.text.len(), i)); }
            shown.extend(seen);
        }
        Ok(out)
    }

    /// A Lisp part's band: PIECE, its last expansion of FORM, while what it
    /// read holds (`bar_draw'), else FORM expanded again into PIECE.
    fn lisp_part<'p>(&mut self, form: &Form, piece: &'p mut Option<Piece>, state: &SpecState, fresh: bool, moved: bool) -> Result<&'p Band> {
        let holds = match piece.as_ref() {
            Some(last) if !fresh && !(moved && last.untracked()) => self.piece_holds(last, state, true)?,
            _ => false,
        };
        if holds { self.display_state.stats.pieces_reused += 1; }
        else { *piece = Some(self.bar_piece(form, state)?); }
        piece.as_ref().map(|piece| &piece.band).ok_or_else(|| "status bar part required".into())
    }

    /// What the native parts show, read once for a bar: STATE's, the
    /// buffer's options, and the active region's size as `region-active-p'
    /// and `count-lines' see it.
    fn bar_facts(&mut self, state: &SpecState) -> Result<Facts> {
        let mut facts = Facts { line: state.line, column: state.column, start: state.start, end: state.end, begv: state.begv,
            zv: state.zv, z: state.z, modified: state.modified, read_only: self.known_on(Known::BufferReadOnly)?,
            line_numbers: self.known_on(Known::DisplayLineNumbers)?, size: self.known_on(Known::SizeIndicationMode)?, region: None };
        if !self.known_on(Known::MarkActive)? || !self.known_on(Known::TransientMarkMode)? { return Ok(facts); }
        let buffer = self.buffer_cell();
        let Some(marker) = self.buffer_mark_value(buffer) else { return Ok(facts) };
        let Some(mark) = self.marker_position_value(marker)?.integer_value().and_then(|m| usize::try_from(m).ok()) else { return Ok(facts) };
        let (start, end) = (state.point.min(mark), state.point.max(mark));
        if start == end { return Ok(facts); }
        let b = self.shown_text(buffer)?;
        let byte = |c: usize| b.byte_of_char(crate::coordinates::CharOffset(c.clamp(1, b.len_chars() + 1) - 1));
        let (from, to) = (byte(start)?, byte(end)?);
        let lines = b.line_of_byte(to)? - b.line_of_byte(from)? + usize::from(to.0 > from.0 && !b.newline_at(to.0 - 1));
        facts.region = Some((lines, end - start));
        Ok(facts)
    }

    /// Whether the variable K names is non-nil where it is read now.
    fn known_on(&mut self, k: Known) -> Result<bool> {
        let slot = self.known_slot(k);
        Ok(!matches!(self.variable_value(slot)?, Value::NIL | Value::UNBOUND))
    }

    /// The native parts' icons: each glyph variable's text (`GLYPHS').
    fn bar_icons(&mut self) -> Result<Icons> {
        let [narrow, modified, read_only, region] = GLYPHS.map(|name| {
            let slot = self.slot(name);
            let value = self.variable_value(slot).unwrap_or(Value::NIL);
            self.str_view(value).map(|s| String::from_utf8_lossy(s.bytes()).into_owned()).unwrap_or_default()
        });
        Ok(Icons { narrow, modified, read_only, region })
    }

    /// The marks of the DRAWN segments: each named one, a pill on its
    /// `romacs-pill' face's background, its text in its `romacs-pill-text'
    /// face's foreground, or its `romacs-pill-modified' face's while
    /// MODIFIED, under the faces of TABLE over BASE.
    pub(super) fn bar_segments(&self, drawn: &[(Range<usize>, usize)], table: &super::super::TableRef, base: &str, modified: bool) -> Vec<Segment> {
        let Some(super::super::BarParts(parts)) = &self.status_bar_parts else { return vec![] };
        let ft = self.face_table(table);
        let face = |name: &Option<String>| name.as_ref().and_then(|name| self.band_face(ft, name, base)).map(|h| ft.face(h));
        drawn.iter().filter_map(|(bytes, i)| {
            let seg = &parts.segs[*i];
            let [pill, text, when_modified] = &seg.pill;
            let pill = face(pill).map(|f| Pill { background: f.background, radius: PILL_RADIUS,
                foreground: modified.then(|| face(when_modified)).flatten().or_else(|| face(text)).map(|t| t.foreground) });
            Some(Segment { bytes: bytes.clone(), name: seg.name.clone()?, pill })
        }).collect()
    }

    /// What the bar last showed, as a band a click reads.
    pub(super) fn bar_click_band(&mut self) -> Result<Option<Band>> {
        let rule = self.width_rule()?;
        let Some(super::super::BarParts(parts)) = &self.status_bar_parts else { return Ok(None) };
        let mut band = Band::plain("", rule.clone());
        for shown in &parts.shown {
            match shown {
                Shown::Text(text) => band.append(&Band::plain(text, rule.clone())),
                Shown::Piece(i, j) => if let Part::Lisp(_, Some(piece)) = &parts.segs[*i].parts[*j] { band.append(&piece.band) },
            }
        }
        Ok(Some(band))
    }
}
