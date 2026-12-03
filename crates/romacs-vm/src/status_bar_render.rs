//! Direct Rust status bar renderer (V21R): compiles `romacs-status-bar-segments'
//! once per spec revision, caches bar faces per `(face_revision, table_id)' and
//! icons via `romacs-icons.el', and renders built-in segments from plain Rust
//! state with zero Lisp evaluation per redisplay.
use super::mode_line::{self, Band, Target};
use crate::{coordinates::ByteOffset, data::Object, width_rule::WidthRule, *};
use romacs_layout_input::{BandMarks, Face, FaceHandle, FaceRun, Pill, Segment, StatusBarSnapshot, TextSlice};
use std::{borrow::Cow, fmt::Write as _};

const PILL_RADIUS: u32 = 6;
const ICON_NARROW: usize = 0;
const ICON_MODIFIED: usize = 1;
const ICON_READ_ONLY: usize = 2;
const ICON_REGION: usize = 3;
const ICON_RECORD: usize = 4;
const ICON_OVERWRITE: usize = 5;
const ICON_BRANCH: usize = 6;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Builtin {
    State, Position, Selection, Buffer, ModeIcon, BufferName, Narrow, Modified,
    Vc, MajorMode, Process, MinorModes, GlobalMode, CentreAlign, RightAlign,
}

const BUILTINS: [(&str, Builtin, Option<i64>); 15] = [
    ("state", Builtin::State, None), ("position", Builtin::Position, Some(80)),
    ("selection", Builtin::Selection, Some(75)), ("buffer", Builtin::Buffer, None),
    ("mode-icon", Builtin::ModeIcon, None), ("buffer-name", Builtin::BufferName, None),
    ("narrow", Builtin::Narrow, None), ("modified", Builtin::Modified, None),
    ("vc", Builtin::Vc, Some(60)), ("major-mode", Builtin::MajorMode, None),
    ("process", Builtin::Process, None), ("minor-modes", Builtin::MinorModes, Some(50)),
    ("global-mode", Builtin::GlobalMode, Some(40)), ("centre-align", Builtin::CentreAlign, None),
    ("right-align", Builtin::RightAlign, None),
];

impl Builtin {
    fn from_name(name: &str) -> Option<Self> { BUILTINS.iter().find(|(n, _, _)| *n == name).map(|(_, b, _)| *b) }
    fn meta(self) -> (&'static str, Option<i64>) {
        BUILTINS.iter().find(|(_, b, _)| *b == self).map_or(("", None), |&(n, _, p)| (n, p))
    }
}

pub(super) enum BarItem {
    Builtin(Builtin),
    Literal(String),
    Var { name: String, slot: usize, face: Option<String>, pill: Option<String>, pill_text: Option<String>, priority: Option<i64> },
}

struct BarFaces {
    key: (u64, u64),
    base_name: &'static str,
    palette: Vec<Face>,
    by_name: Vec<(String, Option<FaceHandle>)>,
    colors: Vec<(String, Option<([u8; 3], [u8; 3])>)>,
}

impl BarFaces {
    fn for_table(vm: &Vm, ft: &super::super::FaceTable, key: (u64, u64)) -> Result<Self> {
        let base_name = if vm.named(ft, "mode-line-active").is_some() { "mode-line-active" } else { "mode-line" };
        let base = vm.named(ft, base_name).ok_or("mode-line face required")?;
        Ok(Self { key, base_name, palette: vec![ft.face(base)], by_name: Vec::with_capacity(8), colors: Vec::with_capacity(8) })
    }
    fn resolve(&mut self, vm: &Vm, ft: &super::super::FaceTable, name: &str) -> Option<FaceHandle> {
        if let Some((_, h)) = self.by_name.iter().find(|(n, _)| n == name) { return *h; }
        let local = vm.band_face(ft, name, self.base_name).map(|h| { self.palette.push(ft.face(h)); FaceHandle(self.palette.len() as u32 - 1) });
        self.by_name.push((name.to_owned(), local));
        local
    }
    /// Cache RGB `(fg, bg)` for pill chrome without inflating `StatusBarSnapshot.faces`.
    fn color(&mut self, vm: &Vm, ft: &super::super::FaceTable, name: &str) -> Option<([u8; 3], [u8; 3])> {
        if let Some((_, c)) = self.colors.iter().find(|(n, _)| n == name) { return *c; }
        let pair = vm.band_face(ft, name, self.base_name).map(|h| { let f = ft.face(h); (f.foreground, f.background) });
        self.colors.push((name.to_owned(), pair));
        pair
    }
    fn pill(&mut self, vm: &Vm, ft: &super::super::FaceTable, bg: &str, fg: Option<&str>, mod_fg: Option<&str>, modified: bool) -> Option<Pill> {
        let (_, background) = self.color(vm, ft, bg)?;
        let foreground = modified.then(|| mod_fg.and_then(|n| self.color(vm, ft, n))).flatten()
            .or_else(|| fg.and_then(|n| self.color(vm, ft, n))).map(|(f, _)| f);
        Some(Pill { background, radius: PILL_RADIUS, foreground })
    }
}

type SlowKey = (u64, u64, u64, usize);
pub(super) type CustomKey = (u64, u64, u64, u64, u64, bool, (usize, usize), u64, u64, usize);

#[derive(Default)]
struct SlowCache {
    global_mode: Option<(SlowKey, Band)>,
    minor_modes: Option<(SlowKey, Band)>,
    major_mode: Option<((u64, u64, u64, u64, u64), Band)>,
    process: Option<((u64, u64, u64, u64), Band)>,
    custom: Option<(CustomKey, Band)>,
}

#[derive(Clone, Copy)]
enum ClickPiece { Plain(usize), BufferName(usize), Slot(usize, usize), Vc(usize), GlobalMode(usize), MinorModes(usize), MajorMode(usize), Process(usize) }

enum ClickRecord { None, Custom, Native { buffer: u64, pieces: Vec<ClickPiece> } }

enum FastPos {
    None,
    NoPosition,
    Position {
        bytes: std::ops::Range<usize>, seg_idx: usize, run_idx: Option<usize>, click_idx: usize,
        width: usize, total_width: usize, columns: usize, any_dropped: bool,
        displayed: usize, line_numbers: bool, size: bool,
    },
}

/// Persistent status bar caches kept on `Vm::status_bar_parts'.
pub(crate) struct BarState {
    spec_epoch: (u64, u64),
    spec: Vec<BarItem>,
    icon_epoch: (u64, u64),
    icons: [String; 7],
    faces: Option<BarFaces>,
    slow: SlowCache,
    click: ClickRecord,
    fast_pos: FastPos,
}

