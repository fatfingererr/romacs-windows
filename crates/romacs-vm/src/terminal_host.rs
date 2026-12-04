use crate::{TerminalBatch, TerminalDelta, TerminalEdit, TerminalPublication, Value, Vm};
use crate::coordinates::ByteOffset;
use crate::data::Object;
use crate::terminal_edits::TerminalStyles;

/// Terminal defaults follow the editor theme: the default colours and the
/// sixteen base colours (`ansi-color-*' faces) a session has not set
/// itself; a colour the session set, and the 256-colour cube and greys,
/// remain literal.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, romacs_snapshot::Snapshot)]
pub enum TerminalColor {
    Foreground,
    Background,
    DimForeground,
    Ansi(u8),
    DimAnsi(u8),
    Rgb([u8; 3]),
    Palette { index: u16, fallback: TerminalFallback },
}

/// What a palette entry means before the terminal program sets it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, romacs_snapshot::Snapshot)]
pub enum TerminalFallback { Foreground, DimForeground, Ansi(u8), DimAnsi(u8), Rgb([u8; 3]) }

pub type TerminalPalette = std::sync::Arc<[(u16, [u8; 3])]>;


/// The sixteen base colours where no theme gives them: Alacritty's.
pub const DEFAULT_ANSI: [[u8; 3]; 16] = [
    [24, 24, 24], [172, 66, 66], [144, 169, 89], [244, 191, 117],
    [106, 159, 181], [170, 117, 159], [117, 181, 170], [216, 216, 216],
    [107, 107, 107], [197, 85, 85], [170, 194, 110], [254, 202, 136],
    [130, 184, 200], [194, 140, 184], [147, 211, 195], [248, 248, 248],
];

/// A colour at the 0.66 a dim cell draws in, Alacritty's factor.
fn dim(rgb: [u8; 3]) -> [u8; 3] { rgb.map(|v| (f32::from(v) * 0.66) as u8) }

/// An immutable cell colour projected without creating global Lisp faces.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, romacs_snapshot::Snapshot)]
pub struct TerminalStyle {
    pub foreground: TerminalColor,
    pub background: TerminalColor,
    pub inverse: bool,
    pub hidden: bool,
}

impl Default for TerminalStyle {
    fn default() -> Self {
        Self { foreground: TerminalColor::Foreground, background: TerminalColor::Background, inverse: false, hidden: false }
    }
}

impl TerminalStyle {
    /// Resolve named and indexed colors against the current terminal palette.
    pub fn with_palette(self, palette: &[(u16, [u8; 3])]) -> Self {
        let rgb = |index| palette.iter().find_map(|&(slot, color)| (slot == index).then_some(color));
        let resolve = |color| {
            let TerminalColor::Palette { index, fallback } = color else { return color };
            if let Some(value) = rgb(index) {
                return TerminalColor::Rgb(value);
            }
            match fallback {
                TerminalFallback::Foreground => TerminalColor::Foreground,
                TerminalFallback::DimForeground => TerminalColor::DimForeground,
                TerminalFallback::Ansi(n) => TerminalColor::Ansi(n),
                TerminalFallback::DimAnsi(n) => rgb(u16::from(n)).map_or(TerminalColor::DimAnsi(n),
                    |value| TerminalColor::Rgb(dim(value))),
                TerminalFallback::Rgb(value) => TerminalColor::Rgb(value),
            }
        };
        Self { foreground: resolve(self.foreground), background: resolve(self.background), ..self }
    }

    /// The face this style draws in over DEFAULT, the sixteen base colours
    /// ANSI resolved from the theme.
    pub(crate) fn face(self, default: &romacs_layout_input::Face, ansi: &[[u8; 3]; 16]) -> romacs_layout_input::Face {
        let color = |value| match value {
            TerminalColor::Foreground => default.foreground,
            TerminalColor::Background => default.background,
            TerminalColor::DimForeground => dim(default.foreground),
            TerminalColor::Ansi(n) => ansi[usize::from(n) % 16],
            TerminalColor::DimAnsi(n) => dim(ansi[usize::from(n) % 16]),
            TerminalColor::Rgb(rgb) => rgb,
            TerminalColor::Palette { .. } => unreachable!("terminal palette resolved before drawing"),
        };
        let (mut foreground, mut background) = (color(self.foreground), color(self.background));
        if self.inverse { std::mem::swap(&mut foreground, &mut background); }
        if self.hidden { foreground = background; }
        romacs_layout_input::Face { foreground, background, ..default.clone() }
    }
}

/// A half-open UTF-8 byte range in the terminal's logical text projection.
#[derive(Clone, Debug, PartialEq, Eq, romacs_snapshot::Snapshot)]
pub struct TerminalStyleRun { pub bytes: std::ops::Range<usize>, pub style: TerminalStyle }

/// An owned terminal publication; no evaluator values cross the PTY boundary.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TerminalSnapshot {
    pub revision: u64,
    pub text: std::sync::Arc<str>,
    pub styles: std::sync::Arc<[TerminalStyleRun]>,
    pub default_colors: [Option<[u8; 3]>; 2],
    pub cursor_byte: usize,
    pub screen_start_byte: usize,
    pub columns: u16,
    pub rows: u16,
    pub alternate_screen: bool,
    pub running: bool,
    pub application_cursor: bool,
    pub bracketed_paste: bool,
}

/// Small protocol state for input routing; independent of transcript materialization.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TerminalInputState {
    pub running: bool,
    pub application_cursor: bool,
    pub bracketed_paste: bool,
    pub alternate_screen: bool,
    /// Whether the shell's own process group is the PTY's foreground one
    /// (`tcgetpgrp' of the PTY is the shell's pid): the shell, not a
    /// program it runs, reads the terminal, as at its prompt.
    pub shell_foreground: bool,
}

impl TerminalSnapshot {
    fn validate(&self) -> Result<(), String> {
        if self.columns == 0 || self.rows == 0 || self.screen_start_byte > self.cursor_byte
            || !self.text.is_char_boundary(self.cursor_byte)
            || !self.text.is_char_boundary(self.screen_start_byte)
        {
            return Err("Invalid terminal publication".into());
        }
        let mut end = 0;
        for run in self.styles.iter() {
            if run.bytes.start < end || run.bytes.start >= run.bytes.end
                || !self.text.is_char_boundary(run.bytes.start) || !self.text.is_char_boundary(run.bytes.end)
            {
                return Err("Invalid terminal style range".into());
            }
            end = run.bytes.end;
        }
        Ok(())
    }

    /// Read protocol flags from an immutable publication.
    pub fn input_state(&self) -> TerminalInputState {
        // A publication does not know the foreground process group.
        TerminalInputState { running: self.running, application_cursor: self.application_cursor, bracketed_paste: self.bracketed_paste, alternate_screen: self.alternate_screen, shell_foreground: false }
    }
}

