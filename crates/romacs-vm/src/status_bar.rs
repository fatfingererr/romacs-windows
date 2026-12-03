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

/// FNV-1a 64-bit hash of an optional buffer name (zero heap allocation in `LineKey').
fn name_hash(name: Option<&str>) -> u64 {
    let Some(s) = name else { return 0 };
    s.bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3))
}

/// What the bar's expansion depends on (`Vm::bar_key').
#[derive(Clone, Debug, PartialEq, Eq, romacs_snapshot::Snapshot)]
pub(crate) struct BarKey {
    epoch: u64, collections: u64, pub(super) faces: (u64, u64), columns: usize, focused: bool,
    minibuffer: (u64, u64, u64),
    line: LineKey,
}

/// What the owner's line depends on (`Vm::line_key').
#[derive(Clone, Debug, PartialEq, Eq, romacs_snapshot::Snapshot)]
pub(crate) struct LineKey {
    id: u64, buffer: u64, name_hash: u64, format: u64, modiff: u64, modified: bool, mark_active: bool,
    point: i64, start: i64, size: (u32, u32), accessible: (usize, usize),
    vc_mode: u64, mode_name: u64,
}

impl BarKey {
    fn same_except_motion(&self, other: &Self) -> bool {
        let (a, b) = (&self.line, &other.line);
        self.epoch == other.epoch && self.collections == other.collections
            && self.faces == other.faces && self.columns == other.columns
            && self.focused == other.focused && self.minibuffer == other.minibuffer
            && a.id == b.id && a.buffer == b.buffer && a.name_hash == b.name_hash
            && a.format == b.format && a.modiff == b.modiff && a.modified == b.modified
            && a.mark_active == b.mark_active && a.size == b.size
            && a.accessible == b.accessible && a.vc_mode == b.vc_mode && a.mode_name == b.mode_name
    }
}

/// Where a frame's status bar goes and what it shows (`Vm::status_bar_plan').
pub(crate) struct BarPlan {
    owner: Value,
    focused: bool,
    window: u64,
    columns: usize,
    format: Value,
    table: super::TableRef,
    pub(crate) place: (u32, u32, u32, u32),
    pub(crate) key: BarKey,
}

impl Vm {
    /// The window GNU's mode-line face rule treats as selected: the selected
    /// window, or while it is an active mini-window, `minibuffer-selected-window'.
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

    /// The window top-level frame ROOT's status bar shows and whether it holds focus.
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

    /// The status bar snapshot top-level frame FRAME wants, or None when hidden.
    pub(crate) fn status_bar_snapshot(&mut self, frame: u64) -> Result<Option<StatusBarSnapshot>> {
        let Some(BarPlan { owner, focused, window, columns, format, table, place: (x, y, width, height), key }) = self.status_bar_plan(frame)? else {
            self.display_state.bar_line = None;
            return Ok(None);
        };
        let place = |bar: StatusBarSnapshot| StatusBarSnapshot { x, y, width, height, ..bar };
        if let Some((known, bar)) = &self.display_state.bar_cache && *known == key {
            return Ok(Some(place(bar.clone())));
        }
        let buffer = self.window(owner)?.buffer;
        let own_slot = self.known_slot(Known::RomacsModeLineFormat);
        let own = format != Value::NIL && self.var(own_slot) == format;
        if own && !key.line.mark_active
            && self.display_state.bar_cache.as_ref().is_some_and(|(k, _)| k.same_except_motion(&key))
            && let Some((_, mut bar)) = self.display_state.bar_cache.take()
            && self.patch_bar_position(buffer, &mut bar, key.line.point.max(1) as usize, key.line.start.max(1) as usize)?
        {
            self.display_state.bar_line = Some((bar.text.utf8.chars().count(), window));
            self.display_state.bar_cache = Some((key, bar.clone()));
            return Ok(Some(place(bar)));
        }
        let bar = if own {
            self.render_native_bar(owner, buffer, window, focused, columns, &table, key.faces)?
        } else {
            let l = &key.line;
            let ck: render::CustomKey = (l.id, l.buffer, l.name_hash, l.format, l.modiff, l.modified, l.accessible, key.epoch, key.collections, columns);
            self.render_custom_bar(owner, format, window, focused, columns, &table, key.faces, ck)?
        };
        self.display_state.bar_line = Some((bar.text.utf8.chars().count(), window));
        self.display_state.bar_cache = Some((key, bar.clone()));
        Ok(Some(place(bar)))
    }

