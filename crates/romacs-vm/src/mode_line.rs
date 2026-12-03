//! GNU's C mode-line engine: `display_mode_element` (`src/xdisp.c:28458`)
//! and `decode_mode_spec` (`src/xdisp.c:29429`), for the painted band
//! (`MODE_LINE_DISPLAY`) and for `format-mode-line`'s string
//! (`MODE_LINE_STRING`, `MODE_LINE_NOPROP`). The format is converted to an owned `Form` before
//! expansion. Executable object constants own collector-traced roots across
//! collecting `:eval` forms; window and buffer are re-read from rooted slots.
use crate::width_rule::WidthRule;
use crate::*;
use std::ops::Range;

#[path = "mode_line_pieces.rs"]
mod pieces;
pub(super) use pieces::Piece;
use pieces::Read;

/// GNU's `mode_line_target`: the band a window paints, or the string
/// `format-mode-line' returns, with face properties or without.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Target { Display, String, NoProp }

/// The text properties a mode line projects besides faces (VM2-G1B): a
/// string element's own, else an enclosing `:propertize''s. A
/// `format-mode-line' string carries them all, and so does the status bar
/// (`BandMarks' and its clicks read them, VM2-STATUS-BAR); a window's band
/// none.
const PROJECTED: [&str; 8] = ["local-map", "keymap", "help-echo", "romacs-segment", "romacs-icon", "romacs-pill", "romacs-pill-text", "romacs-pill-modified"];

/// The properties a window's header or mode line projects: a string's
/// `display', whose `(space ...)' the band shows as a stretch, as GNU's
/// display of a mode-line string does (VM2-MODE-LINE-STRETCH).
const BAND: [&str; 1] = ["display"];

/// The `:propertize' properties that make a construct one of the status
/// bar's segments, which owns all it expands to (`Band::segments').
const SEGMENT: [&str; 5] = ["romacs-segment", "romacs-pill", "romacs-pill-text", "romacs-pill-modified", "romacs-priority"];

/// A piece's projected properties, by name.
/// Each value is shared (`Arc', immutable, so a band is `Send'): a `:propertize''s values reach every piece
/// under it, merged with a string's own or not, as the one object they are
/// (`Vm::mode_line_string' makes each once).
pub(super) type Projected = std::sync::Arc<Vec<(&'static str, std::sync::Arc<Form>)>>;

/// An enclosing `:propertize''s properties the expansion keeps: its face,
/// and for a string its PROJECTED ones.
#[derive(Clone, Default)]
pub(super) struct Propertize {
    face: Option<String>,
    projected: Projected,
}

/// A propertized string's own properties from one character on.
#[derive(Clone, Default)]
struct Own {
    face: Option<String>,
    projected: Projected,
}

impl Band {
    /// Whether this is the status bar's band, which reads segments.
    fn marks(&self) -> bool { self.projected.contains(&"romacs-segment") }
}

/// `Send`, as a `Vm` moving to another thread needs its status bar's
/// last band (`Vm::status_bar_line`) to be.
const _: fn() = || { fn send<T: Send>() {} send::<Band>(); };

/// One expanded mode line: text plus face-name runs over its bytes.
#[derive(Clone)]
pub(super) struct Band {
    pub text: String,
    pub runs: Vec<(Range<usize>, String)>,
    /// A string's projected properties over its bytes.
    pub props: Vec<(Range<usize>, Projected)>,
    /// For the status bar, each `:propertize' construct's segment
    /// properties over all the bytes it expanded to, in expansion order.
    pub segments: Vec<(Range<usize>, Projected)>,
    /// The properties projected: all for a string, the painted ones for
    /// the status bar, none for a window's band.
    projected: &'static [&'static str],
    pub target: Target,
    /// GNU's `mode_line_elt_no` for a string: the count of elements entered
    /// so far, and the count each piece was stored under, its
    /// `mode-line-elt-no' property. A `format-mode-line' inside an `:eval'
    /// restarts the count, as GNU's global does.
    pub elt: i64,
    pub elts: Vec<(Range<usize>, i64)>,
    /// Where each string element's rendering starts in TEXT, ascending: a
    /// display property is seated again at each (display_string), so a
    /// stretch never spans two (`Vm::band_spaces').
    pub element_starts: Vec<usize>,
    /// Columns already built, and the most that can ever be shown. GNU's
    /// display_string stops at the window's last visible column
    /// (`xdisp.c:30105`); text past it is never produced, so no field width
    /// can make the band allocate more than this.
    cols: usize,
    max_cols: usize,
    /// How many columns a character takes (width_rule.rs), read once.
    pub(super) rule: WidthRule,
    /// The columns built in all, which `cols' restarts at an aligned
    /// zone, and whether anything was cut at `max_cols': a piece of the
    /// status bar spliced beside others is the band's only if nothing was
    /// (`pieces').
    width: usize,
    clipped: bool,
    /// While a piece of the status bar is expanded, what it reads.
    reads: Option<Vec<Read>>,
}

/// What `decode_mode_spec` reads from the window and its buffer, taken once
/// when the build starts (char positions are 1-based, as in Lisp).
pub(super) struct SpecState {
    pub buffer_name: String,
    pub start: usize,
    pub end: usize,
    pub begv: usize,
    pub zv: usize,
    pub z: usize,
    pub line: usize,
    pub column: usize,
    pub modified: bool,
    pub frame_cols: usize,
    /// keyboard.c command_loop_level: recursive edits, not minibuffers.
    pub command_loop_level: usize,
    /// The status bar's columns, which its `%-' fills; a painted band is
    /// clipped at four times them, or at `4 * frame_cols'.
    pub clip: Option<usize>,
    /// Whether a painted band is the status bar's: it projects the
    /// properties its painter reads (`BandMarks') and those a click reads
    /// (`local-map', `keymap', `help-echo').
    pub marks: bool,
}