/// Per-evaluator native terminal service. Calls must not evaluate Lisp.
pub trait TerminalHost {
    fn create(&mut self, shell: &str, directory: &str, columns: u16, rows: u16) -> Result<u64, String>;
    /// A terminal that already runs, behind the control socket of its
    /// helper process: one a keeper spawned for this session, or kept for
    /// it across a restart. PTY is the master of the pty the spawner made
    /// for it, when it made one: the helper takes it if its shell is not
    /// started yet. A host with no helper processes has none.
    ///
    /// # Errors
    /// The helper does not answer, or speaks a version this session cannot read.
    fn adopt(&mut self, _control: std::os::fd::OwnedFd, _pty: Option<std::os::fd::OwnedFd>, _columns: u16, _rows: u16) -> Result<u64, String> {
        Err("This terminal host adopts no helper process".into())
    }
    fn send(&mut self, session: u64, bytes: &[u8]) -> Result<(), String>;
    /// Send a key or paste from a displayed screen. False if the host has
    /// already seen a transition to the other screen.
    fn send_on_screen(&mut self, session: u64, alternate: bool, bytes: &[u8]) -> Result<bool, String> {
        if self.input_state(session)?.alternate_screen != alternate { return Ok(false); }
        self.send(session, bytes)?;
        Ok(true)
    }
    fn resize(&mut self, session: u64, columns: u16, rows: u16) -> Result<(), String>;
    fn input_state(&mut self, session: u64) -> Result<TerminalInputState, String>;
    /// Drain identities whose native state changed since the last publication pass.
    fn changed_sessions(&mut self) -> Vec<u64>;
    fn snapshot(&mut self, session: u64) -> Result<TerminalSnapshot, String>;
    fn publication(&mut self, session: u64) -> Result<TerminalPublication, String> {
        self.snapshot(session).map(TerminalPublication::Snapshot)
    }
    fn published(&mut self, _session: u64, _revision: u64, _applied: bool) -> Result<(), String> {
        Ok(())
    }
    fn close(&mut self, session: u64) -> Result<(), String>;
    /// How many of SESSION's updates arrived as the whole grid, and how
    /// many as a change to it; `None` for a host that has no such transport.
    fn transport_counts(&mut self, _session: u64) -> Option<(u64, u64)> { None }
    /// The record version SESSION's helper process speaks, for as long as
    /// it lives; `None` for a host with no helper processes.
    fn helper_version(&mut self, _session: u64) -> Option<u16> { None }
}

#[derive(romacs_snapshot::Snapshot)]
struct SavedView {
    window: Value,
    point: Value,
    start: Value,
    old_point: Value,
    hscroll: i64,
    min_hscroll: i64,
    suspend_auto_hscroll: bool,
}

#[derive(romacs_snapshot::Snapshot)]
struct DormantScreen {
    buffer: Value,
    away: Vec<Value>,
    views: Vec<SavedView>,
    styles: TerminalStyles,
    text_revision: Option<u64>,
    cursor_byte: usize,
    screen_start_byte: usize,
}

#[derive(romacs_snapshot::Snapshot)]
pub(crate) struct TerminalBinding {
    pub(crate) buffer: Value,
    pub(crate) session: u64,
    pub(crate) revision: Option<u64>,
    text_revision: Option<u64>,
    dormant: Option<DormantScreen>,
    /// The windows showing the buffer that do not follow the terminal: a
    /// command moved their point off the cursor or their start off the
    /// grid, or its user freed it (`romacs-term-leave'), on either screen.
    /// The rest follow. Every window writer obeys it (publication,
    /// geometry); a switch of screens clears it. Roots for collection.
    pub(crate) away: Vec<Value>,
    pub(crate) columns: u16,
    pub(crate) rows: u16,
    pub(crate) styles: TerminalStyles,
    pub(crate) default_colors: [Option<[u8; 3]>; 2],
    pub(crate) palette: TerminalPalette,
    /// The last publication's cursor and first grid row, in buffer bytes.
    pub(crate) cursor_byte: usize,
    pub(crate) screen_start_byte: usize,
    /// Whether the last publication showed the alternate screen.
    pub(crate) alternate: bool,
    /// The keymap generation (and screen) at which neither the route's map
    /// nor the global map, `unremapped_maps', remapped `romacs-term-send-key':
    /// a keymap change, or another route or global map, asks again, as GNU's
    /// where_is_cache is flushed. The maps are roots for collection.
    pub(crate) unremapped: Option<(u64, bool)>,
    pub(crate) unremapped_maps: Vec<Value>,
}

impl TerminalBinding {
    pub(crate) fn new(buffer: Value, session: u64, columns: u16, rows: u16) -> Self {
        Self { buffer, session, revision: None, text_revision: None, dormant: None, away: Vec::new(), columns, rows, styles: TerminalStyles::default(),
               default_colors: [None; 2], palette: std::sync::Arc::from([]), cursor_byte: 0, screen_start_byte: 0, alternate: false, unremapped: None, unremapped_maps: Vec::new() }
    }

    pub(crate) fn contains_buffer(&self, buffer: Value) -> bool {
        self.buffer == buffer || self.dormant.as_ref().is_some_and(|screen| screen.buffer == buffer)
    }

    pub(crate) fn styles_for(&self, buffer: Value) -> Option<&TerminalStyles> {
        if self.buffer == buffer { return Some(&self.styles); }
        self.dormant.as_ref().filter(|screen| screen.buffer == buffer).map(|screen| &screen.styles)
    }

    pub(crate) fn visit_values(&mut self) -> impl Iterator<Item = &mut Value> {
        std::iter::once(&mut self.buffer)
            .chain(&mut self.away)
            .chain(&mut self.unremapped_maps)
            .chain(self.dormant.iter_mut().flat_map(|screen| {
                std::iter::once(&mut screen.buffer).chain(&mut screen.away)
                    .chain(screen.views.iter_mut().flat_map(|view| [&mut view.window, &mut view.point, &mut view.start, &mut view.old_point]))
            }))
    }

    pub(crate) fn values(&self) -> impl Iterator<Item = Value> + '_ {
        std::iter::once(self.buffer)
            .chain(self.away.iter().copied())
            .chain(self.unremapped_maps.iter().copied())
            .chain(self.dormant.iter().flat_map(|screen| {
                std::iter::once(screen.buffer).chain(screen.away.iter().copied())
                    .chain(screen.views.iter().flat_map(|view| [view.window, view.point, view.start, view.old_point]))
            }))
    }
}

/// The first byte of the row that shows CURSOR on the last of ROWS rows
/// when the grid from SCREEN is taller than ROWS, else SCREEN.
fn viewport_start(text: &str, screen: usize, cursor: usize, rows: usize) -> usize {
    let breaks: Vec<usize> = text[screen..cursor].match_indices('\n').map(|(i, _)| screen + i + 1).collect();
    if breaks.len() < rows { screen } else { breaks[breaks.len() - rows] }
}

/// The single replacement used by the original, unidentified protocol:
/// non-UTF-8 bytes in OLD (raw bytes, surrogates, etc.) are always replaced.
fn snapshot_edit(old: &[u8], new: &str) -> TerminalEdit {
    let (prefix, suffix) = shared_ends(old, new);
    TerminalEdit { bytes: prefix..old.len() - suffix, text: new[prefix..new.len() - suffix].to_owned() }
}