impl Default for BarState {
    fn default() -> Self {
        Self { spec_epoch: (u64::MAX, u64::MAX), spec: vec![], icon_epoch: (u64::MAX, u64::MAX),
               icons: Default::default(), faces: None, slow: SlowCache::default(), click: ClickRecord::None, fast_pos: FastPos::None }
    }
}

struct Facts {
    line: usize, column: usize, start: usize, end: usize, begv: usize, zv: usize, z: usize,
    modified: bool, read_only: bool, line_numbers: bool, size: bool,
    kbd_macro: bool, overwrite: bool, recursive: usize, region: Option<(usize, usize)>,
}

struct PieceOut {
    text: String, runs: Vec<FaceRun>, width: usize, name: Option<String>, pill: Option<Pill>,
    priority: Option<i64>, clicks: Vec<ClickPiece>,
}

impl PieceOut {
    fn push_plain(&mut self, t: &str, f: Option<FaceHandle>) {
        if t.is_empty() { return; }
        let a = self.text.len();
        self.text.push_str(t);
        if let Some(face) = f { self.runs.push(FaceRun { bytes: a..self.text.len(), face }); }
        self.clicks.push(ClickPiece::Plain(self.text.len() - a));
    }
}

fn middle_cut(name: &str, width: usize) -> Cow<'_, str> {
    let chars = name.chars().count();
    if chars <= width { return Cow::Borrowed(name); }
    if width <= 3 { return Cow::Owned(name.chars().take(width).collect()); }
    let (tail, head) = ((width - 3) / 2, width - 3 - (width - 3) / 2);
    let mut out = String::with_capacity(name.len().min(width + 3));
    out.extend(name.chars().take(head));
    out.push_str("...");
    out.extend(name.chars().skip(chars.saturating_sub(tail)));
    Cow::Owned(out)
}

fn strip_vc_backend(vc: &str) -> &str {
    let s = vc.trim();
    let i = s.bytes().take_while(u8::is_ascii_alphabetic).count();
    if i > 0 && s.as_bytes().get(i).is_some_and(|b| matches!(b, b'-' | b':' | b'@' | b'!' | b'?')) { &s[i + 1..] } else { s }
}

#[allow(clippy::too_many_arguments)]
fn format_position_parts(line: usize, column: usize, start: usize, end: usize, begv: usize, zv: usize,
                         line_numbers: bool, size: bool, out: &mut String) {
    if line_numbers { let _ = write!(out, "C{column} "); }
    else { let _ = write!(out, "{line}:{column} "); }
    if end < zv && start > begv {
        let _ = write!(out, "{:2}%", mode_line::percent99(start - begv, zv - begv));
    }
    if size { out.push(' '); out.push_str(&mode_line::pint2hrstr(0, (zv - begv) as i64)); }
}

fn format_position(facts: &Facts, out: &mut String) {
    format_position_parts(facts.line, facts.column, facts.start, facts.end, facts.begv, facts.zv, facts.line_numbers, facts.size, out);
}

fn text_columns(s: &str, rule: Option<&WidthRule>) -> usize {
    if s.is_ascii() { return s.len(); }
    s.chars().map(|c| if ('\u{FE000}'..='\u{FE0FF}').contains(&c) { 1 } else { rule.map_or(1, |r| r.width(c as u32)) }).sum()
}

fn fitted(pieces: &[PieceOut], columns: usize) -> Vec<bool> {
    let mut width: usize = pieces.iter().map(|p| p.width).sum();
    let mut keep = vec![true; pieces.len()];
    if width <= columns { return keep; }
    let mut ranked: Vec<(i64, usize)> = pieces.iter().enumerate().filter_map(|(i, p)| Some((p.priority?, i))).collect();
    ranked.sort_by_key(|&(prio, i)| (prio, std::cmp::Reverse(i)));
    for (_, i) in ranked {
        if width <= columns { break; }
        keep[i] = false;
        width -= pieces[i].width;
    }
    keep
}

fn humanise_mode_name(form: Form) -> Form {
    match form {
        Form::List(mut items) => match items.first() {
            Some(Form::Sym(s)) if s == "lexical-binding" && items.len() >= 2 => { items[1] = Form::String(String::new()); Form::List(items) }
            Some(Form::Sym(s)) if s == ":eval" => Form::List(items),
            Some(Form::Sym(s)) if s == ":propertize" && items.len() >= 2 => {
                items[1] = humanise_mode_name(std::mem::replace(&mut items[1], Form::Sym("nil".into())));
                Form::List(items)
            }
            _ => Form::List(items.into_iter().map(humanise_mode_name).collect()),
        },
        other => other,
    }
}

fn form_str<'a>(vm: &'a Vm, form: &'a Form) -> Option<Cow<'a, str>> {
    match form {
        Form::String(s) => Some(Cow::Borrowed(s)),
        Form::Object(obj) => obj.value(vm).ok().and_then(|v| vm.str_view(v)).map(|s| Cow::Owned(String::from_utf8_lossy(s.bytes()).into_owned())),
        _ => None,
    }
}

fn is_gnu_modes_str(s: &str) -> bool {
    matches!(s, "%[" | "%]" | "%n" | "(" | ")" | " " | "")
}

fn is_gnu_modes_elt(vm: &Vm, form: &Form) -> bool {
    if let Some(s) = form_str(vm, form) { return is_gnu_modes_str(&s); }
    match form {
        Form::List(items) => match items.as_slice() {
            [Form::Sym(e), Form::List(c)] if e == ":eval" => matches!(c.as_slice(), [Form::Sym(f), Form::Sym(v)] if (f == "car" || f == "cdr") && v == "mode-line-modes-delimiters"),
            [Form::Sym(p), Form::List(inner), ..] if p == ":propertize" => matches!(inner.as_slice(), [s, Form::Sym(m)] if m == "mode-name" && form_str(vm, s).is_some_and(|t| t.is_empty())),
            [s, Form::Sym(m)] if form_str(vm, s).is_some_and(|t| t.is_empty()) => matches!(m.as_str(), "mode-line-process" | "mode-line-minor-modes" | "minor-mode-alist"),
            _ => false,
        },
        _ => false,
    }
}