/// Field widths and precisions, after GNU's C `int` wrap, are clamped here:
/// anything wider than the band's `4 * frame columns` is invisible anyway,
/// and the clamp keeps every column count in this file far from i64 overflow.
const MAX_FIELD: i64 = 1 << 20;

/// The slot where a `format-mode-line' leaves its final element count.
pub(super) const ELT_RESTARTED: &str = "#:vm2-mode-line-elt-no";

/// GNU `lots_of_dashes` (`xdisp.c:29426`).
const LOTS_OF_DASHES: usize = 140;

/// The first `max` characters of `s` (GNU `store_mode_line_string`'s
/// precision, which counts SCHARS).
fn char_prefix(s: &str, max: usize) -> &str {
    s.char_indices().nth(max).map_or(s, |(at, _)| &s[..at])
}

fn chars(s: &str) -> i64 {
    s.chars().count() as i64
}

/// Longest prefix of `s` no wider than `max` columns (GNU `c_string_width`
/// selecting a format string's literal run).
fn prefix<'s>(s: &'s str, max: usize, rule: &WidthRule) -> &'s str {
    let mut used = 0;
    for (at, c) in s.char_indices() {
        let w = rule.width(c as u32);
        if used + w > max {
            return &s[..at];
        }
        used += w;
    }
    s
}

/// GNU `pint2str`: right-justified decimal in WIDTH columns.
fn pint2str(width: i64, d: i64) -> String {
    format!("{:>1$}", d.max(0), width.max(0) as usize)
}

/// GNU `pint2hrstr` (`xdisp.c:29234`): 1.7k style, right-justified.
fn pint2hrstr(width: i64, d: i64) -> String {
    const POWER: [&str; 11] = ["", "k", "M", "G", "T", "P", "E", "Z", "Y", "R", "Q"];
    let (mut quotient, mut remainder, mut tenths, mut exponent) = (d.max(0), 0i64, -1i64, 0usize);
    if quotient >= 1000 {
        loop {
            remainder = quotient % 1000;
            quotient /= 1000;
            exponent += 1;
            if quotient < 1000 {
                break;
            }
        }
        if quotient <= 9 {
            tenths = remainder / 100;
            if remainder % 100 >= 50 {
                if tenths < 9 {
                    tenths += 1;
                } else {
                    quotient += 1;
                    tenths = if quotient == 10 { -1 } else { 0 };
                }
            }
        } else if remainder >= 500 {
            if quotient < 999 {
                quotient += 1;
            } else {
                quotient = 1;
                exponent += 1;
                tenths = 0;
            }
        }
    }
    let number = if tenths >= 0 { format!("{quotient}.{tenths}") } else { quotient.to_string() };
    format!("{number:>0$}{1}", width.max(0) as usize, POWER[exponent.min(10)])
}

/// GNU `percent99`.
fn percent99(n: usize, d: usize) -> usize {
    (((d as f64 - 1.0 + 100.0 * n as f64) / d as f64) as usize).min(99)
}

/// FORM's car and cdr, taken apart rather than copied.
fn split(form: Form) -> Option<(Form, Form)> {
    match form {
        Form::List(mut items) if !items.is_empty() => {
            let car = items.remove(0);
            Some((car, if items.is_empty() { Form::Sym("nil".into()) } else { Form::List(items) }))
        }
        Form::Dotted(mut items, tail) if !items.is_empty() => {
            let car = items.remove(0);
            Some((car, if items.is_empty() { *tail } else { Form::Dotted(items, tail) }))
        }
        _ => None,
    }
}

/// How `display_mode_element' treats a list by its car.
enum Head { Eval, Propertize, Symbol, Limit(i64), Each, Other }

/// Whether NAME is a constant that never lives in an ordinary value cell.
fn is_constant(name: &str) -> bool {
    name == "nil" || name == "t" || name.starts_with(':')
}

fn is_nil(form: &Form) -> bool {
    matches!(form, Form::Sym(s) if s == "nil")
}

fn is_cons(form: &Form) -> bool {
    matches!(form, Form::List(items) | Form::Dotted(items, _) if !items.is_empty())
}

/// What a `:propertize' PLIST gives the pieces inside it: its face and
/// the properties of NAMES it has; none without either.
fn propertize_of(plist: &Form, names: &'static [&'static str]) -> Option<std::sync::Arc<Propertize>> {
    let face = face_of(plist);
    let projected: Vec<(&'static str, std::sync::Arc<Form>)> = match plist {
        Form::List(items) if !names.is_empty() => items.chunks(2)
            .filter_map(|pair| match (&pair[0], pair.get(1)) {
                (Form::Sym(name), Some(value)) if !is_nil(value) => names.iter().find(|p| **p == name).map(|p| (*p, std::sync::Arc::new(value.clone()))),
                _ => None,
            }).collect(),
        _ => vec![],
    };
    (face.is_some() || !projected.is_empty()).then(|| std::sync::Arc::new(Propertize { face, projected: std::sync::Arc::new(projected) }))
}

/// Whether a `:propertize' PLIST has the property NAME.
fn plist_has(plist: &Form, name: &str) -> bool {
    matches!(plist, Form::List(items) if items.chunks(2).any(|pair| matches!(&pair[0], Form::Sym(n) if n == name)))
}

