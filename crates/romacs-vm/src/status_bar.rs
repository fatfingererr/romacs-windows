//! The root frame's status bar (VM2-STATUS-BAR): a band between its root
//! window and its mini-window showing the mode line of the window GNU's
//! mode-line face rule treats as selected, drawn natively in Rust from
//! `romacs-status-bar-segments' (`status_bar_render.rs'), with edge
//! compatibility for `mode-line-format' `nil' (hidden) and custom formats.
use super::mode_line;
use crate::{data::Object, *};
use romacs_layout_input::{Face, StatusBarSnapshot};

#[path = "status_bar_render.rs"]
mod render;
pub(crate) use render::BarState;

fn name_hash(name: Option<&str>) -> u64 {
    let Some(s) = name else { return 0 };
    s.bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3))
}

/// What the bar's expansion depends on (`Vm::bar_key').
#[derive(Clone, Debug, PartialEq, Eq, romacs_snapshot::Snapshot)]
pub(crate) struct BarKey {
    epoch: u64, collections: u64, pub(super) faces: (u64, u64), columns: usize, focused: bool,
    minibuffer: (u64, u64, u64), recursive: usize,
    line: LineKey,
}

/// What the owner's line depends on (`Vm::line_key').
#[derive(Clone, Debug, PartialEq, Eq, romacs_snapshot::Snapshot)]
pub(crate) struct LineKey {
    id: u64, buffer: u64, name_hash: u64, format: u64, modiff: u64, modified: bool, mark_active: bool,
    point: i64, start: i64, size: (u32, u32), accessible: (usize, usize),
    vc_mode: u64, mode_name: u64, proc: (u64, u64, u64),
}

impl BarKey {
    fn same_except_motion(&self, other: &Self) -> bool {
        let (a, b) = (&self.line, &other.line);
        self.epoch == other.epoch && self.collections == other.collections
            && self.faces == other.faces && self.columns == other.columns
            && self.focused == other.focused && self.minibuffer == other.minibuffer
            && self.recursive == other.recursive
            && a.id == b.id && a.buffer == b.buffer && a.name_hash == b.name_hash
            && a.format == b.format && a.modiff == b.modiff && a.modified == b.modified
            && a.mark_active == b.mark_active && a.size == b.size && a.accessible == b.accessible
            && a.vc_mode == b.vc_mode && a.mode_name == b.mode_name && a.proc == b.proc
    }
}

/// Where a frame's status bar goes and what it shows (`Vm::status_bar_plan').
pub(crate) struct BarPlan {
    owner: Value, focused: bool, window: u64, columns: usize, format: Value, table: super::TableRef,
    pub(crate) place: (u32, u32, u32, u32),
    pub(crate) key: BarKey,
}

impl Vm {
    pub(crate) fn real_selected_window(&mut self) -> Result<Value> {
        let selected = self.selected_window_value()?;
        if !self.window(selected)?.mini { return Ok(selected); }
        let level = self.known_slot(Known::RomacsMinibufLevel);
        if !self.variable_value(level)?.integer_value().is_some_and(|n| n > 0) { return Ok(selected); }
        let origin = self.known_slot(Known::RomacsMinibufSelectedWindow);
        let origin = self.variable_value(origin)?;
        Ok(match self.object_if(origin) {
            Some(Object::Window(w)) if w.live() => origin,
            _ => selected,
        })
    }

    pub(crate) fn status_bar_owner(&mut self, root: Value) -> Result<(Value, bool)> {
        let real = self.real_selected_window()?;
        let w = self.window(real)?;
        if w.frame == root && !w.mini { return Ok((real, true)); }
        let selected = self.frame(root)?.selected;
        if self.window(selected).is_ok_and(|w| w.live() && !w.mini) { return Ok((selected, false)); }
        let mut leaves = vec![];
        self.window_leaves(self.frame(root)?.root, &mut leaves)?;
        let last = leaves.into_iter().max_by_key(|&v| self.window(v).map_or(0, |w| w.use_time));
        Ok((last.unwrap_or(selected), false))
    }