fn is_default_misc_info(vm: &Vm, form: &Form) -> bool {
    let Form::List(outer) = form else { return false };
    let [Form::List(entry)] = outer.as_slice() else { return false };
    matches!(entry.as_slice(), [Form::Sym(g), Form::List(inner)] if g == "global-mode-string"
        && matches!(inner.as_slice(), [s, Form::Sym(g2)] if g2 == "global-mode-string" && form_str(vm, s).is_some_and(|t| t.is_empty())))
}

impl Vm {
    #[inline]
    fn sym_str(&self, v: Value) -> Option<&str> {
        (v.tag() == 7).then(|| v.index(7).ok()).flatten().and_then(|i| self.symbol_names.get(i.saturating_sub(1)).map(String::as_str))
    }
    #[inline]
    fn known_var(&mut self, k: Known) -> Value { let s = self.known_slot(k); self.var(s) }
    #[inline]
    fn bar_var(&mut self, slot: usize, buffer: Value) -> Result<Value> {
        if buffer == self.buffer_cell() { self.variable_value(slot) } else { self.value_in_buffer(slot, buffer) }
    }
    #[inline]
    pub(super) fn bar_known(&mut self, k: Known, buffer: Value) -> Result<Value> { let s = self.known_slot(k); self.bar_var(s, buffer) }
    #[inline]
    pub(super) fn bar_known_on(&mut self, k: Known, buffer: Value) -> Result<bool> { Ok(!matches!(self.bar_known(k, buffer)?, Value::NIL | Value::UNBOUND)) }

    fn sync_bar_spec(&mut self, state: &mut BarState) -> Result<()> {
        let key = (self.known_var(Known::RomacsStatusBarSpecEpoch).0, self.gc_stats.collections);
        if state.spec_epoch == key { return Ok(()); }
        let mut cur = self.known_var(Known::RomacsStatusBarSegments);
        state.spec.clear();
        while let Ok((head, tail)) = self.cons_pair(cur) {
            if let Some(item) = self.parse_bar_item(head)? { state.spec.push(item); }
            cur = tail;
        }
        state.spec_epoch = key;
        Ok(())
    }

    fn parse_bar_item(&mut self, val: Value) -> Result<Option<BarItem>> {
        if let Some(name) = self.sym_str(val) { return Ok(Builtin::from_name(name).map(BarItem::Builtin)); }
        if let Some(Object::String(_)) = self.object_if(val) {
            return Ok(Some(BarItem::Literal(String::from_utf8_lossy(&self.string_bytes(val)?).into_owned())));
        }
        let Ok((head, mut rest)) = self.cons_pair(val) else { return Ok(None) };
        let Some(name) = self.sym_str(head).map(str::to_owned) else { return Ok(None) };
        let (mut var_slot, mut is_fn, mut face, mut pill, mut pill_text, mut priority) = (None, false, None, None, None, None);
        while let Ok((k, after_k)) = self.cons_pair(rest) {
            let Ok((v, next)) = self.cons_pair(after_k) else { break };
            let kw = self.sym_str(k).map(str::to_owned);
            let sym = self.sym_str(v).filter(|&s| s != "nil").map(str::to_owned);
            match kw.as_deref() {
                Some(":var") => if let Some(s) = sym { var_slot = Some(self.slot(&s)); },
                Some(":function") => is_fn = true,
                Some(":face") => face = sym,
                Some(":pill") => pill = sym,
                Some(":pill-text") => pill_text = sym,
                Some(":priority") => priority = v.integer_value(),
                _ => {}
            }
            rest = next;
        }
        let slot = match var_slot {
            Some(s) => s,
            None if is_fn => self.slot(&format!("romacs-status-bar--seg-{name}")),
            None => return Ok(None),
        };
        Ok(Some(BarItem::Var { name, slot, face, pill, pill_text, priority }))
    }

    fn sync_bar_icons(&mut self, state: &mut BarState) -> Result<()> {
        let key = (self.known_var(Known::RomacsStatusBarIconEpoch).0, self.gc_stats.collections);
        if state.icon_epoch == key { return Ok(()); }
        let vec_val = self.known_var(Known::RomacsStatusBarIcons);
        state.icons = Default::default();
        if let Some(Object::Vector(v)) = self.object_if(vec_val) {
            let elems: Vec<Value> = v.iter().take(7).copied().collect();
            for (slot, val) in state.icons.iter_mut().zip(elems) {
                if let Some(s) = self.str_view(val) { *slot = String::from_utf8_lossy(s.bytes()).into_owned(); }
            }
        }
        state.icon_epoch = key;
        Ok(())
    }

    fn bar_facts_fast(&mut self, owner: Value, buffer: Value, text_height: u32, need_pos: bool, need_sel: bool) -> Result<Facts> {
        let modified = matches!(self.object(buffer)?, Object::Buffer(b) if b.state.modified());
        let (read_only, line_numbers, size) = (self.bar_known_on(Known::BufferReadOnly, buffer)?, self.bar_known_on(Known::DisplayLineNumbers, buffer)?, self.bar_known_on(Known::SizeIndicationMode, buffer)?);
        let (kbd_macro, overwrite) = (self.bar_known_on(Known::DefiningKbdMacro, buffer)?, self.bar_known_on(Known::OverwriteMode, buffer)?);
        let recursive = self.known_var(Known::RomacsCommandLoopLevel).integer_value().map_or(0, |n| n.max(0) as usize);
        let start_pos = self.marker_position_value(self.window(owner)?.start)?.integer_value().unwrap_or(1) as usize;
        let point_pos = self.window_point_value(owner)?.integer_value().unwrap_or(1) as usize;
        let mark_pos = if need_sel && self.bar_known_on(Known::MarkActive, buffer)? && self.bar_known_on(Known::TransientMarkMode, buffer)? {
            self.buffer_mark_value(buffer).and_then(|m| self.marker_position_value(m).ok()?.integer_value()).and_then(|m| usize::try_from(m).ok())
        } else { None };
        let (_, displayed) = self.window_rows(text_height);
        self.mirror_shown(buffer)?;
        let (line, column, start, end, begv, zv, z, region) = self.bar_geometry_facts(buffer, start_pos, point_pos, mark_pos, displayed, need_pos, line_numbers)?;
        Ok(Facts { line, column, start, end, begv, zv, z, modified, read_only, line_numbers, size, kbd_macro, overwrite, recursive, region })
    }