fn edited_point(point: usize, edit: &TerminalEdit) -> usize {
    if point <= edit.bytes.start {
        point
    } else if point >= edit.bytes.end {
        edit.bytes.start + edit.text.len() + point - edit.bytes.end
    } else {
        edit.bytes.start + (point - edit.bytes.start).min(edit.text.len())
    }
}

impl Vm {
    /// Attach the terminal service before creating terminal buffers.
    pub fn set_terminal_host(&mut self, host: Option<Box<dyn TerminalHost>>) -> Result<(), String> {
        if !self.terminal_bindings.is_empty() {
            return Err("Terminal sessions must be closed before replacing their host".into());
        }
        if host.is_some() {
            self.declare_terminal_errors()?;
        }
        let host = host.map(|host| Box::new(crate::host_calls::Counted(host)) as Box<dyn TerminalHost>);
        self.ui_set(host, |ui| &mut ui.terminal_host);
        Ok(())
    }

    /// The error a terminal command signals without a running terminal,
    /// which attaching the terminal service declares. A world builder, which
    /// attaches none, declares it where a live launch attaches one.
    pub fn declare_terminal_errors(&mut self) -> Result<(), String> {
        // REENTRY(eval_source_raw, boundary): a world build or host setup declaring a constant error: no caller Values
        self.eval_source_raw("(put 'romacs-terminal-not-running 'error-conditions '(romacs-terminal-not-running error)) (put 'romacs-terminal-not-running 'error-message \"Terminal is not running\")")?;
        Ok(())
    }

    /// Snapshot without evaluating Lisp, selecting windows or sending PTY input.
    pub fn terminal_snapshot(&mut self, session: u64) -> Result<TerminalSnapshot, String> {
        self.with_terminal_host(|host| host.snapshot(session))?
    }

    /// Query input flags without materializing terminal history.
    pub fn terminal_input_state(&mut self, session: u64) -> Result<TerminalInputState, String> {
        self.with_terminal_host(|host| host.input_state(session))?
    }

    /// Send explicit input to a live terminal session.
    pub fn terminal_send(&mut self, session: u64, bytes: &[u8]) -> Result<(), String> {
        self.with_terminal_host(|host| host.send(session, bytes))?
    }

    pub(crate) fn terminal_send_on_screen(&mut self, session: u64, alternate: bool, bytes: &[u8]) -> Result<bool, String> {
        self.with_terminal_host(|host| host.send_on_screen(session, alternate, bytes))?
    }


    /// Resize the terminal grid and PTY as one native operation.
    pub fn terminal_resize(&mut self, session: u64, columns: u16, rows: u16) -> Result<(), String> {
        if columns == 0 || rows == 0 { return Err("Invalid terminal geometry".into()); }
        self.with_terminal_host(|host| host.resize(session, columns, rows))?
    }


    /// Apply publications to their buffers; return whether a displayed buffer changed.
    pub fn poll_terminal_output(&mut self) -> Result<bool, String> {
        let Ok(ready) = self.with_terminal_host(|host| host.changed_sessions()) else { return Ok(false); };
        if self.terminal_bindings.is_empty() { return Ok(false); }
        self.ensure_windows()?;
        let mut changed = false;
        let mut index = 0;
        while index < self.terminal_bindings.len() {
            let binding = &self.terminal_bindings[index];
            let (buffer, session, revision) = (binding.buffer, binding.session, binding.revision);
            if !self.live_buffer_value(buffer) {
                self.close_terminal_binding(session)?;
                changed |= self.buffer_text_is_displayed(buffer)?;
                continue;
            }
            if revision.is_none() || ready.contains(&session) {
                let update = self.with_terminal_host(|host| host.publication(session))??;
                let updates_dormant = matches!(&update, TerminalPublication::Delta(batch)
                    if batch.grids.iter().any(|grid| grid.alternate_screen != batch.alternate_screen));
                if self.apply_terminal_output(index, update)? {
                    let binding = &self.terminal_bindings[index];
                    changed |= self.buffer_text_is_displayed(binding.buffer)?;
                    if updates_dormant && !changed && let Some(screen) = &binding.dormant {
                        changed |= self.buffer_text_is_displayed(screen.buffer)?;
                    }
                }
            }
            index += 1;
        }
        Ok(changed)
    }

    pub(crate) fn close_terminal_binding(&mut self, session: u64) -> Result<(), String> {
        let Some(index) = self.terminal_bindings.iter().position(|binding| binding.session == session)
            else { return Ok(()) };
        self.with_terminal_host(|host| host.close(session))??;
        let binding = &self.terminal_bindings[index];
        if binding.alternate && self.live_buffer_value(binding.buffer)
            && binding.dormant.as_ref().is_some_and(|screen| self.live_buffer_value(screen.buffer))
        {
            self.switch_terminal_screen(index)?;
        }
        let binding = self.terminal_bindings.remove(index);
        self.terminal_ended(session, binding.buffer);
        if let Some(screen) = binding.dormant {
            self.terminal_ended(session, screen.buffer);
            if !binding.alternate && self.live_buffer_value(screen.buffer) {
                self.kill_buffer_model(screen.buffer)?;
            }
        }
        Ok(())
    }

    fn apply_terminal_output(&mut self, index: usize, update: TerminalPublication) -> Result<bool, String> {
        match update {
            TerminalPublication::Pending => Ok(false),
            TerminalPublication::Disconnected => Ok(true),
            TerminalPublication::Snapshot(snapshot) => {
                if self.terminal_bindings[index].revision == Some(snapshot.revision) {
                    return Ok(false);
                }
                self.apply_terminal_snapshot(index, snapshot)?;
                Ok(true)
            }
            TerminalPublication::Delta(batch) => {
                let session = self.terminal_bindings[index].session;
                let revision = batch.revision;
                let result = self.apply_terminal_batch(index, batch);
                let applied = matches!(result, Ok(true));
                let acknowledged = self.with_terminal_host(|host| host.published(session, revision, applied));
                result.and_then(|applied| acknowledged?.map(|()| applied))
            }
        }
    }

    fn apply_terminal_snapshot(&mut self, index: usize, snapshot: TerminalSnapshot) -> Result<(), String> {
        snapshot.validate()?;
        let buffer = self.terminal_bindings[index].buffer;
        let text = self.text(buffer)?;
        if !text.multibyte() {
            return Err("Terminal requires a Unicode buffer".into());
        }
        let old = text.all_internal_bytes();
        let edit = snapshot_edit(&old, &snapshot.text);
        let edits = if edit.bytes.is_empty() && edit.text.is_empty() { &[][..] } else { std::slice::from_ref(&edit) };
        self.update_terminal_buffer(index, edits, snapshot.cursor_byte, snapshot.screen_start_byte,
                                    snapshot.alternate_screen, false)?;
        let binding = &mut self.terminal_bindings[index];
        binding.styles.reset(&snapshot.styles);
        binding.default_colors = snapshot.default_colors;
        binding.revision = Some(snapshot.revision);
        Ok(())
    }