    pub(crate) fn status_bar_snapshot(&mut self, frame: u64) -> Result<Option<StatusBarSnapshot>> {
        let Some(BarPlan { owner, focused, window, columns, format, table, place: (x, y, width, height), key }) = self.status_bar_plan(frame)? else {
            self.display_state.bar_line = None;
            self.display_state.bar_expanded = None;
            return Ok(None);
        };
        let place = |bar: StatusBarSnapshot| StatusBarSnapshot { x, y, width, height, ..bar };
        let own_slot = self.known_slot(Known::RomacsModeLineFormat);
        let own = format != Value::NIL && self.var(own_slot) == format;
        if !own {
            self.display_state.bar_cache = None;
            let bar = self.render_custom_bar(owner, format, window, focused, columns, &table, key.faces)?;
            self.display_state.bar_line = Some((bar.text.utf8.chars().count(), window));
            self.display_state.bar_expanded = Some(key);
            return Ok(Some(place(bar)));
        }
        if let Some((known, bar)) = &self.display_state.bar_cache && *known == key {
            self.display_state.bar_expanded = Some(key);
            return Ok(Some(place(bar.clone())));
        }
        let buffer = self.window(owner)?.buffer;
        if !key.line.mark_active
            && self.display_state.bar_cache.as_ref().is_some_and(|(k, _)| k.same_except_motion(&key))
            && let Some(bar) = self.render_motion_bar(buffer, window, focused, columns, key.line.point.max(1) as usize, key.line.start.max(1) as usize)?
        {
            self.display_state.bar_line = Some((bar.text.utf8.chars().count(), window));
            self.display_state.bar_expanded = Some(key.clone());
            self.display_state.bar_cache = Some((key, bar.clone()));
            return Ok(Some(place(bar)));
        }
        let bar = self.render_native_bar(owner, buffer, window, focused, columns, &table, key.faces, key.line.proc)?;
        self.display_state.bar_line = Some((bar.text.utf8.chars().count(), window));
        self.display_state.bar_expanded = Some(key.clone());
        self.display_state.bar_cache = Some((key, bar.clone()));
        Ok(Some(place(bar)))
    }

    pub(crate) fn status_bar_plan(&mut self, frame: u64) -> Result<Option<BarPlan>> {
        let top = self.frame_of_id(frame)?;
        let native = self.top_geometry(top)?;
        let reserved = native.status_reserved;
        if !self.status_bar_wanted(top) { return Ok(None); }
        let (owner, focused) = self.status_bar_owner(top)?;
        let Some(format) = self.window_mode_line_format(owner)? else { return Ok(None) };
        let window = self.window(owner)?.id;
        let [width, height] = native.text_area;
        let columns = StatusBarSnapshot::columns(width, self.window_state.column);
        let border = self.host_border(top);
        let root = self.frame(top)?.root;
        let y = if self.status_bar_top(top) { self.window(root)?.y.saturating_sub(reserved) }
                else { height - native.mini_reserved - reserved };
        let (key, table) = self.bar_key(owner, format, focused, columns)?;
        Ok(Some(BarPlan { owner, focused, window, columns, format, table, place: (border, border + y, width, reserved), key }))
    }

