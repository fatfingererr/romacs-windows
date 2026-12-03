//! The root frame's status bar (VM2-STATUS-BAR): a band between its root
//! window and its mini-window showing the mode line of the window GNU's
//! mode-line face rule treats as selected, expanded at the bar's columns
//! in `mode-line-active', like a window's own band. `romacs-status-bar-lines'
//! reserves it (window.rs `status_bar_reservation'); its height is the row
//! the host measures for its faces.
use super::mode_line;
use crate::{data::Object, *};
use romacs_layout_input::{BandMarks, Face, FaceHandle, FaceRun, Pill, Segment, StatusBarSnapshot, TextSlice};

/// What the bar's expansion depends on (`Vm::bar_key').
#[derive(Clone, Debug, PartialEq, Eq, romacs_snapshot::Snapshot)]
pub(crate) struct BarKey {
    epoch: u64, collections: u64, faces: (u64, u64), columns: usize, focused: bool,
    minibuffer: (u64, u64, u64),
    line: LineKey,
}

impl BarKey {
    /// This key less what only the line's `%'-specs read, which each
    /// piece's read set holds (`Vm::mode_line_spliced'): its window's point
    /// and start, and its buffer's tick, modified flag and narrowing.
    fn stable(&self) -> BarKey {
        let line = LineKey { point: 0, start: 0, modiff: 0, modified: false, accessible: (0, 0), ..self.line.clone() };
        BarKey { line, ..self.clone() }
    }
}

/// What the owner's line depends on (`Vm::line_key').
#[derive(Clone, Debug, PartialEq, Eq, romacs_snapshot::Snapshot)]
pub(crate) struct LineKey {
    id: u64, buffer: u64, name: Option<String>, format: u64, modiff: u64, modified: bool,
    point: i64, start: i64, size: (u32, u32), accessible: (usize, usize),
}

/// Where a frame's status bar goes and what it shows
/// (`Vm::status_bar_plan'): the window whose line it is, whether that
/// window has the focus, its width in columns, its place (x, y, width,
/// height) and the key its line is expanded under.
pub(crate) struct BarPlan {
    owner: Value,
    focused: bool,
    window: u64,
    columns: usize,
    pub(crate) place: (u32, u32, u32, u32),
    pub(crate) key: BarKey,
}

/// The corner radius of a segment's pill, in pixels.
const PILL_RADIUS: u32 = 6;