/// OUTER's projected properties over OWN's: an enclosing `:propertize'
/// wins (display_mode_element), else the string's own show.
fn merged(outer: Option<&Propertize>, own: Option<&Own>) -> Option<Projected> {
    let outer = outer.map(|o| &o.projected).filter(|p| !p.is_empty());
    let own = own.map(|o| &o.projected).filter(|p| !p.is_empty());
    match (outer, own) {
        (None, None) => None,
        (Some(p), None) | (None, Some(p)) => Some(p.clone()),
        (Some(outer), Some(own)) => Some(std::sync::Arc::new(outer.iter().cloned()
            .chain(own.iter().filter(|(name, _)| !outer.iter().any(|(o, _)| o == name)).cloned()).collect())),
    }
}

/// The `face` of a `:propertize` plist: a face symbol, or the first symbol of
/// a face list. Anonymous face specs are not projected (VM2-G1B).
fn face_of(props: &Form) -> Option<String> {
    let Form::List(items) = props else { return None };
    let value = items.chunks(2).find(|pair| matches!(&pair[0], Form::Sym(s) if s == "face"))?.get(1)?;
    match value {
        Form::Sym(s) if s != "nil" => Some(s.clone()),
        Form::List(faces) => faces.iter().find_map(|f| match f {
            Form::Sym(s) if s != "nil" && !s.starts_with(':') => Some(s.clone()),
            _ => None,
        }),
        _ => None,
    }
}

impl Band {
    /// An empty band for TARGET, projecting PROJECTED, at most MAX_COLS wide.
    fn new(target: Target, projected: &'static [&'static str], max_cols: usize, rule: WidthRule) -> Band {
        Band { text: String::new(), runs: vec![], props: vec![], segments: vec![], projected, target, elt: 0, elts: vec![],
               element_starts: vec![], cols: 0, max_cols, rule, width: 0, clipped: false, reads: None }
    }
    /// Note READ while a piece is expanded.
    fn note(&mut self, read: Read) {
        if let Some(reads) = &mut self.reads { reads.push(read); }
    }
    /// The band without the bytes of DROP, disjoint ranges in order: its
    /// text, and every range over it moved to the text left, a range
    /// left empty gone.
    pub(super) fn drop_ranges(&mut self, drop: &[Range<usize>]) {
        // Bytes dropped before each range, to move a position by one search.
        let mut before = Vec::with_capacity(drop.len());
        let mut total = 0;
        for range in drop { before.push(total); total += range.len(); }
        let moved = |at: usize| {
            let k = drop.partition_point(|r| r.start < at);
            if k == 0 { return at; }
            let last = &drop[k - 1];
            at - before[k - 1] - (at.min(last.end) - last.start)
        };
        let mut text = String::with_capacity(self.text.len());
        let mut next = 0;
        for (at, ch) in self.text.char_indices() {
            while next < drop.len() && drop[next].end <= at { next += 1; }
            if drop.get(next).is_some_and(|r| r.contains(&at)) { continue; }
            text.push(ch);
        }
        fn remap<T>(ranges: &mut Vec<(Range<usize>, T)>, moved: &dyn Fn(usize) -> usize) {
            for (range, _) in ranges.iter_mut() { *range = moved(range.start)..moved(range.end); }
            ranges.retain(|(range, _)| !range.is_empty());
        }
        remap(&mut self.runs, &moved);
        remap(&mut self.props, &moved);
        remap(&mut self.segments, &moved);
        remap(&mut self.elts, &moved);
        self.text = text;
    }
    /// `n` columns of padding, never more than can still be shown.
    fn pad(&mut self, n: i64, face: Option<&String>) {
        let n = usize::try_from(n).unwrap_or(0);
        let room = self.max_cols.saturating_sub(self.cols);
        if n > room { self.clipped = true; }
        self.push(&" ".repeat(n.min(room)), face, None);
    }

    /// An element's own padding, which GNU stores with no element number.
    fn pad_element(&mut self, n: i64) {
        let begin = self.text.len();
        self.pad(n, None);
        if self.elts.last().is_some_and(|(range, _)| range.start >= begin) { self.elts.pop(); }
    }

    /// Append text. A painted band clips it at `max_cols` and shows control
    /// characters as GNU's `^X`; a string keeps them all
    /// (`store_mode_line_string`, `store_mode_line_noprop`).
    fn push(&mut self, s: &str, face: Option<&String>, projected: Option<&Projected>) {
        let begin = self.text.len();
        if self.target == Target::Display { self.push_clipped(s) } else { self.text.push_str(s) }
        if self.text.len() == begin || self.target == Target::NoProp { return; }
        if let Some(face) = face { self.runs.push((begin..self.text.len(), face.clone())); }
        if self.target == Target::String { self.elts.push((begin..self.text.len(), self.elt)); }
        if let Some(projected) = projected { self.props.push((begin..self.text.len(), projected.clone())); }
    }

    /// Append S in an enclosing `:propertize' OUTER over a string's OWN
    /// properties there.
    fn push_piece(&mut self, s: &str, outer: Option<&Propertize>, own: Option<&Own>) {
        let face = outer.and_then(|o| o.face.as_ref()).or_else(|| own.and_then(|o| o.face.as_ref()));
        self.push(s, face, merged(outer, own).as_ref());
    }

    /// Append S, the characters from START of a string whose own
    /// properties are OWN (`ml_own_props'), each run in its own.
    fn push_own(&mut self, s: &str, own: &[(usize, Own)], start: usize, outer: Option<&Propertize>) {
        let mut run = own.partition_point(|(at, _)| *at <= start).saturating_sub(1);
        let mut from = 0;
        for (k, (at, _)) in s.char_indices().enumerate() {
            // Character K of S is the string's character START + K.
            if own.get(run + 1).is_some_and(|(next, _)| start + k >= *next) {
                if at > from { self.push_piece(&s[from..at], outer, Some(&own[run].1)); }
                from = at;
                while own.get(run + 1).is_some_and(|(next, _)| start + k >= *next) { run += 1; }
            }
        }
        if from < s.len() { self.push_piece(&s[from..], outer, Some(&own[run].1)); }
    }

    fn push_clipped(&mut self, s: &str) {
        for c in s.chars() {
            let (shown, w) = match c {
                '\u{0}'..='\u{1f}' | '\u{7f}' => ([Some('^'), Some(char::from((c as u8) ^ 0x40))], 2),
                _ => ([Some(c), None], self.rule.width(c as u32)),
            };
            if self.cols + w > self.max_cols {
                self.cols = self.max_cols;
                self.clipped = true;
                break;
            }
            self.cols += w;
            self.width += w;
            self.text.extend(shown.into_iter().flatten());
        }
    }
}