    fn apply_terminal_batch(&mut self, index: usize, mut batch: TerminalBatch) -> Result<bool, String> {
        let binding = &self.terminal_bindings[index];
        if batch.base != 0 && binding.revision != Some(batch.base) {
            return Ok(false);
        }
        if self.terminal_bindings[index].dormant.is_none() &&
            (batch.alternate_screen || batch.grids.iter().any(|grid| grid.alternate_screen))
        {
            self.create_alternate_buffer(index)?;
        }
        for grid in &mut batch.grids {
            if !self.validate_terminal_grid(index, batch.base, grid)? {
                return Ok(false);
            }
        }
        if batch.alternate_screen != self.terminal_bindings[index].alternate {
            self.switch_terminal_screen(index)?;
        }
        let updated_inactive = batch.grids.iter().any(|grid| grid.alternate_screen != batch.alternate_screen);
        for grid in batch.grids {
            if grid.alternate_screen == batch.alternate_screen {
                self.update_terminal_buffer(index, &grid.edits, grid.cursor_byte, grid.screen_start_byte,
                                            grid.alternate_screen, true)?;
                self.terminal_bindings[index].styles.replace(grid.keep_styles, grid.styles);
            } else {
                self.update_dormant_grid(index, grid)?;
            }
        }
        let binding = &mut self.terminal_bindings[index];
        if batch.base == 0 && !updated_inactive && let Some(screen) = &mut binding.dormant {
            screen.text_revision = None;
        }
        binding.default_colors = batch.default_colors;
        binding.palette = batch.palette;
        binding.revision = Some(batch.revision);
        Ok(true)
    }

    fn validate_terminal_grid(&self, index: usize, base: u64, delta: &mut TerminalDelta) -> Result<bool, String> {
        let binding = &self.terminal_bindings[index];
        let (buffer, revision) = if delta.alternate_screen == binding.alternate {
            (binding.buffer, binding.text_revision)
        } else {
            let Some(screen) = &binding.dormant else { return Ok(false) };
            (screen.buffer, screen.text_revision)
        };
        let Object::Buffer(text) = self.object(buffer)? else { return Ok(false) };
        if base == 0 || revision.is_none() {
            let [edit] = delta.edits.as_mut_slice() else { return Ok(false) };
            if edit.bytes != (0..0) { return Ok(false); }
            delta.keep_styles = 0..0;
            // A full retransmission can be identical, for example when the
            // helper first sends the primary again after recovering in alt.
            // Preserve its coordinates without flattening the buffer.
            let end = text.len_bytes();
            let mut incoming = edit.text.as_bytes();
            let same = end == incoming.len()
                && text.store_text().chunks(0..end).is_ok_and(|mut it| {
                    it.all(|(slice, _)| match slice {
                        romacs_store::Slice::Utf8(s) => incoming
                            .strip_prefix(s.as_bytes())
                            .is_some_and(|rest| { incoming = rest; true }),
                        romacs_store::Slice::Verbatim(b) => incoming
                            .strip_prefix(b)
                            .is_some_and(|rest| { incoming = rest; true }),
                        romacs_store::Slice::Raw(_) => false,
                    })
                });
            if same {
                delta.edits.clear();
            } else {
                edit.bytes.end = end;
            }
        } else if revision != Some(text.edits_revision()) {
            return Ok(false);
        }
        Ok(delta.validate(text).is_ok())
    }

    fn update_dormant_grid(&mut self, index: usize, delta: TerminalDelta) -> Result<(), String> {
        let inactive = self.terminal_bindings[index].dormant.as_ref().ok_or("Missing terminal screen")?;
        let buffer = inactive.buffer;
        let Object::Buffer(text) = self.object(buffer)? else { return Err("Missing terminal buffer".into()) };
        let point = delta.edits.iter().rev().fold(text.point.0, edited_point);
        self.apply_terminal_edits(buffer, &delta.edits, true)?;
        let revision = self.finish_terminal_text(buffer, point)?;
        let inactive = self.terminal_bindings[index].dormant.as_mut().ok_or("Missing terminal screen")?;
        inactive.styles.replace(delta.keep_styles, delta.styles);
        inactive.cursor_byte = delta.cursor_byte;
        inactive.screen_start_byte = delta.screen_start_byte;
        inactive.text_revision = Some(revision);
        Ok(())
    }

    fn create_alternate_buffer(&mut self, index: usize) -> Result<(), String> {
        let main = self.terminal_bindings[index].buffer;
        let Object::Buffer(text) = self.object(main)? else { return Err("Missing terminal buffer".into()) };
        let name = format!(" {} alternate", text.state.name.as_deref().unwrap_or("terminal"));
        let session = text.state.terminal;
        let locals = text.per_buffer.clone();
        let keymap = self.terminal_base_keymap(main, text.local_keymap);
        let buffer = self.create_named_buffer(&name, true)?;
        let Object::Buffer(text) = self.object_mut(buffer)? else { return Err("Missing terminal buffer".into()) };
        text.per_buffer = locals;
        text.local_keymap = keymap;
        text.state.terminal = session;
        let saved = self.buffer_cell();
        self.set_buffer_cell(buffer);
        let cleared = self.mark_alternate_buffer(main);
        self.set_buffer_cell(saved);
        cleared?;
        self.terminal_bindings[index].dormant = Some(DormantScreen {
            buffer, away: Vec::new(), views: Vec::new(), styles: TerminalStyles::default(),
            text_revision: None, cursor_byte: 0, screen_start_byte: 0,
        });
        Ok(())
    }

    fn terminal_base_keymap(&mut self, buffer: Value, installed: Value) -> Value {
        // A sequence's temporary route is released in the primary buffer.
        if installed != Value::NIL && installed != Value::UNBOUND
            && ["romacs-term--passthrough", "romacs-term--alternate", "romacs-term--away"]
                .iter().any(|name| self.buffer_variable(buffer, name) == Ok(installed))
        {
            self.buffer_variable(buffer, "romacs-term-mode-map").unwrap_or(installed)
        } else {
            installed
        }
    }

    fn mark_alternate_buffer(&mut self, primary: Value) -> Result<(), String> {
        // A redisplay callback belongs to the view where it was installed.
        let hook = self.slot("pre-redisplay-functions");
        let index = self.buffer_cell().index(0)? - 1;
        if let Some(at) = self.local_at(index, hook) {
            self.store_local(index, hook, at, crate::variable_runtime::LocalStore::Kill);
        }
        for (variable, value) in [("romacs-term--primary-buffer", primary),
                                  ("romacs-term-handle", Value::NIL), ("desktop-save-buffer", Value::NIL)] {
            let slot = self.slot(variable);
            self.make_local_variable(slot)?;
            // The new buffer is still being initialized. A watcher could reenter the VM.
            self.assign_variable(slot, value)?;
        }
        Ok(())
    }