impl Vm {
    /// The window GNU's mode-line face rule treats as selected
    /// (CURRENT_MODE_LINE_ACTIVE_FACE_ID_3, dispextern.h:1553, with the
    /// real selected window, xdisp.c:28153): the selected window, or while
    /// it is the mini-window of an active minibuffer, the window
    /// `minibuffer-selected-window' names.
    pub(crate) fn real_selected_window(&mut self) -> Result<Value> {
        let selected = self.selected_window_value()?;
        if !self.window(selected)?.mini { return Ok(selected); }
        let level = self.slot("romacs--minibuf-level");
        if !self.variable_value(level)?.integer_value().is_some_and(|n| n > 0) { return Ok(selected); }
        let origin = self.slot("romacs--minibuf-selected-window");
        let origin = self.variable_value(origin)?;
        Ok(match self.object_if(origin) {
            Some(Object::Window(w)) if w.live() => origin,
            _ => selected,
        })
    }
    /// The window top-level frame ROOT's status bar shows
    /// (`romacs-status-bar-window') and whether it holds the focus: the
    /// real selected window while it is one of ROOT's ordinary windows;
    /// else ROOT's own selected window, unfocused.
    pub(crate) fn status_bar_owner(&mut self, root: Value) -> Result<(Value, bool)> {
        let real = self.real_selected_window()?;
        let w = self.window(real)?;
        if w.frame == root && !w.mini { return Ok((real, true)); }
        let selected = self.frame(root)?.selected;
        if self.window(selected).is_ok_and(|w| w.live() && !w.mini) { return Ok((selected, false)); }
        // ROOT's mini-window is selected without a minibuffer: the
        // ordinary window selected last.
        let mut leaves = vec![];
        self.window_leaves(self.frame(root)?.root, &mut leaves)?;
        let last = leaves.into_iter().max_by_key(|&v| self.window(v).map_or(0, |w| w.use_time));
        Ok((last.unwrap_or(selected), false))
    }
    /// The status bar the frame wants, whether or not its last layout
    /// found room for it (`status_bar_shown' says), so a bar dropped for
    /// its height is measured again. Runs the owning window's mode-line
    /// Lisp.
    /// The frame is the top-level frame whose id is FRAME.
    pub(crate) fn status_bar_snapshot(&mut self, frame: u64) -> Result<Option<StatusBarSnapshot>> {
        let Some(BarPlan { owner, focused, window, columns, place: (x, y, width, height), key }) = self.status_bar_plan(frame)? else { return Ok(None) };
        let place = |bar: StatusBarSnapshot| StatusBarSnapshot { x, y, width, height, ..bar };
        // Expanded again only when GNU's redisplay would update the line
        // (`BarKey'); otherwise the last expansion is shown where the bar is now.
        if let Some((known, bar)) = &self.display_state.bar_cache && *known == key {
            return Ok(Some(place(bar.clone())));
        }
        // Whether the owner's buffer is modified, read before its line's Lisp
        // runs: that may collect, which moves windows (`owner' is not rooted).
        let buffer = self.window(owner)?.buffer;
        // The owner's buffer's faces: its `face-remapping-alist' remaps the
        // bar's faces as it would the window's own mode line.
        let table = self.window_faces(owner)?;
        let modified = matches!(self.object(buffer)?, Object::Buffer(b) if b.state.modified());
        let band = self.status_bar_band(owner, columns, key.stable())?;
        // Kept for a click, which reads it as a string (`status_bar_target').
        self.status_bar_line = band.clone().map(super::BarLine);
        let ft = self.face_table(&table);
        let base_name = if self.named(ft, "mode-line-active").is_some() { "mode-line-active" } else { "mode-line" };
        let base = self.named(ft, base_name).ok_or("mode-line face required")?;
        let (text, runs, props, segments) = band.map_or_else(Default::default, |band| (band.text, band.runs, band.props, band.segments));
        // Its pills read whether its buffer is modified (`romacs-pill-modified').
        let marks = self.band_marks(&text, &props, &segments, &table, base_name, if modified { text.len() } else { 0 })?;
        // The bar's faces: its base face first, then those its runs use.
        let ft = self.face_table(&table);
        let mut faces = vec![ft.face(base)];
        let mut local: std::collections::HashMap<u32, FaceHandle> = std::collections::HashMap::new();
        let mut face_runs = vec![];
        for (bytes, name) in runs {
            let Some(handle) = self.band_face(ft, &name, base_name) else { continue };
            let face = *local.entry(handle.0).or_insert_with(|| {
                faces.push(ft.face(handle));
                FaceHandle(faces.len() as u32 - 1)
            });
            face_runs.push(FaceRun { bytes, face });
        }
        let bar = StatusBarSnapshot { x: 0, y: 0, width: 0, height: 0,
            text: TextSlice { extends: vec![], utf8: text, face_runs, raw: vec![] }, face: FaceHandle(0), faces, window, focused, marks };
        self.display_state.bar_cache = Some((key, bar.clone()));
        Ok(Some(place(bar)))
    }
    /// Where top-level frame FRAME's status bar goes and what its line is
    /// expanded under (`BarKey'); None when the frame wants none.
    pub(crate) fn status_bar_plan(&mut self, frame: u64) -> Result<Option<BarPlan>> {
        let top = self.frame_of_id(frame)?;
        let native = self.top_geometry(top)?;
        let reserved = native.status_reserved;
        if !self.status_bar_wanted(top) { return Ok(None); }
        let (owner, focused) = self.status_bar_owner(top)?;
        let window = self.window(owner)?.id;
        let [width, height] = native.text_area;
        let columns = StatusBarSnapshot::columns(width, self.window_state.column);
        let border = self.host_border(top);
        // At the top the bar ends where the root window starts; at the
        // bottom it starts above the mini-window.
        let root = self.frame(top)?.root;
        let y = if self.status_bar_top(top) { self.window(root)?.y.saturating_sub(reserved) }
                else { height - native.mini_reserved - reserved };
        let key = self.bar_key(owner, focused, columns)?;
        Ok(Some(BarPlan { owner, focused, window, columns, place: (border, border + y, width, reserved), key }))
    }
    /// The key the status bar was last expanded under (`Vm::bar_key'):
    /// after a redisplay, the one the bar it painted was.
    pub(crate) fn status_bar_expanded(&self) -> Option<BarKey> {
        self.display_state.bar_cache.as_ref().map(|(key, _)| key.clone())
    }
    /// Structural hash of `frame-title-format' (up to BUDGET nodes), invariant
    /// across garbage collections so GC never forces a title recomputation.
    fn hash_title_format(&self, value: Value, budget: &mut usize, hasher: &mut impl std::hash::Hasher) -> bool {
        use std::hash::Hash;
        if *budget == 0 { return false; }
        *budget -= 1;
        if value == Value::NIL { 0u8.hash(hasher); return true; }
        if value == Value::TRUE { 1u8.hash(hasher); return true; }
        if let Some(n) = value.integer_value() { (2u8, n).hash(hasher); return true; }
        if let Some(slot) = value.index_if(7).and_then(|i| i.checked_sub(1)) {
            (3u8, slot, self.symbol_names.get(slot)).hash(hasher);
            return true;
        }
        if let Some(view) = self.str_view(value) {
            (4u8, view.is_multibyte(), view.bytes()).hash(hasher);
            return true;
        }
        if let Ok((car, cdr)) = self.cons_pair(value) {
            5u8.hash(hasher);
            return self.hash_title_format(car, budget, hasher)
                && self.hash_title_format(cdr, budget, hasher);
        }
        false
    }
    /// The window title's format hash (when structural), and what a format of
    /// `%b' depends on (`romacs--title-format-static-p'): the selected
    /// window's buffer name, `frame-title-format''s content, `multiple-frames',
    /// and what moves mode lines.  Not point or `gc_stats.collections', so
    /// neither cursor motion nor GC recomputes the title.
    pub fn frame_title_key(&mut self) -> Result<(Option<u64>, u64)> {
        use std::hash::{Hash, Hasher};
        let window = self.selected_window_value()?;
        let buffer = self.window(window)?.buffer;
        let state = match self.object(buffer)? {
            Object::Buffer(b) => &b.state,
            Object::ByteBuffer(b) => &b.state,
            _ => return Err("buffer required".into()),
        };
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        state.name.hash(&mut hasher);
        let format_slot = self.slot("frame-title-format");
        let format_val = self.variable_value(format_slot)?;
        let multi_slot = self.slot("multiple-frames");
        let multi = self.variable_value(multi_slot)? != Value::NIL;
        let mut fmt_hasher = std::collections::hash_map::DefaultHasher::new();
        let mut budget = 64;
        let format = self.hash_title_format(format_val, &mut budget, &mut fmt_hasher)
            .then(|| fmt_hasher.finish());
        (format, multi, self.display_state.mode_line_epoch).hash(&mut hasher);
        Ok((format, hasher.finish()))
    }
    /// What the bar's line shows depends on, as GNU's redisplay decides when
    /// to update a mode line (`update_mode_lines', a window's buffer, its
    /// point, start and size, the buffer's tick and modified state), for
    /// OWNER, with the faces, the bar's COLUMNS, FOCUSED, the minibuffer's
    /// state and the collections (cached values move with them). No other
    /// window's state is in it: output in another window's buffer leaves
    /// the bar alone.
    fn bar_key(&mut self, owner: Value, focused: bool, columns: usize) -> Result<BarKey> {
        let line = self.line_key(owner)?;
        let [level, origin] = ["romacs--minibuf-level", "romacs--minibuf-selected-window"].map(|name| self.slot(name));
        Ok(BarKey {
            epoch: self.display_state.mode_line_epoch, collections: self.gc_stats.collections,
            // The owner's table changes with its buffer's remapping too.
            faces: (self.display_state.face_revision, self.window_faces(owner)?.id()), columns, focused,
            minibuffer: (self.variable_value(level)?.0, self.variable_value(origin)?.0, self.selected_window_value()?.0),
            line,
        })
    }
    /// What WINDOW's own line depends on (`bar_key').
    fn line_key(&mut self, window: Value) -> Result<LineKey> {
        let format = self.window_mode_line_format(window)?.map_or(0, |v| v.0);
        let w = self.window(window)?;
        let (id, buffer, size, start) = (w.id, w.buffer, (w.width, w.height), w.start);
        let start = self.marker_position_value(start)?.integer_value().unwrap_or(1);
        let point = self.window_point_value(window)?.integer_value().unwrap_or(1);
        let text = self.text(buffer)?;
        let (state, accessible) = (text.state(), text.accessible());
        // Its name too: `rename-buffer' changes `%b' without a modification.
        Ok(LineKey { id, buffer: buffer.0, name: state.name.clone(), format, modiff: state.modiff, modified: state.modified(),
                     point, start, size, accessible: (accessible.start.0, accessible.end.0) })
    }
    /// The marks of a bar's TEXT: its segments, from the `:propertize'
    /// constructs that name one (SEGMENTS, which own all they expanded to)
    /// and from strings that carry `romacs-segment' (PROPS), each a pill on
    /// the background of its `romacs-pill' face, its text in the foreground
    /// of its `romacs-pill-text' face; and each character a `romacs-icon'
    /// alist names, drawn as that icon (`icon_index'). A pill that starts
    /// before MODIFIED, a byte, has its text in the foreground of its
    /// `romacs-pill-modified' face where it names one: the bar's own
    /// line, whose buffer is modified.
    pub(super) fn band_marks(&mut self, text: &str, props: &[(std::ops::Range<usize>, mode_line::Projected)],
                  segments: &[(std::ops::Range<usize>, mode_line::Projected)], table: &super::TableRef, base: &str, modified: usize) -> Result<BandMarks> {
        let mut marks = BandMarks::default();
        // Every segment's faces under one table, before the icon work.
        let ft = self.face_table(table);
        let structural: Vec<Segment> = segments.iter().filter_map(|(bytes, projected)| self.segment_of(bytes, projected, ft, base, bytes.start < modified)).collect();
        let found: Vec<Option<Segment>> = props.iter().map(|(bytes, projected)| self.segment_of(bytes, projected, ft, base, bytes.start < modified)).collect();
        // A string's segment inside a construct of the same name is that
        // construct's: each name's ranges, ordered, searched per run.
        let mut by_name: std::collections::HashMap<&str, Vec<std::ops::Range<usize>>> = std::collections::HashMap::new();
        for s in &structural { by_name.entry(s.name.as_str()).or_default().push(s.bytes.clone()); }
        for ranges in by_name.values_mut() { ranges.sort_by_key(|r| r.start); }
        let contained = |name: &str, bytes: &std::ops::Range<usize>| by_name.get(name).is_some_and(|ranges| {
            let at = ranges.partition_point(|r| r.start <= bytes.start);
            at > 0 && ranges[at - 1].end >= bytes.end
        });
        let mut icons: Option<std::collections::HashMap<u64, char>> = None;
        for ((bytes, projected), segment) in props.iter().zip(found) {
            if let Some(segment) = segment && !contained(&segment.name, bytes) {
                match marks.segments.last_mut() {
                    // One segment's pieces are adjacent runs of its name.
                    Some(last) if last.name == segment.name && last.bytes.end == segment.bytes.start && last.pill == segment.pill => {
                        last.bytes.end = segment.bytes.end;
                    }
                    _ => marks.segments.push(segment),
                }
            }
            let Some((_, alist)) = projected.iter().find(|(name, _)| *name == "romacs-icon") else { continue };
            let icons = match &icons { Some(icons) => icons, None => icons.insert(self.icon_index()?) };
            if icons.is_empty() { continue; }
            // The piece's own alist, its first entry per character (assq),
            // resolved to icons once.
            let mut own: std::collections::HashMap<i64, Option<char>> = std::collections::HashMap::new();
            for (key, name) in self.ml_icon_alist(alist) {
                if !own.contains_key(&key) { own.insert(key, icons.get(&self.intern(&name).0).copied()); }
            }
            for (at, c) in text[bytes.clone()].char_indices() {
                if let Some(&Some(icon)) = own.get(&(c as i64)) { marks.icons.push((bytes.start + at, icon)); }
            }
        }
        marks.segments.extend(structural);
        marks.segments.sort_by_key(|s| (s.bytes.start, std::cmp::Reverse(s.bytes.end)));
        Ok(marks)
    }
    /// Fit BAND, a marked band, into COLUMNS (VM2-MODE-LINE): drop each
    /// character its `romacs-icon' alist maps to `none', then whole
    /// segments that have a `romacs-priority', the lowest first (of equal
    /// ones the later), until the rest is no wider; a segment without one
    /// stays.
    pub(super) fn fit_band(&mut self, band: &mut mode_line::Band, columns: usize) -> Result<()> {
        if band.segments.is_empty() && band.props.is_empty() { return Ok(()); }
        // Each character's byte and columns, once; a dropped flag each and
        // the running width, so every drop costs its own characters only.
        let rule = band.rule.clone();
        let cells = |c: char| if ('\u{FE000}'..='\u{FE0FF}').contains(&c) { 1 } else { rule.width(c as u32) };
        let chars: Vec<(usize, usize)> = band.text.char_indices().map(|(at, c)| (at, cells(c))).collect();
        let index = |byte: usize| chars.partition_point(|(at, _)| *at < byte);
        let mut dropped = vec![false; chars.len()];
        let mut width: usize = chars.iter().map(|(_, w)| w).sum();
        let mut drop = |range: std::ops::Range<usize>, dropped: &mut Vec<bool>, width: &mut usize| {
            for i in index(range.start)..index(range.end) {
                if !dropped[i] { dropped[i] = true; *width -= chars[i].1; }
            }
        };
        for (bytes, projected) in &band.props {
            let Some((_, alist)) = projected.iter().find(|(name, _)| *name == "romacs-icon") else { continue };
            // Each key's first entry decides, as `assq' (and the painter) does.
            let mut first: std::collections::HashMap<i64, bool> = std::collections::HashMap::new();
            for (key, name) in self.ml_icon_alist(alist) { first.entry(key).or_insert(name == "none"); }
            let none: std::collections::HashSet<i64> = first.into_iter().filter(|(_, none)| *none).map(|(key, _)| key).collect();
            if none.is_empty() { continue; }
            for (at, c) in band.text[bytes.clone()].char_indices() {
                if none.contains(&(c as i64)) { drop(bytes.start + at..bytes.start + at + c.len_utf8(), &mut dropped, &mut width); }
            }
        }
        if width > columns {
            let mut ranked: Vec<(i64, std::ops::Range<usize>)> = band.segments.iter().filter_map(|(range, projected)| {
                projected.iter().find(|(name, _)| *name == "romacs-priority")
                    .and_then(|(_, form)| match &**form { Form::Int(n) => Some((*n, range.clone())), _ => None })
            }).collect();
            ranked.sort_by_key(|(priority, range)| (*priority, std::cmp::Reverse(range.start)));
            for (_, range) in ranked {
                if width <= columns { break; }
                drop(range, &mut dropped, &mut width);
            }
        }
        // The dropped characters as ordered byte ranges, in one pass.
        let mut merged: Vec<std::ops::Range<usize>> = vec![];
        for (i, &(at, _)) in chars.iter().enumerate() {
            if !dropped[i] { continue; }
            let end = chars.get(i + 1).map_or(band.text.len(), |(next, _)| *next);
            match merged.last_mut() {
                Some(last) if last.end == at => last.end = end,
                _ => merged.push(at..end),
            }
        }
        if !merged.is_empty() { band.drop_ranges(&merged); }
        Ok(())
    }
    /// The segment PROJECTED names over BYTES, if it names one; its pill's
    /// text in its `romacs-pill-modified' face when MODIFIED.
    fn segment_of(&self, bytes: &std::ops::Range<usize>, projected: &mode_line::Projected, table: &super::FaceTable, base: &str, modified: bool) -> Option<Segment> {
        let value = |name: &str| projected.iter().find(|(n, _)| *n == name).and_then(|(_, form)| self.ml_form_name(form));
        let face = |name: &str| value(name).and_then(|face| self.band_face(table, &face, base)).map(|h| table.face(h));
        let name = value("romacs-segment")?;
        let pill = face("romacs-pill").map(|f| Pill { background: f.background, radius: PILL_RADIUS,
                                                      foreground: modified.then(|| face("romacs-pill-modified")).flatten()
                                                          .or_else(|| face("romacs-pill-text")).map(|t| t.foreground) });
        Some(Segment { bytes: bytes.clone(), name, pill })
    }
    /// What the bar shows now, as `romacs-status-bar-string' gives it.
    fn status_bar_shown_text(&mut self) -> Result<Option<String>> {
        let top = self.selected_top_frame();
        // No frame yet (before `ensure_windows'), no bar.
        if self.top_geometry(top).map_or(0, |g| g.status_reserved) == 0 { return Ok(None); }
        let Some(bar) = self.status_bar_snapshot(self.frame(top)?.id)? else { return Ok(None) };
        let column = self.window_state.column.max(1) as f32;
        let advances: Vec<f32> = if self.display_state.hosted && self.has_layout_host() {
            // The characters as painted: an icon in place of the one it marks.
            let mut shown = String::new();
            let mut map = vec![];
            let mut icons = bar.marks.icons.iter().peekable();
            for (byte, ch) in bar.text.utf8.char_indices() {
                while icons.peek().is_some_and(|(at, _)| *at < byte) { icons.next(); }
                map.push((byte, shown.len()));
                shown.push(icons.peek().filter(|(at, _)| *at == byte).map_or(ch, |&&(_, icon)| icon));
            }
            map.push((bar.text.utf8.len(), shown.len()));
            let at = |byte: usize| map[map.partition_point(|(b, _)| *b < byte)].1;
            let face_runs = bar.text.face_runs.iter().map(|run| FaceRun { bytes: at(run.bytes.start)..at(run.bytes.end), face: run.face }).collect();
            let background = bar.faces[bar.face.0 as usize].background;
            let input = romacs_layout_input::MeasureInput {
                font_selection: self.display_state.font_selection_order,
                font_alternatives: self.font_alternative_state()?,
                fontsets: self.fontset_state(),
                no_font: self.no_font_display(),
                faces: bar.faces.iter().map(|f| romacs_layout_input::Face { background, ..f.clone() }).collect(),
                text: TextSlice { extends: vec![], utf8: shown, face_runs, raw: vec![] },
            };
            self.host_layout(&input)?.glyphs.iter().map(|(advance, _)| *advance as f32).collect()
        } else {
            let rule = self.width_rule()?;
            bar.text.utf8.chars().map(|c| rule.width(c as u32) as f32 * column).collect()
        };
        let places = bar.places(&advances);
        Ok(Some(bar.shown_text(&places, column)))
    }
    /// A symbol's name from a projected value's FORM.
    fn ml_form_name(&self, form: &Form) -> Option<String> {
        match form {
            Form::Sym(name) if name != "nil" => Some(name.clone()),
            Form::Object(object) => object.value(self).ok().and_then(|v| self.ml_face_name(v)),
            _ => None,
        }
    }
    /// A `romacs-icon' alist FORM's entries: a character and an icon name.
    fn ml_icon_alist(&self, form: &Form) -> Vec<(i64, String)> {
        let form = match form { Form::Object(object) => object.value(self).map(|v| self.mode_line_form(v)).unwrap_or(Form::Sym("nil".into())), form => form.clone() };
        let Form::List(entries) = form else { return vec![] };
        entries.into_iter().filter_map(|entry| match entry {
            Form::Dotted(key, name) => match (key.as_slice(), *name) {
                ([Form::Int(k)], Form::Sym(name)) => Some((*k, name)),
                _ => None,
            },
            _ => None,
        }).collect()
    }
    /// Each icon's character by its name's symbol, read in place from
    /// `romacs-icons-alist' once for a bar, while Romacs Icons is there to
    /// draw them (`romacs-icons--font' t) and wanted (`romacs-icons-source'
    /// `romacs', `romacs-icons-ascii' nil), as `romacs-icon' decides; else
    /// none.
    fn icon_index(&mut self) -> Result<std::collections::HashMap<u64, char>> {
        let [font, source, ascii, alist] = ["romacs-icons--font", "romacs-icons-source", "romacs-icons-ascii", "romacs-icons-alist"].map(|name| self.slot(name));
        let romacs = self.intern("romacs");
        let mut index = std::collections::HashMap::new();
        if self.variable_value(font)? != Value::TRUE || self.variable_value(source)? != romacs
            || !matches!(self.variable_value(ascii)?, Value::NIL | Value::UNBOUND) { return Ok(index); }
        let mut tail = self.variable_value(alist)?;
        while let Ok((entry, rest)) = self.cons_pair(tail) {
            tail = rest;
            let Ok((key, fields)) = self.cons_pair(entry) else { continue };
            let point = self.cons_pair(fields).ok().and_then(|(point, _)| point.integer_value());
            // The first entry for a name is the one `assq' finds.
            if let Some(c) = point.and_then(|p| u32::try_from(p).ok()).and_then(char::from_u32) { index.entry(key.0).or_insert(c); }
        }
        Ok(index)
    }
    /// The bar's band (VM2-STATUS-BAR): OWNER's line at COLUMNS, fitted
    /// there, and the click map of what it shows recorded. None when it has
    /// no line. Only OWNER's: another window's own format, a terminal's or
    /// a popup's, describes a buffer the bar does not. The line's pieces
    /// are kept under STABLE (`BarKey::stable'), and the last ones reused
    /// when they were kept under it too.
    fn status_bar_band(&mut self, owner: Value, columns: usize, stable: BarKey) -> Result<Option<mode_line::Band>> {
        let id = self.window(owner)?.id;
        let last = match self.status_bar_pieces.take() {
            Some(super::BarPieces(known, pieces)) if known == stable => pieces,
            _ => vec![],
        };
        let mut band = self.window_line(owner, columns, last)?.map(|(band, pieces)| {
            self.status_bar_pieces = Some(super::BarPieces(stable, pieces));
            band
        });
        if let Some(band) = band.as_mut() { self.fit_band(band, columns)?; }
        self.display_state.bar_line = band.as_ref().map(|band| (band.text.chars().count(), id));
        Ok(band)
    }
    /// WINDOW's line as the bar shows it: its effective format expanded at
    /// COLUMNS with its buffer current and WINDOW selected, as GNU's
    /// display_mode_lines selects it (frame-local, without select-window's
    /// point effects, restored), reading its own point and start. Unlike
    /// GNU's, no window's point is installed in its buffer: nothing moves.
    /// Spliced from LAST, the pieces of its last expansion
    /// (`Vm::mode_line_spliced'), and its pieces now beside it.
    fn window_line(&mut self, window: Value, columns: usize, last: Vec<mode_line::Piece>) -> Result<Option<(mode_line::Band, Vec<mode_line::Piece>)>> {
        let Some(format) = self.window_mode_line_format(window)? else { return Ok(None) };
        let format = self.band_format_form(format);
        let [root, buffer_slot, saved, selection] = ["#:vm2-status-bar-window", "#:vm2-status-bar-buffer", "#:vm2-status-bar-current", "#:vm2-status-bar-selected"].map(|name| self.slot(name));
        self.set_var(root, window);
        self.set_var(buffer_slot, self.window(window)?.buffer);
        self.set_var(saved, self.buffer_cell());
        self.set_buffer_cell(self.var(buffer_slot));
        self.display_state.building_band = true;
        let outcome = (|| {
            let window = self.var(root);
            let [_, below] = self.window_dividers(window)?;
            let text_height = self.window(window)?.height.saturating_sub(below);
            let mut state = self.mode_line_state(root, buffer_slot, text_height)?;
            state.clip = Some(columns);
            state.marks = true;
            let frame = self.frame_value_peek();
            let selected = self.frame(frame)?.selected;
            self.set_var(selection, selected);
            self.frame_mut(frame)?.selected = window;
            let band = self.mode_line_spliced(&format, &state, last).and_then(|(band, pieces)| {
                if !pieces.is_empty() && self.display_check() { self.check_splice(&band, &format, &state)?; }
                Ok((band, pieces))
            });
            let frame = self.frame_value_peek();
            self.frame_mut(frame)?.selected = self.var(selection);
            band
        })();
        self.display_state.building_band = false;
        if self.buffer_state(self.var(saved)).is_ok_and(|b| b.live) {
            self.set_buffer_cell(self.var(saved));
        }
        for slot in [root, buffer_slot, saved, selection] { self.set_var(slot, Value::UNBOUND); }
        outcome.map(Some)
    }
    /// BAR, the bar top-level frame ROOT wants, when its last layout made
    /// room for it.
    pub(crate) fn status_bar_shown(&self, root: Value, bar: Option<StatusBarSnapshot>) -> Option<StatusBarSnapshot> {
        bar.filter(|_| self.top_geometry(root).is_ok_and(|g| g.status_reserved > 0))
    }
    /// Whether BAR's row, as the host measures its faces, is a new height
    /// for top-level frame ROOT's bar: then it is recorded, and ROOT must
    /// be laid out again around it before it is painted.
    pub(crate) fn refit_status_bar(&mut self, root: Value, bar: Option<&StatusBarSnapshot>) -> Result<bool> {
        let Some(bar) = bar else { return Ok(false) };
        if !self.display_state.hosted || !self.has_layout_host() { return Ok(false); }
        let mut runs: Vec<usize> = std::iter::once(0).chain(bar.text.face_runs.iter().map(|run| run.face.0 as usize)).collect();
        runs.sort_unstable();
        runs.dedup();
        // Measured once per face revision and faces used: a key repaints
        // the bar with the same faces.
        let revision = self.display_state.face_revision;
        let used: Vec<Face> = runs.iter().filter_map(|&i| bar.faces.get(i).cloned()).collect();
        let measured = match &self.display_state.bar_fit {
            Some((known, faces, height)) if *known == revision && *faces == used => *height,
            _ => {
                let height = self.face_row_height(bar.faces.clone(), runs)?;
                self.display_state.bar_fit = Some((revision, used, height));
                height
            }
        };
        if measured == 0 || measured == self.top_geometry(root)?.status_height { return Ok(false); }
        self.top_geometry_mut(root)?.status_height = measured;
        Ok(true)
    }
}