    pub(crate) fn status_bar_expanded(&self) -> Option<BarKey> {
        self.display_state.bar_expanded.clone()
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

    fn bar_key(&mut self, owner: Value, format: Value, focused: bool, columns: usize) -> Result<(BarKey, super::TableRef)> {
        let line = self.line_key(owner, format)?;
        let table = self.window_faces(owner)?;
        let level = self.known_slot(Known::RomacsMinibufLevel);
        let origin = self.known_slot(Known::RomacsMinibufSelectedWindow);
        let recursive = self.effective_recursive_depth();
        let key = BarKey {
            epoch: self.display_state.mode_line_epoch, collections: self.gc.stats.collections,
            faces: (self.display_state.face_revision, table.id()), columns, focused,
            minibuffer: (self.variable_value(level)?.0, self.variable_value(origin)?.0, self.selected_window_value()?.0),
            recursive, line,
        };
        Ok((key, table))
    }

    pub(super) fn buffer_process_key(&mut self, buf: Value) -> (u64, u64, u64) {
        let slot = self.known_slot(Known::ProcessAlist);
        let mut tail = match self.var(slot) { Value::UNBOUND => Value::NIL, v => v };
        while let Ok((pair, rest)) = self.cons_pair(tail) {
            if let Ok((_, p)) = self.cons_pair(pair)
                && let Some(Object::Process(proc)) = self.object_if(p)
                && proc.get(crate::subprocess::Slot::Buffer) == buf
            {
                let st = proc.raw_status.map_or(proc.get(crate::subprocess::Slot::Status).0, |r| (r as u64) ^ (1u64 << 63));
                return (p.0, proc.tick, st);
            }
            tail = rest;
        }
        (0, 0, 0)
    }

    fn line_key(&mut self, window: Value, format: Value) -> Result<LineKey> {
        let w = self.window(window)?;
        let (id, buffer, size, start) = (w.id, w.buffer, (w.width, w.height), w.start);
        let start = self.marker_position_value(start)?.integer_value().unwrap_or(1);
        let point = self.window_point_value(window)?.integer_value().unwrap_or(1);
        let vc_mode = self.bar_known(Known::VcMode, buffer)?.0;
        let mode_name = self.bar_known(Known::ModeName, buffer)?.0;
        let mark_active = self.bar_known_on(Known::MarkActive, buffer)?;
        let proc = self.buffer_process_key(buffer);
        let text = self.text(buffer)?;
        let (state, accessible) = (text.state(), text.accessible());
        Ok(LineKey { id, buffer: buffer.0, name_hash: name_hash(state.name.as_deref()), format: format.0,
                     modiff: state.modiff, modified: state.modified(), mark_active, point, start, size,
                     accessible: (accessible.start.0, accessible.end.0), vc_mode, mode_name, proc })
    }

    /// What the bar shows now, as `romacs-status-bar-string' gives it.
    /// Inside an active band expansion (e.g. Ediff wrapping `romacs-mode-line-format'
    /// or `format-mode-line'), renders for the window/buffer being formatted without
    /// re-entering `status_bar_snapshot'.
    fn status_bar_shown_text(&mut self) -> Result<Option<String>> {
        if self.display_state.formatting_band > 0 {
            let win = self.selected_window_value()?;
            let buf = self.buffer_cell();
            let cols = (self.window(win)?.width / self.window_state.column.max(1)).max(1) as usize;
            return Ok(Some(self.render_native_bar_text(win, buf, cols)?.replace('%', "%%")));
        }
        let top = self.selected_top_frame();
        if self.top_geometry(top).map_or(0, |g| g.status_reserved) == 0 { return Ok(None); }
        let Some(bar) = self.status_bar_snapshot(self.frame(top)?.id)? else { return Ok(None) };
        let column = self.window_state.column.max(1) as f32;
        let advances: Vec<f32> = if self.display_state.hosted && self.has_layout_host() {
            let background = bar.faces[bar.face.0 as usize].background;
            let input = romacs_layout_input::MeasureInput {
                font_selection: self.display_state.font_selection_order,
                font_alternatives: self.font_alternative_state()?,
                fontsets: self.fontset_state(),
                no_font: self.no_font_display(),
                faces: bar.faces.iter().map(|f| Face { background, ..f.clone() }).collect(),
                text: bar.text.clone(),
            };
            self.host_layout(&input)?.glyphs.iter().map(|(advance, _)| *advance as f32).collect()
        } else {
            let rule = self.width_rule()?;
            bar.text.utf8.chars().map(|c| rule.width(c as u32) as f32 * column).collect()
        };
        let places = bar.places(&advances);
        Ok(Some(bar.shown_text(&places, column)))
    }

    fn set_buffer_point_clamped(&mut self, buffer: Value, pos: i64) -> Result<()> {
        let pos = pos.max(1) as usize;
        match self.object_mut(buffer)? {
            Object::Buffer(b) => {
                let acc = b.accessible();
                let (begv, zv) = (b.char_of_byte(acc.start)?.0 + 1, b.char_of_byte(acc.end)?.0 + 1);
                b.point = b.byte_of_char(crate::coordinates::CharOffset(pos.clamp(begv, zv) - 1))?;
            }
            Object::ByteBuffer(b) => b.point = crate::coordinates::ByteOffset((pos - 1).clamp(b.restriction.start.0, b.restriction.end.0)),
            _ => return Err("buffer required".into()),
        }
        Ok(())
    }

    /// Run F with WINDOW selected, WINDOW's point installed in BUFFER, and BUFFER current,
    /// keeping roots on a GC-traced stack so nested expansions never clobber outer state.
    pub(super) fn window_line<T>(&mut self, window: Value, buffer: Value, columns: usize,
                                 f: impl FnOnce(&mut Vm, &mode_line::SpecState) -> Result<T>) -> Result<T> {
        let stack = self.slot("#:vm2-status-bar-stack");
        let saved_buf = self.buffer_cell();
        let saved_sel = self.frame(self.frame_value_peek())?.selected;
        let swap_pt = window != saved_sel && self.window(window)?.buffer == buffer;
        let target_pt = swap_pt.then(|| self.window_point_value(window)?.as_integer()).transpose()?;
        let saved_pt = swap_pt.then(|| self.buffer_point_position(buffer)).transpose()?;
        let entry = self.list_value(&[window, buffer, saved_buf, saved_sel]);
        let prev = match self.var(stack) { Value::UNBOUND => Value::NIL, v => v };
        let pushed = self.alloc_cons(entry, prev);
        self.set_var(stack, pushed);
        let prev_building = self.display_state.building_band;
        self.display_state.building_band = true;
        self.display_state.formatting_band += 1;
        let outcome = (|| {
            let (win, r1) = self.cons_pair(self.cons_pair(self.var(stack))?.0)?;
            let (buf, _) = self.cons_pair(r1)?;
            let [_, below] = self.window_dividers(win)?;
            let text_height = self.window(win)?.height.saturating_sub(below);
            if let Some(pt) = target_pt { self.set_buffer_point_clamped(buf, pt)?; }
            self.set_buffer_cell(buf);
            self.frame_mut(self.frame_value_peek())?.selected = win;
            let mut state = self.mode_line_state_values(win, buf, text_height)?;
            state.clip = Some(columns);
            f(self, &state)
        })();
        self.display_state.formatting_band -= 1;
        self.display_state.building_band = prev_building;
        if let Ok((top, rest)) = self.cons_pair(self.var(stack)) {
            self.set_var(stack, if rest == Value::NIL { Value::UNBOUND } else { rest });
            if let Ok((_, r1)) = self.cons_pair(top) && let Ok((buf_v, r2)) = self.cons_pair(r1)
                && let Ok((old_buf, r3)) = self.cons_pair(r2) && let Ok((old_sel, _)) = self.cons_pair(r3)
            {
                if let Some(pt) = saved_pt && self.buffer_state(buf_v).is_ok_and(|b| b.live) { let _ = self.set_buffer_point_clamped(buf_v, pt); }
                if self.window(old_sel).is_ok_and(|w| w.live()) { self.frame_mut(self.frame_value_peek())?.selected = old_sel; }
                if self.buffer_state(old_buf).is_ok_and(|b| b.live) { self.set_buffer_cell(old_buf); }
            }
        }
        outcome
    }

    pub(crate) fn status_bar_shown(&self, root: Value, bar: Option<StatusBarSnapshot>) -> Option<StatusBarSnapshot> {
        bar.filter(|_| self.top_geometry(root).is_ok_and(|g| g.status_reserved > 0))
    }

    pub(crate) fn refit_status_bar(&mut self, root: Value, bar: Option<&StatusBarSnapshot>) -> Result<bool> {
        let Some(bar) = bar else { return Ok(false) };
        if !self.display_state.hosted || !self.has_layout_host() { return Ok(false); }
        let revision = self.display_state.face_revision;
        let table_id = self.display_state.bar_cache.as_ref().map_or(u64::MAX, |(k, _)| k.faces.1);
        let mut mask = 1u64;
        let mut fits_mask = bar.faces.len() <= 64;
        for run in &bar.text.face_runs {
            let idx = run.face.0 as usize;
            if idx < 64 { mask |= 1u64 << idx; } else { fits_mask = false; }
        }
        let measured = if fits_mask && let Some((r, t, m, h)) = self.display_state.bar_fit && r == revision && t == table_id && m == mask {
            h
        } else {
            let mut runs: Vec<usize> = std::iter::once(0).chain(bar.text.face_runs.iter().map(|r| r.face.0 as usize)).collect();
            runs.sort_unstable();
            runs.dedup();
            let height = self.face_row_height(bar.faces.clone(), runs)?;
            if fits_mask { self.display_state.bar_fit = Some((revision, table_id, mask, height)); }
            height
        };
        if measured == 0 || measured == self.top_geometry(root)?.status_height { return Ok(false); }
        self.top_geometry_mut(root)?.status_height = measured;
        Ok(true)
    }
}

/// The status bar's surface for Lisp (prims/frame.rs).
impl crate::window::Windows<'_> {
    pub(crate) fn status_bar_window(&mut self) -> std::result::Result<Value, crate::prim::Fault> {
        self.vm.ensure_windows().map_err(crate::prim::Fault::Error)?;
        let root = self.vm.selected_top_frame();
        Ok(self.vm.status_bar_owner(root).map_err(crate::prim::Fault::Error)?.0)
    }

