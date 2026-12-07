//! Direct Rust status bar renderer (V21R): compiles `romacs-status-bar-segments'
//! once per spec revision, caches bar faces per `(face_revision, table_id)' and
//! icons via `romacs-icons.el', and renders built-in segments from plain Rust
//! state with zero Lisp evaluation per redisplay.
use super::mode_line::{self, Band, Target};
use crate::{coordinates::ByteOffset, data::Object, width_rule::WidthRule, *};
use romacs_layout_input::{BandMarks, Face, FaceHandle, FaceRun, Pill, Segment, StatusBarSnapshot, TextSlice};
use std::{borrow::Cow, fmt::Write as _};

const PILL_RADIUS: u32 = 6;
const ICON_NARROW: usize = 0; const ICON_MODIFIED: usize = 1; const ICON_READ_ONLY: usize = 2;
const ICON_REGION: usize = 3; const ICON_RECORD: usize = 4; const ICON_OVERWRITE: usize = 5; const ICON_BRANCH: usize = 6;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Builtin {
    State, Position, Selection, Buffer, ModeIcon, BufferName, Narrow, Modified,
    Vc, MajorMode, Process, MinorModes, GlobalMode, CentreAlign, RightAlign,
}
const BUILTINS: [(&str, Builtin, Option<i64>); 15] = [
    ("state", Builtin::State, None), ("position", Builtin::Position, Some(80)), ("selection", Builtin::Selection, Some(75)),
    ("buffer", Builtin::Buffer, None), ("mode-icon", Builtin::ModeIcon, None), ("buffer-name", Builtin::BufferName, None),
    ("narrow", Builtin::Narrow, None), ("modified", Builtin::Modified, None), ("vc", Builtin::Vc, Some(60)),
    ("major-mode", Builtin::MajorMode, None), ("process", Builtin::Process, None), ("minor-modes", Builtin::MinorModes, Some(50)),
    ("global-mode", Builtin::GlobalMode, Some(40)), ("centre-align", Builtin::CentreAlign, None), ("right-align", Builtin::RightAlign, None),
];

pub(super) enum BarItem {
    Builtin(Builtin), Literal(String),
    Var { name: String, slot: usize, face: Option<String>, pill: Option<String>, pill_text: Option<String>, priority: Option<i64> },
}

struct BarFaces {
    key: (u64, u64), base_name: &'static str, palette: Vec<Face>,
    by_name: Vec<(String, Option<FaceHandle>)>, colors: Vec<(String, Option<([u8; 3], [u8; 3])>)>,
}
impl BarFaces {
    fn for_table(vm: &Vm, ft: &super::super::FaceTable, key: (u64, u64)) -> Result<Self> {
        let base_name = if vm.named(ft, "mode-line-active").is_some() { "mode-line-active" } else { "mode-line" };
        let base = vm.named(ft, base_name).ok_or("mode-line face required")?;
        Ok(Self { key, base_name, palette: vec![ft.face(base)], by_name: Vec::with_capacity(8), colors: Vec::with_capacity(8) })
    }
    fn resolve(&mut self, vm: &Vm, ft: &super::super::FaceTable, name: &str) -> Option<FaceHandle> {
        if let Some((_, h)) = self.by_name.iter().find(|(n, _)| n == name) { return *h; }
        let h = vm.band_face(ft, name, self.base_name).map(|f| { self.palette.push(ft.face(f)); FaceHandle(self.palette.len() as u32 - 1) });
        self.by_name.push((name.to_owned(), h));
        h
    }
    fn name_of(&self, handle: FaceHandle) -> Option<&String> {
        self.by_name.iter().find_map(|(n, h)| (*h == Some(handle)).then_some(n))
    }
    fn color(&mut self, vm: &Vm, ft: &super::super::FaceTable, name: &str) -> Option<([u8; 3], [u8; 3])> {
        if let Some((_, c)) = self.colors.iter().find(|(n, _)| n == name) { return *c; }
        let c = vm.band_face(ft, name, self.base_name).map(|h| { let f = ft.face(h); (f.foreground, f.background) });
        self.colors.push((name.to_owned(), c));
        c
    }
    fn pill(&mut self, vm: &Vm, ft: &super::super::FaceTable, bg: &str, fg: Option<&str>, mod_fg: Option<&str>, modified: bool) -> Option<Pill> {
        let (_, background) = self.color(vm, ft, bg)?;
        let foreground = modified.then(|| mod_fg.and_then(|n| self.color(vm, ft, n))).flatten()
            .or_else(|| fg.and_then(|n| self.color(vm, ft, n))).map(|(f, _)| f);
        Some(Pill { background, radius: PILL_RADIUS, foreground })
    }
}

type ProcKey = (u64, u64, u64);
type SlowKey = (u64, u64, u64, u64, usize);

#[derive(Default)]
struct SlowCache {
    global_mode: Option<(SlowKey, Band)>, minor_modes: Option<(SlowKey, Band)>,
    major_mode: Option<((u64, u64, u64, u64, u64, u64), Band)>,
    process: Option<((u64, u64, u64, ProcKey, u64, u64), Band)>,
}

#[derive(Clone, Copy)]
enum ClickPiece { Plain(usize), BufferName(usize), Var(usize, usize), Band(u8, usize) }
enum ClickRecord { None, Custom(Band), Native(Vec<ClickPiece>) }

/// Persistent status bar caches kept on `Vm::status_bar_parts'.
pub(crate) struct BarState {
    spec_epoch: (u64, u64), spec: Vec<BarItem>, icon_epoch: (u64, u64), icons: [String; 7],
    faces: Option<BarFaces>, slow: SlowCache, click: ClickRecord,
    cached_pieces: Vec<PieceOut>, motion_meta: Option<(usize, bool, bool, Option<FaceHandle>)>,
}
impl Default for BarState {
    fn default() -> Self {
        Self { spec_epoch: (u64::MAX, u64::MAX), spec: vec![], icon_epoch: (u64::MAX, u64::MAX),
               icons: Default::default(), faces: None, slow: SlowCache::default(), click: ClickRecord::None,
               cached_pieces: vec![], motion_meta: None }
    }
}