    fn switch_terminal_screen(&mut self, index: usize) -> Result<(), String> {
        let before = self.terminal_bindings[index].buffer;
        let selected = self.selected_window_value()?;
        let current = self.buffer_cell();
        let windows = self.terminal_windows(before)?;
        let leaving_alternate = self.terminal_bindings[index].alternate;
        let saved = if leaving_alternate { Vec::new() } else {
            self.save_terminal_views(before, &windows, selected)?
        };
        let binding = &mut self.terminal_bindings[index];
        let other = binding.dormant.as_mut().ok_or("Missing terminal screen")?;
        std::mem::swap(&mut binding.buffer, &mut other.buffer);
        std::mem::swap(&mut binding.styles, &mut other.styles);
        std::mem::swap(&mut binding.away, &mut other.away);
        std::mem::swap(&mut binding.text_revision, &mut other.text_revision);
        std::mem::swap(&mut binding.cursor_byte, &mut other.cursor_byte);
        std::mem::swap(&mut binding.screen_start_byte, &mut other.screen_start_byte);
        if leaving_alternate { other.away.clear(); }
        binding.alternate = !binding.alternate;
        let restore = std::mem::replace(&mut other.views, saved);
        let buffer = binding.buffer;
        for window in windows {
            self.set_window_buffer_value(window, buffer, true)?;
            if let Some(view) = restore.iter().find(|view| view.window == window) {
                self.restore_terminal_view(buffer, view, selected)?;
            }
        }
        if current == before && self.window(selected)?.buffer == buffer {
            self.set_buffer_cell(buffer);
        } else {
            self.set_buffer_cell(current);
        }
        Ok(())
    }

    fn terminal_windows(&self, buffer: Value) -> Result<Vec<Value>, String> {
        let mut windows = Vec::new();
        for frame in self.frames() {
            if let Ok(frame) = self.frame(frame) && frame.live {
                self.window_leaves(frame.root, &mut windows)?;
            }
        }
        windows.retain(|&window| self.window(window).is_ok_and(|window| window.buffer == buffer));
        Ok(windows)
    }

    fn save_terminal_views(&mut self, buffer: Value, windows: &[Value], selected: Value) -> Result<Vec<SavedView>, String> {
        let mut saved = Vec::with_capacity(windows.len());
        for &window in windows {
            let Some((point, start)) = self.window_place(window, buffer, window == selected)? else { continue };
            let Object::Buffer(text) = self.object(buffer)? else { return Err("Missing terminal buffer".into()) };
            let position = |at| Value::integer(text.char_of_byte(ByteOffset(at))?.0 as i64 + 1);
            let (point, start) = (position(point)?, position(start)?);
            let state = self.window(window)?;
            let (hscroll, min_hscroll, suspend_auto_hscroll, old_point) =
                (state.hscroll, state.min_hscroll, state.suspend_auto_hscroll, state.old_point);
            let old_point = if suspend_auto_hscroll && old_point != Value::NIL {
                let marker = self.terminal_anchor(buffer, self.marker_position_value(old_point)?)?;
                let bias = self.window_point_bias(buffer)?;
                self.set_marker_bias(marker, bias)?;
                marker
            } else {
                Value::NIL
            };
            saved.push(SavedView {
                window, point: self.terminal_anchor(buffer, point)?, start: self.terminal_anchor(buffer, start)?,
                old_point, hscroll, min_hscroll, suspend_auto_hscroll,
            });
        }
        Ok(saved)
    }

    fn terminal_anchor(&mut self, buffer: Value, position: Value) -> Result<Value, String> {
        let marker = self.allocate_object(Object::Marker(Box::new(crate::annotations::Marker {
            buffer: Value::NIL, anchor: None, bias: crate::anchors::Bias::Left, last_position: 0,
        })));
        self.set_marker_object(marker, position, buffer)
    }

    fn restore_terminal_view(&mut self, buffer: Value, view: &SavedView, selected: Value) -> Result<(), String> {
        let window = self.window(view.window)?;
        let (point_marker, start_marker) = (window.point, window.start);
        let point = self.marker_position_value(view.point)?;
        let start = self.marker_position_value(view.start)?;
        self.set_marker_object(point_marker, point, buffer)?;
        self.set_marker_object(start_marker, start, buffer)?;
        if view.old_point != Value::NIL {
            self.set_window_old_point(view.window, self.marker_position_value(view.old_point)?, buffer)?;
        }
        let window = self.window_mut(view.window)?;
        (window.hscroll, window.min_hscroll, window.suspend_auto_hscroll) =
            (view.hscroll, view.min_hscroll, view.suspend_auto_hscroll);
        if view.window == selected {
            let Object::Buffer(text) = self.object_mut(buffer)? else { return Err("Missing terminal buffer".into()) };
            text.point = text.byte_of_char(crate::coordinates::CharOffset((point.as_integer()? - 1) as usize))?;
        }
        Ok(())
    }

    fn update_terminal_buffer(&mut self, index: usize, edits: &[TerminalEdit], cursor: usize, screen: usize,
                              alternate: bool, discard_views: bool) -> Result<(), String> {
        let buffer = self.terminal_bindings[index].buffer;
        if alternate != self.terminal_bindings[index].alternate {
            self.terminal_bindings[index].away.clear();
        }
        self.prune_away(index)?;
        let selected = self.selected_window_value()?;
        let follow = self.window(selected)?.buffer != buffer
            || !self.terminal_bindings[index].away.contains(&selected);
        let following = self.following_windows(index)?;
        let Object::Buffer(text) = self.object(buffer)? else { return Err("Terminal requires a Unicode buffer".into()) };
        let point = if follow { cursor } else { edits.iter().rev().fold(text.point.0, edited_point) };
        self.apply_terminal_edits(buffer, edits, discard_views)?;
        let revision = self.finish_terminal_text(buffer, point)?;
        self.move_terminal_followers(buffer, cursor, screen, &following)?;
        let binding = &mut self.terminal_bindings[index];
        binding.cursor_byte = cursor;
        binding.screen_start_byte = screen;
        binding.alternate = alternate;
        binding.text_revision = Some(revision);
        Ok(())
    }

    fn finish_terminal_text(&mut self, buffer: Value, point: usize) -> Result<u64, String> {
        let Object::Buffer(text) = self.object_mut(buffer)? else { return Err("Terminal requires a Unicode buffer".into()) };
        let accessible = text.accessible();
        let mut point = point.clamp(accessible.start.0, accessible.end.0);
        while text.char_of_byte(ByteOffset(point)).is_err() { point -= 1; }
        text.point = ByteOffset(point);
        // HOST(pure): the buffer's modified flag, not a file's
        text.state.set_modified(false);
        Ok(text.edits_revision())
    }