    #[allow(clippy::too_many_arguments)]
    fn bar_geometry_facts(&mut self, buffer: Value, start_pos: usize, point_pos: usize, mark_pos: Option<usize>, displayed: usize,
                          need_pos: bool, line_numbers: bool) -> Result<(usize, usize, usize, usize, usize, usize, usize, Option<(usize, usize)>)> {
        let mut need_rule_col: Option<(usize, usize)> = None;
        let (line, mut column, start, end, begv, zv, z, region) = {
            let b = self.shown_text(buffer)?;
            let acc = b.accessible();
            let (begv_b, zv_b, len_b, z) = (acc.start.0, acc.end.0, b.len_bytes(), b.len_chars() + 1);
            let begv = if begv_b == 0 { 1 } else { b.char_of_byte(acc.start)?.0 + 1 };
            let zv = if zv_b == len_b { z } else { b.char_of_byte(acc.end)?.0 + 1 };
            let byte_at = |c: usize| b.byte_of_char(crate::coordinates::CharOffset(c.clamp(1, z) - 1)).map(|o| o.0.clamp(begv_b, zv_b));
            let (mut line, mut column, mut start, mut end) = (1, 0, begv, zv);
            if need_pos {
                let point_b = byte_at(point_pos)?;
                if !line_numbers {
                    let begv_line = if begv_b == 0 { 0 } else { b.line_of_byte(acc.start)? };
                    line = b.line_of_byte(ByteOffset(point_b))? - begv_line + 1;
                }
                let ls = crate::window::line_start(b, begv_b, point_b);
                let slice = b.slice(ByteOffset(ls)..ByteOffset(point_b))?;
                if slice.bytes().all(|byte| (0x20..0x7f).contains(&byte)) { column = slice.len(); }
                else { need_rule_col = Some((ls, point_b)); }
                start = start_pos.clamp(begv, zv);
                if start > begv {
                    let sb = byte_at(start)?;
                    let found = crate::text::Newlines::newlines_after(b.body(), sb, zv_b, displayed);
                    let eb = match found.last { Some(last) if found.count == displayed => last + 1, _ if displayed == 0 => sb, _ => zv_b };
                    end = if eb == zv_b { zv } else { b.char_of_byte(ByteOffset(eb))?.0 + 1 };
                }
            }
            let region = if let Some(mark) = mark_pos {
                let (s, e) = (point_pos.min(mark), point_pos.max(mark));
                if s < e {
                    let (fb, tb) = (b.byte_of_char(crate::coordinates::CharOffset(s.clamp(1, z) - 1))?, b.byte_of_char(crate::coordinates::CharOffset(e.clamp(1, z) - 1))?);
                    Some((b.line_of_byte(tb)? - b.line_of_byte(fb)? + usize::from(tb.0 > fb.0 && !b.newline_at(tb.0 - 1)), e - s))
                } else { None }
            } else { None };
            (line, column, start, end, begv, zv, z, region)
        };
        if let Some((ls, point_b)) = need_rule_col {
            let r = self.width_rule()?;
            let b = self.shown_text(buffer)?;
            let slice = b.slice(ByteOffset(ls)..ByteOffset(point_b))?;
            column = slice.char_indices().fold(0, |col, (at, c)| col + r.columns(b.column_code(ls + at, c), col));
        }
        Ok((line, column, start, end, begv, zv, z, region))
    }

    fn append_lisp_str(&mut self, val: Value, default_face: Option<FaceHandle>, faces: &mut BarFaces, table: &super::super::TableRef, out: &mut String, runs: &mut Vec<FaceRun>) -> Result<usize> {
        let Some(Object::String(s)) = self.object_if(val) else { return Ok(0) };
        let has_props = !s.properties.is_empty();
        let bytes = self.string_bytes(val)?;
        if bytes.is_empty() { return Ok(0); }
        let (start, text) = (out.len(), String::from_utf8_lossy(&bytes));
        out.push_str(&text);
        let end = out.len();
        if !has_props {
            if let Some(f) = default_face { runs.push(FaceRun { bytes: start..end, face: f }); }
            return Ok(end - start);
        }
        let face_key = self.known_symbol(Known::Face);
        let c2b: Vec<usize> = text.char_indices().map(|(at, _)| start + at).collect();
        let starts = self.property_run_starts(val).map_err(crate::forwarded::fault_text)?;
        let mut named: Vec<(usize, Option<String>)> = Vec::with_capacity(starts.len());
        for cpos in starts {
            let v = self.property_textget(val, cpos, face_key).map_err(crate::forwarded::fault_text)?;
            named.push((c2b.get(cpos as usize).copied().unwrap_or(end), self.ml_face_name(v)));
        }
        let ft = self.face_table(table);
        for (i, (b0, name)) in named.iter().enumerate() {
            let b1 = named.get(i + 1).map_or(end, |n| n.0);
            if *b0 < b1 && let Some(face) = name.as_deref().and_then(|n| faces.resolve(self, ft, n)).or(default_face) {
                runs.push(FaceRun { bytes: *b0..b1, face });
            }
        }
        Ok(end - start)
    }

    fn append_band(vm: &Vm, band: &Band, default_face: Option<FaceHandle>, faces: &mut BarFaces, ft: &super::super::FaceTable, out: &mut String, runs: &mut Vec<FaceRun>) {
        if band.text.is_empty() { return; }
        let (base, mut at) = (out.len(), 0usize);
        out.push_str(&band.text);
        for (range, name) in &band.runs {
            if range.start > at && let Some(f) = default_face { runs.push(FaceRun { bytes: base + at..base + range.start, face: f }); }
            if range.start < range.end && let Some(f) = faces.resolve(vm, ft, name).or(default_face) {
                runs.push(FaceRun { bytes: base + range.start..base + range.end, face: f });
            }
            at = at.max(range.end);
        }
        if at < band.text.len() && let Some(f) = default_face { runs.push(FaceRun { bytes: base + at..base + band.text.len(), face: f }); }
    }

    fn cached_band<K: PartialEq + Copy>(&mut self, slot: &mut Option<(K, Band)>, key: K, owner: &mut Value, buffer: &mut Value, columns: usize,
                                        form: impl FnOnce(&mut Vm, Value) -> Result<Option<Form>>) -> Result<Band> {
        if let Some((k, band)) = slot && *k == key { self.display_state.stats.pieces_reused += 1; return Ok(band.clone()); }
        let [os, bs] = ["#:vm2-bar-owner", "#:vm2-bar-buf"].map(|n| self.slot(n));
        self.set_var(os, *owner);
        self.set_var(bs, *buffer);
        let outcome = (|| {
            let b = self.var(bs);
            match form(self, b)? {
                Some(fmt) => { let o = self.var(os); self.window_line(o, columns, |vm, st| vm.mode_line_bar_band(&fmt, st)) }
                None => Ok(Band::new(Target::Display, &[], 0, self.width_rule()?)),
            }
        })();
        *owner = self.replace_var(os, Value::UNBOUND);
        *buffer = self.replace_var(bs, Value::UNBOUND);
        let band = outcome?;
        *slot = Some((key, band.clone()));
        Ok(band)
    }