struct Facts {
    line: usize, column: usize, start: usize, end: usize, begv: usize, zv: usize, z: usize,
    modified: bool, read_only: bool, line_numbers: bool, size: bool, kbd_macro: bool, overwrite: bool,
    recursive: usize, region: Option<(usize, usize)>,
}
struct PieceOut { text: String, runs: Vec<FaceRun>, width: usize, name: Option<String>, pill: Option<Pill>, priority: Option<i64>, clicks: Vec<ClickPiece>, is_position: bool }
impl PieceOut {
    fn new(name: Option<String>, priority: Option<i64>, is_position: bool) -> Self {
        Self { text: String::new(), runs: vec![], width: 0, name, pill: None, priority, clicks: vec![], is_position }
    }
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
    let tail = (width - 3) / 2;
    let mut out = String::with_capacity(name.len().min(width + 3));
    out.extend(name.chars().take(width - 3 - tail));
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
fn format_position(line: usize, col: usize, start: usize, end: usize, begv: usize, zv: usize, line_numbers: bool, size: bool, out: &mut String) {
    if line_numbers { let _ = write!(out, "C{col} "); } else { let _ = write!(out, "{line}:{col} "); }
    if end < zv && start > begv { let _ = write!(out, "{:2}%", mode_line::percent99(start - begv, zv - begv)); }
    if size { out.push(' '); out.push_str(&mode_line::pint2hrstr(0, (zv - begv) as i64)); }
}

fn text_columns(s: &str, rule: Option<&WidthRule>) -> usize {
    if s.is_ascii() { return s.len(); }
    s.chars().map(|c| if matches!(c, '\u{E000}'..='\u{F8FF}' | '\u{F0000}'..='\u{FFFFD}' | '\u{100000}'..='\u{10FFFD}') { 1 } else { rule.map_or(1, |r| r.width(c as u32)) }).sum()
}

fn kept_pieces(pieces: &[PieceOut], columns: usize) -> Vec<bool> {
    let mut width: usize = pieces.iter().map(|p| p.width).sum();
    let mut keep = vec![true; pieces.len()];
    if width > columns {
        let mut ranked: Vec<(i64, usize)> = pieces.iter().enumerate().filter_map(|(i, p)| Some((p.priority?, i))).collect();
        ranked.sort_by_key(|&(prio, i)| (prio, std::cmp::Reverse(i)));
        for (_, i) in ranked { if width <= columns { break; } keep[i] = false; width -= pieces[i].width; }
    }
    keep
}

fn assemble_bar(pieces: &[PieceOut], columns: usize, window: u64, focused: bool, palette: Vec<Face>) -> (StatusBarSnapshot, Vec<ClickPiece>) {
    let keep = kept_pieces(pieces, columns);
    let (mut utf8, mut face_runs, mut segments, mut clicks) = (String::with_capacity(96), Vec::with_capacity(12), Vec::with_capacity(pieces.len()), Vec::with_capacity(pieces.len()));
    for (i, p) in pieces.iter().enumerate() {
        if !keep[i] || p.text.is_empty() { continue; }
        let at = utf8.len();
        utf8.push_str(&p.text);
        face_runs.extend(p.runs.iter().map(|r| FaceRun { bytes: r.bytes.start + at..r.bytes.end + at, face: r.face }));
        if let Some(name) = &p.name { segments.push(Segment { bytes: at..utf8.len(), name: name.clone(), pill: p.pill }); }
        clicks.extend_from_slice(&p.clicks);
    }
    (StatusBarSnapshot { x: 0, y: 0, width: 0, height: 0, text: TextSlice { extends: vec![], utf8, face_runs, raw: vec![] },
                         face: FaceHandle(0), faces: palette, window, focused, marks: BandMarks { segments, icons: vec![] } }, clicks)
}

fn humanise_mode_name(form: Form) -> Form {
    let Form::List(mut items) = form else { return form };
    match items.first() {
        Some(Form::Sym(s)) if s == "lexical-binding" && items.len() >= 2 => { items[1] = Form::String(String::new()); Form::List(items) }
        Some(Form::Sym(s)) if s == ":eval" => Form::List(items),
        Some(Form::Sym(s)) if s == ":propertize" && items.len() >= 2 => { items[1] = humanise_mode_name(std::mem::replace(&mut items[1], Form::Sym("nil".into()))); Form::List(items) }
        _ => Form::List(items.into_iter().map(humanise_mode_name).collect()),
    }
}

impl Vm {
    #[inline] fn sym_str(&self, v: Value) -> Option<&str> { (v.tag() == 7).then(|| v.index(7).ok()).flatten().and_then(|i| self.symbol_names.get(i.saturating_sub(1)).map(String::as_str)) }
    #[inline] fn known_var(&mut self, k: Known) -> Value { let s = self.known_slot(k); self.var(s) }
    #[inline] fn bar_var(&mut self, slot: usize, buf: Value) -> Result<Value> { if buf == self.buffer_cell() { self.variable_value(slot) } else { self.value_in_buffer(slot, buf) } }
    #[inline] pub(super) fn bar_known(&mut self, k: Known, buf: Value) -> Result<Value> { let s = self.known_slot(k); self.bar_var(s, buf) }
    #[inline] pub(super) fn bar_known_on(&mut self, k: Known, buf: Value) -> Result<bool> { Ok(!matches!(self.bar_known(k, buf)?, Value::NIL | Value::UNBOUND)) }

    fn sync_bar_spec(&mut self, state: &mut BarState) -> Result<()> {
        let key = (self.known_var(Known::RomacsStatusBarSpecEpoch).0, self.gc.stats.collections);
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
        if let Some(name) = self.sym_str(val) { return Ok(BUILTINS.iter().find(|(n, _, _)| *n == name).map(|(_, b, _)| BarItem::Builtin(*b))); }
        if matches!(self.object_if(val), Some(Object::String(_))) { return Ok(Some(BarItem::Literal(String::from_utf8_lossy(&self.string_bytes(val)?).into_owned()))); }
        let Ok((head, mut rest)) = self.cons_pair(val) else { return Ok(None) };
        let Some(name) = self.sym_str(head).map(str::to_owned) else { return Ok(None) };
        let (mut var_slot, mut is_fn, mut face, mut pill, mut pill_text, mut priority) = (None, false, None, None, None, None);
        while let Ok((k, after_k)) = self.cons_pair(rest) && let Ok((v, next)) = self.cons_pair(after_k) {
            let sym = self.sym_str(v).filter(|&s| s != "nil").map(str::to_owned);
            match self.sym_str(k).map(str::to_owned).as_deref() {
                Some(":var") => if let Some(s) = sym { var_slot = Some(self.slot(&s)); },
                Some(":function") => is_fn = true, Some(":face") => face = sym, Some(":pill") => pill = sym,
                Some(":pill-text") => pill_text = sym, Some(":priority") => priority = v.integer_value(), _ => {}
            }
            rest = next;
        }
        let slot = var_slot.or_else(|| is_fn.then(|| self.slot(&format!("romacs-status-bar--seg-{name}"))));
        Ok(slot.map(|slot| BarItem::Var { name, slot, face, pill, pill_text, priority }))
    }