    pub(crate) fn window_of_id(&mut self, id: Value) -> std::result::Result<Value, crate::prim::Fault> {
        let Some(id) = id.integer_value().and_then(|id| u64::try_from(id).ok()) else { return Ok(Value::NIL) };
        let windows = self.vm.leaf_windows().map_err(crate::prim::Fault::Error)?;
        Ok(windows.into_iter().find(|&w| self.vm.window(w).is_ok_and(|w| w.id == id)).unwrap_or(Value::NIL))
    }

    pub(crate) fn status_bar_target(&mut self, column: Value) -> std::result::Result<Value, crate::prim::Fault> {
        let at = column.integer_value().and_then(|c| usize::try_from(c).ok()).unwrap_or(0);
        let Some(id) = self.vm.display_state.bar_target(at) else { return Ok(Value::NIL) };
        let window = self.window_of_id(Value::integer(id as i64).map_err(crate::prim::Fault::Error)?)?;
        if window == Value::NIL { return Ok(Value::NIL); }
        let wslot = self.vm.slot("#:vm2-status-bar-click-win");
        self.vm.set_var(wslot, window);
        let buf = self.vm.window(window).map_err(crate::prim::Fault::Error)?.buffer;
        let string = self.vm.bar_click_string(buf).map_err(crate::prim::Fault::Error)?;
        let window = self.vm.replace_var(wslot, Value::UNBOUND);
        let Some(string) = string else { return Ok(Value::NIL) };
        if string == Value::NIL || !self.vm.window(window).is_ok_and(|w| w.live()) { return Ok(Value::NIL); }
        Ok(self.vm.list_value(&[window, string, column]))
    }

    pub(crate) fn status_bar_height(&mut self) -> u32 {
        let root = self.vm.selected_top_frame();
        self.vm.top_geometry(root).map_or(0, |g| g.status_reserved)
    }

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