    fn global_mode_form(&mut self, buffer: Value) -> Result<Option<Form>> {
        let (misc, gms, modes) = (self.bar_known(Known::ModeLineMiscInfo, buffer)?, self.bar_known(Known::GlobalModeString, buffer)?, self.bar_known(Known::ModeLineModes, buffer)?);
        let mut items: Vec<Form> = vec![];
        if !matches!(modes, Value::NIL | Value::UNBOUND) && let Form::List(elts) = self.band_format_form(modes) {
            items.extend(elts.into_iter().filter(|e| !is_gnu_modes_elt(self, e)));
        }
        if !matches!(misc, Value::NIL | Value::UNBOUND) {
            let form = self.band_format_form(misc);
            if !(matches!(gms, Value::NIL | Value::UNBOUND) && is_default_misc_info(self, &form)) { items.push(form); }
        } else if !matches!(gms, Value::NIL | Value::UNBOUND) {
            items.push(Form::Sym("global-mode-string".into()));
        }
        Ok((!items.is_empty()).then(|| Form::List(std::iter::once(Form::String(String::new())).chain(items).collect())))
    }

    fn native_process_status(&mut self, buffer: Value) -> Option<String> {
        let proc_val = crate::prim::Leaf::new(self).buffer_process(buffer);
        if proc_val == Value::NIL { return None; }
        let Object::Process(p) = self.object_if(proc_val)? else { return None };
        let status = p.get(crate::subprocess::Slot::Status);
        self.sym_str(self.cons_pair(status).map_or(status, |(h, _)| h)).map(|s| format!(":{s}"))
    }

    fn push_buffer_name(&mut self, out: &mut PieceOut, buffer: Value) -> Result<()> {
        let max_w = self.known_var(Known::RomacsStatusBarNameWidth).integer_value().and_then(|n| usize::try_from(n).ok()).unwrap_or(48);
        let bname = self.buffer_state(buffer)?.name.as_deref().unwrap_or("").to_owned();
        let shown = middle_cut(&bname, max_w);
        if !shown.is_empty() { out.text.push_str(&shown); out.clicks.push(ClickPiece::BufferName(shown.len())); }
        Ok(())
    }

    fn push_flags(out: &mut PieceOut, facts: &Facts, icons: &[String; 7], narrow: bool, modified: bool) {
        if narrow && (facts.begv > 1 || facts.zv < facts.z) { out.push_plain(&format!(" {}", icons[ICON_NARROW]), None); }
        if modified {
            if facts.read_only { out.push_plain(&format!(" {}", icons[ICON_READ_ONLY]), None); }
            else if facts.modified { out.push_plain(&format!(" {}", icons[ICON_MODIFIED]), None); }
            else { out.push_plain(" ", None); }
        }
    }

    fn push_cached_band(&self, band: &Band, prefix: &str, click: impl FnOnce(usize) -> ClickPiece,
                        faces: &mut BarFaces, table: &super::super::TableRef, out: &mut PieceOut) {
        if band.text.is_empty() { return; }
        if !prefix.is_empty() { out.push_plain(prefix, None); }
        Self::append_band(self, band, None, faces, self.face_table(table), &mut out.text, &mut out.runs);
        out.clicks.push(click(band.text.len()));
    }