    fn apply_terminal_edits(&mut self, buffer: Value, edits: &[TerminalEdit], discard_views: bool) -> Result<(), String> {
        if edits.is_empty() { return Ok(()); }
        let index = buffer.index(0)? - 1;
        let marks = self.family_record(index);
        let Object::Buffer(text) = self.objects.entry_mut(index) else { unreachable!("terminal buffer") };
        if discard_views { text.discard_contiguous_views(); }
        let applied = edits.iter().rev().try_for_each(|edit| {
            text.replace(ByteOffset(edit.bytes.start)..ByteOffset(edit.bytes.end), edit.text.as_bytes())
        });
        self.family_fetch(marks);
        applied?;
        let (mut old, mut new) = (0, 0);
        for edit in edits {
            let at = new + edit.bytes.start - old;
            (old, new) = (edit.bytes.end, at + edit.text.len());
            self.evaporate_overlays_at(buffer, ByteOffset(at)..ByteOffset(new))?;
        }
        Ok(())
    }

    fn move_terminal_followers(&mut self, buffer: Value, cursor: usize, screen: usize, following: &[Value]) -> Result<(), String> {
        if following.is_empty() { return Ok(()); }
        let Object::Buffer(text) = self.object(buffer)? else { unreachable!("terminal buffer") };
        let position = |byte| Value::integer(text.char_of_byte(ByteOffset(byte))?.0 as i64 + 1);
        let (point, start) = (position(cursor)?, position(screen)?);
        for &window in following {
            let window = self.window(window)?;
            let (point_marker, start_marker) = (window.point, window.start);
            self.set_marker_object(point_marker, point, buffer)?;
            self.set_marker_object(start_marker, start, buffer)?;
        }
        Ok(())
    }

    /// The window whose size BUFFER's pty follows: the selected window
    /// (the one a minibuffer was entered from, while it is selected) when
    /// it shows BUFFER, else the first window in tree order that does.
    pub(crate) fn controlling_window(&mut self, buffer: Value, showing: &[Value]) -> Result<Option<Value>, String> {
        let mut selected = self.selected_window_value()?;
        if self.window(selected)?.mini {
            let slot = self.slot("romacs--minibuf-selected-window");
            let outer = self.variable_value(slot)?;
            if matches!(self.object_if(outer), Some(crate::data::Object::Window(w)) if w.live()) { selected = outer; }
        }
        if self.window(selected)?.buffer == buffer && showing.contains(&selected) { return Ok(Some(selected)); }
        Ok(showing.first().copied())
    }

    /// The windows showing binding INDEX's buffer that follow its grid: the
    /// selected one, and any other not scrolled back before the grid of the
    /// last publication.
    fn following_windows(&mut self, index: usize) -> Result<Vec<Value>, String> {
        let buffer = self.terminal_bindings[index].buffer;
        let mut out = vec![];
        for w in self.terminal_windows(buffer)? {
            if !self.terminal_bindings[index].away.contains(&w) { out.push(w); }
        }
        Ok(out)
    }

    /// Forget away windows that are dead or no longer show the buffer.
    fn prune_away(&mut self, index: usize) -> Result<(), String> {
        let buffer = self.terminal_bindings[index].buffer;
        let mut away = std::mem::take(&mut self.terminal_bindings[index].away);
        let mut kept = Vec::with_capacity(away.len());
        for w in away.drain(..) {
            let live = matches!(self.object_if(w), Some(crate::data::Object::Window(window)) if window.live());
            if live && self.window(w)?.buffer == buffer { kept.push(w); }
        }
        self.terminal_bindings[index].away = kept;
        Ok(())
    }

    /// Run at each geometry publication: size every terminal's pty to its
    /// controlling window's stable body (`stable_window_body'), so a grown
    /// mini-window never resizes it, and keep a following terminal's
    /// cursor row visible in each window showing it. Hidden terminals keep
    /// their size.
    pub(crate) fn reconcile_terminal_geometry(&mut self) -> Result<(), String> {
        if self.terminal_bindings.is_empty() { return Ok(()); }
        let leaves = self.leaf_windows()?;
        let selected = self.selected_window_value()?;
        for index in 0..self.terminal_bindings.len() {
            let buffer = self.terminal_bindings[index].buffer;
            let mut showing = vec![];
            for &w in &leaves { if self.window(w)?.buffer == buffer { showing.push(w); } }
            let Some(control) = self.controlling_window(buffer, &showing)? else { continue };
            if let Some((columns, rows)) = self.stable_window_body(control)? {
                let binding = &self.terminal_bindings[index];
                if (binding.columns, binding.rows) != (columns, rows) {
                    self.terminal_resize(binding.session, columns, rows)?;
                    self.terminal_bindings[index].columns = columns;
                    self.terminal_bindings[index].rows = rows;
                }
            }
            if self.terminal_bindings[index].revision.is_some() {
                self.prune_away(index)?;
                for &w in &showing {
                    if !self.terminal_bindings[index].away.contains(&w) { self.terminal_viewport(index, w, w == selected)?; }
                }
            }
        }
        Ok(())
    }

    /// Show a following terminal's grid in WINDOW from its first row, or,
    /// while WINDOW is shorter than the grid, from the row that puts the
    /// cursor on its last line. A window other than the selected one also
    /// takes the cursor as point. Only following windows come here: a window
    /// its user scrolled is away (`TerminalBinding::away`).
    fn terminal_viewport(&mut self, index: usize, window: Value, selected: bool) -> Result<(), String> {
        use crate::coordinates::ByteOffset;
        let binding = &self.terminal_bindings[index];
        let (buffer, cursor, screen) = (binding.buffer, binding.cursor_byte, binding.screen_start_byte);
        let w = self.window(window)?;
        let rows = (w.height / self.window_state.line.max(1)).saturating_sub(1).max(1) as usize;
        let (start_marker, point_marker) = (w.start, w.point);
        let start = self.marker_byte(self.marker(start_marker)?)?;
        let point = self.marker_byte(self.marker(point_marker)?)?;
        let crate::data::Object::Buffer(text) = self.object(buffer)? else { return Ok(()) };
        let Ok(grid) = text.slice(ByteOffset(screen)..ByteOffset(cursor)) else { return Ok(()) };
        let wanted = screen + viewport_start(&grid, 0, grid.len(), rows);
        let position = |byte| -> Result<Value, String> { Value::integer(text.char_of_byte(ByteOffset(byte))?.0 as i64 + 1) };
        let (wanted_start, wanted_point) = (position(wanted)?, position(cursor)?);
        if start != Some(wanted) { self.set_marker_object(start_marker, wanted_start, buffer)?; }
        if !selected && point != Some(cursor) { self.set_marker_object(point_marker, wanted_point, buffer)?; }
        Ok(())
    }

    /// A window's point and start, as bytes of BUFFER: the selected
    /// window's point is the buffer's.
    fn window_place(&mut self, window: Value, buffer: Value, selected: bool) -> Result<Option<(usize, usize)>, String> {
        let w = self.window(window)?;
        let (start_marker, point_marker) = (w.start, w.point);
        let start = self.marker_byte(self.marker(start_marker)?)?;
        let point = if selected {
            match self.object(buffer)? { crate::data::Object::Buffer(text) => Some(text.point.0), _ => None }
        } else {
            self.marker_byte(self.marker(point_marker)?)?
        };
        Ok(start.zip(point).map(|(start, point)| (point, start)))
    }