/// The own properties of character K of a string whose own are OWN.
fn own_at(own: &[(usize, Own)], k: usize) -> Option<&Own> {
    own[..own.partition_point(|(at, _)| *at <= k)].last().map(|(_, own)| own)
}

impl Vm {
    /// SYMBOL's value as a form, None while it is void; the read noted in
    /// BAND (`Band::note').
    fn ml_form_symbol_value(&mut self, band: &mut Band, symbol: &Form) -> Result<Option<Form>> {
        let (slot, own) = match symbol {
            Form::Sym(name) if is_constant(name) => return Ok(Some(Form::Sym(name.clone()))),
            Form::Sym(name) => (self.slot(name), name.starts_with("romacs-mode-line-")),
            Form::Generated(id) => (self.generated_symbol(*id).index(7)? - 1, false),
            _ => return Ok(None),
        };
        let value = self.variable_value(slot)?;
        band.note(Read::Var(slot, value.0));
        Ok((value != Value::UNBOUND).then(|| self.ml_slot_form(slot, value, own)))
    }

    fn ml_symbol_value(&mut self, name: &str) -> Result<Option<Form>> {
        if is_constant(name) {
            return Ok(Some(Form::Sym(name.into())));
        }
        let slot = self.slot(name);
        let value = self.variable_value(slot)?;
        Ok((value != Value::UNBOUND).then(|| self.ml_slot_form(slot, value, name.starts_with("romacs-mode-line-"))))
    }

    /// VALUE, SLOT's, as a form. Romacs's own segments (OWN,
    /// lisp/ui/romacs-mode-line.el) are set, never edited in place: each is
    /// converted once while it holds the same object. Any other variable
    /// is read as it is now, as GNU does.
    fn ml_slot_form(&mut self, slot: usize, value: Value, own: bool) -> Form {
        if !own { return self.mode_line_form(value); }
        if let Some((known, form)) = self.mode_line_forms.get(&slot) && *known == value { return form.clone(); }
        let form = self.mode_line_form(value);
        self.mode_line_forms.insert(slot, (value, form.clone()));
        form
    }

    /// VALUE, a window's mode-line format, as the expander's form: Romacs's
    /// own `romacs-mode-line-format' converted once while it is that
    /// object (`ml_symbol_value'), any other format as it is now.
    pub(super) fn band_format_form(&mut self, value: Value) -> Form {
        let slot = self.slot("romacs-mode-line-format");
        if self.var(slot) == value && value != Value::NIL && value != Value::UNBOUND {
            if let Some((known, form)) = self.mode_line_forms.get(&slot) && *known == value { return form.clone(); }
            let form = self.mode_line_form(value);
            self.mode_line_forms.insert(slot, (value, form.clone()));
            return form;
        }
        self.mode_line_form(value)
    }
    /// Preserve executable object constants in collector-traced handles.
    pub(super) fn mode_line_form(&self, value: Value) -> Form {
        self.expansion_form(value, 0).unwrap_or(Form::Vector(vec![]))
    }

    /// A string element's text. A string with text properties reaches the
    /// expander as an object (`expansion_form`), as GNU's `propertize`d
    /// mode-line strings do; it expands as its text, and its own faces come
    /// and the properties a string projects from `ml_own_props' (VM2-G1B).
    fn ml_string(&self, elt: &Form) -> Result<Option<String>> {
        Ok(match elt {
            Form::String(s) => Some(s.clone()),
            Form::Bytes(b) => Some(String::from_utf8_lossy(b).into_owned()),
            Form::Object(object) => {
                let value = object.value(self)?;
                match self.object_if(value) {
                    Some(data::Object::String(_)) => Some(String::from_utf8_lossy(&self.string_bytes(value)?).into_owned()),
                    _ => None,
                }
            }
            _ => None,
        })
    }