    /// Where top-level frame FRAME's status bar goes and what it depends on;
    /// None when the frame wants none or the owner buffer hides it (`mode-line-format' nil).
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
        self.display_state.bar_cache.as_ref().map(|(key, _)| key.clone())
    }

    /// The window title's format, and what a format of `%b' depends on.
    pub fn frame_title_key(&mut self) -> Result<(u64, u64)> {
        use std::hash::{Hash, Hasher};
        let window = self.selected_window_value()?;
        let buffer = self.window(window)?.buffer;
        let state = match self.object(buffer)? {
            Object::Buffer(b) => &b.state,
            Object::ByteBuffer(b) => &b.state,
            _ => return Err("buffer required".into()),
        };
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        (buffer.0, &state.name).hash(&mut hasher);
        let format = self.slot("frame-title-format");
        let format = self.variable_value(format)?.0;
        (format, self.display_state.mode_line_epoch, self.gc_stats.collections).hash(&mut hasher);
        Ok((format, hasher.finish()))
    }

    fn bar_key(&mut self, owner: Value, format: Value, focused: bool, columns: usize) -> Result<(BarKey, super::TableRef)> {
        let line = self.line_key(owner, format)?;
        let table = self.window_faces(owner)?;
        let level = self.known_slot(Known::RomacsMinibufLevel);
        let origin = self.known_slot(Known::RomacsMinibufSelectedWindow);
        let key = BarKey {
            epoch: self.display_state.mode_line_epoch, collections: self.gc_stats.collections,
            faces: (self.display_state.face_revision, table.id()), columns, focused,
            minibuffer: (self.variable_value(level)?.0, self.variable_value(origin)?.0, self.selected_window_value()?.0),
            line,
        };
        Ok((key, table))
    }

    fn line_key(&mut self, window: Value, format: Value) -> Result<LineKey> {
        let w = self.window(window)?;
        let (id, buffer, size, start) = (w.id, w.buffer, (w.width, w.height), w.start);
        let start = self.marker_position_value(start)?.integer_value().unwrap_or(1);
        let point = self.window_point_value(window)?.integer_value().unwrap_or(1);
        let vc_mode = self.bar_known(Known::VcMode, buffer)?.0;
        let mode_name = self.bar_known(Known::ModeName, buffer)?.0;
        let mark_active = self.bar_known_on(Known::MarkActive, buffer)?;
        let (state, accessible) = match self.object(buffer)? {
            Object::Buffer(b) => (&b.state, b.accessible()),
            Object::ByteBuffer(b) => (&b.state, b.restriction.clone()),
            _ => return Err("buffer required".into()),
        };
        Ok(LineKey { id, buffer: buffer.0, name_hash: name_hash(state.name.as_deref()), format: format.0,
                     modiff: state.modiff, modified: state.modified(), mark_active, point, start, size,
                     accessible: (accessible.start.0, accessible.end.0), vc_mode, mode_name })
    }

    /// What the bar shows now, as `romacs-status-bar-string' gives it.
    fn status_bar_shown_text(&mut self) -> Result<Option<String>> {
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

    /// Run F with WINDOW selected and its buffer current (used only for custom
    /// formats and slow compatibility segments, never per key on the default bar).
    pub(super) fn window_line<T>(&mut self, window: Value, columns: usize, f: impl FnOnce(&mut Vm, &mode_line::SpecState) -> Result<T>) -> Result<T> {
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
            let frame = self.frame_value_peek();
            let selected = self.frame(frame)?.selected;
            self.set_var(selection, selected);
            self.frame_mut(frame)?.selected = window;
            let outcome = f(self, &state);
            let frame = self.frame_value_peek();
            self.frame_mut(frame)?.selected = self.var(selection);
            outcome
        })();
        self.display_state.building_band = false;
        if self.buffer_state(self.var(saved)).is_ok_and(|b| b.live) {
            self.set_buffer_cell(self.var(saved));
        }
        for slot in [root, buffer_slot, saved, selection] { self.set_var(slot, Value::UNBOUND); }
        outcome
    }

    pub(crate) fn status_bar_shown(&self, root: Value, bar: Option<StatusBarSnapshot>) -> Option<StatusBarSnapshot> {
        bar.filter(|_| self.top_geometry(root).is_ok_and(|g| g.status_reserved > 0))
    }

    /// Whether BAR's row height changed for top-level frame ROOT. Keyed by
    /// `(face_revision, table_id, used_mask)' so per-key updates allocate nothing.
    pub(crate) fn refit_status_bar(&mut self, root: Value, bar: Option<&StatusBarSnapshot>) -> Result<bool> {
        let Some(bar) = bar else { return Ok(false) };
        if !self.display_state.hosted || !self.has_layout_host() { return Ok(false); }
        let revision = self.display_state.face_revision;
        let table_id = self.display_state.bar_cache.as_ref().map_or(0, |(k, _)| k.faces.1);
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
        let Some(string) = self.vm.bar_click_string().map_err(crate::prim::Fault::Error)? else { return Ok(Value::NIL) };
        let slot = self.vm.slot("#:vm2-status-bar-string");
        self.vm.set_var(slot, string);
        let window = self.window_of_id(Value::integer(id as i64).map_err(crate::prim::Fault::Error)?)?;
        let string = self.vm.replace_var(slot, Value::UNBOUND);
        if window == Value::NIL || string == Value::NIL { return Ok(Value::NIL); }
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