    /// Mark away every window showing a published terminal on its normal
    /// screen whose point left the cursor, or whose start left the grid:
    /// before the screen's first row, or past the cursor's row. Run after
    /// each command (`romacs-term--track'), so a command in any window, a
    /// scroll from another (`scroll-other-window') included, counts.
    pub(crate) fn terminal_track(&mut self) -> Result<(), String> {
        if self.terminal_bindings.is_empty() { return Ok(()); }
        let selected = self.selected_window_value()?;
        for index in 0..self.terminal_bindings.len() {
            let binding = &self.terminal_bindings[index];
            if binding.revision.is_none() || binding.alternate { continue; }
            let (buffer, cursor, screen) = (binding.buffer, binding.cursor_byte, binding.screen_start_byte);
            let line = match self.object(buffer)? {
                Object::Buffer(text) if screen <= cursor && cursor <= text.len_bytes() =>
                    text.newline_before(cursor, screen).map_or(screen, |i| i + 1),
                _ => continue,
            };
            for w in self.terminal_windows(buffer)? {
                if self.terminal_bindings[index].away.contains(&w) { continue; }
                let Some((point, start)) = self.window_place(w, buffer, w == selected)? else { continue };
                if point != cursor || start < screen || start > line.max(screen) {
                    self.terminal_bindings[index].away.push(w);
                }
            }
        }
        Ok(())
    }

    /// Make WINDOW follow binding INDEX again, at once: its start where a
    /// publication would put it and its point (the buffer's, when it is
    /// the selected window) on the cursor.
    pub(crate) fn terminal_snap(&mut self, index: usize, window: Value) -> Result<(), String> {
        self.terminal_bindings[index].away.retain(|&w| w != window);
        let binding = &self.terminal_bindings[index];
        if binding.revision.is_none() || self.window(window)?.buffer != binding.buffer { return Ok(()); }
        let (buffer, cursor) = (binding.buffer, binding.cursor_byte);
        let selected = window == self.selected_window_value()?;
        self.terminal_viewport(index, window, selected)?;
        if selected {
            let crate::data::Object::Buffer(text) = self.object_mut(buffer)? else { return Ok(()) };
            let accessible = text.accessible();
            if text.char_of_byte(crate::coordinates::ByteOffset(cursor)).is_ok() {
                text.point = crate::coordinates::ByteOffset(cursor.clamp(accessible.start.0, accessible.end.0));
            }
        }
        Ok(())
    }

    /// Send EVENT, a key just read at the start of a command, straight to the
    /// selected terminal when the command loop would only have sent it:
    /// no minibuffer or recursive edit is reading; the terminal follows its
    /// cursor in the selected window, runs, and has its own local map; no keyboard macro, input method, keyboard
    /// translation or overriding map is in effect; no buffer-local command
    /// hook but romacs-term's own is set (global ones are skipped for the
    /// key); no text property, emulation or minor-mode
    /// map binds or remaps the key; and the route's map (romacs-term's
    /// generated one, under `romacs-term-mode-map') or the global map
    /// through it gives `romacs-term-send-key'. Then handle the key and return
    /// true. If the screen changed at the host, consume the key without sending:
    /// the command reader must not reinterpret it against the new screen.
    /// False leaves the key for the command loop. Lisp never runs here.
    pub fn terminal_passthrough_key(&mut self, event: &crate::CommandEvent) -> Result<bool, String> {
        if self.terminal_bindings.is_empty() { return Ok(false); }
        // A minibuffer or recursive edit reads its own keys, whichever
        // window is selected.
        for level in ["romacs--minibuf-level", "romacs--command-loop-level"] {
            let slot = self.slot(level);
            if self.variable_value(slot)?.integer_value().is_some_and(|n| n > 0) { return Ok(false); }
        }
        let window = self.selected_window_value()?;
        let w = self.window(window)?;
        if w.mini { return Ok(false); }
        let buffer = w.buffer;
        let Some(index) = self.terminal_bindings.iter().position(|b| b.buffer == buffer) else { return Ok(false) };
        let binding = &self.terminal_bindings[index];
        if binding.revision.is_none() || binding.away.contains(&window) { return Ok(false); }
        let (session, alternate) = (binding.session, binding.alternate);
        let value = |vm: &mut Self, name: &str| -> Result<Value, String> {
            let slot = vm.slot(name);
            let v = vm.value_in_buffer(slot, buffer)?;
            Ok(if v == Value::UNBOUND { Value::NIL } else { v })
        };
        for name in ["defining-kbd-macro", "executing-kbd-macro", "overriding-terminal-local-map", "overriding-local-map",
                     "keyboard-translate-table"] {
            if value(self, name)? != Value::NIL { return Ok(false); }
        }
        // A translation of the key, or one it begins, is the reader's
        // (`input-decode-map', `key-translation-map').
        if let Some(Ok(key)) = event.key_value(self) {
            for name in ["input-decode-map", "key-translation-map"] {
                let map = value(self, name)?;
                let Some(map) = self.resolve_keymap(map) else { continue };
                if self.lookup_one_event(map, key, false, true).map_or(true, |b| b != Value::NIL) { return Ok(false); }
            }
        }
        // GNU's `input-method-function' is `list' when no input method is on.
        let method = value(self, "input-method-function")?;
        if method != Value::NIL && method != self.intern("list") { return Ok(false); }
        // Global command hooks are skipped: the key's effect is in the pty,
        // not the buffer (VM2-TERM-KEYS).  A buffer-local hook other than
        // romacs-term's own (and the local `t') is a package watching this
        // buffer's keys, so they go through the loop.
        let ours = self.intern("romacs-term--track");
        for hook in ["pre-command-hook", "post-command-hook"] {
            let slot = self.slot(hook);
            let local = value(self, hook)?;
            if local == self.var(slot) { continue; }
            let mut tail = local;
            for _ in 0..64 {
                let Ok((head, rest)) = self.cons_pair(tail) else { break };
                if head != ours && head != Value::TRUE { return Ok(false); }
                tail = rest;
            }
            if tail != Value::NIL && self.cons_pair(tail).is_err() { return Ok(false); }
        }
        let mode_map = value(self, "romacs-term-mode-map")?;
        let index_of = buffer.index(0)? - 1;
        if *self.local_keymap(index_of) != mode_map || mode_map == Value::NIL { return Ok(false); }
        let Some(event) = event.key_value(self) else { return Ok(false) };
        let event = event?;
        let send = self.intern("romacs-term-send-key");
        // A keymap or local-map property at point comes first: the
        // character's (`get-char-property'), or the one an insertion there
        // would inherit (`get-pos-property'), as keymap.c get_local_map
        // finds them (`Vm::current_active_maps').
        // The reader widens before it looks: a
        // narrowed buffer goes through the loop.
        let point = match self.object(buffer)? {
            crate::data::Object::Buffer(text) if text.accessible() == (crate::coordinates::ByteOffset(0)..crate::coordinates::ByteOffset(text.len_bytes())) =>
                text.char_of_byte(text.point)?.0 as i64 + 1,
            _ => return Ok(false),
        };
        for property in ["keymap", "local-map"] {
            let property = self.intern(property);
            let at = Value::integer(point)?;
            if self.get_char_property_values(at, property, buffer)? != Value::NIL { return Ok(false); }
            if self.get_pos_property_values(at, property, buffer).map_err(|_| "keymap property")? != Value::NIL { return Ok(false); }
        }
        // The route's map, then the global map, as the command loop's lookup:
        // `romacs-term-send-key' directly, or a global command the route
        // remaps to it (`self-insert-command' for non-ASCII characters).
        let route = value(self, if alternate { "romacs-term--alternate" } else { "romacs-term--passthrough" })?;
        let global = self.var(self.names["#:vm2-global-keymap"]);
        // Events with default bindings, as the reader's `key-binding'; remaps
        // without, as `command-remapping'.
        let lookup = |vm: &mut Self, map: Value, key: Value, remap: bool| vm.lookup_one_event(map, key, remap, !remap).ok();
        let Some(direct) = lookup(self, route, event, false) else { return Ok(false) };
        let remapped = if direct == send { None } else if direct != Value::NIL { return Ok(false) } else {
            let Some(command) = lookup(self, global, event, false) else { return Ok(false) };
            if command.tag() != 7 || lookup(self, route, command, true) != Some(send) { return Ok(false); }
            Some(command)
        };
        let generation = (self.keymap_generation(), alternate);
        let binding = &self.terminal_bindings[index];
        if binding.unremapped != Some(generation) || binding.unremapped_maps != [route, global] {
            for map in [route, global] {
                if lookup(self, map, send, true) != Some(Value::NIL) { return Ok(false); }
            }
            self.terminal_bindings[index].unremapped = Some(generation);
            self.terminal_bindings[index].unremapped_maps = vec![route, global];
        }
        // Emulation and minor-mode maps that are on and bind the key or remap
        // a command the lookup went through come first: the loop decides.
        let mut alists = vec![];
        let mut tail = value(self, "emulation-mode-map-alists")?;
        for _ in 0..64 {
            let Ok((head, rest)) = self.cons_pair(tail) else { break };
            alists.push(if head.tag() == 7 { let v = self.value_in_buffer(head.index(7)? - 1, buffer)?; if v == Value::UNBOUND { Value::NIL } else { v } } else { head });
            tail = rest;
        }
        alists.push(value(self, "minor-mode-overriding-map-alist")?);
        alists.push(value(self, "minor-mode-map-alist")?);
        for alist in alists {
            let mut tail = alist;
            for _ in 0..4096 {
                let Ok((entry, rest)) = self.cons_pair(tail) else { break };
                tail = rest;
                let Ok((variable, map)) = self.cons_pair(entry) else { continue };
                if variable.tag() != 7 { continue; }
                let on = self.value_in_buffer(variable.index(7)? - 1, buffer)?;
                if on == Value::NIL || on == Value::UNBOUND { continue; }
                let Some(map) = self.resolve_keymap(map) else { continue };
                for (key, remap) in [(Some(event), false), (Some(send), true), (remapped, true)] {
                    let Some(key) = key else { continue };
                    if lookup(self, map, key, remap) != Some(Value::NIL) { return Ok(false); }
                }
            }
        }
        let state = self.terminal_input_state(session)?;
        if !state.running { return Ok(false); }
        let bytes = if let Some(code) = event.integer_value() {
            let Some(key) = crate::terminal_keys::character_event(code) else { return Ok(false) };
            crate::terminal_keys::encode(key, state.application_cursor)
        } else {
            let name = &self.symbol_names[event.index(7)? - 1];
            crate::terminal_keys::encode(crate::terminal_keys::symbol_event(name), state.application_cursor)
        };
        let Ok(bytes) = bytes else { return Ok(false) };
        if bytes.is_empty() { return Ok(false); }
        if state.alternate_screen == alternate {
            self.terminal_send_on_screen(session, alternate, &bytes)?;
        }
        Ok(true)
    }