    fn sync_bar_icons(&mut self, state: &mut BarState) -> Result<()> {
        let key = (self.known_var(Known::RomacsStatusBarIconEpoch).0, self.gc.stats.collections);
        if state.icon_epoch == key { return Ok(()); }
        state.icons = Default::default();
        let vec_v = self.known_var(Known::RomacsStatusBarIcons);
        if let Some(Object::Vector(v)) = self.object_if(vec_v) {
            let elems: Vec<Value> = v.iter().take(7).copied().collect();
            for (slot, val) in state.icons.iter_mut().zip(elems) { if let Some(s) = self.str_view(val) { *slot = String::from_utf8_lossy(s.bytes()).into_owned(); } }
        }
        state.icon_epoch = key;
        Ok(())
    }

    #[inline] pub(super) fn effective_recursive_depth(&mut self) -> usize {
        let raw = self.known_var(Known::RomacsCommandLoopLevel).integer_value().map_or(0, |n| n.max(0) as usize);
        let ignored = self.names.get("romacs-status-bar-ignore-recursive-depth")
            .and_then(|&slot| self.var(slot).integer_value()).map_or(0, |n| n.max(0) as usize);
        raw.saturating_sub(ignored)
    }

    fn bar_facts_fast(&mut self, owner: Value, buf: Value, text_height: u32, need_pos: bool, need_sel: bool) -> Result<Facts> {
        let modified = self.buffer_state(buf)?.modified();
        let (read_only, line_numbers, size) = (self.bar_known_on(Known::BufferReadOnly, buf)?, self.bar_known_on(Known::DisplayLineNumbers, buf)?, self.bar_known_on(Known::SizeIndicationMode, buf)?);
        let (kbd_macro, overwrite) = (self.bar_known_on(Known::DefiningKbdMacro, buf)?, self.bar_known_on(Known::OverwriteMode, buf)?);
        let recursive = self.effective_recursive_depth();
        let start_pos = self.marker_position_value(self.window(owner)?.start)?.integer_value().unwrap_or(1) as usize;
        let point_pos = if self.window(owner)?.buffer != buf {
            match self.object(buf)? { Object::Buffer(b) => b.char_of_byte(b.point)?.0 + 1, Object::ByteBuffer(b) => b.point.0 + 1, _ => 1 }
        } else { self.window_point_value(owner)?.integer_value().unwrap_or(1) as usize };
        let mark_pos = (need_sel && self.bar_known_on(Known::MarkActive, buf)? && self.bar_known_on(Known::TransientMarkMode, buf)?)
            .then(|| self.buffer_mark_value(buf).and_then(|m| self.marker_position_value(m).ok()?.integer_value()).and_then(|m| usize::try_from(m).ok())).flatten();
        let (_, displayed) = self.window_rows(text_height);
        self.mirror_shown(buf)?;
        let (line, column, start, end, begv, zv, z, region) = self.bar_geometry_facts(buf, start_pos, point_pos, mark_pos, displayed, need_pos, line_numbers)?;
        Ok(Facts { line, column, start, end, begv, zv, z, modified, read_only, line_numbers, size, kbd_macro, overwrite, recursive, region })
    }

    #[allow(clippy::too_many_arguments)]
    fn bar_geometry_facts(&mut self, buf: Value, start_pos: usize, point_pos: usize, mark_pos: Option<usize>, displayed: usize,
                          need_pos: bool, line_numbers: bool) -> Result<(usize, usize, usize, usize, usize, usize, usize, Option<(usize, usize)>)> {
        let mut need_rule = None;
        let (line, mut col, start, end, begv, zv, z, region) = {
            let b = self.shown_text(buf)?;
            let acc = b.accessible();
            let (begv_b, zv_b, len_b, z) = (acc.start.0, acc.end.0, b.len_bytes(), b.len_chars() + 1);
            let begv = if begv_b == 0 { 1 } else { b.char_of_byte(acc.start)?.0 + 1 };
            let zv = if zv_b == len_b { z } else { b.char_of_byte(acc.end)?.0 + 1 };
            let byte_at = |c: usize| b.byte_of_char(crate::coordinates::CharOffset(c.clamp(1, z) - 1)).map(|o| o.0.clamp(begv_b, zv_b));
            let (mut line, mut col, mut start, mut end) = (1, 0, begv, zv);
            if need_pos {
                let pb = byte_at(point_pos)?;
                if !line_numbers { line = b.line_of_byte(ByteOffset(pb))? - if begv_b == 0 { 0 } else { b.line_of_byte(acc.start)? } + 1; }
                let ls = crate::window::line_start(b, begv_b, pb);
                let sl = b.slice(ByteOffset(ls)..ByteOffset(pb))?;
                if sl.bytes().all(|x| (0x20..0x7f).contains(&x)) { col = sl.len(); } else { need_rule = Some((ls, pb)); }
                start = start_pos.clamp(begv, zv);
                if start > begv {
                    let sb = byte_at(start)?;
                    let f = crate::text::Newlines::newlines_after(b.body(), sb, zv_b, displayed);
                    let eb = match f.last { Some(last) if f.count == displayed => last + 1, _ if displayed == 0 => sb, _ => zv_b };
                    end = if eb == zv_b { zv } else { b.char_of_byte(ByteOffset(eb))?.0 + 1 };
                }
            }
            let region = if let Some(mark) = mark_pos && point_pos != mark {
                let (s, e) = (point_pos.min(mark), point_pos.max(mark));
                let (fb, tb) = (b.byte_of_char(crate::coordinates::CharOffset(s.clamp(1, z) - 1))?, b.byte_of_char(crate::coordinates::CharOffset(e.clamp(1, z) - 1))?);
                Some((b.line_of_byte(tb)? - b.line_of_byte(fb)? + usize::from(tb.0 > fb.0 && !b.newline_at(tb.0 - 1)), e - s))
            } else { None };
            (line, col, start, end, begv, zv, z, region)
        };
        if let Some((ls, pb)) = need_rule {
            let r = self.buffer_width_rule(buf)?;
            let b = self.shown_text(buf)?;
            col = b.column_range(ls..pb, &r, None)?.unwrap_or(0);
        }
        Ok((line, col, start, end, begv, zv, z, region))
    }