    fn push_vc(&mut self, icons: &[String; 7], faces: &mut BarFaces, buffer: Value, table: &super::super::TableRef, out: &mut PieceOut) -> Result<()> {
        let vc = self.bar_known(Known::VcMode, buffer)?;
        let Some(s) = self.str_view(vc) else { return Ok(()) };
        let branch = strip_vc_backend(&String::from_utf8_lossy(s.bytes())).to_owned();
        if branch.is_empty() { return Ok(()); }
        let dim = faces.resolve(self, self.face_table(table), "romacs-mode-line-dim");
        out.push_plain("  ", None);
        if !icons[ICON_BRANCH].is_empty() { out.push_plain(&format!("{} ", icons[ICON_BRANCH]), dim); }
        out.text.push_str(&branch);
        out.clicks.push(ClickPiece::Vc(branch.len()));
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn render_builtin_meta(&mut self, which: Builtin, icons: &[String; 7], faces: &mut BarFaces, slow: &mut SlowCache,
                           owner: &mut Value, buffer: &mut Value, columns: usize, table: &super::super::TableRef, out: &mut PieceOut) -> Result<()> {
        let (ep, gc) = (self.display_state.mode_line_epoch, self.gc_stats.collections);
        match which {
            Builtin::Vc => self.push_vc(icons, faces, *buffer, table, out)?,
            Builtin::MajorMode => {
                let val = self.bar_known(Known::ModeName, *buffer)?;
                if let Some(Object::String(_)) = self.object_if(val) {
                    out.push_plain(" ", None);
                    let n = self.append_lisp_str(val, None, faces, table, &mut out.text, &mut out.runs)?;
                    if n > 0 { out.clicks.push(ClickPiece::Plain(n)); }
                } else if !matches!(val, Value::NIL | Value::UNBOUND) {
                    let lex = self.bar_known(Known::LexicalBinding, *buffer)?.0;
                    let band = self.cached_band(&mut slow.major_mode, (buffer.0, val.0, lex, ep, gc), owner, buffer, columns, |vm, b| {
                        let v = vm.bar_known(Known::ModeName, b)?;
                        Ok(Some(humanise_mode_name(vm.band_format_form(v))))
                    })?;
                    self.push_cached_band(&band, " ", ClickPiece::MajorMode, faces, table, out);
                }
            }
            Builtin::Process => {
                let val = self.bar_known(Known::ModeLineProcess, *buffer)?;
                if matches!(val, Value::NIL | Value::UNBOUND) {
                    if let Some(st) = self.native_process_status(*buffer) { out.push_plain(&st, None); }
                } else if let Some(s) = self.str_view(val) && !s.bytes().contains(&b'%') {
                    let n = self.append_lisp_str(val, None, faces, table, &mut out.text, &mut out.runs)?;
                    if n > 0 { out.clicks.push(ClickPiece::Plain(n)); }
                } else {
                    let band = self.cached_band(&mut slow.process, (buffer.0, val.0, ep, gc), owner, buffer, columns, |vm, b| {
                        let v = vm.bar_known(Known::ModeLineProcess, b)?;
                        Ok(Some(vm.band_format_form(v)))
                    })?;
                    self.push_cached_band(&band, "", ClickPiece::Process, faces, table, out);
                }
            }
            Builtin::GlobalMode => {
                let band = self.cached_band(&mut slow.global_mode, (buffer.0, ep, gc, columns), owner, buffer, columns, |vm, b| vm.global_mode_form(b))?;
                self.push_cached_band(&band, "", ClickPiece::GlobalMode, faces, table, out);
            }
            Builtin::MinorModes => {
                let band = self.cached_band(&mut slow.minor_modes, (buffer.0, ep, gc, columns), owner, buffer, columns, |_, _| Ok(Some(Form::List(vec![Form::String(String::new()), Form::String(" ".into()), Form::Sym("minor-mode-alist".into())]))))?;
                self.push_cached_band(&band, "", ClickPiece::MinorModes, faces, table, out);
            }
            _ => {}
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn render_builtin(&mut self, which: Builtin, facts: &Facts, icons: &[String; 7], faces: &mut BarFaces, slow: &mut SlowCache,
                      owner: &mut Value, buffer: &mut Value, columns: usize, table: &super::super::TableRef, rule: &mut Option<WidthRule>) -> Result<PieceOut> {
        let (name, priority) = which.meta();
        let mut out = PieceOut { text: String::new(), runs: vec![], width: 0, name: Some(name.into()), pill: None, priority, clicks: vec![] };
        match which {
            Builtin::State if facts.kbd_macro || facts.overwrite || facts.recursive > 0 => {
                let ft = self.face_table(table);
                let f = faces.resolve(self, ft, "romacs-mode-line-state");
                out.pill = faces.pill(self, ft, "romacs-mode-line-state-pill", Some("romacs-mode-line-state-pill"), None, false);
                if facts.kbd_macro { out.push_plain(&format!(" {} ", icons[ICON_RECORD]), f); }
                if facts.overwrite { out.push_plain(&format!(" {} ", icons[ICON_OVERWRITE]), f); }
                if facts.recursive > 0 { out.push_plain(&if facts.recursive > 5 { "...".into() } else { format!("{}{}", "[".repeat(facts.recursive), "]".repeat(facts.recursive)) }, f); }
            }
            Builtin::State => {}
            Builtin::Position => {
                let f = faces.resolve(self, self.face_table(table), "romacs-mode-line-dim");
                let mut pos = String::with_capacity(24);
                format_position(facts, &mut pos);
                out.push_plain(&pos, f);
            }
            Builtin::Selection => if let Some((l, c)) = facts.region {
                let f = faces.resolve(self, self.face_table(table), "romacs-mode-line-dim");
                out.push_plain(&format!("  {} {l}×{c}", icons[ICON_REGION]), f);
            },
            Builtin::Buffer => {
                out.pill = faces.pill(self, self.face_table(table), "romacs-mode-line-pill", Some("romacs-mode-line-pill"), Some("romacs-mode-line-modified"), facts.modified);
                out.push_plain(" ", None);
                let icon_val = self.bar_known(Known::RomacsStatusBarModeIcon, *buffer)?;
                let n = self.append_lisp_str(icon_val, None, faces, table, &mut out.text, &mut out.runs)?;
                if n > 0 { out.clicks.push(ClickPiece::Plain(n)); }
                self.push_buffer_name(&mut out, *buffer)?;
                Self::push_flags(&mut out, facts, icons, true, true);
            }
            Builtin::ModeIcon => {
                let icon_val = self.bar_known(Known::RomacsStatusBarModeIcon, *buffer)?;
                let n = self.append_lisp_str(icon_val, None, faces, table, &mut out.text, &mut out.runs)?;
                if n > 0 { out.clicks.push(ClickPiece::Plain(n)); }
            }
            Builtin::BufferName => self.push_buffer_name(&mut out, *buffer)?,
            Builtin::Narrow => Self::push_flags(&mut out, facts, icons, true, false),
            Builtin::Modified => Self::push_flags(&mut out, facts, icons, false, true),
            Builtin::CentreAlign | Builtin::RightAlign => out.push_plain(" ", None),
            _ => self.render_builtin_meta(which, icons, faces, slow, owner, buffer, columns, table, &mut out)?,
        }
        if !out.text.is_ascii() && rule.is_none() { *rule = Some(self.width_rule()?); }
        out.width = text_columns(&out.text, rule.as_ref());
        Ok(out)
    }

    #[allow(clippy::too_many_arguments)]
    fn render_item(&mut self, item: &BarItem, facts: &Facts, icons: &[String; 7], faces: &mut BarFaces, slow: &mut SlowCache,
                   owner: &mut Value, buffer: &mut Value, columns: usize, table: &super::super::TableRef, rule: &mut Option<WidthRule>) -> Result<PieceOut> {
        match item {
            BarItem::Builtin(b) => self.render_builtin(*b, facts, icons, faces, slow, owner, buffer, columns, table, rule),
            BarItem::Literal(s) => {
                if !s.is_ascii() && rule.is_none() { *rule = Some(self.width_rule()?); }
                Ok(PieceOut { width: text_columns(s, rule.as_ref()), text: s.clone(), runs: vec![], name: None, pill: None, priority: None, clicks: vec![ClickPiece::Plain(s.len())] })
            }
            BarItem::Var { name, slot, face, pill, pill_text, priority } => {
                let val = self.bar_var(*slot, *buffer)?;
                let (mut text, mut runs) = (String::new(), vec![]);
                let def_face = face.as_deref().and_then(|n| faces.resolve(self, self.face_table(table), n));
                let added = self.append_lisp_str(val, def_face, faces, table, &mut text, &mut runs)?;
                let p = (added > 0).then(|| pill.as_deref().and_then(|bg| faces.pill(self, self.face_table(table), bg, pill_text.as_deref(), None, false))).flatten();
                if !text.is_ascii() && rule.is_none() { *rule = Some(self.width_rule()?); }
                Ok(PieceOut { width: text_columns(&text, rule.as_ref()), text, runs, name: Some(name.clone()), pill: p, priority: *priority,
                              clicks: if added > 0 { vec![ClickPiece::Slot(*slot, added)] } else { vec![] } })
            }
        }
    }

    /// Fast path for cursor motion on the native bar: patch only `position' in place.
    pub(super) fn patch_bar_position(&mut self, buffer: Value, bar: &mut StatusBarSnapshot, point_pos: usize, start_pos: usize) -> Result<bool> {
        let Some(super::super::BarParts(mut state)) = self.status_bar_parts.take() else { return Ok(false) };
        let ok = self.patch_bar_position_inner(&mut state, buffer, bar, point_pos, start_pos);
        self.status_bar_parts = Some(super::super::BarParts(state));
        ok
    }

    fn patch_bar_position_inner(&mut self, state: &mut BarState, buffer: Value, bar: &mut StatusBarSnapshot,
                                point_pos: usize, start_pos: usize) -> Result<bool> {
        let FastPos::Position { bytes, seg_idx, run_idx, click_idx, width, total_width, columns, any_dropped, displayed, line_numbers, size } = &mut state.fast_pos else {
            return Ok(matches!(state.fast_pos, FastPos::NoPosition));
        };
        if self.bar_known_on(Known::DisplayLineNumbers, buffer)? != *line_numbers
            || self.bar_known_on(Known::SizeIndicationMode, buffer)? != *size
        { return Ok(false); }
        self.mirror_shown(buffer)?;
        let (line, col, start, end, begv, zv, _, _) = self.bar_geometry_facts(buffer, start_pos, point_pos, None, *displayed, true, *line_numbers)?;
        let mut pos = String::with_capacity(24);
        format_position_parts(line, col, start, end, begv, zv, *line_numbers, *size, &mut pos);
        let (new_w, new_total) = (pos.len(), *total_width - *width + pos.len());
        if (*any_dropped && new_w != *width) || new_total > *columns { return Ok(false); }
        let (old_end, new_end) = (bytes.end, bytes.start + pos.len());
        bar.text.utf8.replace_range(bytes.clone(), &pos);
        if new_end != old_end {
            let shift = |x: usize| x.wrapping_add_signed(new_end as isize - old_end as isize);
            if let Some(ri) = *run_idx { bar.text.face_runs[ri].bytes.end = new_end; }
            for r in &mut bar.text.face_runs { if r.bytes.start >= old_end { r.bytes = shift(r.bytes.start)..shift(r.bytes.end); } }
            bar.marks.segments[*seg_idx].bytes.end = new_end;
            for s in &mut bar.marks.segments[*seg_idx + 1..] { s.bytes = shift(s.bytes.start)..shift(s.bytes.end); }
            if let ClickRecord::Native { pieces, .. } = &mut state.click { pieces[*click_idx] = ClickPiece::Plain(pos.len()); }
            bytes.end = new_end;
            *width = new_w;
            *total_width = new_total;
        }
        Ok(true)
    }

    /// Render the native Rust status bar for OWNER at COLUMNS.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn render_native_bar(&mut self, mut owner: Value, mut buffer: Value, window: u64, focused: bool, columns: usize,
                                    table: &super::super::TableRef, face_key: (u64, u64)) -> Result<StatusBarSnapshot> {
        let mut state = self.status_bar_parts.take().map(|super::super::BarParts(s)| s).unwrap_or_default();
        self.sync_bar_spec(&mut state)?;
        self.sync_bar_icons(&mut state)?;
        let pos_count = state.spec.iter().filter(|i| matches!(i, BarItem::Builtin(Builtin::Position))).count();
        let need_sel = state.spec.iter().any(|i| matches!(i, BarItem::Builtin(Builtin::Selection)));
        let [_, below] = self.window_dividers(owner)?;
        let text_height = self.window(owner)?.height.saturating_sub(below);
        let (_, displayed) = self.window_rows(text_height);
        let facts = self.bar_facts_fast(owner, buffer, text_height, pos_count > 0, need_sel)?;
        let mut faces = match state.faces.take() { Some(f) if f.key == face_key => f, _ => BarFaces::for_table(self, self.face_table(table), face_key)? };
        let (mut rule, mut pieces) = (None, Vec::with_capacity(state.spec.len()));
        let BarState { spec, icons, slow, .. } = &mut state;
        for item in spec.iter() { pieces.push(self.render_item(item, &facts, icons, &mut faces, slow, &mut owner, &mut buffer, columns, table, &mut rule)?); }
        let keep = fitted(&pieces, columns);
        let any_dropped = keep.iter().any(|&k| !k);
        let total_width: usize = pieces.iter().enumerate().filter(|&(i, _)| keep[i]).map(|(_, p)| p.width).sum();
        let (mut utf8, mut face_runs, mut segments, mut click_pieces) = (String::with_capacity(96), Vec::with_capacity(12), Vec::with_capacity(pieces.len()), Vec::with_capacity(pieces.len()));
        let mut fast_pos = if pos_count == 0 { FastPos::NoPosition } else { FastPos::None };
        for (i, piece) in pieces.into_iter().enumerate() {
            if !keep[i] || piece.text.is_empty() { continue; }
            let (at, run_base, seg_idx, click_idx) = (utf8.len(), face_runs.len(), segments.len(), click_pieces.len());
            utf8.push_str(&piece.text);
            let run_count = piece.runs.len();
            face_runs.extend(piece.runs.into_iter().map(|r| FaceRun { bytes: r.bytes.start + at..r.bytes.end + at, face: r.face }));
            let is_pos = pos_count == 1 && piece.name.as_deref() == Some("position") && run_count <= 1 && piece.clicks.len() == 1;
            if let Some(name) = piece.name { segments.push(Segment { bytes: at..utf8.len(), name, pill: piece.pill }); }
            if is_pos {
                fast_pos = FastPos::Position { bytes: at..utf8.len(), seg_idx, run_idx: (run_count == 1).then_some(run_base), click_idx,
                                               width: piece.width, total_width, columns, any_dropped, displayed,
                                               line_numbers: facts.line_numbers, size: facts.size };
            }
            click_pieces.extend(piece.clicks);
        }
        let palette = faces.palette.clone();
        state.faces = Some(faces);
        state.fast_pos = fast_pos;
        state.click = ClickRecord::Native { buffer: buffer.0, pieces: click_pieces };
        self.status_bar_parts = Some(super::super::BarParts(state));
        Ok(StatusBarSnapshot { x: 0, y: 0, width: 0, height: 0, text: TextSlice { extends: vec![], utf8, face_runs, raw: vec![] },
                               face: FaceHandle(0), faces: palette, window, focused, marks: BandMarks { segments, icons: vec![] } })
    }

    /// Render a custom (non-default) `mode-line-format' as one cached segment.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn render_custom_bar(&mut self, mut owner: Value, format: Value, window: u64, focused: bool, columns: usize,
                                    table: &super::super::TableRef, face_key: (u64, u64), custom_key: CustomKey) -> Result<StatusBarSnapshot> {
        let mut state = self.status_bar_parts.take().map(|super::super::BarParts(s)| s).unwrap_or_default();
        let mut buf = self.window(owner)?.buffer;
        let band = self.cached_band(&mut state.slow.custom, custom_key, &mut owner, &mut buf, columns, |vm, _| Ok(Some(vm.band_format_form(format))))?;
        let mut faces = match state.faces.take() { Some(f) if f.key == face_key => f, _ => BarFaces::for_table(self, self.face_table(table), face_key)? };
        let (mut utf8, mut face_runs) = (String::with_capacity(band.text.len()), Vec::with_capacity(band.runs.len()));
        Self::append_band(self, &band, None, &mut faces, self.face_table(table), &mut utf8, &mut face_runs);
        let palette = faces.palette.clone();
        state.faces = Some(faces);
        state.fast_pos = FastPos::None;
        state.click = ClickRecord::Custom;
        self.status_bar_parts = Some(super::super::BarParts(state));
        Ok(StatusBarSnapshot { x: 0, y: 0, width: 0, height: 0, text: TextSlice { extends: vec![], utf8, face_runs, raw: vec![] },
                               face: FaceHandle(0), faces: palette, window, focused, marks: BandMarks::default() })
    }

    /// Build the click string for the last painted bar on demand (zero per-key cost).
    pub(super) fn bar_click_string(&mut self) -> Result<Option<Value>> {
        let Some(super::super::BarParts(state)) = self.status_bar_parts.take() else { return Ok(None) };
        let result = match &state.click {
            ClickRecord::None => Ok(None),
            ClickRecord::Custom => state.slow.custom.as_ref().map(|(_, b)| self.mode_line_string(b, Value::NIL)).transpose(),
            ClickRecord::Native { buffer, pieces } => self.build_native_click(*buffer, pieces, &state.slow).map(Some),
        };
        self.status_bar_parts = Some(super::super::BarParts(state));
        result
    }

    fn build_native_click(&mut self, buffer: u64, pieces: &[ClickPiece], slow: &SlowCache) -> Result<Value> {
        let text = self.display_state.bar_cache.as_ref().map(|(_, b)| b.text.utf8.clone()).unwrap_or_default();
        let multibyte = !text.is_ascii();
        let string = self.make_lisp_string(text.into_bytes(), multibyte);
        let root = self.slot("#:vm2-click-str");
        self.set_var(root, string);
        let (buf, mut at) = (Value(buffer), 0usize);
        let live = self.buffer_state(buf).is_ok_and(|b| b.live);
        for &piece in pieces {
            let n = match piece {
                ClickPiece::Plain(n) => n,
                ClickPiece::BufferName(n) => {
                    let map = self.known_var(Known::ModeLineBufferIdentificationKeymap);
                    if !matches!(map, Value::NIL | Value::UNBOUND) {
                        let prop = self.intern_property_key("local-map");
                        if let Ok(Object::String(s)) = self.object_mut(self.var(root)) { s.properties.put(ByteOffset(at)..ByteOffset(at + n), prop, map); }
                    }
                    n
                }
                ClickPiece::Slot(slot, n) => { if live && let Ok(src) = self.bar_var(slot, buf) { self.copy_click_props(root, at, n, src)?; } n }
                ClickPiece::Vc(n) => { if live && let Ok(src) = self.bar_known(Known::VcMode, buf) { self.copy_click_props(root, at, n, src)?; } n }
                ClickPiece::GlobalMode(n) => { if let Some((_, b)) = &slow.global_mode { self.apply_band_props(root, at, b)?; } n }
                ClickPiece::MinorModes(n) => { if let Some((_, b)) = &slow.minor_modes { self.apply_band_props(root, at, b)?; } n }
                ClickPiece::MajorMode(n) => { if let Some((_, b)) = &slow.major_mode { self.apply_band_props(root, at, b)?; } n }
                ClickPiece::Process(n) => { if let Some((_, b)) = &slow.process { self.apply_band_props(root, at, b)?; } n }
            };
            at += n;
        }
        Ok(self.replace_var(root, Value::UNBOUND))
    }

    fn copy_click_props(&mut self, dst_root: usize, dst_byte: usize, dst_len: usize, src: Value) -> Result<()> {
        if !matches!(self.object_if(src), Some(Object::String(s)) if !s.properties.is_empty()) { return Ok(()); }
        let raw = self.string_bytes(src)?;
        let text = String::from_utf8_lossy(&raw);
        let c2b: Vec<usize> = text.char_indices().map(|(b, _)| b).collect();
        let starts = self.property_run_starts(src).map_err(crate::forwarded::fault_text)?;
        for name in ["local-map", "keymap", "help-echo"] {
            let (key, prop) = (self.intern(name), self.intern_property_key(name));
            for (i, &c0) in starts.iter().enumerate() {
                let b0 = c2b.get(c0 as usize).copied().unwrap_or(raw.len());
                if b0 >= dst_len { break; }
                let b1 = starts.get(i + 1).and_then(|&c| c2b.get(c as usize).copied()).unwrap_or(raw.len()).min(dst_len);
                let v = self.property_textget(src, c0, key).map_err(crate::forwarded::fault_text)?;
                if v != Value::NIL && b0 < b1 && let Ok(Object::String(s)) = self.object_mut(self.var(dst_root)) {
                    s.properties.put(ByteOffset(dst_byte + b0)..ByteOffset(dst_byte + b1), prop, v);
                }
            }
        }
        Ok(())
    }

    fn apply_band_props(&mut self, dst_root: usize, dst_byte: usize, band: &Band) -> Result<()> {
        for (range, props) in &band.props {
            for (name, form) in props.iter() {
                let (prop, value) = (self.intern_property_key(name), self.ml_prop_value(form)?);
                if let Ok(Object::String(s)) = self.object_mut(self.var(dst_root)) {
                    s.properties.put(ByteOffset(dst_byte + range.start)..ByteOffset(dst_byte + range.end), prop, value);
                }
            }
        }
        Ok(())
    }
}