    /// A propertized string element's own properties: GNU merges an
    /// enclosing `:propertize''s PROPS onto them unless the element is
    /// risky (display_mode_element), so each character shows its `face'
    /// (a symbol, or a face list's first one) where PROPS give none, and
    /// the properties of NAMES (`Band::projected') where PROPS do
    /// not give them. Runs, each from its first character; None when no
    /// character has any, or a band's PROPS give its face.
    fn ml_own_props(&mut self, elt: &Form, props: Option<&Propertize>, risky: bool, names: &'static [&'static str]) -> Result<Option<Vec<(usize, Own)>>> {
        if risky || (names.is_empty() && props.is_some_and(|p| p.face.is_some())) { return Ok(None); }
        let Form::Object(object) = elt else { return Ok(None) };
        let value = object.value(self)?;
        // A string without properties shows none; of NAMES, only those it
        // carries somewhere are read per run.
        let names: Vec<&'static str> = match self.object_if(value) {
            Some(data::Object::String(s)) if !s.properties.is_empty() => names.iter().copied().filter(|name| self.property_key(name).is_some_and(|key| s.properties.has_key(key))).collect(),
            _ => return Ok(None),
        };
        if self.string_bytes(value)?.is_empty() { return Ok(None); }
        let face = self.intern("face");
        let keys: Vec<Value> = names.iter().map(|name| self.intern(name)).collect();
        let mut runs: Vec<(usize, Own)> = vec![];
        for start in self.property_run_starts(value).map_err(crate::forwarded::fault_text)? {
            let v = self.property_textget(value, start, face).map_err(crate::forwarded::fault_text)?;
            let mut projected = vec![];
            for (&name, &key) in names.iter().zip(&keys) {
                let v = self.property_textget(value, start, key).map_err(crate::forwarded::fault_text)?;
                if v != Value::NIL { projected.push((name, std::sync::Arc::new(Form::Object(crate::handle::FormObject::new(self, v))))); }
            }
            let own = Own { face: self.ml_face_name(v), projected: std::sync::Arc::new(projected) };
            let same = runs.last().is_some_and(|(_, last)| last.face == own.face && last.projected.is_empty() && own.projected.is_empty());
            if !same { runs.push((start as usize, own)); }
        }
        Ok(runs.iter().any(|(_, own)| own.face.is_some() || !own.projected.is_empty()).then_some(runs))
    }

    /// A `face' property's name: a symbol, or a face list's first symbol.
    pub(crate) fn ml_face_name(&self, value: Value) -> Option<String> {
        let name = |v: Value| (v.tag() == 7 && v != Value::NIL).then(|| v.index(7).ok())
            .flatten().and_then(|i| self.symbol_names.get(i.saturating_sub(1)).cloned())
            .filter(|n| !n.starts_with(':'));
        let mut tail = value;
        if value.tag() != 3 { return name(value); }
        while let Ok((head, rest)) = self.cons_pair(tail) {
            if let Some(found) = name(head) { return Some(found); }
            tail = rest;
        }
        None
    }

    /// GNU's C `Fget (elt, Qrisky_local_variable)`, read in place: compiling
    /// a `get' request for every symbol of every mode line made each redisplay
    /// retire enough request code to force a collection every few keys.
    fn ml_risky_marked(&mut self, symbol: &Form) -> bool {
        let symbol = match symbol {
            Form::Sym(name) => self.intern(name),
            Form::Generated(id) => self.generated_symbol(*id),
            _ => return false,
        };
        let key = self.intern("risky-local-variable");
        self.symbol_property(symbol, key).is_ok_and(|v| v != Value::NIL)
    }

    /// The element count a `format-mode-line' inside an `:eval' left, once
    /// it restarted GNU's global count.
    fn ml_elt_restarted(&mut self) -> Option<i64> {
        let slot = self.slot(ELT_RESTARTED);
        let n = self.var(slot).integer_value();
        self.set_var(slot, Value::UNBOUND);
        n
    }

    /// The treatment of the list FORM, a cons, by its car.
    fn ml_head(&self, form: &Form) -> Result<Head> {
        let (Form::List(items) | Form::Dotted(items, _)) = form else { return Ok(Head::Other) };
        let car = &items[0];
        let string_car = self.ml_string(car)?.is_some();
        Ok(match car {
            Form::Sym(s) if s == ":eval" => Head::Eval,
            Form::Sym(s) if s == ":propertize" => Head::Propertize,
            Form::Sym(_) | Form::Generated(_) => Head::Symbol,
            Form::Int(lim) => Head::Limit(*lim),
            Form::String(_) | Form::Bytes(_) | Form::List(_) | Form::Dotted(..) | Form::Object(_)
                if string_car || !matches!(car, Form::Object(_)) => Head::Each,
            _ => Head::Other,
        })
    }

    /// Expand a whole mode-line format for the window whose buffer is current.
    pub(super) fn mode_line_band(&mut self, format: &Form, state: &SpecState) -> Result<Band> {
        self.display_state.stats.bands += 1;
        self.mode_line_expand(format, state, Target::Display)
    }

    pub(super) fn mode_line_expand(&mut self, format: &Form, state: &SpecState, target: Target) -> Result<Band> {
        // The status bar's painter clips what it shows (a right side shows
        // whole), so its text is clipped where a window band's is.
        let max_cols = if target == Target::Display { 4 * state.clip.unwrap_or(state.frame_cols) } else { usize::MAX };
        let projected: &'static [&'static str] = match target {
            Target::String => &PROJECTED,
            Target::Display if state.marks => &PROJECTED,
            Target::Display => &BAND,
            Target::NoProp => &[],
        };
        let mut band = Band::new(target, projected, max_cols, self.width_rule()?);
        self.mode_line_element(&mut band, state, 0, 0, 0, format.clone(), None, false)?;
        Ok(band)
    }

    #[allow(clippy::too_many_arguments)] // GNU's display_mode_element signature
    fn mode_line_element(
        &mut self,
        band: &mut Band,
        state: &SpecState,
        mut depth: usize,
        mut field_width: i64,
        mut precision: i64,
        mut elt: Form,
        mut props: Option<std::sync::Arc<Propertize>>,
        mut risky: bool,
    ) -> Result<i64> {
        if band.text.len() > 1 << 16 {
            return Err("mode-line expansion limit".into());
        }
        let mut n = 0i64;
        let mut literal = false;
        loop {
            // `tail_recurse' too counts as entering an element.
            if band.target == Target::String { band.elt += 1; }
            if depth > 100 {
                elt = Form::String("*too-deep*".into());
            }
            depth += 1;
            if let Some(s) = self.ml_string(&elt)? {
                // A start stays only if the element renders text: an empty
                // one (a `%M' of "") seats nothing, so it splits no stretch.
                let start = band.text.len();
                let seated = band.element_starts.last() != Some(&start);
                if seated { band.element_starts.push(start); }
                // GNU replaces a risky string's properties with PROPS and
                // otherwise merges PROPS onto the string's own: where PROPS
                // has no face, the string's own faces show.
                // The status bar reads a string's own projected properties;
                // a window's band its faces and `display'.
                let own_names: &'static [&'static str] = match band.target {
                    Target::String | Target::Display => band.projected,
                    Target::NoProp => &[],
                };
                let own = self.ml_own_props(&elt, props.as_deref(), risky, own_names)?;
                if literal {
                    // GNU `store_mode_line_string`: precision and N count characters.
                    let shown = if precision - n > 0 { char_prefix(&s, (precision - n) as usize) } else { &s };
                    n += chars(shown);
                    match &own { Some(own) => band.push_own(shown, own, 0, props.as_deref()), None => band.push_piece(shown, props.as_deref(), None) }
                    if seated && band.text.len() == start { band.element_starts.pop(); }
                    break;
                }
                let mut rest = s.split('\0').next().unwrap_or_default();
                while (precision <= 0 || n < precision) && !rest.is_empty() {
                    if !rest.starts_with('%') {
                        let percent = rest.find('%').unwrap_or(rest.len());
                        let segment = &rest[..percent];
                        // `c_string_width` selects by columns; the selected
                        // substring then counts its characters (`xdisp.c` MODE_LINE_STRING).
                        let shown = if precision > 0 { prefix(segment, (precision - n) as usize, &band.rule) } else { segment };
                        n += chars(shown);
                        match &own {
                            // The segment's first character's index in S.
                            Some(own) => band.push_own(shown, own, chars(&s[..rest.as_ptr() as usize - s.as_ptr() as usize]) as usize, props.as_deref()),
                            None => band.push_piece(shown, props.as_deref(), None),
                        }
                        rest = &rest[percent..];
                        continue;
                    }
                    // rest starts with '%'. Its expansion takes the string's
                    // own face there (xdisp.c display_mode_element takes the
                    // text properties at the construct's offset).
                    let at = own.as_deref().and_then(|own| own_at(own, chars(&s[..rest.as_ptr() as usize - s.as_ptr() as usize]) as usize));
                    let face = props.as_deref().and_then(|p| p.face.as_ref()).or_else(|| at.and_then(|o| o.face.as_ref()));
                    rest = &rest[1..];
                    let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
                    // GNU accumulates the width in a C `int` (`xdisp.c:28663`);
                    // 32.0.50 wraps it modulo 2^32 (`gnu/field-wrap.txt`).
                    let mut field = i64::from(rest[..digits].bytes()
                        .fold(0i32, |f, d| f.wrapping_mul(10).wrapping_add(i32::from(d - b'0'))))
                        .min(MAX_FIELD);
                    rest = &rest[digits..];
                    if field_width - n > 0 && field > field_width - n {
                        field = field_width - n;
                    }
                    let prec = precision - n;
                    let Some(c) = rest.chars().next() else { break };
                    rest = &rest[c.len_utf8()..];
                    if c == 'M' {
                        let value = self.ml_form_symbol_value(band, &Form::Sym("global-mode-string".into()))?.unwrap_or(Form::Sym("nil".into()));
                        n += self.mode_line_element(band, state, depth, field, prec, value, props.clone(), risky)?;
                        continue;
                    }
                    let spec = self.decode_mode_spec(state, c, field, band.target)?;
                    if band.reads.is_some() {
                        // `%s' and `%@' run Lisp, which no read set covers.
                        band.note(if matches!(c, 's' | '@') { Read::Untracked } else { Read::Spec(c, field, spec.clone()) });
                    }
                    let shown = if prec > 0 { char_prefix(&spec, prec as usize) } else { spec.as_str() };
                    let mut written = chars(shown);
                    band.push_piece(shown, props.as_deref(), at);
                    if field > written {
                        band.pad(field - written, face);
                        written = field;
                    }
                    n += written;
                }
                if seated && band.text.len() == start { band.element_starts.pop(); }
                break;
            }
            // ELT is taken, not copied: each arm moves its parts on.
            match std::mem::replace(&mut elt, Form::Sym(String::new())) {
                symbol @ (Form::Sym(_) | Form::Generated(_)) => {
                    if !risky && !self.ml_risky_marked(&symbol) {
                        risky = true;
                    }
                    let Some(value) = self.ml_form_symbol_value(band, &symbol)? else { break };
                    if self.ml_string(&value)?.is_some() {
                        literal = true;
                    }
                    if value.name().ok().is_some_and(|name| symbol.name().ok() == Some(name)) {
                        break;
                    }
                    elt = value;
                }
                form @ (Form::List(_) | Form::Dotted(..)) if is_cons(&form) => {
                    let head = self.ml_head(&form)?;
                    let (car, cdr) = split(form).expect("cons");
                    match head {
                        Head::Eval => {
                            if risky {
                                break;
                            }
                            if let Some((expression, _)) = split(cdr) {
                                band.note(Read::Untracked);
                                // GNU `dsafe_eval`: an error displays as nil.
                                self.ml_elt_restarted();
                                self.display_state.mode_line_evals += 1;
                                // REENTRY(eval_datum_raw, rooted): elements are forms with rooted objects; the window and buffer are #: slots (display.rs)
                                let spec = match self.eval_datum_raw(&expression) {
                                    Ok(value) => self.mode_line_form(value),
                                    Err(error) => {
                                        self.display_state.diagnostics.get_mut().push(format!(":eval: {error}"));
                                        Form::Sym("nil".into())
                                    }
                                };
                                if band.target == Target::String && let Some(n) = self.ml_elt_restarted() { band.elt = n; }
                                n += self.mode_line_element(band, state, depth, field_width - n, precision - n, spec, props.clone(), risky)?;
                            }
                            break;
                        }
                        Head::Propertize => {
                            if risky {
                                break;
                            }
                            if let Some((inner, plist)) = split(cdr) {
                                let start = band.text.len();
                                // In the status bar a construct naming a segment
                                // owns all it expands to (`Band::segments').
                                let segment = (band.target == Target::Display && band.marks()
                                               && plist_has(&plist, "romacs-segment"))
                                    .then(|| propertize_of(&plist, &SEGMENT)).flatten().map(|p| p.projected.clone());
                                // The bar's painter lays out the zone a `centre-align'
                                // or `right-align' marker starts on its own and
                                // shows it whole: it gets its own columns, however
                                // long the zone before it ran.
                                if segment.as_ref().is_some_and(|s| s.iter().any(|(name, v)| *name == "romacs-segment" && matches!(&**v, Form::Sym(v) if v == "right-align" || v == "centre-align"))) {
                                    band.cols = 0;
                                }
                                n += self.mode_line_element(band, state, depth, field_width - n, precision - n, inner, propertize_of(&plist, band.projected), risky)?;
                                if let Some(projected) = segment && band.text.len() > start {
                                    band.segments.push((start..band.text.len(), projected));
                                }
                            }
                            break;
                        }
                        Head::Symbol => {
                            let truthy = self.ml_form_symbol_value(band, &car)?.is_some_and(|v| !is_nil(&v));
                            let Some((then, rest)) = split(cdr) else {
                                elt = Form::String("*invalid*".into());
                                continue;
                            };
                            if truthy {
                                elt = then;
                                continue;
                            }
                            if is_nil(&rest) {
                                break;
                            }
                            let Some((otherwise, _)) = split(rest) else {
                                elt = Form::String("*invalid*".into());
                                continue;
                            };
                            elt = otherwise;
                        }
                        Head::Limit(lim) => {
                            // `int lim = XFIXNUM (car)` (`xdisp.c:28879`): the low 32 bits.
                            let lim = i64::from(lim as i32).clamp(-MAX_FIELD, MAX_FIELD);
                            elt = cdr;
                            if lim < 0 {
                                precision = if precision <= 0 { -lim } else { precision.min(-lim) };
                            } else if lim > 0 {
                                let lim = if precision > 0 { precision.min(lim) } else { lim };
                                field_width = field_width.max(lim);
                            }
                        }
                        Head::Each => {
                            // The elements of the list (a dotted tail is not one).
                            let mut items = vec![car];
                            match cdr {
                                Form::List(rest) | Form::Dotted(rest, _) => items.extend(rest),
                                _ => {}
                            }
                            let count = items.len();
                            for (index, item) in items.into_iter().enumerate() {
                                if 0 < precision && precision <= n {
                                    break;
                                }
                                let last = index + 1 == count;
                                n += self.mode_line_element(band, state, depth, if last { field_width - n } else { 0 }, precision - n, item, props.clone(), risky)?;
                            }
                            break;
                        }
                        Head::Other => break,
                    }
                }
                _ => {
                    elt = Form::String("*invalid*".into());
                }
            }
        }
        if field_width > 0 && n < field_width {
            band.pad_element(field_width - n);
            n = field_width;
        }
        Ok(n)
    }

    /// GNU `decode_mode_spec` for the current (window's) buffer.
    fn decode_mode_spec(&mut self, state: &SpecState, c: char, field: i64, target: Target) -> Result<String> {
        let width = field.min(4 * state.frame_cols as i64);
        let read_only = self.ml_symbol_value("buffer-read-only")?.is_some_and(|v| !is_nil(&v));
        // Unibyte characters are bytes, not UTF-8 sequences. Preserve ASCII
        // and paint high bytes as GNU's default octal glyphs.
        let unibyte = |bytes: &[u8]| -> String { bytes.iter().map(|&b| {
            if b.is_ascii() { char::from(b).to_string() } else { format!("\\{b:03o}") }
        }).collect() };
        // A unibyte string value reaches here as an object.
        let string_of = |vm: &Self, value: Option<Form>| -> Result<String> { Ok(match value {
            Some(Form::String(s)) => s,
            Some(Form::Bytes(bytes)) => unibyte(&bytes),
            Some(Form::Object(object)) => match vm.str_view(object.value(vm)?) {
                Some(view) if view.is_multibyte() => String::from_utf8_lossy(view.bytes()).into_owned(),
                Some(view) => unibyte(view.bytes()),
                None => String::new(),
            },
            _ => String::new(),
        }) };
        let (top, bottom, begv, zv) = (state.start, state.end, state.begv, state.zv);
        Ok(match c {
            '*' if read_only => "%".into(),
            '*' | '&' => if state.modified { "*" } else { "-" }.into(),
            '+' => if state.modified { "*" } else if read_only { "%" } else { "-" }.into(),
            '%' => "%".into(),
            '[' if state.command_loop_level > 5 => "[[[... ".into(),
            ']' if state.command_loop_level > 5 => " ...]]]".into(),
            '[' | ']' => c.to_string().repeat(state.command_loop_level),
            // A string's dashes are "infinitely long" as two.
            '-' if target != Target::Display => "--".into(),
            // The status bar has no dashes: they would fill it (VM2-STATUS-BAR).
            '-' if state.clip.is_some() => String::new(),
            '-' => "-".repeat(if field <= 0 || field as usize > LOTS_OF_DASHES { 4 * state.frame_cols - 1 } else { LOTS_OF_DASHES }),
            'b' => state.buffer_name.clone(),
            'c' => pint2str(width, state.column as i64),
            'C' => pint2str(width, state.column as i64 + 1),
            'e' => String::new(),
            // No frame title or explicit name on a window frame.
            'F' => "Emacs".into(),
            'f' => { let name = self.ml_symbol_value("buffer-file-name")?; string_of(self, name)? }
            'i' => pint2str(width, (zv - begv) as i64),
            'I' => pint2hrstr(width, (zv - begv) as i64),
            'l' => pint2str(width, state.line as i64),
            'm' => { let name = self.ml_symbol_value("mode-name")?; string_of(self, name)? }
            'n' => if begv > 1 || zv < state.z { " Narrow" } else { "" }.into(),
            'o' => if zv <= bottom {
                if top <= begv { "All" } else { "Bottom" }.into()
            } else if top <= begv {
                "Top".into()
            } else {
                format!("{:2}%", percent99(top - begv, (top - begv) + (zv - bottom)))
            },
            'p' => if bottom >= zv {
                if top <= begv { "All" } else { "Bottom" }.into()
            } else if top <= begv {
                "Top".into()
            } else {
                format!("{:2}%", percent99(top - begv, zv - begv))
            },
            'P' => if zv <= bottom {
                if top <= begv { "All" } else { "Bottom" }.into()
            } else {
                let percent = percent99(bottom - begv, zv - begv);
                if begv < top { format!("{percent:2}%") } else { format!("Top{percent:2}%") }
            },
            'q' => {
                if top <= begv && zv <= bottom {
                    "All   ".into()
                } else {
                    let top = if top <= begv { 0 } else { percent99(top - begv, zv - begv) };
                    let bottom = if zv <= bottom { 100 } else { percent99(bottom - begv, zv - begv) };
                    if top == bottom { format!("{top}%") } else { format!("{top}-{bottom}%") }
                }
            }
            // The status of the buffer's process (xdisp.c:29813).
            's' => {
                let process = Form::List(vec![Form::Sym("get-buffer-process".into()), Form::List(vec![Form::Sym("current-buffer".into())])]);
                let form = Form::List(vec![
                    Form::Sym("let".into()),
                    Form::List(vec![Form::List(vec![Form::Sym("process".into()), process])]),
                    Form::List(vec![
                        Form::Sym("if".into()),
                        Form::Sym("process".into()),
                        Form::List(vec![Form::Sym("symbol-name".into()), Form::List(vec![Form::Sym("process-status".into()), Form::Sym("process".into())])]),
                        Form::String("no process".into()),
                    ]),
                ]);
                self.display_state.mode_line_evals += 1;
                // REENTRY(eval_datum_raw, clean): constant forms (%@, %s); the window and buffer are #: slots (display.rs); %s reads only the result
                match self.eval_datum_raw(&form) {
                    Ok(value) => { let form = self.mode_line_form(value); string_of(self, Some(form))? }
                    Err(_) => "no process".into(),
                }
            }
            '@' => {
                let form = crate::Form::List(vec![
                    Form::Sym("and".into()),
                    Form::List(vec![Form::Sym("stringp".into()), Form::Sym("default-directory".into())]),
                    Form::List(vec![Form::Sym("fboundp".into()), Form::List(vec![Form::Sym("quote".into()), Form::Sym("file-remote-p".into())])]),
                    Form::List(vec![Form::Sym("file-remote-p".into()), Form::Sym("default-directory".into())]),
                ]);
                self.display_state.mode_line_evals += 1;
                // REENTRY(eval_datum_raw, clean): constant forms (%@, %s); the window and buffer are #: slots (display.rs); %s reads only the result
                if self.eval_datum_raw(&form).is_ok_and(|v| v != Value::NIL) { "@" } else { "-" }.into()
            }
            // A window-system frame shows the buffer's coding system
            // (xdisp.c:29840). The initial terminal keeps GNU's "not yet
            // decided" mnemonics (`decode_mode_spec_coding`).
            'z' | 'Z' if self.frame_type() != Value::TRUE => {
                let multibyte = !matches!(self.object_if(self.buffer_cell()), Some(crate::data::Object::ByteBuffer(_)));
                let slot = self.slot("buffer-file-coding-system");
                let coding = self.variable_value(slot)?;
                let coding = if coding == Value::UNBOUND { Value::NIL } else { coding };
                self.mode_spec_coding(coding, multibyte, c == 'Z')?
            }
            'z' => "-".into(),
            'Z' => {
                let mnemonic = self.ml_symbol_value("eol-mnemonic-undecided")?;
                format!("-{}", if matches!(mnemonic, Some(Form::String(_) | Form::Bytes(_) | Form::Object(_))) {
                    string_of(self, mnemonic)?
                } else {
                    ":".into()
                })
            },
            _ => String::new(),
        })
    }
}