    fn append_lisp_str(&mut self, val: Value, def: Option<FaceHandle>, faces: &mut BarFaces, table: &super::super::TableRef, out: &mut String, runs: &mut Vec<FaceRun>) -> Result<usize> {
        let Some(Object::String(s)) = self.object_if(val) else { return Ok(0) };
        let has_props = s.properties.has_intervals();
        let bytes = self.string_bytes(val)?;
        if bytes.is_empty() { return Ok(0); }
        let (start, valid_utf8) = (out.len(), std::str::from_utf8(&bytes).is_ok());
        out.push_str(&String::from_utf8_lossy(&bytes));
        let end = out.len();
        if !has_props || !valid_utf8 { if let Some(f) = def { runs.push(FaceRun { bytes: start..end, face: f }); } return Ok(end - start); }
        let face_key = crate::store_val::store_key(self.intern_property_key("face"));
        let named: Vec<(usize, usize, Option<String>)> = match self.object_if(val) {
            Some(Object::String(s)) => s.properties.runs().iter(0..bytes.len()).map(|(r, set)| (
                start + r.start, start + r.end,
                set.get(face_key).map(|p| self.store_pool.resolve(&p.value)).and_then(|v| self.ml_face_name(v)),
            )).collect(),
            _ => vec![],
        };
        let ft = self.face_table(table);
        for (b0, b1, name) in named {
            if b0 < b1 && let Some(face) = name.as_deref().and_then(|n| faces.resolve(self, ft, n)).or(def) { runs.push(FaceRun { bytes: b0..b1, face }); }
        }
        Ok(end - start)
    }

    fn append_band(vm: &Vm, band: &Band, faces: &mut BarFaces, ft: &super::super::FaceTable, out: &mut String, runs: &mut Vec<FaceRun>) {
        if band.text.is_empty() { return; }
        let base = out.len();
        out.push_str(&band.text);
        for (r, name) in &band.runs { if r.start < r.end && let Some(face) = faces.resolve(vm, ft, name) { runs.push(FaceRun { bytes: base + r.start..base + r.end, face }); } }
    }

    fn cached_band<K: PartialEq + Copy>(&mut self, slot: &mut Option<(K, Band)>, key: K, owner: &mut Value, buf: &mut Value, columns: usize,
                                        form: impl FnOnce(&mut Vm, Value) -> Result<Option<Form>>) -> Result<Band> {
        if let Some((k, band)) = slot && *k == key { self.display_state.stats.pieces_reused += 1; return Ok(band.clone()); }
        let stack = self.slot("#:vm2-bar-root-stack");
        let pair = self.alloc_cons(*owner, *buf);
        let prev = match self.var(stack) { Value::UNBOUND => Value::NIL, v => v };
        let pushed = self.alloc_cons(pair, prev);
        self.set_var(stack, pushed);
        let outcome = (|| {
            let b = self.cons_pair(self.cons_pair(self.var(stack))?.0)?.1;
            match form(self, b)? {
                Some(fmt) => { let (o, b) = self.cons_pair(self.cons_pair(self.var(stack))?.0)?; self.window_line(o, b, columns, |vm, st| vm.mode_line_expand(&fmt, st, Target::Bar)) }
                None => Ok(Band::new(Target::Display, &[], 0, self.buffer_width_rule(b)?)),
            }
        })();
        if let Ok((top, rest)) = self.cons_pair(self.var(stack)) {
            self.set_var(stack, if rest == Value::NIL { Value::UNBOUND } else { rest });
            if let Ok((o, b)) = self.cons_pair(top) { (*owner, *buf) = (o, b); }
        }
        let band = outcome?;
        *slot = Some((key, band.clone()));
        Ok(band)
    }

    fn global_mode_form(&mut self, buf: Value) -> Result<Option<Form>> {
        let (misc, gms, modes) = (self.bar_known(Known::ModeLineMiscInfo, buf)?, self.bar_known(Known::GlobalModeString, buf)?, self.bar_known(Known::ModeLineModes, buf)?);
        let (gnu_modes, gnu_misc) = (self.known_var(Known::RomacsStatusBarGnuModes), self.known_var(Known::RomacsStatusBarGnuMisc));
        let mut items: Vec<Form> = vec![];
        let mut cur = modes;
        while let Ok((elt, tail)) = self.cons_pair(cur) {
            let mut m = gnu_modes;
            let mut skip = self.str_view(elt).is_some_and(|s| matches!(s.bytes(), b"" | b" "));
            while !skip && let Ok((h, t)) = self.cons_pair(m) { if h == elt { skip = true; } m = t; }
            if !skip { items.push(self.mode_line_form(elt)); }
            cur = tail;
        }
        if !matches!(misc, Value::NIL | Value::UNBOUND) { if !(matches!(gms, Value::NIL | Value::UNBOUND) && misc == gnu_misc) { items.push(self.mode_line_form(misc)); } }
        else if !matches!(gms, Value::NIL | Value::UNBOUND) { items.push(Form::Sym("global-mode-string".into())); }
        Ok((!items.is_empty()).then(|| Form::List(std::iter::once(Form::String(String::new())).chain(items).collect())))
    }

    fn push_cached_band(&self, band: &Band, prefix: &str, idx: u8, faces: &mut BarFaces, table: &super::super::TableRef, out: &mut PieceOut) {
        if band.text.is_empty() { return; }
        if !prefix.is_empty() { out.push_plain(prefix, None); }
        Self::append_band(self, band, faces, self.face_table(table), &mut out.text, &mut out.runs);
        out.clicks.push(ClickPiece::Band(idx, band.text.len()));
    }