    /// Whether idle/background service work is needed, including hidden terminals.
    pub fn has_terminals(&self) -> bool { !self.terminal_bindings.is_empty() }
}

#[cfg(test)]
mod tests {
    use super::viewport_start;

    #[test]
    fn viewport_keeps_the_cursor_row_on_the_last_line() {
        let text = "old\nr0\nr1\nr2\nr3";
        let (screen, cursor) = (4, text.len());
        assert_eq!(viewport_start(text, screen, cursor, 5), screen, "a grid that fits shows from its first row");
        assert_eq!(viewport_start(text, screen, cursor, 4), screen);
        assert_eq!(&text[viewport_start(text, screen, cursor, 2)..], "r2\nr3");
        assert_eq!(&text[viewport_start(text, screen, cursor, 1)..], "r3");
    }

    #[test]
    fn base_colours_come_from_the_theme_s_sixteen() {
        use super::{TerminalColor, TerminalStyle};
        let default = romacs_layout_input::Face { decor: Default::default(), foreground: [200, 200, 200], background: [0, 0, 0], family: String::new(), pixel_size: 10.0, weight: 400, italic: false, width: 5 };
        let mut ansi = super::DEFAULT_ANSI;
        ansi[1] = [100, 50, 10];
        let style = |foreground| TerminalStyle { foreground, ..Default::default() }.face(&default, &ansi).foreground;
        assert_eq!(style(TerminalColor::Ansi(1)), [100, 50, 10]);
        assert_eq!(style(TerminalColor::DimAnsi(1)), [66, 33, 6], "a dim base colour is the theme's at 0.66");
        assert_eq!(style(TerminalColor::Ansi(2)), super::DEFAULT_ANSI[2]);
        assert_eq!(style(TerminalColor::Rgb([1, 2, 3])), [1, 2, 3], "a colour the session set stays literal");
    }
}

/// The bytes OLD, a terminal buffer's text, and NEW, the terminal's, share
/// at their start and at their end, each a run of whole characters. A
/// placeholder of OLD (PLACEHOLDERS, its offsets) is not the Unicode
/// character it borrows, which NEW may hold: what lies from the first to
/// past the last is never shared.
fn is_internal_boundary(bytes: &[u8], at: usize) -> bool {
    at == bytes.len() || (bytes[at] & 0xC0) != 0x80
}

fn shared_ends(old: &[u8], new: &str) -> (usize, usize) {
    let new_bytes = new.as_bytes();
    let mut prefix = old.iter().zip(new_bytes).take_while(|(a, b)| a == b).count();
    while !is_internal_boundary(old, prefix) || !new.is_char_boundary(prefix) { prefix -= 1; }
    let mut suffix = old[prefix..].iter().rev().zip(new_bytes[prefix..].iter().rev()).take_while(|(a, b)| a == b).count();
    while !is_internal_boundary(old, old.len() - suffix) || !new.is_char_boundary(new.len() - suffix) { suffix -= 1; }
    (prefix, suffix)
}