/// The status bar's surface for Lisp (prims/frame.rs).
impl crate::window::Windows<'_> {
    /// `romacs-status-bar-window': the window the status bar shows.
    pub(crate) fn status_bar_window(&mut self) -> std::result::Result<Value, crate::prim::Fault> {
        self.vm.ensure_windows().map_err(crate::prim::Fault::Error)?;
        let root = self.vm.selected_top_frame();
        Ok(self.vm.status_bar_owner(root).map_err(crate::prim::Fault::Error)?.0)
    }
    /// `romacs--window-of-id': the live window whose display id is ID, the
    /// one a host's pointer event names, else nil.
    pub(crate) fn window_of_id(&mut self, id: Value) -> std::result::Result<Value, crate::prim::Fault> {
        let Some(id) = id.integer_value().and_then(|id| u64::try_from(id).ok()) else { return Ok(Value::NIL) };
        let windows = self.vm.leaf_windows().map_err(crate::prim::Fault::Error)?;
        Ok(windows.into_iter().find(|&w| self.vm.window(w).is_ok_and(|w| w.id == id)).unwrap_or(Value::NIL))
    }
    /// `romacs--status-bar-target': for the status bar's shown character
    /// COLUMN, (WINDOW STRING COLUMN): the window whose line it is, and the
    /// bar's text as it was last painted, a string with the properties a
    /// click reads; nil past its line or with no bar.
    pub(crate) fn status_bar_target(&mut self, column: Value) -> std::result::Result<Value, crate::prim::Fault> {
        let at = column.integer_value().and_then(|c| usize::try_from(c).ok()).unwrap_or(0);
        let Some(id) = self.vm.display_state.bar_target(at) else { return Ok(Value::NIL) };
        // The kept line as a string, built now: no Lisp runs, it allocates.
        let Some(line) = self.vm.status_bar_line.take() else { return Ok(Value::NIL) };
        let string = self.vm.mode_line_string(&line.0, Value::NIL);
        self.vm.status_bar_line = Some(line);
        let string = string.map_err(crate::prim::Fault::Error)?;
        let slot = self.vm.slot("#:vm2-status-bar-string");
        self.vm.set_var(slot, string);
        let window = self.window_of_id(Value::integer(id as i64).map_err(crate::prim::Fault::Error)?)?;
        let string = self.vm.replace_var(slot, Value::UNBOUND);
        if window == Value::NIL || string == Value::NIL { return Ok(Value::NIL); }
        Ok(self.vm.list_value(&[window, string, column]))
    }
    /// `romacs-status-bar-height': the pixels the selected frame's
    /// top-level frame's last layout left for its status bar, 0 while it
    /// shows none.
    pub(crate) fn status_bar_height(&mut self) -> u32 {
        let root = self.vm.selected_top_frame();
        self.vm.top_geometry(root).map_or(0, |g| g.status_reserved)
    }
    /// The text the status bar shows (`romacs-status-bar-string'), placed
    /// as the painter places it (`StatusBarSnapshot::places') with the
    /// advances the host measures, or a column each without a host; nil
    /// while it shows none. Expands the bar's mode line now.
    pub(crate) fn status_bar_text(&mut self) -> std::result::Result<Value, crate::prim::Fault> {
        let text = self.vm.status_bar_shown_text().map_err(crate::prim::Fault::Error)?;
        Ok(text.map_or(Value::NIL, |text| self.vm.make_lisp_string(text.into_bytes(), true)))
    }
}