    fn push_vc(&mut self, icons: &[String; 7], faces: &mut BarFaces, buf: Value, table: &super::super::TableRef, out: &mut PieceOut) -> Result<()> {
        let vc = self.bar_known(Known::VcMode, buf)?;
        let Some(s) = self.str_view(vc) else { return Ok(()) };
        let branch = strip_vc_backend(&String::from_utf8_lossy(s.bytes())).to_owned();
        if branch.is_empty() { return Ok(()); }
        let dim = faces.resolve(self, self.face_table(table), "romacs-mode-line-dim");
        out.push_plain("  ", None);
        if !icons[ICON_BRANCH].is_empty() { out.push_plain(&format!("{} ", icons[ICON_BRANCH]), dim); }
        out.text.push_str(&branch);
        out.clicks.push(ClickPiece::Var(self.known_slot(Known::VcMode), branch.len()));
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn render_builtin_meta(&mut self, which: Builtin, icons: &[String; 7], faces: &mut BarFaces, slow: &mut SlowCache,
                           window: u64, proc_key: ProcKey, owner: &mut Value, buf: &mut Value, columns: usize, table: &super::super::TableRef, out: &mut PieceOut) -> Result<()> {
        let (ep, gc) = (self.display_state.mode_line_epoch, self.gc.stats.collections);
        match which {
            Builtin::Vc => self.push_vc(icons, faces, *buf, table, out)?,
            Builtin::MajorMode => {
                let val = self.bar_known(Known::ModeName, *buf)?;
                if matches!(self.object_if(val), Some(Object::String(_))) {
                    out.push_plain(" ", None);
                    let n = self.append_lisp_str(val, None, faces, table, &mut out.text, &mut out.runs)?;
                    if n > 0 { out.clicks.push(ClickPiece::Plain(n)); }
                } else if !matches!(val, Value::NIL | Value::UNBOUND) {
                    let lex = self.bar_known(Known::LexicalBinding, *buf)?.0;
                    let band = self.cached_band(&mut slow.major_mode, (window, buf.0, val.0, lex, ep, gc), owner, buf, columns,
                        |vm, b| { let v = vm.bar_known(Known::ModeName, b)?; Ok(Some(humanise_mode_name(vm.mode_line_form(v)))) })?;
                    self.push_cached_band(&band, " ", 2, faces, table, out);
                }
            }
            Builtin::Process => {
                let val = self.bar_known(Known::ModeLineProcess, *buf)?;
                if matches!(val, Value::NIL | Value::UNBOUND) {
                    let p = crate::prim::Leaf::new(self).buffer_process(*buf);
                    if p != Value::NIL && let Ok(st) = crate::prim::Leaf::new(self).process_status(p) && let Some(name) = self.sym_str(st).map(str::to_owned) {
                        out.push_plain(&format!(":{name}"), None);
                    }
                } else if let Some(s) = self.str_view(val) && !s.bytes().contains(&b'%') {
                    let n = self.append_lisp_str(val, None, faces, table, &mut out.text, &mut out.runs)?;
                    if n > 0 { out.clicks.push(ClickPiece::Plain(n)); }
                } else {
                    let band = self.cached_band(&mut slow.process, (window, buf.0, val.0, proc_key, ep, gc), owner, buf, columns,
                        |vm, b| { let v = vm.bar_known(Known::ModeLineProcess, b)?; Ok(Some(vm.mode_line_form(v))) })?;
                    self.push_cached_band(&band, "", 3, faces, table, out);
                }
            }
            Builtin::GlobalMode => {
                let band = self.cached_band(&mut slow.global_mode, (window, buf.0, ep, gc, columns), owner, buf, columns, |vm, b| vm.global_mode_form(b))?;
                self.push_cached_band(&band, "", 0, faces, table, out);
            }
            Builtin::MinorModes => {
                let band = self.cached_band(&mut slow.minor_modes, (window, buf.0, ep, gc, columns), owner, buf, columns,
                    |_, _| Ok(Some(Form::List(vec![Form::String(String::new()), Form::String(" ".into()), Form::Sym("minor-mode-alist".into())]))))?;
                self.push_cached_band(&band, "", 1, faces, table, out);
            }
            _ => {}
        }
        Ok(())
    }

    fn push_buf_part(&mut self, which: Builtin, facts: &Facts, icons: &[String; 7], faces: &mut BarFaces, buf: Value, table: &super::super::TableRef, out: &mut PieceOut) -> Result<()> {
        if matches!(which, Builtin::Buffer | Builtin::ModeIcon) {
            if which == Builtin::Buffer {
                out.pill = faces.pill(self, self.face_table(table), "romacs-mode-line-pill", Some("romacs-mode-line-pill"), Some("romacs-mode-line-modified"), facts.modified);
                out.push_plain(" ", None);
            }
            let iv = self.bar_known(Known::RomacsStatusBarModeIcon, buf)?;
            let n = self.append_lisp_str(iv, None, faces, table, &mut out.text, &mut out.runs)?;
            if n > 0 { out.clicks.push(ClickPiece::Plain(n)); }
        }
        if matches!(which, Builtin::Buffer | Builtin::BufferName) {
            let max_w = self.known_var(Known::RomacsStatusBarNameWidth).integer_value().and_then(|n| usize::try_from(n).ok()).unwrap_or(48);
            let bname = self.buffer_state(buf)?.name.as_deref().unwrap_or("").to_owned();
            let shown = middle_cut(&bname, max_w);
            if !shown.is_empty() { out.text.push_str(&shown); out.clicks.push(ClickPiece::BufferName(shown.len())); }
        }
        if matches!(which, Builtin::Buffer | Builtin::Narrow) && (facts.begv > 1 || facts.zv < facts.z) { out.push_plain(&format!(" {}", icons[ICON_NARROW]), None); }
        if matches!(which, Builtin::Buffer | Builtin::Modified) {
            if facts.read_only { out.push_plain(&format!(" {}", icons[ICON_READ_ONLY]), None); }
            else if facts.modified { out.push_plain(&format!(" {}", icons[ICON_MODIFIED]), None); }
            else { out.push_plain(" ", None); }
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn render_item(&mut self, item: &BarItem, facts: &Facts, icons: &[String; 7], faces: &mut BarFaces, slow: &mut SlowCache,
                   window: u64, proc_key: ProcKey, owner: &mut Value, buf: &mut Value, columns: usize, table: &super::super::TableRef, rule: &mut Option<WidthRule>) -> Result<PieceOut> {
        let mut out = match item {
            BarItem::Literal(s) => { let mut o = PieceOut::new(None, None, false); o.push_plain(s, None); o }
            BarItem::Var { name, slot, face, pill, pill_text, priority } => {
                let mut o = PieceOut::new(Some(name.clone()), *priority, false);
                let def = face.as_deref().and_then(|n| faces.resolve(self, self.face_table(table), n));
                let val = self.bar_var(*slot, *buf)?;
                let n = self.append_lisp_str(val, def, faces, table, &mut o.text, &mut o.runs)?;
                if n > 0 { o.pill = pill.as_deref().and_then(|bg| faces.pill(self, self.face_table(table), bg, pill_text.as_deref(), None, false)); o.clicks.push(ClickPiece::Var(*slot, n)); }
                o
            }
            BarItem::Builtin(b) => {
                let &(name, _, priority) = BUILTINS.iter().find(|(_, x, _)| x == b).unwrap_or(&("", Builtin::State, None));
                let mut o = PieceOut::new(Some(name.into()), priority, *b == Builtin::Position);
                match *b {
                    Builtin::State if facts.kbd_macro || facts.overwrite || facts.recursive > 0 => {
                        let ft = self.face_table(table);
                        let f = faces.resolve(self, ft, "romacs-mode-line-state");
                        o.pill = faces.pill(self, ft, "romacs-mode-line-state-pill", Some("romacs-mode-line-state-pill"), None, false);
                        if facts.kbd_macro { o.push_plain(&format!(" {} ", icons[ICON_RECORD]), f); }
                        if facts.overwrite { o.push_plain(&format!(" {} ", icons[ICON_OVERWRITE]), f); }
                        if facts.recursive > 0 { o.push_plain(&if facts.recursive > 5 { " ... ".into() } else { format!(" {}{} ", "[".repeat(facts.recursive), "]".repeat(facts.recursive)) }, f); }
                    }
                    Builtin::Position => {
                        let f = faces.resolve(self, self.face_table(table), "romacs-mode-line-dim");
                        let mut pos = String::with_capacity(24);
                        format_position(facts.line, facts.column, facts.start, facts.end, facts.begv, facts.zv, facts.line_numbers, facts.size, &mut pos);
                        o.push_plain(&pos, f);
                    }
                    Builtin::Selection => if let Some((l, c)) = facts.region { o.push_plain(&format!("  {} {l}×{c}", icons[ICON_REGION]), faces.resolve(self, self.face_table(table), "romacs-mode-line-dim")); },
                    Builtin::Buffer | Builtin::ModeIcon | Builtin::BufferName | Builtin::Narrow | Builtin::Modified => self.push_buf_part(*b, facts, icons, faces, *buf, table, &mut o)?,
                    Builtin::CentreAlign | Builtin::RightAlign => o.push_plain(" ", None),
                    Builtin::State => {}
                    other => self.render_builtin_meta(other, icons, faces, slow, window, proc_key, owner, buf, columns, table, &mut o)?,
                }
                o
            }
        };
        if !out.text.is_ascii() && rule.is_none() { *rule = Some(self.buffer_width_rule(*buf)?); }
        out.width = text_columns(&out.text, rule.as_ref());
        Ok(out)
    }

    #[allow(clippy::too_many_arguments)]
    fn render_native_pieces(&mut self, state: &mut BarState, mut owner: Value, mut buf: Value, window: u64, columns: usize,
                            table: &super::super::TableRef, face_key: (u64, u64), proc_key: ProcKey) -> Result<(Vec<PieceOut>, BarFaces, (usize, bool, bool, Option<FaceHandle>))> {
        self.sync_bar_spec(state)?;
        self.sync_bar_icons(state)?;
        let need_pos = state.spec.iter().any(|i| matches!(i, BarItem::Builtin(Builtin::Position)));
        let need_sel = state.spec.iter().any(|i| matches!(i, BarItem::Builtin(Builtin::Selection)));
        let [_, below] = self.window_dividers(owner)?;
        let text_height = self.window(owner)?.height.saturating_sub(below);
        let (_, displayed) = self.window_rows(text_height);
        let facts = self.bar_facts_fast(owner, buf, text_height, need_pos, need_sel)?;
        let mut faces = match state.faces.take() { Some(f) if f.key == face_key => f, _ => BarFaces::for_table(self, self.face_table(table), face_key)? };
        let (mut rule, mut pieces) = (None, Vec::with_capacity(state.spec.len()));
        let BarState { spec, icons, slow, .. } = state;
        for item in spec.iter() { pieces.push(self.render_item(item, &facts, icons, &mut faces, slow, window, proc_key, &mut owner, &mut buf, columns, table, &mut rule)?); }
        let pos_face = need_pos.then(|| faces.resolve(self, self.face_table(table), "romacs-mode-line-dim")).flatten();
        Ok((pieces, faces, (displayed, facts.line_numbers, facts.size, pos_face)))
    }

    /// Reassemble the bar from cached pieces on cursor motion, regenerating only `position'.
    pub(super) fn render_motion_bar(&mut self, buf: Value, window: u64, focused: bool, columns: usize, point_pos: usize, start_pos: usize) -> Result<Option<StatusBarSnapshot>> {
        let Some(super::super::BarParts(mut state)) = self.status_bar_parts.take() else { return Ok(None) };
        let res = (|| -> Result<Option<StatusBarSnapshot>> {
            let (Some((displayed, line_numbers, size, pos_face)), Some(faces)) = (state.motion_meta, &state.faces) else { return Ok(None) };
            if self.bar_known_on(Known::DisplayLineNumbers, buf)? != line_numbers || self.bar_known_on(Known::SizeIndicationMode, buf)? != size { return Ok(None); }
            if state.cached_pieces.iter().any(|p| p.is_position) {
                self.mirror_shown(buf)?;
                let (line, col, start, end, begv, zv, _, _) = self.bar_geometry_facts(buf, start_pos, point_pos, None, displayed, true, line_numbers)?;
                let mut pos = String::with_capacity(24);
                format_position(line, col, start, end, begv, zv, line_numbers, size, &mut pos);
                for p in &mut state.cached_pieces {
                    if !p.is_position { continue; }
                    p.text.clear(); p.runs.clear(); p.clicks.clear();
                    p.push_plain(&pos, pos_face);
                    p.width = pos.len();
                }
            }
            let (bar, clicks) = assemble_bar(&state.cached_pieces, columns, window, focused, faces.palette.clone());
            state.click = ClickRecord::Native(clicks);
            Ok(Some(bar))
        })();
        self.status_bar_parts = Some(super::super::BarParts(state));
        res
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn render_native_bar(&mut self, owner: Value, buf: Value, window: u64, focused: bool, columns: usize,
                                    table: &super::super::TableRef, face_key: (u64, u64), proc_key: ProcKey) -> Result<StatusBarSnapshot> {
        let mut state = self.status_bar_parts.take().map(|super::super::BarParts(s)| s).unwrap_or_default();
        let (pieces, faces, meta) = self.render_native_pieces(&mut state, owner, buf, window, columns, table, face_key, proc_key)?;
        let (bar, clicks) = assemble_bar(&pieces, columns, window, focused, faces.palette.clone());
        (state.faces, state.cached_pieces, state.motion_meta, state.click) = (Some(faces), pieces, Some(meta), ClickRecord::Native(clicks));
        self.status_bar_parts = Some(super::super::BarParts(state));
        Ok(bar)
    }

    fn piece_click_props(&mut self, buf: Value, clicks: &[ClickPiece], slow: &SlowCache, wanted: &'static [&'static str]) -> Result<Vec<(std::ops::Range<usize>, mode_line::Projected)>> {
        if wanted.is_empty() { return Ok(vec![]); }
        let bands = [slow.global_mode.as_ref().map(|x| &x.1), slow.minor_modes.as_ref().map(|x| &x.1),
                     slow.major_mode.as_ref().map(|x| &x.1), slow.process.as_ref().map(|x| &x.1)];
        let keys: Vec<_> = wanted.iter().map(|&n| (n, crate::store_val::store_key(self.intern_property_key(n)))).collect();
        let (mut out, mut at) = (vec![], 0usize);
        for &c in clicks {
            let n = match c {
                ClickPiece::Plain(n) => n,
                ClickPiece::BufferName(n) => {
                    let map = self.known_var(Known::ModeLineBufferIdentificationKeymap);
                    if wanted.contains(&"local-map") && !matches!(map, Value::NIL | Value::UNBOUND) {
                        out.push((at..at + n, std::sync::Arc::new(vec![("local-map", std::sync::Arc::new(Form::Object(crate::handle::FormObject::new(self, map))))])));
                    }
                    n
                }
                ClickPiece::Var(slot, n) => {
                    if let Ok(src) = self.bar_var(slot, buf) && let Some(Object::String(s)) = self.object_if(src) && s.properties.has_intervals() {
                        let spans: Vec<_> = s.properties.runs().iter(0..s.bytes().len().min(n)).map(|(r, set)| {
                            let ps: Vec<_> = set.props().iter().filter_map(|p| {
                                let v = self.store_pool.resolve(&p.value);
                                (v != Value::NIL).then(|| keys.iter().find(|(_, kid)| *kid == p.key).map(|&(name, _)| (name, v)))?
                            }).collect();
                            (at + r.start, at + r.end.min(n), ps)
                        }).collect();
                        for (b0, b1, ps) in spans {
                            if b0 < b1 && !ps.is_empty() {
                                let forms: Vec<_> = ps.into_iter().map(|(name, v)| (name, std::sync::Arc::new(Form::Object(crate::handle::FormObject::new(self, v))))).collect();
                                out.push((b0..b1, std::sync::Arc::new(forms)));
                            }
                        }
                    }
                    n
                }
                ClickPiece::Band(idx, n) => {
                    if let Some(b) = bands.get(idx as usize).copied().flatten() {
                        for (r, props) in &b.props {
                            let ps: Vec<_> = props.iter().filter(|(name, _)| wanted.contains(name)).cloned().collect();
                            if r.start < r.end && !ps.is_empty() { out.push((at + r.start..at + r.end, std::sync::Arc::new(ps))); }
                        }
                    }
                    n
                }
            };
            at += n;
        }
        Ok(out)
    }

    /// Splice rendered native bar pieces directly into an enclosing Band without
    /// re-parsing `%`-constructs, preserving faces and projected click properties.
    pub(in super::super) fn splice_native_bar(&mut self, band: &mut Band, state: &mode_line::SpecState, precision: i64,
                                    outer: Option<&mode_line::Propertize>) -> Result<i64> {
        let (win, buf) = (self.selected_window_value()?, self.buffer_cell());
        let cols = state.clip.unwrap_or_else(|| (self.window(win).map_or(0, |w| w.width) / self.window_state.column.max(1)).max(1) as usize);
        let (window_id, table) = (self.window(win)?.id, self.window_faces(win)?);
        let mut local = BarState::default();
        let pk = self.buffer_process_key(buf);
        let (pieces, faces, _) = self.render_native_pieces(&mut local, win, buf, window_id, cols, &table, (self.display_state.face_revision, table.id()), pk)?;
        let live_buf = self.buffer_cell();
        let keep = kept_pieces(&pieces, cols);
        let mut written = 0i64;
        for (i, p) in pieces.iter().enumerate() {
            if !keep[i] || p.text.is_empty() || (precision > 0 && written >= precision) { continue; }
            let limit = if precision > 0 { p.text.char_indices().nth((precision - written) as usize).map_or(p.text.len(), |(b, _)| b) } else { p.text.len() };
            let props = if band.target == Target::NoProp { vec![] } else { self.piece_click_props(live_buf, &p.clicks, &local.slow, band.projected)? };
            let mut cuts: Vec<usize> = std::iter::once(0).chain(std::iter::once(limit))
                .chain(p.runs.iter().flat_map(|r| [r.bytes.start, r.bytes.end]))
                .chain(props.iter().flat_map(|(r, _)| [r.start, r.end]))
                .filter(|&b| b <= limit).collect();
            cuts.sort_unstable(); cuts.dedup();
            for w in cuts.windows(2) {
                let (a, b) = (w[0], w[1]);
                if a >= b { continue; }
                let face = p.runs.iter().find(|r| r.bytes.start <= a && a < r.bytes.end).and_then(|r| faces.name_of(r.face));
                let own_p = props.iter().find(|(r, _)| r.start <= a && a < r.end).map(|(_, pr)| pr);
                band.push_spliced(&p.text[a..b], outer, face, own_p);
                written += p.text[a..b].chars().count() as i64;
            }
        }
        Ok(written)
    }

    pub(super) fn render_native_bar_text(&mut self, owner: Value, buf: Value, columns: usize) -> Result<String> {
        let mut state = BarState::default();
        let (window, table) = (self.window(owner)?.id, self.window_faces(owner)?);
        let pk = self.buffer_process_key(buf);
        let (pieces, faces, _) = self.render_native_pieces(&mut state, owner, buf, window, columns, &table, (self.display_state.face_revision, table.id()), pk)?;
        Ok(assemble_bar(&pieces, columns, window, true, faces.palette).0.text.utf8)
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn render_custom_bar(&mut self, owner: Value, format: Value, window: u64, focused: bool, columns: usize,
                                    table: &super::super::TableRef, face_key: (u64, u64)) -> Result<StatusBarSnapshot> {
        let mut state = self.status_bar_parts.take().map(|super::super::BarParts(s)| s).unwrap_or_default();
        let buf = self.window(owner)?.buffer;
        let fmt = self.mode_line_form(format);
        let band = self.window_line(owner, buf, columns, |vm, st| vm.mode_line_expand(&fmt, st, Target::Bar))?;
        let mut faces = match state.faces.take() { Some(f) if f.key == face_key => f, _ => BarFaces::for_table(self, self.face_table(table), face_key)? };
        let (mut utf8, mut face_runs) = (String::with_capacity(band.text.len()), Vec::with_capacity(band.runs.len()));
        Self::append_band(self, &band, &mut faces, self.face_table(table), &mut utf8, &mut face_runs);
        let palette = faces.palette.clone();
        state.cached_pieces.clear();
        (state.faces, state.motion_meta, state.click) = (Some(faces), None, ClickRecord::Custom(band));
        self.status_bar_parts = Some(super::super::BarParts(state));
        Ok(StatusBarSnapshot { x: 0, y: 0, width: 0, height: 0, text: TextSlice { extends: vec![], utf8, face_runs, raw: vec![] },
                               face: FaceHandle(0), faces: palette, window, focused, marks: BandMarks::default() })
    }

    pub(super) fn bar_click_string(&mut self, buf: Value) -> Result<Option<Value>> {
        let Some(super::super::BarParts(state)) = self.status_bar_parts.take() else { return Ok(None) };
        let res = match &state.click {
            ClickRecord::None => Ok(None),
            ClickRecord::Custom(band) => self.mode_line_string(band, Value::NIL).map(Some),
            ClickRecord::Native(pieces) => self.build_native_click(buf, pieces, &state.slow).map(Some),
        };
        self.status_bar_parts = Some(super::super::BarParts(state));
        res
    }

    fn build_native_click(&mut self, buf: Value, pieces: &[ClickPiece], slow: &SlowCache) -> Result<Value> {
        let text = self.display_state.bar_cache.as_ref().map(|(_, b)| b.text.utf8.clone()).unwrap_or_default();
        let multibyte = !text.is_ascii();
        let (root, bslot) = (self.slot("#:vm2-click-str"), self.slot("#:vm2-click-buf"));
        self.set_var(bslot, buf);
        let s = self.make_lisp_string(text.into_bytes(), multibyte);
        self.set_var(root, s);
        let bands = [slow.global_mode.as_ref().map(|x| &x.1), slow.minor_modes.as_ref().map(|x| &x.1),
                     slow.major_mode.as_ref().map(|x| &x.1), slow.process.as_ref().map(|x| &x.1)];
        let mut at = 0usize;
        for &piece in pieces {
            let live_buf = self.var(bslot);
            let live = self.buffer_state(live_buf).is_ok_and(|b| b.live);
            let n = match piece {
                ClickPiece::Plain(n) => n,
                ClickPiece::BufferName(n) => {
                    let map = self.known_var(Known::ModeLineBufferIdentificationKeymap);
                    if !matches!(map, Value::NIL | Value::UNBOUND) {
                        let prop = crate::store_val::store_key(self.intern_property_key("local-map"));
                        let sv = self.store_pool.intern(map);
                        if let Ok(Object::String(st)) = self.object_mut(self.var(root)) {
                            let len = st.bytes().len();
                            st.properties.put_pairs(len, at..at + n, &[(prop, sv, romacs_store::Typed::None)], false);
                        }
                    }
                    n
                }
                ClickPiece::Var(slot, n) => { if live && let Ok(src) = self.bar_var(slot, live_buf) { self.copy_click_props(root, at, n, src)?; } n }
                ClickPiece::Band(idx, n) => { if let Some(b) = bands.get(idx as usize).copied().flatten() { self.apply_band_props(root, at, b)?; } n }
            };
            at += n;
        }
        self.set_var(bslot, Value::UNBOUND);
        Ok(self.replace_var(root, Value::UNBOUND))
    }

    fn copy_click_props(&mut self, dst_root: usize, dst_byte: usize, dst_len: usize, src: Value) -> Result<()> {
        let keys = ["local-map", "keymap", "help-echo"].map(|n| crate::store_val::store_key(self.intern_property_key(n)));
        let spans: Vec<_> = match self.object_if(src) {
            Some(Object::String(s)) if s.properties.has_intervals() => s.properties.runs().iter(0..s.bytes().len().min(dst_len)).map(|(r, set)| {
                let pairs: Vec<_> = set.props().iter().filter(|p| keys.contains(&p.key) && self.store_pool.resolve(&p.value) != Value::NIL)
                    .map(|p| (p.key, p.value.clone(), romacs_store::Typed::None)).collect();
                (dst_byte + r.start, dst_byte + r.end.min(dst_len), pairs)
            }).collect(),
            _ => return Ok(()),
        };
        if let Ok(Object::String(dst)) = self.object_mut(self.var(dst_root)) {
            let len = dst.bytes().len();
            for (b0, b1, pairs) in spans { if b0 < b1 && !pairs.is_empty() { dst.properties.put_pairs(len, b0..b1, &pairs, false); } }
        }
        Ok(())
    }

    fn apply_band_props(&mut self, dst_root: usize, dst_byte: usize, band: &Band) -> Result<()> {
        for (r, props) in &band.props {
            for (name, form) in props.iter() {
                let (prop, val) = (crate::store_val::store_key(self.intern_property_key(name)), self.ml_prop_value(form)?);
                let sv = self.store_pool.intern(val);
                if let Ok(Object::String(s)) = self.object_mut(self.var(dst_root)) {
                    let len = s.bytes().len();
                    s.properties.put_pairs(len, dst_byte + r.start..dst_byte + r.end, &[(prop, sv, romacs_store::Typed::None)], false);
                }
            }
        }
        Ok(())
    }
}