#[cfg(test)]
mod frame_title_tests {
    use crate::Vm;

    #[test]
    fn frame_title_key_survives_gc_and_detects_format_mutations() {
        let mut vm = Vm::new();
        vm.eval_source(r#"(setq frame-title-format (list "%b" " - Romacs"))"#).unwrap();
        let k1 = vm.frame_title_key().unwrap();
        assert!(k1.0.is_some());
        vm.eval_source("(garbage-collect)").unwrap();
        let k2 = vm.frame_title_key().unwrap();
        assert_eq!(k1, k2, "GC must not invalidate frame_title_key");

        vm.eval_source(r#"(setcar frame-title-format "%b!")"#).unwrap();
        let k3 = vm.frame_title_key().unwrap();
        assert_ne!(k2, k3, "in-place format edit must move frame_title_key");

        vm.eval_source(r#"(setq frame-title-format "custom %b")"#).unwrap();
        let k4 = vm.frame_title_key().unwrap();
        assert_ne!(k3, k4, "setq format must move frame_title_key");

        vm.eval_source(r#"(rename-buffer "renamed")"#).unwrap();
        let k5 = vm.frame_title_key().unwrap();
        assert_ne!(k4.1, k5.1, "buffer rename must move frame_title_key");
    }

    #[test]
    fn local_as_str_reads_utf8_and_rejects_raw_bytes() {
        let mut vm = Vm::new();
        assert_eq!(vm.eval_source(r#""plain ascii""#).unwrap().as_str(), Some("plain ascii"));
        assert_eq!(vm.eval_source(r#"(propertize "title → ok" 'face 'bold)"#).unwrap().as_str(), Some("title → ok"));
        assert_eq!(vm.eval_source(r#"(unibyte-string ?a 255)"#).unwrap().as_str(), None);
        assert_eq!(vm.eval_source(r#"(string-to-multibyte (unibyte-string ?a 255))"#).unwrap().as_str(), None);
        assert_eq!(vm.eval_source("42").unwrap().as_str(), None);
    }
}
