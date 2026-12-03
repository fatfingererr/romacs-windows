//! G1a's single VM-owned frame/window. Only owned data leaves this module.
use crate::{coordinates::ByteOffset, data::Object, overlay_order::SortItem, properties::Key, *};
#[cfg(test)]
#[path = "display_tests.rs"]
mod tests;
#[path = "mode_line.rs"]
mod mode_line;
/// The status bar's last fitted band, kept for a click to read
/// (`Vm::status_bar_line`, `status_bar_target`).
#[derive(Clone)]
pub(crate) struct BarLine(mode_line::Band);
/// The pieces of the status bar's last line, and the key they were
/// expanded under less what only `%'-specs read (`BarKey::stable').
pub(crate) struct BarPieces(status_bar::BarKey, Vec<mode_line::Piece>);
#[path = "status_bar.rs"]
mod status_bar;
#[path = "mini_window.rs"]
mod mini_window;
pub(super) use mini_window::Segment;
#[path = "display_check.rs"]
mod display_check;
#[path = "shown_rows.rs"]
mod shown_rows;
#[path = "display_trigger.rs"]
mod display_trigger;
pub use display_trigger::{DisplayAcceptance, Staleness};
pub(crate) use mini_window::{buffer_of, shown_end};
use romacs_face::{
    Attribute, AttrsBuilder, Base, BoundedDatum, FaceDef, LispGraph, LiveView, NodeView,
    Slot as FaceSlot, Value as FaceValue,
};
use romacs_layout_input::{Answer, BandStretches, Question, Face, FaceHandle, FaceRun, StatusBarSnapshot, Stretch, StretchWidth, TextSlice, WindowSnapshot};

#[cfg(test)]
thread_local! {
    static BUSY_COLOR_RESOLUTIONS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// The faces a snapshot publishes: `default' first, then what has been
/// shown, realised from the lface vectors the first time something asks
/// (`Vm::named'). A handle means one face for the table's life, and a face
/// change drops the table: the work follows what shows, not what exists.
#[derive(romacs_snapshot::Snapshot)]
pub(super) struct FaceTable {
    // CELL(Plain)
    faces: std::cell::RefCell<Vec<Face>>,
    /// Each name asked for: its handle, or None for no such face.
    // CELL(Plain)
    index: std::cell::RefCell<std::collections::HashMap<String, Option<u32>>>,
    /// Each band's face asked for, then each name shown over it: its handle.
    // CELL(Plain)
    over: std::cell::RefCell<std::collections::HashMap<String, std::collections::HashMap<String, Option<u32>>>>,
    /// The faces merged for text, by content: windows share one index
    /// space, since a band's handle outlives the window text it came with.
    // CELL(Plain)
    merged: std::cell::RefCell<std::collections::HashMap<u64, Vec<u32>>>,
    /// The definitions and the buffer's `face-remapping-alist' its faces
    /// realize through (xfaces.c lookup_basic_face, get_lface_attributes).
    // CELL(Plain)
    view: std::cell::RefCell<LiveView>,
    /// Which table this is: a window's text is laid out again when its
    /// buffer's remapping makes it another.
    pub(crate) id: u64,
    /// The host row height of its default face (the row floor), once asked.
    // CELL(Plain)
    floor: std::cell::Cell<Option<(u64, u32)>>,
}
impl FaceTable {
    pub(crate) fn face(&self, handle: FaceHandle) -> Face {
        self.faces.borrow()[handle.0 as usize].clone()
    }
    pub(crate) fn faces_borrow(&self) -> std::cell::Ref<'_, [Face]> {
        std::cell::Ref::map(self.faces.borrow(), Vec::as_slice)
    }
    pub(crate) fn len(&self) -> usize {
        self.faces.borrow().len()
    }
    /// FACE's handle, made once for equal faces.
    fn add(&self, face: Face) -> FaceHandle {
        use std::hash::{Hash, Hasher};
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        (face.foreground, face.background, &face.family, face.pixel_size.to_bits(), face.weight, face.italic, face.width, face.decor).hash(&mut hasher);
        let mut merged = self.merged.borrow_mut();
        let bucket = merged.entry(hasher.finish()).or_default();
        let mut faces = self.faces.borrow_mut();
        if let Some(&known) = bucket.iter().find(|&&i| faces[i as usize] == face) { return FaceHandle(known); }
        faces.push(face);
        bucket.push(faces.len() as u32 - 1);
        FaceHandle(faces.len() as u32 - 1)
    }
}

/// A face table's id as the caches and the display code using the table
/// hold it, counted: `DisplayState` keeps the table while anything holds
/// its id, so a table a face change let go stays the same table for the
/// code still using it (a publication's Lisp, a nested frame). Only the id
/// is shared, never the table, which `DisplayState` alone owns.
#[derive(Clone, Debug, romacs_snapshot::Snapshot)]
pub(crate) struct TableRef {
    id: std::sync::Arc<u64>,
}
impl TableRef {
    pub(crate) fn id(&self) -> u64 {
        *self.id
    }
    /// Whether anything but `DisplayState`'s own ref holds the table.
    fn held(&self) -> bool {
        std::sync::Arc::strong_count(&self.id) > 1
    }
}

/// More faces than a screen shows in a long while: a table past this is
/// dropped, so one that outlives many distinct merged faces stays small
/// (`Vm::table_serves').
const FACE_TABLE_LIMIT: usize = 4096;

/// A window's faces: its table's, given with each use, with the window's
/// own `default' where a terminal gives it one.
#[derive(Clone, romacs_snapshot::Snapshot)]
pub(crate) struct WindowFaces {
    default: Face,
}
impl WindowFaces {
    fn new(table: &FaceTable) -> WindowFaces {
        WindowFaces { default: table.face(FaceHandle(0)) }
    }
    fn get(&self, table: &FaceTable, handle: FaceHandle) -> Face {
        if handle.0 == 0 { self.default.clone() } else { table.face(handle) }
    }
    /// The list a snapshot carries.
    fn published(&self, table: &FaceTable) -> Vec<Face> {
        let mut faces = table.faces.borrow().clone();
        faces[0] = self.default.clone();
        faces
    }
}


/// What laying a window out from its start established, in its buffer's
/// bytes: where its last displayed row ends, where its fully visible rows
/// end (MAX: through the end of its text), its text area's height, and
/// where point showed, at the byte it was then, when a row held it.
#[derive(Clone, Copy, Debug, PartialEq, romacs_snapshot::Snapshot)]
pub(crate) struct Laid {
    pub end: usize,
    pub visible_end: usize,
    pub body_height: f32,
    pub point: Option<(usize, romacs_layout_input::PointPlace)>,
}

/// A window's text as a snapshot publishes it (`Vm::window_text`): byte
/// offsets are into TEXT, which starts at buffer byte BASE.
pub(crate) struct ShownText {
    pub(crate) text: TextSlice,
    start_byte: usize,
    pub(crate) point_byte: usize,
    faces: WindowFaces,
    base: usize,
    /// Buffer byte range published into TEXT (including leading/trailing invisible text).
    pub(crate) range: std::ops::Range<usize>,
    /// TEXT reaches the end of the accessible text, not only the last row
    /// the window can show.
    pub(crate) at_zv: bool,
    table: TableRef,
    /// The merged face rows FACES gained, by `face' value.
    merged: std::collections::HashMap<u64, FaceHandle>,
    /// Where TEXT is the display elements of the buffer (`display'
    /// strings and spaces, overlay strings, invisible text left out), not
    /// its characters: which buffer bytes its bytes show, and its stretches.
    /// BASE is then 0 and the segments hold buffer bytes.
    segments: Option<Vec<mini_window::Segment>>,
    stretches: Vec<romacs_layout_input::Stretch>,
    /// The characters shown as images, in byte order.
    images: Vec<romacs_layout_input::InlineImage>,
    wrap_flips: Vec<u32>,
    line_numbers: Option<romacs_layout_input::LineNumbers>,
    /// Which of its kept walk's marks TEXT's elements are, when one is kept
    /// (`shown_rows::Walk::published`).
    marks: Option<shown_rows::Published>,
}

/// The labels LABELS gives the lines starting at STARTS, (display byte,
/// buffer byte) in TEXT, whose accessible part starts at BEGV; none for
/// the empty line at the end of a text of LEN bytes reaching ZV.
fn line_numbers(vm: &Vm, table: &FaceTable, text: &crate::text::TextBody, begv: usize, labels: &crate::prim::LineLabels, starts: Vec<(usize, usize)>, len: usize, at_zv: bool)
    -> romacs_layout_input::LineNumbers {
    let face = vm.named(table, "line-number").unwrap_or(FaceHandle(0));
    let current = vm.named(table, "line-number-current-line").unwrap_or(face);
    let line_of = |byte| text.line_of_byte(crate::coordinates::ByteOffset(byte)).unwrap_or(0) as i64;
    let first = line_of(begv);
    let mut out = vec![];
    for (display, buffer) in starts {
        if display == len && at_zv { break; }
        let line = line_of(buffer) - first;
        out.push((display, labels.label(line), line == labels.point_line));
    }
    romacs_layout_input::LineNumbers { columns: (labels.width + 2) as u32, face, current, labels: out }
}

/// What a window's display elements read for their faces: its buffer,
/// the overlays there with a `face' that apply to it, in increasing
/// priority, and the buffer face's layers and realized face from byte
/// RUN.0 to RUN.1; with the faces realized for them.
struct ElementFaces {
    buffer: Value,
    face: Value,
    /// The face overlays over the span, each with its sort item and range.
    overlays: Vec<(SortItem, usize, usize, Value)>,
    /// The text whose property runs bound RUN.
    end: usize,
    run: (usize, usize, FaceHandle, Vec<Value>),
    /// No `char-property-alias-alist' entry or `default-text-properties'
    /// can give text a face.
    plain: bool,
    /// The last element's position and byte.
    cursor: (i64, usize),
    merged: std::collections::HashMap<u64, FaceHandle>,
    layered: std::collections::HashMap<Vec<u64>, FaceHandle>,
    /// The end-of-line faces of layer lists (`Vm::extend_face').
    extended: std::collections::HashMap<Vec<u64>, Option<FaceHandle>>,
}

impl ElementFaces {
    /// The region over RANGE in FACE, as simple.el's region overlay
    /// (`redisplay--update-region-highlight'): priority (nil . 100), so it
    /// is merged among the overlays as GNU sorts them.
    fn add_region(&mut self, range: std::ops::Range<usize>, face: Value) {
        let item = SortItem { overlay: Value::NIL, start: range.start as u32, end: range.end as u32, priority: 0, secondary: 100, inserted: u64::MAX };
        self.overlays.push((item, range.start, range.end, face));
    }

    /// The layers covering AT, ordered by priority, and the first byte
    /// at which an overlay can join or leave that set.
    fn layers_at(&self, at: usize) -> (Vec<Value>, usize) {
        let mut next = self.end.max(at + 1);
        let mut covering = Vec::new();
        for &(item, start, end, face) in &self.overlays {
            if at < start {
                next = next.min(start);
            } else if at < end {
                next = next.min(end);
                covering.push((item, face));
            }
        }
        let layers = crate::overlay_order::sort_overlays(covering, |o| o.0).into_iter().rev()
            .map(|(_, face)| face).filter(|&face| face != Value::NIL).collect();
        (layers, next)
    }

    /// For WINDOW's BUFFER over the bytes SPAN.
    fn new(vm: &mut Vm, window: Value, buffer: Value, span: std::ops::Range<usize>) -> Result<Self> {
        let face = vm.known_symbol(crate::known::Known::Face);
        let end = span.end;
        let mut covering = vec![];
        if span.start < span.end {
            vm.visit_overlays_in(buffer, ByteOffset(span.start)..ByteOffset(span.end), |overlay, range| covering.push((overlay, range)))?;
        }
        let mut overlays = vec![];
        for (overlay, range) in covering {
            // A face-less overlay still ranks the others (the comparator is
            // not transitive); merging skips its nil face.
            let value = vm.overlay_get(overlay, face)?;
            if range.start < range.end && vm.overlay_applies_to(overlay, window) {
                overlays.push((vm.overlay_sort_item(overlay)?, range.start.0, range.end.0, value));
            }
        }
        let aliases = vm.list_values(vm.annotation_variable("char-property-alias-alist"))?;
        let plain = vm.annotation_variable("default-text-properties") == Value::NIL
            && !aliases.into_iter().any(|entry| vm.cons_pair(entry).is_ok_and(|(key, _)| key == face));
        Ok(ElementFaces { buffer, face, overlays, end,
            run: (0, 0, FaceHandle(0), vec![]), plain, cursor: (0, 0), merged: Default::default(), layered: Default::default(), extended: Default::default() })
    }
}

impl ShownText {
    /// What `alone_snapshot` moved out of this text into SNAPSHOT, back.
    fn take_back(&mut self, snapshot: WindowSnapshot) {
        (self.text, self.stretches, self.images, self.wrap_flips) = (snapshot.text, snapshot.stretches, snapshot.images, snapshot.wrap_flips);
    }
    /// The buffer byte TEXT's byte DISPLAY shows.
    pub(crate) fn buffer_byte(&self, display: usize) -> usize {
        self.segments.as_deref().map_or(self.base + display, |s| shown_byte(s, display))
    }
    /// If display byte DISPLAY lies inside a string segment at BUFFER whose
    /// rendered text is TEXT, its character offset within that string.
    pub(crate) fn string_offset(&self, display: usize, buffer: usize, text: &str) -> Option<usize> {
        let seg = self.segments.as_deref()?.iter()
            .find(|s| s.string && s.buffer == buffer && display >= s.display && display < s.display + s.len)?;
        (self.text.utf8.get(seg.display..seg.display + seg.len)? == text)
            .then(|| self.text.utf8[seg.display..display].chars().count())
    }
    /// Borrow this `ShownText` as a `SliceView`.
    pub(crate) fn view(&self) -> romacs_layout_input::SliceView<'_> {
        romacs_layout_input::SliceView::with_elements(&self.text, &self.stretches, &self.images, &self.wrap_flips)
    }
    pub(crate) fn start_byte(&self) -> usize { self.start_byte }
    pub(crate) fn line_numbers(&self) -> Option<&romacs_layout_input::LineNumbers> { self.line_numbers.as_ref() }
    pub(crate) fn published_faces(&self, vm: &Vm) -> Vec<Face> { self.faces.published(vm.face_table(&self.table)) }
    pub(crate) fn has_segments(&self) -> bool { self.segments.is_some() }
}

#[derive(romacs_snapshot::Snapshot)]
pub(super) struct DisplayState {
    /// What lies beneath the default face: its attributes are all absolute.
    base: Base,
    /// A face's function `:height' as its value over the default height when
    /// it was set (VM2-FACEFN1): realising a face runs no Lisp.
    pub(super) face_heights: std::collections::BTreeMap<String, i64>,
    /// Every face table, by id, with the ref that counts its holders: the
    /// caches below and display code in progress hold the others.
    /// A few at a time (the plain one, eight remapped, each terminal's and
    /// those held), so found by a scan of their refs.
    tables: Vec<(TableRef, FaceTable)>,
    /// Tables a cache let go while something still held them.
    retired: Vec<u64>,
    /// The faces shown so far, until a face changes.
    face_table: Option<TableRef>,
    /// Comment ink and glass background, cached until the theme faces change.
    #[snapshot(fresh)]
    busy_badge_colors: Option<[[u8; 3]; 2]>,
    /// Face tables realized through a buffer's `face-remapping-alist', the
    /// latest first: the face revision, the alist's value, the values of
    /// the window parameters its `:filtered' faces test, and the table.
    remapped: Vec<(u64, BoundedDatum, Vec<Option<romacs_face::Datum>>, TableRef)>,
    /// Each terminal's own table, by session: what its programs colour
    /// stays out of every other buffer's.
    terminal_tables: std::collections::HashMap<u64, TableRef>,
    /// The last face table's id.
    table_ids: u64,
    pub(super) font_selection_order: romacs_layout_input::FontSelectionState,
    pub(crate) font_alternatives: romacs_layout_input::FontAlternativeState,
    /// The alternative families' alist as last found naming
    /// FONT_ALTERNATIVES' families (`Vm::font_alternatives_moved'): its
    /// value, and each cons of its spines with the car and cdr it then
    /// held, as bits.
    alternative_cells: Option<(u64, Vec<(u64, u64, u64)>)>,
    pub(super) fontsets: crate::fontsets::Registry,
    /// Last publication **per window**, keyed by the window's stable id. One
    /// shared snapshot made every window compare against whichever window
    /// published last, so alternating between two windows bumped the version
    /// every time and repainted the whole frame for nothing.
    ///
    /// Pruned in `delete_window_value`: ids are monotonic and never reused, so
    /// an unpruned map would grow for the life of the VM once windows start
    /// churning.
    #[snapshot(fresh)]
    previous: std::collections::BTreeMap<u64, WindowSnapshot>,
    /// Per window id, what its last full snapshot read (`ShownKey`), for
    /// GNU's redisplay shortcuts (`Vm::reuse_shown`).
    #[snapshot(fresh)]
    shown: std::collections::BTreeMap<u64, Shown>,
    /// Per window id, the window laid out from its start under a key
    /// (`Vm::window_layout`): by its last paint, or since by redisplay or a
    /// motion, painted or not. A face change misses by the key's face
    /// revision; dropped when the window publishes again, as what its bands
    /// then paint may change the layout under the same key.
    #[snapshot(fresh)]
    laid: std::collections::BTreeMap<u64, (ShownKey, Laid)>,
    /// The window being redisplayed in full, and the rows its text was
    /// converted in so far, by id, under what the conversion read
    /// (`shown_rows`): its next question reads them again. Empty outside.
    converting: Option<u64>,
    #[snapshot(fresh)]
    walks: std::collections::BTreeMap<u64, shown_rows::Walk>,
    /// `shown' when a frame last skipped the hooks (`Vm::defer_parse'), until
    /// the hooks run: they are told what changed since they last ran.
    #[snapshot(fresh)]
    hooked: Option<std::collections::BTreeMap<u64, Shown>>,
    /// The last overlay revision given (`Vm::overlay_changed`): overlays
    /// are display state no buffer modification tick counts, and each
    /// buffer's windows read its own revision.
    pub(super) overlays: u64,
    /// Per window id, how its last publication's display text maps to
    /// buffer text, when overlay strings were spliced in.
    #[snapshot(fresh)]
    segments: std::collections::BTreeMap<u64, Vec<mini_window::Segment>>,
    /// Per window id, the buffer byte its last publication's text starts at.
    #[snapshot(fresh)]
    bases: std::collections::BTreeMap<u64, usize>,
    /// Advances when what fonts faces realize may change.
    pub(crate) face_revision: u64,
    /// The status bar's row height for its faces, for a face revision.
    pub(super) bar_fit: Option<(u64, Vec<Face>, u32)>,
    /// The status bar's last line as fitted (`Vm::status_bar_target'):
    /// its characters, and its window's id.
    bar_line: Option<(usize, u64)>,
    /// The bar's last expansion and what it depended on (`Vm::bar_key').
    pub(super) bar_cache: Option<(status_bar::BarKey, StatusBarSnapshot)>,
    /// Advanced by `force-mode-line-update' and `set-buffer-modified-p':
    /// GNU's `update_mode_lines'; the bar's segment cache is dropped.
    pub(crate) mode_line_epoch: u64,
    /// The slots of `DISPLAY_VARIABLES` and the `special_changes` they
    /// were resolved under (`Vm::display_variable_slots`).
    variable_slots: Option<(u64, [usize; DISPLAY_VARIABLES.len()])>,
    /// Advances when a frame parameter is stored: what a frame's pane
    /// chrome, a layer's look and a child frame's place read
    /// (`Vm::display_stale').
    pub(crate) frame_revision: u64,
    /// Advances at each explicit invalidation (`DisplayState::invalidate'):
    /// `force-window-update', realized faces freed, a frame made, deleted,
    /// shown, hidden or restacked. Unlike `version', which every buffer's
    /// edit and every publication moves, a quiet timer leaves it.
    pub(crate) invalidations: u64,
    pub version: u64,
    /// Whether a host has applied a layout: batch never does (VM2-POSVIS1).
    pub(super) hosted: bool,
    pub(super) width: u32,
    pub(super) height: u32,
    building_band: bool,
    // CELL(Plain)
    diagnostics: std::cell::RefCell<Vec<String>>,
    /// Every evaluator entry a mode-line expansion made (`Vm::mode_line_evals').
    pub(super) mode_line_evals: u64,
    /// The in-place writes to strings' characters and properties: every
    /// `aset', fill and clear of one, and every property change.
    pub(crate) string_writes: u64,
    /// The mutable values the window's conversion read (`Vm::note_read'):
    /// display specifications, glyph vectors and face lists, which nothing
    /// in a window's key moves when Lisp changes one in place.
    pub(crate) read: Vec<Value>,
    /// It read what no copy compares: a form's or a variable's value.
    pub(crate) read_unknown: bool,
    /// The redisplay trigger's lists, kept empty between checks so a
    /// check allocates nothing (`Vm::display_stale`).
    #[snapshot(fresh)]
    trigger: display_trigger::TriggerLists,
    /// It read a string's characters and properties (`Vm::note_string').
    pub(crate) read_strings: bool,
    /// What redisplay did, counted (`romacs--display-stats`).
    pub(super) stats: crate::display_stats::DisplayStats,
    /// Per window id, the causes the reuse check has told of it
    /// (`Vm::check_reuse`), a bit each.
    check_told: std::collections::BTreeMap<u64, u16>,
}

impl DisplayState {
    pub(super) fn turn_switch_blocked(&self) -> bool {
        self.stats.cycle_open() || self.converting.is_some() || self.building_band
    }
}

/// `Send`, as a `Vm` moving to another thread needs its display state to be.
const _: fn() = || { fn send<T: Send>() {} send::<DisplayState>(); };

/// A row a row question answers (`Vm::rows_of_span`): the buffer byte it
/// starts at, its height, and the first byte it shows.
pub(crate) type SpanRow = (usize, f32, usize);

/// What a row question lays out of a window (`Vm::lay_out_rows`).
#[derive(Clone, Copy, Debug)]
pub(crate) enum Span {
    /// What it paints: its text from its start, as tall as its text area,
    /// scrolled as it is, with the bands it paints now.
    Window,
    /// Its buffer's lines from byte FROM, a line start or the window's
    /// start inside one, through the end of byte TO's line, in a window as
    /// wide and tall enough for them all, with no bands.
    Lines(usize, usize),
    /// As `Lines`, but its text ends at byte TO, inside a line or not: a
    /// long line costs what the question reads of it. Its end's place is
    /// the window end's point, so that whether a truncated row was cut
    /// before the end shows.
    Upto(usize, usize),
}

/// What a Lisp question asks of a window's rows beside them
/// (`Vm::lay_out_asking`): the cursor placed at buffer byte AT, point
/// staying where it is for all else; the byte at GOAL_X on that row
/// (`romacs_layout_input::Question`); the rows WIDTH wide, and no more of
/// them than fit in HEIGHT.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Ask { pub at: Option<usize>, pub goal: Option<romacs_layout_input::Goal>, pub width: Option<u32>, pub height: Option<u32> }

impl DisplayState {
    /// A face changed: what faces realize may differ.
    pub(super) fn faces_changed(&mut self) {
        self.busy_badge_colors = None;
        let caches: Vec<TableRef> = self.face_table.take().into_iter()
            .chain(self.remapped.drain(..).map(|(.., table)| table))
            .chain(self.terminal_tables.drain().map(|(_, table)| table))
            .collect();
        for table in caches {
            self.release(table);
        }
        self.face_revision += 1;
    }
    /// The table TABLE names: kept while TABLE lives.
    pub(super) fn table(&self, table: &TableRef) -> &FaceTable {
        match self.tables.iter().find(|(own, _)| std::sync::Arc::ptr_eq(&own.id, &table.id)) {
            Some((_, found)) => found,
            None => unreachable!("a face table stays while its ref lives (`release`, `reap`)"),
        }
    }
    /// TABLE, a new one, owned from now on; retired tables no one holds go.
    fn adopt(&mut self, table: FaceTable) -> TableRef {
        self.reap();
        let held = TableRef { id: std::sync::Arc::new(table.id) };
        self.tables.push((held.clone(), table));
        held
    }
    /// A cache lets TABLE go: the table goes too unless something else
    /// holds it, and then once nothing does (`reap`).
    fn release(&mut self, table: TableRef) {
        let id = table.id();
        drop(table);
        self.retired.push(id);
        self.reap();
    }
    /// Drop the retired tables nothing holds any longer.
    fn reap(&mut self) {
        let tables = &mut self.tables;
        self.retired.retain(|id| {
            let held = tables.iter().any(|(own, _)| own.id() == *id && own.held());
            if !held { tables.retain(|(own, _)| own.id() != *id); }
            held
        });
    }
    pub(super) fn set_font_alternative_families(&mut self, names: Vec<Vec<String>>) {
        self.font_alternatives.set_family_alist(names);
        self.face_revision += 1;
        self.previous.clear();
        self.invalidate();
    }
    /// free_all_realized_faces: republish every window with fresh faces.
    pub(super) fn free_realized_faces(&mut self) {
        self.previous.clear();
        self.invalidate();
    }
    pub(super) fn set_font_selection_order(&mut self, order: [romacs_layout_input::FontSelectionAttribute; 4]) {
        if self.font_selection_order.set_order(order) {
            self.face_revision += 1;
            self.previous.clear();
            self.invalidate();
        }
    }
    /// What the frame shows may have changed in a way no window's record
    /// holds: the display version moves, and the redisplay trigger's
    /// count of invalidations (`Vm::display_stale').
    pub(super) fn invalidate(&mut self) {
        self.version = self.version.wrapping_add(1);
        self.invalidations += 1;
    }
    /// Whether no window's layout is recorded: an image holds none, as
    /// what a layout found is this process's (`world_quiescent`).
    pub(crate) fn laid_empty(&self) -> bool {
        self.laid.is_empty() && self.walks.is_empty()
    }
    /// A layout record of no window: what an image must refuse.
    #[cfg(test)]
    pub(crate) fn record_laid_for_test(&mut self) {
        let key = ShownKey { collections: 0, overlays: 0, hosted: false, buffer: Value::NIL, shows: 0, selected_id: 0, selected: Value::NIL,
            modiff: 0, accessible: (0, 0), start: 0, mark: Value::NIL, native_region: false, terminal: None, geometry: (0, 0, 0, 0, 0), min_hscroll: 0,
            suspended: false, chrome: ([0; 2], [0; 2], false, false), root: (0, 0), metrics: (0, 0), faces: 0, table: 0,
            variables: [Value::NIL; DISPLAY_VARIABLES.len()], tables: TableEdits::default(), header: Value::NIL };
        self.laid.insert(0, (key, Laid { end: 0, visible_end: 0, body_height: 0.0, point: None }));
    }
    /// Republish window ID in full next time (force-window-update).
    pub(super) fn repaint_window(&mut self, id: u64) {
        self.previous.remove(&id);
        self.invalidate();
    }
    /// The id of the window whose line holds the status bar's shown
    /// character COLUMN; none past its line.
    pub(super) fn bar_target(&self, column: usize) -> Option<u64> {
        self.bar_line.filter(|(chars, _)| column < *chars).map(|(_, id)| id)
    }
    /// Forget the status bar's click map and its last expansion: a display
    /// detached or replaced shows neither (`Vm::set_display_host`).
    pub(crate) fn forget_status_bar(&mut self) {
        self.bar_line = None;
        self.bar_cache = None;
    }
    /// Forget a deleted window's last publication. Ids are monotonic and never
    /// reused, so without this the map grows for the life of the VM.
    pub(super) fn forget_window(&mut self, id: u64) {
        self.previous.remove(&id);
        self.shown.remove(&id);
        self.laid.remove(&id);
        self.walks.remove(&id);
        self.segments.remove(&id);
        self.bases.remove(&id);
        self.check_told.remove(&id);
    }
    /// How window ID's last publication maps display bytes to buffer bytes.
    pub(super) fn segments(&self, id: u64) -> Option<&[mini_window::Segment]> {
        self.segments.get(&id).map(Vec::as_slice)
    }
    /// The buffer byte window ID's last publication starts at.
    pub(super) fn base(&self, id: u64) -> usize {
        self.bases.get(&id).copied().unwrap_or(0)
    }
    /// The byte window ID's last published text shows buffer byte BYTE at,
    /// or None where that text does not show it.
    pub(super) fn published_byte(&self, id: u64, byte: usize) -> Option<usize> {
        match self.segments(id) {
            None => byte.checked_sub(self.base(id)),
            // Half open, as the echo area maps its text: a byte at a
            // string's position is the text after the string.
            Some(segments) => segments.iter().find(|s| !s.string && s.buffer <= byte && byte < s.buffer + s.len)
                .map(|s| s.display + (byte - s.buffer)),
        }
    }
    /// Window END.id's last publication was painted as END reports, ending
    /// at buffer byte BYTE.
    pub(super) fn painted_rows(&mut self, end: &romacs_layout_input::WindowEnd, byte: usize) {
        let base = self.base(end.id);
        let segments = self.segments.get(&end.id).cloned();
        if let Some(shown) = self.shown.get(&end.id) && !shown.mini {
            self.laid.insert(end.id, (shown.key.clone(), laid(end, byte, base, shown.len, shown.at_zv, segments.as_deref())));
        }
    }
    /// What lies beneath the default face before any frame sets it: every
    /// attribute absolute.
    fn initial_base() -> Base {
        let mut attrs = AttrsBuilder::default();
        for a in Attribute::ALL {
            let v = match a {
                Attribute::Family => FaceValue::Str("Liberation Mono".into()),
                Attribute::Foundry => FaceValue::Str("unspecified".into()),
                Attribute::Foreground | Attribute::DistantForeground => {
                    FaceValue::Str("#ffffff".into())
                }
                Attribute::Background => FaceValue::Str("#000000".into()),
                Attribute::Height => FaceValue::Height(romacs_face::Height::Absolute(150)),
                Attribute::Width | Attribute::Weight | Attribute::Slant => {
                    FaceValue::Symbol("normal".into())
                }
                _ => FaceValue::Bool(false),
            };
            attrs.set(a, FaceSlot::Set(v));
        }
        Base::new(attrs.build()).expect("absolute frame base")
    }
    pub fn new() -> Self {
        Self {
            font_selection_order: romacs_layout_input::FontSelectionState::default(),
            font_alternatives: romacs_layout_input::FontAlternativeState::default(),
            alternative_cells: None,
            base: Self::initial_base(),
            face_heights: Default::default(),
            fontsets: Default::default(),
            tables: Default::default(),
            retired: vec![],
            face_table: None,
            busy_badge_colors: None,
            remapped: vec![],
            terminal_tables: Default::default(),
            table_ids: 0,
            previous: std::collections::BTreeMap::new(),
            shown: std::collections::BTreeMap::new(),
            laid: std::collections::BTreeMap::new(),
            converting: None,
            walks: std::collections::BTreeMap::new(),
            hooked: None,
            overlays: 0,
            segments: std::collections::BTreeMap::new(),
            bases: std::collections::BTreeMap::new(),
            face_revision: 0,
            bar_fit: None,
            bar_line: None,
            bar_cache: None,
            mode_line_epoch: 0,
            frame_revision: 0,
            invalidations: 0,
            variable_slots: None,
            version: 0,
            hosted: false,
            width: 0,
            height: 0,
            building_band: false,
            diagnostics: Default::default(),
            mode_line_evals: 0,
            string_writes: 0,
            read: vec![],
            read_unknown: false,
            trigger: Default::default(),
            read_strings: false,
            stats: crate::display_stats::DisplayStats::default(),
            check_told: std::collections::BTreeMap::new(),
        }
    }
}
/// Whether every byte of CHUNK shows as itself: printable ASCII, a
/// newline or a TAB. Branch-free, so that it vectorizes.
#[expect(clippy::needless_bitwise_bool, reason = "a lazy `||` branches per byte and keeps the scan from vectorizing")]
fn plain_bytes(chunk: &[u8]) -> bool {
    !chunk.iter().fold(false, |odd, &c| odd | ((c < 0x20) & (c != b'\n') & (c != b'\t')) | (c >= 0x7f))
}
/// The buffer-local variables a window's text, faces, start or mode line
/// read, besides its buffer's text and the window itself.
const DISPLAY_VARIABLES: [&str; 40] = [
    "mode-line-format", "header-line-format", "truncate-lines", "word-wrap", "tab-width",
    // HOST(delayed-variable): the window record's display variables, read through variable_value,
    // which checks the fence
    "truncate-partial-width-windows", "mark-active", "transient-mark-mode", "line-spacing",
    "buffer-invisibility-spec", "selective-display", "scroll-margin", "face-remapping-alist",
    "cursor-type", "show-trailing-whitespace", "buffer-display-table", "fontification-functions",
    "display-line-numbers", "display-line-numbers-width", "display-line-numbers-current-absolute",
    "fringe-indicator-alist", "indicate-empty-lines", "indicate-buffer-boundaries", "auto-hscroll-mode",
    "hscroll-margin", "maximum-scroll-margin",
    // Where underlines go (`buffer_underline_rules').
    "underline-minimum-offset", "x-underline-at-descent-line", "x-use-underline-position-properties",
    // What the iterator shows a character as (`Look`) and what text reads its
    // properties by. The prefixes rows start with are watched by frame.el
    // (`set-buffer-redisplay'), which republishes the windows showing a
    // buffer whose own value changed, and every window for a default one.
    "ctl-arrow", "nobreak-char-display", "nobreak-char-ascii-display", "display-raw-bytes-as-hex",
    "unibyte-display-via-language-environment", "word-wrap-by-category", "char-property-alias-alist", "default-text-properties",
    "standard-display-table", "glyphless-char-display", "char-width-table",
];
/// NAME's index in `DISPLAY_VARIABLES`.
const fn display_variable(name: &str) -> usize {
    let mut i = 0;
    while i < DISPLAY_VARIABLES.len() {
        let (a, b) = (DISPLAY_VARIABLES[i].as_bytes(), name.as_bytes());
        let mut same = a.len() == b.len();
        let mut k = 0;
        while same && k < a.len() { same = a[k] == b[k]; k += 1; }
        if same { return i; }
        i += 1;
    }
    panic!("no such display variable")
}
/// The display variables whose lists rows read, changed in place as their
/// values are (`remove-from-invisibility-spec' deletes from its list). The
/// remapping's table is keyed on its contents, and the cursor is read again
/// at each reuse.
const ROW_LISTS: [usize; 3] = [display_variable("buffer-invisibility-spec"), display_variable("char-property-alias-alist"), display_variable("default-text-properties")];
/// The display variables that name char tables rows read.
const ROW_TABLES: [usize; 4] = [display_variable("buffer-display-table"), display_variable("standard-display-table"), display_variable("glyphless-char-display"), display_variable("char-width-table")];
const MARK_ACTIVE: usize = 6;
const TRANSIENT_MARK_MODE: usize = 7;

/// What a window does about tree-sitter faces this frame
/// (`Vm::treesit_parse_pending`).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Plain {
    /// It fontifies.
    No,
    /// It keeps the faces it has: its parse is on a thread, or a small
    /// edit shows before its parse.
    Kept,
    /// Its buffer's first parse has not landed: it takes stopgap faces.
    First,
}

/// What fontifying a window's text ahead of its layout did
/// (`Vm::fontify_ahead`).
#[derive(Clone, Copy)]
enum Ahead {
    /// Nothing: the window fontifies after its layout.
    Not,
    /// The window's text from START to END is fontified, the window
    /// reading STATE after (`Vm::window_text_state`).
    Done { start: usize, end: usize, state: (u64, u64, Value) },
    /// Its Lisp deleted the window.
    Gone,
}

/// What a window's last full snapshot read, besides its point, its cursor
/// and its mode line's Lisp: while this is unchanged, so are the window's
/// text, faces and start (GNU redisplay's test that a window needs no
/// redrawing). A moving collection renames every Value in it, so a
/// collection counts as a change.
#[derive(Clone, PartialEq, romacs_snapshot::Snapshot)]
struct ShownKey {
    collections: u64,
    overlays: u64,
    hosted: bool,
    buffer: Value,
    /// `Window::shows' and the selected window's id: what stands for the
    /// Values above across a collection, which moves them.
    shows: u64,
    selected_id: u64,
    selected: Value,
    modiff: u64,
    /// The accessible region (GNU's clip_changed): narrowing edits nothing.
    accessible: (usize, usize),
    start: i64,
    mark: Value,
    /// Whether the native highlight draws the region (`native_region_asked'):
    /// a highlight function's answer changes it with no edit.
    native_region: bool,
    /// A terminal's session and output revision: its colors restyle the
    /// buffer's faces with no modification of its own.
    terminal: Option<(u64, Option<u64>)>,
    geometry: (u32, u32, u32, i64, u32),
    /// The least hscroll and whether an explicit scroll holds automatic
    /// hscrolling: under `auto-hscroll-mode' `current-line' they decide
    /// how far rows other than point's are scrolled.
    min_hscroll: i64,
    suspended: bool,
    /// The window's fringe and margin widths, whether the fringes are
    /// outside the margins, and whether its frame draws pane chrome, which
    /// paints the fringes in the window background: what its chrome places.
    chrome: ([u32; 2], [u32; 2], bool, bool),
    root: (u32, u32),
    metrics: (u32, u32),
    /// What fonts faces realize (`DisplayState::face_revision`).
    faces: u64,
    /// The face table the window's buffer shows in (its remapping's).
    table: u64,
    variables: [Value; DISPLAY_VARIABLES.len()],
    /// The char tables its variables name and their parents, and the edits
    /// of each: one is changed in place (`Vm::table_edits').
    tables: TableEdits,
    /// The header line format the window wants (window_wants_header_line):
    /// its parameter's or its buffer's, nil when it shows none.
    header: Value,
}

/// The fields of a window's `ShownKey` that cost a read each: the
/// redisplay trigger compares them before it builds the rest, which reads
/// every display variable, so a window showing other text is found stale
/// without them.
#[derive(Clone, Copy, PartialEq)]
struct KeyHead {
    collections: u64,
    overlays: u64,
    hosted: bool,
    buffer: Value,
    shows: u64,
    selected_id: u64,
    selected: Value,
    modiff: u64,
    accessible: (usize, usize),
    start: i64,
}

impl KeyHead {
    /// Whether KEY was built with this head.
    fn heads(&self, key: &ShownKey) -> bool {
        *self == KeyHead {
            collections: key.collections, overlays: key.overlays, hosted: key.hosted, buffer: key.buffer,
            shows: key.shows, selected_id: key.selected_id, selected: key.selected, modiff: key.modiff,
            accessible: key.accessible, start: key.start,
        }
    }
}

/// The most char tables a key holds the edits of: more read as changed.
const TABLE_EDITS: usize = 16;

/// A key's char tables' edits (`Vm::table_edits'), held inline: the
/// redisplay trigger builds a key at each check, and allocates nothing.
/// Keys with more tables than it holds are never equal, so such a window
/// is laid out again.
#[derive(Clone, Default, romacs_snapshot::Snapshot)]
struct TableEdits {
    len: usize,
    edits: [(u64, u64); TABLE_EDITS],
}

impl TableEdits {
    fn push(&mut self, edit: (u64, u64)) {
        if let Some(slot) = self.edits.get_mut(self.len) { *slot = edit; }
        self.len += 1;
    }
    /// The edits held, None past what it holds.
    fn held(&self) -> Option<&[(u64, u64)]> {
        self.edits.get(..self.len)
    }
}

impl PartialEq for TableEdits {
    fn eq(&self, other: &Self) -> bool {
        self.held().is_some_and(|edits| Some(edits) == other.held())
    }
}

impl ShownKey {
    /// OTHER shows what this showed (GNU's test that a window's current
    /// matrix is up to date: its buffer's text, overlays and narrowing,
    /// its start, size, scroll and faces), whatever Lisp ran between.
    fn same_size(&self, other: &Self) -> bool {
        self.geometry == other.geometry
    }
    /// OTHER shows the same buffer from the same start in the same size and
    /// scroll: its text, and so where it ends, may have changed.
    fn same_view(&self, other: &Self) -> bool {
        (self.shows, self.start, self.geometry) == (other.shows, other.start, other.geometry)
    }
    fn same_display(&self, other: &Self) -> bool {
        (self.shows, self.modiff, self.accessible, self.start, self.overlays, self.geometry, self.min_hscroll, self.suspended)
            == (other.shows, other.modiff, other.accessible, other.start, other.overlays, other.geometry, other.min_hscroll, other.suspended)
            && (self.chrome, self.root, self.metrics, self.faces) == (other.chrome, other.root, other.metrics, other.faces)
    }
}


#[derive(Clone, romacs_snapshot::Snapshot)]
struct Shown {
    view_generation: u64,
    text_revision: Option<u64>,
    key: ShownKey,
    point: i64,
    mini: bool,
    /// The published text's length, and whether it reaches ZV.
    len: usize,
    at_zv: bool,
    /// The face table its handles index: a remapping changes the table with
    /// no change of face.
    table: u64,
    /// The key the recorded end was laid out under when redisplay recorded
    /// it since the last paint (`record_end_laid'), else KEY's.
    ended: Option<ShownKey>,
    /// Where its elements show the buffer's positions, for point to move
    /// over without converting them again (`reuse_shown').
    elements: Option<shown_rows::Elements>,
    /// The lists and vectors its conversion read, as data
    /// (`read_as_published'); none where one could not be copied.
    read: Option<Vec<(Value, BoundedDatum)>>,
    /// The in-place writes to strings (`DisplayState::string_writes') when
    /// it showed one, before, after or in place of text.
    strings: Option<u64>,
    /// The image cache's removals (`ImageCache::removals') when it showed
    /// an image or its placeholder: a flushed image is decoded again.
    images: Option<u64>,
    /// The window's pane revisions and the picture revision the frame on
    /// screen names: one a submitted frame was built with, or one the
    /// render thread composed (`PaneRevisions`, `Vm::display_stale'). The
    /// pair is held, so a fresh view's pair is never taken for it.
    picture: Option<PanePicture>,
    /// The pair and the picture the last snapshot was built with: named
    /// once a submitted frame carries this window (`Vm::display_acceptance').
    built: Option<PanePicture>,
}

/// A window's pane revisions and a picture revision they held.
type PanePicture = (std::sync::Arc<romacs_display_protocol::pane_revisions::PaneRevisions>, u64);

/// WINDOW's pane revisions and the picture they now hold; None for a
/// window showing no stand-in.
fn pane_picture(window: &crate::window::Window) -> Option<PanePicture> {
    window.pane_revisions.as_ref().map(|revisions| (std::sync::Arc::clone(revisions), revisions.picture()))
}

/// A reused window's bands as painted (`Vm::fresh_bands'): their text,
/// stretches and faces, and the faces its table gained past its last
/// publication's list.
struct FreshBands {
    mode_line: Option<TextSlice>,
    header_line: Option<TextSlice>,
    band_stretches: BandStretches,
    mode_line_face: FaceHandle,
    header_line_face: FaceHandle,
    added: Vec<Face>,
}

impl FreshBands {
    /// SNAPSHOT, a reused window's last publication, painting these bands.
    fn apply(self, snapshot: &mut WindowSnapshot) {
        (snapshot.mode_line, snapshot.header_line, snapshot.band_stretches) = (self.mode_line, self.header_line, self.band_stretches);
        (snapshot.mode_line_face, snapshot.header_line_face) = (self.mode_line_face, self.header_line_face);
        snapshot.faces.extend(self.added);
    }
    /// Whether SHOWN, the window's last publication, already paints these
    /// bands: the same text, stretches and faces.
    fn shown_in(&self, shown: &WindowSnapshot) -> bool {
        self.added.is_empty()
            && (&self.mode_line, &self.header_line, &self.band_stretches, self.mode_line_face, self.header_line_face)
                == (&shown.mode_line, &shown.header_line, &shown.band_stretches, shown.mode_line_face, shown.header_line_face)
    }
}

/// The bands redisplay built for a window, before their faces.
#[derive(Default)]
struct Bands {
    mode_line: Option<mode_line::Band>,
    header_line: Option<mode_line::Band>,
}

/// A mode-line band as a text slice whose faces index TABLE, and the
/// stretches its runs of SPACES make (`Vm::band_spaces').
fn band_slice(vm: &Vm, table: &FaceTable, band: mode_line::Band, base: &str, spaces: &[(std::ops::Range<usize>, StretchWidth)]) -> (TextSlice, Vec<Stretch>) {
    let (utf8, runs, stretches) = shown_band(&band.text, band.runs, spaces);
    (TextSlice { extends: vec![],
        face_runs: runs.into_iter()
            .filter_map(|(bytes, face)| Some(FaceRun { bytes, face: vm.band_face(table, &face, base)? }))
            .collect(),
        utf8,
        raw: vec![],
    }, stretches)
}

/// A band's text as the display shows it, with its face runs moved to
/// match: a C0 control character or DEL as `^X` (`ctl-arrow'), a C1 one as
/// its octal escape, as GNU's display of a mode or header line shows them;
/// each run of SPACES, the characters a `(space ...)' display replaces, as
/// one placeholder space, the stretch at its byte. `format-mode-line'
/// keeps them; a subject with a control character in a header line is
/// drawn, never refused.
fn shown_band<T>(text: &str, runs: Vec<(std::ops::Range<usize>, T)>, spaces: &[(std::ops::Range<usize>, StretchWidth)])
                 -> (String, Vec<(std::ops::Range<usize>, T)>, Vec<Stretch>) {
    if spaces.is_empty() && !text.chars().any(char::is_control) {
        return (text.to_owned(), runs, vec![]);
    }
    // (old byte, new byte) at each character, then the end.
    let mut map = Vec::with_capacity(text.len() + 1);
    let mut shown = String::with_capacity(text.len() + 8);
    let mut stretches = vec![];
    let mut spaces = spaces.iter().peekable();
    for (at, c) in text.char_indices() {
        map.push((at, shown.len()));
        while spaces.peek().is_some_and(|(bytes, _)| bytes.end <= at) { spaces.next(); }
        if let Some((bytes, width)) = spaces.peek().filter(|(bytes, _)| bytes.contains(&at)) {
            if at == bytes.start {
                stretches.push(Stretch { byte: shown.len(), width: *width });
                shown.push(' ');
            }
            continue;
        }
        match c {
            '\u{0}'..='\u{1f}' | '\u{7f}' => { shown.push('^'); shown.push(char::from((c as u8) ^ 0x40)); }
            c if c.is_control() => shown.push_str(&format!("\\{:o}", c as u32)),
            c => shown.push(c),
        }
    }
    map.push((text.len(), shown.len()));
    let moved = |byte: usize| map[map.partition_point(|&(old, _)| old < byte)].1;
    let runs = runs.into_iter().map(|(bytes, face)| (moved(bytes.start)..moved(bytes.end), face)).collect();
    (shown, runs, stretches)
}

struct Graph<'a>(&'a Vm);
impl LispGraph for Graph<'_> {
    type Node = u64;
    fn view(&self, n: u64) -> NodeView<'_, u64> {
        let v = Value(n);
        if v == Value::NIL {
            return NodeView::Nil;
        }
        if v == Value::TRUE {
            return NodeView::T;
        }
        if let Some(i) = v.integer_value() {
            return NodeView::Int(i);
        }
        if let Some(s) = self.0.source_string_if(v) {
            return NodeView::Str(s);
        }
        if self.0.str_view(v).is_some() {
            return NodeView::Other("not-unicode-string");
        }
        if v.tag() == 7 {
            let i = v.payload() as usize;
            if i > 0
                && !self.0.generated_slots.contains_key(&(i - 1))
                && let Some(s) = self.0.symbol_names.get(i - 1)
            {
                return NodeView::Symbol(s);
            }
        }
        if let Ok((a, b)) = self.0.cons_pair(v) {
            return NodeView::Cons(a.0, b.0);
        }
        if let Some(Object::Float(f)) = self.0.object_if(v) {
            return NodeView::Float(*f);
        }
        NodeView::Other("unsupported face datum")
    }
}
/// The newlines in TEXT, at most LIMIT.
impl Vm {
    /// The text animations the display draws over the frame being frozen
    /// (romacs_display_protocol::text_animation): `romacs-animate--elements',
    /// which lisp/ui/romacs-animate.el keeps, a list of (KEY WINDOW BUFFER
    /// START COLS ROWS FPS MOVING KIND), each while WINDOW is live and shows
    /// BUFFER, keyed by KEY and WINDOW.  START is the buffer position (or
    /// marker) where the block's first row begins.  MOVING is t, nil (held
    /// where it is) or `still' (motion is off: its still frame).  KIND is
    /// (logo CELL-ASPECT EPOCH) or (working WORK EPOCH FACE BEATS).
    /// They travel with the frame, so each frame the display shows says
    /// which animations it has: none once the buffer is no longer shown.
    /// The block's row in WINDOW is counted here, from the window start
    /// this frame's redisplay chose: a command that scrolls (M->, C-v,
    /// recenter) moves the start after Lisp's hooks have run, so no Lisp
    /// can know it.  A block out of the window's rows holds its motion.
    pub fn text_animations(&mut self) -> Result<Vec<(u64, romacs_display_protocol::text_animation::TextAnimation)>> {
        use romacs_display_protocol::text_animation::{TextAnimation, TextAnimationKind};
        let slot = self.slot("romacs-animate--elements");
        let list = self.variable_value(slot).unwrap_or(Value::NIL);
        if list == Value::NIL || list == Value::UNBOUND { return Ok(vec![]); }
        let natural = |v: Value| v.integer_value().and_then(|n| u64::try_from(n).ok()).ok_or("natural number required");
        let still = self.intern("still");
        let mut animations = vec![];
        for entry in self.list_values(list)? {
            let fields = self.list_values(entry)?;
            let [key, window, buffer, start, cols, rows, fps, moving, kind] = fields[..] else { return Err("bad text animation entry".into()) };
            let shown = match self.object_if(window) {
                Some(Object::Window(w)) => w.buffer == buffer,
                _ => false,
            };
            if !shown { continue; }
            let rows = natural(rows)? as u32;
            // A marker of the caller's, read as this frame freezes: one
            // detached or in another buffer places nothing.
            let start = match start.integer_value() {
                Some(n) => n,
                None => {
                    if self.marker(start)?.buffer != buffer { continue; }
                    match self.marker_position_value(start)?.integer_value() { Some(n) => n, None => continue }
                }
            };
            let (top, in_view) = self.text_animation_row(window, start, rows)?;
            let kind = self.text_animation_kind(kind)?;
            // Keyed by animation and window: each window showing one has its
            // own motion.
            let window = self.window(window)?.id;
            // A working thread is placed by the host on the row its layout
            // lays START on: START as a byte of the text it published.
            let anchor = match kind {
                TextAnimationKind::Working { .. } => {
                    let byte = self.shown_text(buffer).ok().and_then(|b| {
                        let pos = (start.max(1) as usize - 1).min(b.len_chars());
                        b.byte_of_char(coordinates::CharOffset(pos)).ok().map(|o| o.0)
                    });
                    match byte.and_then(|byte| self.display_state.published_byte(window, byte)) { Some(a) => Some(a), None => continue }
                }
                _ => None,
            };
            animations.push(((natural(key)? << 32) | (window & 0xffff_ffff), TextAnimation {
                window, top, cols: natural(cols)? as u32, rows, anchor, rise: None,
                fps: natural(fps)? as u32, moving: (anchor.is_some() || in_view) && moving != Value::NIL && moving != still,
                still: moving == still, kind,
            }));
        }
        Ok(animations)
    }
    /// The kind of a text animation entry, KIND: (logo CELL-ASPECT EPOCH) or
    /// (working WORK EPOCH FACE BEATS), its faces read as this frame
    /// freezes, so a theme switch recolours it.
    fn text_animation_kind(&mut self, kind: Value) -> Result<romacs_display_protocol::text_animation::TextAnimationKind> {
        use romacs_display_protocol::text_animation::TextAnimationKind;
        let natural = |v: Value| v.integer_value().and_then(|n| u64::try_from(n).ok()).ok_or("natural number required");
        let logo = self.intern("logo");
        let working = self.intern("working");
        Ok(match self.list_values(kind)?[..] {
            [head, cell_aspect, epoch] if head == logo => {
                let cell_aspect = match (cell_aspect.integer_value(), self.object_if(cell_aspect)) {
                    (Some(n), _) => n as f64,
                    (None, Some(Object::Float(f))) => *f,
                    _ => return Err("number required".into()),
                };
                // Its colours are faces, so the landing follows the theme.
                let colours = romacs_display_protocol::text_animation::LogoColours {
                    mark: self.display_face("romacs-landing-mark")?.foreground,
                    word: self.display_face("romacs-landing-word")?.foreground,
                };
                TextAnimationKind::Logo { cell_aspect, epoch: natural(epoch)?, colours }
            }
            // (working WORK EPOCH FACE BEATS): lisp/ui/romacs-working.el's
            // thread, in FACE's foreground.
            [head, work, epoch, face, beats] if head == working => {
                use romacs_logo::working::Work;
                let work = match self.symbol_name_of(work).as_deref() {
                    Some("running") => Work::Running,
                    Some("waiting") => Work::Waiting,
                    Some("failed") => Work::Failed,
                    _ => Work::Idle,
                };
                let face = self.symbol_name_of(face).ok_or("face symbol required")?;
                TextAnimationKind::Working { work, beats: natural(beats)?, epoch: natural(epoch)?,
                                             colour: self.display_face(&face)?.foreground,
                                             bead: self.display_face("default")?.foreground }
            }
            _ => return Err("bad text animation kind".into()),
        })
    }
    /// The visual row of WINDOW where a block of ROWS lines starting at
    /// buffer position START begins, counted in lines from the window's
    /// start (negative above it), and whether any of its rows is in the
    /// window.  Counts at most the lines that decide that.
    fn text_animation_row(&mut self, window: Value, start: i64, rows: u32) -> Result<(i32, bool)> {
        let w = self.window(window)?;
        let (buffer, marker) = (w.buffer, w.start);
        let window_rows = w.height / self.window_state.line.max(1);
        let window_start = self.marker_position_value(marker)?.integer_value().unwrap_or(1);
        let Ok(b) = self.shown_text(buffer) else { return Err("buffer required".into()) };
        let byte = |pos: i64| -> Result<usize> {
            let pos = (pos.max(1) as usize - 1).min(b.len_chars());
            Ok(b.byte_of_char(coordinates::CharOffset(pos))?.0)
        };
        let (from, to) = (byte(start.min(window_start))?, byte(start.max(window_start))?);
        let limit = rows.max(window_rows) as usize;
        let lines = crate::window::newlines(b, from, to, limit) as i32;
        let top = if start <= window_start { -lines } else { lines };
        Ok((top, -top < rows as i32 && top < window_rows as i32))
    }
    /// The selected top-level frame at the start of a host redisplay.
    pub(crate) fn freeze_host_frame(&mut self) -> (std::time::Instant, Result<romacs_layout_input::FrameSnapshot>) {
        let native = self.ensure_windows().and_then(|()| self.top_geometry(self.selected_top_frame()));
        let (width, height) = native.map_or((0, 0), |native| (native.width, native.height));
        let started = crate::host::monotonic();
        self.redisplay_begin();
        // REENTRY(frame_snapshot, clean): the dimensions and snapshot are plain data.
        (started, self.frame_snapshot(width, height))
    }

    /// Freeze every live leaf and the inactive minibuffer of the selected
    /// frame's top-level frame, WIDTH by HEIGHT; no heap handles escape.
    pub fn frame_snapshot(&mut self, width: u32, height: u32) -> Result<romacs_layout_input::FrameSnapshot> {
        self.ensure_windows()?;
        let frame = self.frame(self.selected_top_frame())?.id;
        self.frame_snapshot_of(frame, width, height)
    }
    /// Freeze every live leaf and the inactive minibuffer of the top-level
    /// frame whose id is FRAME, WIDTH by HEIGHT. The frame is named by its
    /// id, and found again after each step that runs Lisp.
    pub(crate) fn frame_snapshot_of(&mut self, frame: u64, width: u32, height: u32) -> Result<romacs_layout_input::FrameSnapshot> {
        self.prepare_redisplay()?;
        let font_alternatives = self.font_alternative_state()?;
        let mut windows = self.frame_window_snapshots(frame, width, height)?;
        // The bar is laid out around once more when its row's height changed.
        let mut status_bar = self.status_bar_snapshot(frame)?;
        if self.refit_status_bar(self.frame_of_id(frame)?, status_bar.as_ref())? {
            windows = self.frame_window_snapshots(frame, width, height)?;
            status_bar = self.status_bar_snapshot(frame)?;
        }
        let status_bar = self.status_bar_shown(self.frame_of_id(frame)?, status_bar);
        let mut echo_plate = None;
        let children = self.child_frame_snapshots(frame, &mut echo_plate);
        // Child windows measured with their own sizes; the frame's stand.
        self.display_state.width = width;
        self.display_state.height = height;
        let background_alpha = self.frame_background_alpha(self.frame_of_id(frame)?)?;
        let tab_bar = self.tab_bar_snapshot(frame)?;
        let mut chrome = self.pane_chrome(self.frame_of_id(frame)?)?;
        let [caption, glass] = self.busy_badge_colors()?;
        chrome.busy_caption = Some(caption);
        chrome.busy_plate = echo_plate.or(Some((glass, chrome.style.layer_radius)));
        let no_font = self.no_font_display();
        Ok(romacs_layout_input::FrameSnapshot { font_selection: self.display_state.font_selection_order, font_alternatives, fontsets: self.fontset_state(), width, height, windows, background_alpha, children: children?, tab_bar, chrome, status_bar, no_font })
    }
    /// The Lisp a redisplay runs before it reads the windows, in
    /// redisplay_internal's order: prepare_menu_bars, then the window
    /// change functions. Each runs only when it has something to do.
    pub(crate) fn prepare_redisplay(&mut self) -> Result<()> {
        if self.redisplay_inhibited()? { return Ok(()); }
        if self.treesit_deferred.is_none() {
            self.run_pre_redisplay()?;
            self.display_state.hooked = None;
        }
        self.run_window_change_functions()
    }
    /// Top-level frame FRAME's pane chrome, from its `romacs-pane-radius',
    /// `romacs-pane-dim' and `romacs-pane-chrome' parameters
    /// (lisp/ui/romacs-chrome.el) and the `romacs-pane-focus' and
    /// `romacs-pane-border' faces' foregrounds: the window with the focus edge
    /// is the one the status bar shows (`status_bar_owner'), whether or
    /// not the frame shows one (VM2-PANE-CHROME).
    pub(crate) fn pane_chrome(&mut self, frame: Value) -> Result<romacs_layout_input::FrameChrome> {
        let radius = self.frame_parameter_of(frame, "romacs-pane-radius")?
            .and_then(|v| v.integer_value()).and_then(|r| u32::try_from(r).ok()).unwrap_or(0);
        let dim = match self.frame_parameter_of(frame, "romacs-pane-dim")? {
            Some(v) => match self.object_if(v) { Some(Object::Float(f)) => *f as f32, _ => v.integer_value().unwrap_or(0) as f32 },
            None => 0.0,
        }.clamp(0.0, 1.0);
        // The edge and hairline are faces, so they follow every theme and
        // face change; only a frame that asks for pane chrome draws them.
        let drawn = self.frame_parameter_of(frame, "romacs-pane-chrome")?.is_some_and(|v| v != Value::NIL);
        let (focus, border) = if drawn {
            (Some(self.display_face("romacs-pane-focus")?.foreground), Some(self.display_face("romacs-pane-border")?.foreground))
        } else { (None, None) };
        let cursor = self.frame_colour_parameter(frame, "cursor-color")?;
        let style = self.frame_style(frame)?;
        let selected = self.status_bar_owner(frame)?.0;
        let selected = self.window(selected)?.id;
        let minibuffer = self.window(self.frame(frame)?.minibuffer)?.id;
        Ok(romacs_layout_input::FrameChrome { internal_border: self.host_border(frame), radius, dim, focus, border, cursor, selected, minibuffer, style, ..Default::default() })
    }
    /// FRAME's parameter NAME, if it has one.
    pub(crate) fn frame_parameter_of(&mut self, frame: Value, name: &str) -> Result<Option<Value>> {
        let key = self.intern(name);
        Ok(self.frame(frame)?.parameters.iter().find(|(k, _)| *k == key).map(|&(_, v)| v))
    }
    /// `frame_parameter_of` the parameter K.
    pub(crate) fn frame_parameter_known(&mut self, frame: Value, k: crate::known::Known) -> Result<Option<Value>> {
        let key = self.known_symbol(k);
        Ok(self.frame(frame)?.parameters.iter().find(|(k, _)| *k == key).map(|&(_, v)| v))
    }
    /// WINDOW's cursor in BUFFER, selected and not (xdisp.c
    /// get_window_cursor_type): the buffer's `cursor-type', `t' meaning
    /// the frame's `cursor-type' parameter (a box without one), and for an
    /// unselected window `cursor-in-non-selected-windows', `t' meaning the
    /// selected kind modified.  A nil `cursor-type' shows none either way.
    fn window_cursor_kinds(&mut self, window: Value, buffer: Value) -> Result<romacs_layout_input::CursorKinds> {
        use romacs_layout_input::{CursorKind, CursorKinds};
        let own = self.buffer_variable(buffer, "cursor-type")?;
        if own == Value::NIL {
            return Ok(CursorKinds { selected: CursorKind::None, unselected: CursorKind::None });
        }
        let selected = if own == Value::TRUE {
            let frame = self.window(window)?.frame;
            match self.frame_parameter_of(frame, "cursor-type")? {
                Some(value) => self.specified_cursor(value),
                None => CursorKind::Box,
            }
        } else {
            self.specified_cursor(own)
        };
        let other = self.buffer_variable(buffer, "cursor-in-non-selected-windows")?;
        Ok(if other == Value::TRUE {
            CursorKinds::modified(selected)
        } else {
            CursorKinds { selected, unselected: self.specified_cursor(other) }
        })
    }
    /// The cursor kind VALUE, a `cursor-type' setting, names.
    fn specified_cursor(&mut self, value: Value) -> romacs_layout_input::CursorKind {
        use romacs_layout_input::CursorKind;
        let name = |vm: &mut Self, v: Value| {
            ["nil", "box", "hollow", "bar", "hbar"].into_iter().find(|name| vm.intern(name) == v)
        };
        match self.cons_pair(value) {
            Ok((car, cdr)) => match cdr.as_integer().ok().and_then(|n| u32::try_from(n).ok()) {
                Some(size) => CursorKind::specified(name(self, car), Some(size)),
                None => CursorKind::Hollow,
            },
            Err(_) => CursorKind::specified(name(self, value), None),
        }
    }
    /// FRAME's material (`romacs-style'), a vector of its numbers
    /// (`romacs-style--wire'), else the `flat' style.
    fn frame_style(&mut self, frame: Value) -> Result<romacs_layout_input::Style> {
        let value = self.frame_parameter_of(frame, "romacs-style")?;
        let Some(Object::Vector(slots)) = value.and_then(|v| self.object_if(v)) else { return Ok(Default::default()) };
        let &[layer, band, reach, drop, opacity, glow_reach, glow_opacity] = &slots[..] else { return Ok(Default::default()) };
        let number = |v: Value| match self.object_if(v) {
            Some(Object::Float(f)) => Some(*f as f32),
            _ => v.integer_value().map(|n| n as f32),
        };
        let numbers = [layer, band, reach, drop, opacity, glow_reach, glow_opacity].map(number);
        let [Some(layer_radius), Some(band_radius), Some(reach), Some(drop), Some(opacity), Some(glow_reach), Some(glow_opacity)] = numbers
        else { return Ok(Default::default()) };
        Ok(romacs_layout_input::Style { layer_radius, band_radius, shadow: [reach, drop, opacity], glow: [glow_reach, glow_opacity] })
    }
    /// FRAME's parameter NAME when it names a colour.
    fn frame_colour_parameter(&mut self, frame: Value, name: &str) -> Result<Option<[u8; 3]>> {
        let value = self.frame_parameter_of(frame, name)?;
        let Some(text) = value.and_then(|v| self.source_string_if(v)) else { return Ok(None) };
        Ok(romacs_display_protocol::x11_colors::x11_color_value(&text).map(|(r, g, b)| [r, g, b]))
    }
    /// FRAME's parameter NAME when it is a `#RRGGBB' colour.
    fn frame_hex_parameter(&mut self, frame: Value, name: &str) -> Result<Option<[u8; 3]>> {
        let value = self.frame_parameter_of(frame, name)?;
        let Some(text) = value.and_then(|v| self.source_string_if(v)) else { return Ok(None) };
        let hex = text.strip_prefix('#').filter(|h| h.len() == 6 && h.bytes().all(|b| b.is_ascii_hexdigit()));
        Ok(hex.map(|h| std::array::from_fn(|i| u8::from_str_radix(&h[2 * i..2 * i + 2], 16).unwrap())))
    }
    /// Every shown descendant of the top-level frame whose id is TOP,
    /// lowest first: a visible frame whose ancestors are visible, placed in
    /// TOP. Frames are named by their ids: a window's redisplay runs Lisp,
    /// which may collect and move them, or delete one.
    fn child_frame_snapshots(&mut self, top: u64, echo_plate: &mut Option<([u8; 3], f32)>) -> Result<Vec<romacs_layout_input::ChildFrameSnapshot>> {
        let root = self.frame_of_id(top)?;
        let style = self.frame_style(root)?;
        let ids: Vec<u64> = self.child_frames_bottom_up(root).into_iter().filter_map(|f| self.frame(f).ok().map(|f| f.id)).collect();
        let mut children = vec![];
        for id in ids {
            let Some(frame) = self.frames().into_iter().find(|&f| self.frame(f).is_ok_and(|f| f.id == id)) else { continue };
            if !self.frame_shown(frame) { continue; }
            let (x, y) = self.frame_origin(frame)?;
            let f = self.frame(frame)?;
            let (width, height, border, root, hosts, background_alpha) =
                (f.width, f.height, f.border, f.root, f.hosts_minibuffer, f.alpha_background);
            let default = self.display_face("default")?;
            let edge = self.display_face("child-frame-border")?;
            // An unspecified border face draws in the default foreground.
            let border_color = if edge.background == default.background { default.foreground } else { edge.background };
            // A number is the layer's own; `t' is the style's, whichever is
            // in force now.
            let radius = match self.frame_parameter_of(frame, "romacs-layer-radius")? {
                Some(Value::TRUE) => style.layer_radius as u32,
                value => value.and_then(|v| v.integer_value()).and_then(|r| u32::try_from(r).ok()).unwrap_or(0),
            };
            // A glass layer (one with rounded corners) takes its colours
            // from faces: its background from `romacs-layer-glass', or the
            // face its `romacs-layer-face' parameter names (a toast's), and
            // its glow from `romacs-layer-glow', or the face its
            // `romacs-layer-glow-face' parameter names (an error toast's).
            let (background, glow) = if radius > 0 {
                let named = |vm: &mut Self, parameter: &str, default: &str| -> Result<String> {
                    Ok(match vm.frame_parameter_of(frame, parameter)? {
                        Some(v) => vm.symbol_name_of(v).filter(|name| name != "nil").unwrap_or_else(|| default.into()),
                        None => default.into(),
                    })
                };
                let face = named(self, "romacs-layer-face", "romacs-layer-glass")?;
                let glow = named(self, "romacs-layer-glow-face", "romacs-layer-glow")?;
                (self.display_face(&face)?.background, Some(self.display_face(&glow)?.foreground))
            } else {
                (self.frame_hex_parameter(frame, "background-color")?.unwrap_or(default.background), None)
            };
            // All FRAME's reads come before its windows' redisplay, which runs
            // Lisp that may collect and move it.
            let selection = self.frame_parameter_of(frame, "romacs-layer-selection")?
                .and_then(|v| v.integer_value()).and_then(|row| u32::try_from(row).ok());
            let shadow = self.frame_parameter_of(frame, "romacs-layer-shadow")?.is_some_and(|v| v != Value::NIL);
            // A hairline in a face's foreground, glass or not: an error toast's.
            let outline = match self.frame_parameter_of(frame, "romacs-layer-outline-face")?.and_then(|v| self.symbol_name_of(v)) {
                Some(face) if face != "nil" => Some(self.display_face(&face)?.foreground),
                _ => None,
            };
            let mut windows = self.snapshot_leaves(self.leaf_ids(root)?, false)?;
            // The hosted mini-window is placed in the top-level frame; drawn in this one.
            if hosts {
                *echo_plate = Some((background, radius as f32));
                let mini = self.window(self.mini_window())?.id;
                let local = |n: u32, origin: i32| u32::try_from(i64::from(n) - i64::from(origin)).unwrap_or(0);
                windows.extend(self.snapshot_leaves(vec![mini], false)?.into_iter().map(|placed|
                    romacs_layout_input::PlacedWindowSnapshot { x: local(placed.x, x), y: local(placed.y, y), ..placed }));
            }
            // The frame's `background-color' is its default face's background
            // (frame.c gui_set_background_color): text whose faces leave the
            // background unspecified shows it.
            if background != default.background {
                for face in windows.iter_mut().flat_map(|w| w.snapshot.faces.iter_mut()) {
                    if face.background == default.background { face.background = background; }
                }
            }
            children.push(romacs_layout_input::ChildFrameSnapshot { id, x, y, width, height, border, border_color,
                                                                     background, background_alpha, windows,
                                                                     selection, radius, glow, shadow, outline });
        }
        Ok(children)
    }
    /// The exact list returned by the family setter, held in a lazy traced slot.
    pub fn font_alternative_family_root(&self) -> crate::handle::Local<'_> {
        crate::handle::Local::new(self, self.font_alternative_family_value())
    }
    fn font_alternative_family_value(&self) -> Value {
        self.names.get(prim::FONT_ALTERNATIVE_FAMILIES)
            .map(|&slot| self.var(slot))
            .filter(|&value| value != Value::UNBOUND)
            .unwrap_or(Value::NIL)
    }
    /// Freeze live Lisp state, not a stale copy from the setter. Malformed later
    /// user mutation is an error rather than silently missing fallback rows.
    /// `char-script-table''s `symbol' ranges.
    fn symbol_script_ranges(&mut self) -> Vec<(u32, u32)> {
        let (table, symbol) = (self.slot("char-script-table"), self.slot("symbol"));
        let symbol = Value::reference(symbol + 1, 7);
        let Ok(table) = self.variable_value(table) else { return Vec::new() };
        self.char_table_runs(table).map_or_else(|_| Vec::new(), |runs| runs.into_iter().filter(|&(_, _, value)| value == symbol).map(|(from, to, _)| (from, to)).collect())
    }
    /// The fontsets painting reads; a change goes to the display host too,
    /// so its own answers retire before a query asks for one.
    pub fn fontset_state(&mut self) -> std::sync::Arc<romacs_layout_input::FontsetState> {
        self.ensure_charsets();
        let option = self.known_slot(crate::known::Known::UseDefaultFontForSymbols);
        let wanted = !matches!(self.variable_value(option), Ok(Value::NIL | Value::UNBOUND) | Err(_));
        if wanted == self.display_state.fontsets.symbols_empty() {
            let symbols = if wanted { self.symbol_script_ranges() } else { Vec::new() };
            // A table without the script stays empty, and costs this walk.
            if !symbols.is_empty() || !wanted { self.display_state.fontsets.set_symbols(symbols); }
        }
        let (tick, charsets) = (self.charsets.ordered_tick, &self.charsets);
        let (state, changed) = self.display_state.fontsets.state(tick, || {
            let rank: std::collections::HashMap<u32, u32> = charsets.ordered.iter().take_while(|&&id| Some(id) != charsets.non_preferred_head)
                .enumerate().map(|(rank, &id)| (id as u32, rank as u32)).collect();
            let preferred = rank.len() as u32;
            (rank, preferred)
        });
        if changed { self.with_window_system_host(|host| host.set_fontsets(std::sync::Arc::clone(&state))); }
        state
    }
    pub fn font_alternative_state(&mut self) -> Result<romacs_layout_input::FontAlternativeState> {
        fn spine(vm: &Vm, original: Value) -> Result<Vec<Value>> {
            let mut seen = std::collections::HashSet::new();
            let mut tail = original;
            let mut values = Vec::new();
            while tail != Value::NIL {
                if !seen.insert(tail.0) {
                    return Err("circular-list in alternative font family state".into());
                }
                let (car, cdr) = vm.cons_pair(tail)
                    .map_err(|_| "listp required in alternative font family state")?;
                values.push(car);
                tail = cdr;
            }
            Ok(values)
        }
        let mut rows = Vec::new();
        for row in spine(self, self.font_alternative_family_value())? {
            let mut names = Vec::new();
            for symbol in spine(self, row)? {
                let name = self.alternative_name(symbol).ok_or("symbolp required in alternative font family state")?;
                names.push(name.to_owned());
            }
            rows.push(names);
        }
        if rows != self.display_state.font_alternatives.family_alist() {
            // Direct setcar/setcdr bypasses the setter. Invalidate when its
            // changed effective state is first observed, before publication.
            self.display_state.set_font_alternative_families(rows);
        }
        Ok(self.display_state.font_alternatives.clone())
    }
    /// An alternative family's name: a symbol's, nil's or t's.
    fn alternative_name(&self, symbol: Value) -> Option<&str> {
        if symbol == Value::NIL { return Some("nil"); }
        if symbol == Value::TRUE { return Some("t"); }
        symbol.index_if(7).and_then(|index| index.checked_sub(1)).and_then(|slot| self.symbol_names.get(slot)).map(String::as_str)
    }
    /// Whether the alternative families' alist Lisp holds now names other
    /// families than the state last observed (`font_alternative_state').
    /// The live alist is walked from the variable's value: while each of
    /// its conses is, by its bits, the one kept when its names last
    /// matched, with the car and cdr it held then, it names the same
    /// symbols; else its names are compared, and the conses kept again. No
    /// kept bits are read through. An in-place `aset' of a family's name
    /// string slips past: its symbol stays.
    pub(super) fn font_alternatives_moved(&mut self) -> bool {
        let root = self.font_alternative_family_value();
        if self.alternative_cells_hold(root) { return false; }
        let renamed = self.font_alternatives_renamed();
        self.display_state.alternative_cells = (!renamed).then(|| (root.0, self.alternative_cells(root)));
        renamed
    }
    /// Whether ROOT, the alist's value now, walked along the rows
    /// FONT_ALTERNATIVES names, meets the conses `alternative_cells' kept, in
    /// order, holding what they held, and ends where they ended.
    fn alternative_cells_hold(&self, root: Value) -> bool {
        let Some((seen, cells)) = &self.display_state.alternative_cells else { return false };
        if *seen != root.0 { return false; }
        let mut kept = cells.iter();
        let mut rows = root;
        for names in self.display_state.font_alternatives.family_alist() {
            let Ok((row, rest)) = self.cons_pair(rows) else { return false };
            if kept.next() != Some(&(rows.0, row.0, rest.0)) { return false; }
            let mut tail = row;
            for _ in names {
                let Ok((symbol, next)) = self.cons_pair(tail) else { return false };
                if kept.next() != Some(&(tail.0, symbol.0, next.0)) { return false; }
                tail = next;
            }
            if tail != Value::NIL { return false; }
            rows = rest;
        }
        rows == Value::NIL && kept.next().is_none()
    }
    /// The conses of ROWS, the alternative families' alist, as
    /// `alternative_cells' keeps them, along the rows FONT_ALTERNATIVES
    /// names.
    fn alternative_cells(&self, mut rows: Value) -> Vec<(u64, u64, u64)> {
        let mut cells = vec![];
        for names in self.display_state.font_alternatives.family_alist() {
            let Ok((row, rest)) = self.cons_pair(rows) else { break };
            cells.push((rows.0, row.0, rest.0));
            let mut tail = row;
            for _ in names {
                let Ok((symbol, next)) = self.cons_pair(tail) else { break };
                cells.push((tail.0, symbol.0, next.0));
                tail = next;
            }
            rows = rest;
        }
        cells
    }
    /// Whether the alternative families' alist names other families than
    /// the state last observed, read without allocating. A malformed or
    /// circular one reads as renamed, for `font_alternative_state' to
    /// report.
    fn font_alternatives_renamed(&self) -> bool {
        let mut rows = self.font_alternative_family_value();
        for names in self.display_state.font_alternatives.family_alist() {
            let Ok((row, rest)) = self.cons_pair(rows) else { return true };
            let mut tail = row;
            for name in names {
                let Ok((symbol, next)) = self.cons_pair(tail) else { return true };
                if self.alternative_name(symbol) != Some(name.as_str()) { return true; }
                tail = next;
            }
            if tail != Value::NIL { return true; }
            rows = rest;
        }
        rows != Value::NIL
    }
    pub fn font_selection_order(&self) -> [romacs_layout_input::FontSelectionAttribute; 4] {
        self.display_state.font_selection_order.order()
    }
    pub fn font_selection_state(&self) -> romacs_layout_input::FontSelectionState {
        self.display_state.font_selection_order
    }
    pub fn display_default_face(&self) -> Result<Face> {
        self.snapshot_face("default")
    }
    /// The terminal's sixteen base colours: the `ansi-color-*' faces'
    /// foregrounds, Alacritty's where the theme holds no such face.
    fn terminal_ansi(&self) -> [[u8; 3]; 16] {
        const NAMES: [&str; 8] = ["black", "red", "green", "yellow", "blue", "magenta", "cyan", "white"];
        std::array::from_fn(|i| {
            let name = format!("ansi-color-{}{}", if i < 8 { "" } else { "bright-" }, NAMES[i % 8]);
            self.snapshot_face(&name).map_or(crate::terminal_host::DEFAULT_ANSI[i], |face| face.foreground)
        })
    }
    /// The face NAME as painting realizes it: one that is no face paints
    /// in the default face (`painted_face').
    pub(crate) fn display_face(&self, name: &str) -> Result<Face> {
        let fresh;
        let table = match &self.display_state.face_table {
            Some(table) => self.display_state.table(table),
            None => { fresh = self.face_table_for(0, &romacs_face::Remap::empty(), false)?; &fresh }
        };
        Ok(table.face(self.named(table, name).unwrap_or(FaceHandle(0))))
    }

    /// Once per face change, realize the badge's colours apart from the
    /// window face table, so text snapshots need not carry its faces.
    fn busy_badge_colors(&mut self) -> Result<[[u8; 3]; 2]> {
        if let Some(colors) = self.display_state.busy_badge_colors { return Ok(colors); }
        #[cfg(test)]
        BUSY_COLOR_RESOLUTIONS.with(|count| count.set(count.get() + 1));
        let table = self.face_table_for(0, &romacs_face::Remap::empty(), false)?;
        let face = |name| table.face(self.named(&table, name).unwrap_or(FaceHandle(0)));
        let colors = [face("font-lock-comment-face").foreground, face("romacs-layer-glass").background];
        self.display_state.busy_badge_colors = Some(colors);
        Ok(colors)
    }

    /// Commit scalar display mutations only after the frozen frame has painted.
    pub fn display_apply_journal(&mut self) -> bool {
        let mut changed = false;
        self.referrers();
        let (windows, objects) = (self.referrers.as_ref().map_or(&[][..], |r| &r.windows), &mut self.objects);
        for &i in windows {
            if let Object::Window(w) = objects.entry_mut(i)
                && let Some(next) = w.pending_vscroll.take()
                && next != w.vscroll_px
            {
                w.vscroll_px = next;
                changed = true;
            }
        }
        if changed {
            self.display_state.version += 1;
        }
        changed
    }
    /// Record a display diagnostic the host reports after the paint.
    pub(crate) fn display_diagnostic(&mut self, text: String) {
        self.display_state.diagnostics.get_mut().push(text);
    }
    pub fn take_display_diagnostics(&mut self) -> Vec<String> {
        std::mem::take(self.display_state.diagnostics.get_mut())
    }
    /// How a window-system frame shows a character no font has a glyph for:
    /// `glyphless-char-display''s `no-font' extra slot, as
    /// lookup_glyphless_char_display reads it for C -1, the graphical half
    /// of a cons, nil or any other method being `empty-box'.
    pub(crate) fn no_font_display(&mut self) -> romacs_layout_input::NoFont {
        use romacs_layout_input::NoFont;
        let slot = self.known_slot(crate::known::Known::GlyphlessCharDisplay);
        let table = self.variable_value(slot).unwrap_or(Value::NIL);
        let method = match self.object_if(table) { Some(Object::CharTable(t)) => t.extras().first().copied().unwrap_or(Value::NIL), _ => Value::NIL };
        let method = self.cons_pair_if(method).map_or(method, |(graphical, _)| graphical);
        if method == self.known_symbol(crate::known::Known::HexCode) { NoFont::HexCode }
        else if method == self.known_symbol(crate::known::Known::ThinSpace) { NoFont::ThinSpace }
        else if let Some(text) = self.str_view(method).and_then(|view| view.as_str().map(str::to_owned)) { NoFont::Acronym(text) }
        else { NoFont::EmptyBox }
    }
    /// BUFFER's text as display reads it, a unibyte buffer's through its
    /// mirror (`mirror_shown' brings that up to date).
    pub(crate) fn shown_text(&self, buffer: Value) -> Result<&crate::annotations::AnnotatedBuffer> {
        match self.object(buffer)? {
            Object::Buffer(b) => Ok(b),
            Object::ByteBuffer(b) => b.shown().ok_or_else(|| "unibyte buffer not mirrored".into()),
            _ => Err("buffer required".into()),
        }
    }
    /// What must run before display reads BUFFER's text.
    pub(crate) fn mirror_shown(&mut self, buffer: Value) -> Result<()> {
        match self.object_mut(buffer)? {
            Object::ByteBuffer(b) => b.mirror_now(),
            _ => Ok(()),
        }
    }
    pub(crate) fn display_symbol(&mut self, name: &str) -> Value {
        Value::reference(self.slot(name) + 1, 7)
    }
    pub(super) fn display_buffer(&mut self, v: Value) -> Result<Value> {
        let v = if let Some(view) = self.str_view(v) {
            let name = view.as_str().ok_or("not-unicode-string")?.to_owned();
            let slot = self.slot(&format!("#:vm2-buffer:{name}"));
            self.var(slot)
        } else {
            v
        };
        match self.object_if(v) {
            Some(Object::Buffer(b)) if b.state.live => Ok(v),
            Some(Object::ByteBuffer(b)) if b.state.live => Ok(v),
            _ => Err("live buffer required".into()),
        }
    }
    pub(super) fn display_primitive(
        &mut self,
        p: Primitive,
        start: usize,
        n: usize,
    ) -> Result<Value> {
        use Primitive::*;
        if matches!(
            p,
            SelectedWindow | WindowBuffer | WindowPoint | WindowStart
        ) || (p as usize >= DeleteWindowInternal as usize
            && p as usize <= WindowTotalWidth as usize)
        {
            return self.window_primitive(p, start, n);
        }
        let valid = match p {
            DisplayDefineFace => n == 2,
            SelectedFrame => n == 0,
            WindowVscroll => n <= 2,
            SetWindowVscroll => (2..=4).contains(&n),
            DisplayError => n >= 1,
            _ => n <= 1,
        };
        if !valid {
            return Err("wrong primitive arity".into());
        }
        if p == DisplayError {
            let message = self.format_string(start, n)?;
            return Err(self.source_string(message)?.to_owned());
        }
        if p == DisplayDefineFace {
            let name = self.mutator.stack[start];
            let face = match Graph(self).view(name.0) {
                NodeView::Symbol(s) => s.to_owned(),
                _ => return Err("face symbol required".into()),
            };
            let spec = self.mutator.stack[start + 1];
            self.declare_face(name, spec)?;
            self.display_state.version += 1;
            // A new face can name text whose face no snapshot resolved yet.
            self.display_state.shown.clear();
            return Ok(name);
        }
        let frame = matches!(p, SelectedFrame | FramePixelWidth | FramePixelHeight);
        let identity = if frame {
            self.selected_frame_value()?
        } else {
            self.selected_window_value()?
        };
        let argument = if n > 0 && self.mutator.stack[start] != Value::NIL { self.mutator.stack[start] } else { identity };
        if frame && !self.frame(argument).is_ok_and(|f| f.live) {
            return Err("unknown frame/window".into());
        }
        match p {
            SelectedFrame => Ok(identity),
            // window.c Fwindow_vscroll: pixels, else canonical lines,
            // a float when not whole.
            WindowVscroll => {
                let window = self.decode_window(if n > 0 { self.mutator.stack[start] } else { Value::NIL }, true, false)?;
                let pixels = n > 1 && self.mutator.stack[start + 1] != Value::NIL;
                self.window_vscroll(window, pixels)
            }
            // Fset_window_vscroll: VSCROLL lines of the frame's height, or
            // pixels, truncated, never negative; the value is the vscroll.
            SetWindowVscroll => {
                let value = self.mutator.stack[start + 1];
                let amount = match (value.integer_value(), self.object_if(value)) {
                    (Some(i), _) => i as f64,
                    (None, Some(Object::Float(f))) => *f,
                    _ => {
                        let predicate = self.intern("numberp");
                        return Err(self.signal_error("wrong-type-argument", &[predicate, value], "Wrong type argument: numberp".into()));
                    }
                };
                let pixels = n > 2 && self.mutator.stack[start + 2] != Value::NIL;
                let line = f64::from(self.window_state.line.max(1));
                let next = (if pixels { amount } else { line * amount }).trunc().clamp(0.0, f64::from(u32::MAX)) as u32;
                let window = self.decode_window(self.mutator.stack[start], true, false)?;
                let building_band = self.display_state.building_band;
                let (deferred, changed) = {
                    let w = self.window_mut(window)?;
                    if building_band {
                        let mut deferred = false;
                        if next != w.vscroll_px || w.pending_vscroll.is_some() {
                            deferred = w.pending_vscroll.is_none();
                            w.pending_vscroll = Some(next);
                        }
                        (deferred, false)
                    } else {
                        let changed = w.vscroll_px != next;
                        w.vscroll_px = next;
                        (false, changed)
                    }
                };
                if deferred {
                    self.display_state.diagnostics.get_mut().push(
                        ":eval: deferred set-window-vscroll until after paint (D-ML1)".into(),
                    );
                }
                if changed {
                    self.display_state.version += 1;
                }
                self.window_vscroll_of(next, pixels)
            }
            // The top-level frame's is the size it was last displayed at; a child
            // frame's its own.
            FramePixelWidth | FramePixelHeight if self.frame(argument)?.parent == Value::NIL => Value::integer(i64::from(
                if p == FramePixelWidth { self.display_state.width } else { self.display_state.height })),
            FramePixelWidth => Value::integer(i64::from(self.frame_native(argument)?.0)),
            FramePixelHeight => Value::integer(i64::from(self.frame_native(argument)?.1)),
            _ => Err("unknown display primitive".into()),
        }
    }
    /// WINDOW's vertical scroll, as `window-vscroll' answers it.
    fn window_vscroll(&mut self, window: Value, pixels: bool) -> Result<Value> {
        // The committed scroll: one set while a band is built applies after.
        let px = self.window(window)?.vscroll_px;
        self.window_vscroll_of(px, pixels)
    }
    /// PX pixels of vertical scroll, or with PIXELS nil in canonical lines
    /// (FRAME_CANON_Y_FROM_PIXEL_Y: a float unless whole).
    fn window_vscroll_of(&mut self, px: u32, pixels: bool) -> Result<Value> {
        let line = self.window_state.line.max(1);
        if pixels || px % line == 0 { return Value::integer(i64::from(if pixels { px } else { px / line })); }
        Ok(self.allocate_object(crate::data::Object::Float(f64::from(px) / f64::from(line))))
    }
    /// Copy the selected window into Seam L. No heap handle or borrowed storage escapes.
    /// `buffer_version` is a conservative VM display revision (also changes on face,
    /// point and window mutations); hosts may compare it to request a redraw.
    /// Read-only: how many windows hold a published snapshot. The publication
    /// map is Rust-side state, not a Lisp heap object, so no heap-object or
    /// live-byte count can observe a leak in it; a test has to ask directly.
    pub fn published_window_count(&self) -> usize {
        self.display_state.previous.len()
    }
    /// Read-only: the buffer byte window ID's last published text starts at;
    /// the snapshot's byte offsets count from it.
    pub fn published_base(&self, id: u64) -> usize {
        self.display_state.base(id)
    }
    /// Read-only: the buffer byte window ID's last published text shows at
    /// its byte DISPLAY.
    pub fn published_buffer_byte(&self, id: u64, display: usize) -> usize {
        self.display_state.segments(id).map_or(self.display_state.base(id) + display, |s| shown_byte(s, display))
    }
    /// The revision of BUFFER's text: what a publication of it shows.
    fn text_revision(&self, buffer: Value) -> Option<u64> {
        match self.object_if(buffer)? {
            Object::Buffer(buffer) => Some(buffer.body().edits_revision()),
            _ => None,
        }
    }

    /// Window ID's publication in FRAME, the one this paint lays out: how
    /// its display bytes map to its buffer, and what it showed of it.
    pub(crate) fn display_picture(&self, frame: &romacs_layout_input::FrameSnapshot, id: u64) -> Option<crate::TypingPicture> {
        let snapshot = frame.windows.iter().chain(frame.children.iter().flat_map(|child| &child.windows))
            .map(|placed| &placed.snapshot).find(|snapshot| snapshot.id == id)?;
        if self.display_state.previous.get(&id)?.buffer_version != snapshot.buffer_version { return None; }
        let shown = self.display_state.shown.get(&id)?;
        let clips = snapshot.wrap == romacs_layout_input::LineWrap::Truncate || snapshot.hscroll != romacs_layout_input::Hscroll::default();
        let mapping = (self.published_base(id), self.display_state.segments(id).unwrap_or_default().to_vec());
        let point = (snapshot.point_byte, self.published_buffer_byte(id, snapshot.point_byte));
        Some(crate::TypingPicture::new((id, shown.view_generation, shown.text_revision?), mapping, point, clips))
    }

    /// How many times a mode-line expansion entered the evaluator: its
    /// `:eval' elements and the `%@' and `%s' specs, since the VM started.
    pub fn mode_line_evals(&self) -> u64 {
        self.display_state.mode_line_evals
    }
    /// Read-only: the display version a renderer uses to decide whether to repaint.
    pub fn display_version(&self) -> u64 {
        self.display_state.version
    }
    /// The selected window's id, on whichever frame it is.
    pub fn selected_window_id(&mut self) -> Result<u64> {
        let window = self.selected_window_value()?;
        Ok(self.window(window)?.id)
    }
    pub fn display_snapshot(&mut self, width: u32, height: u32) -> Result<WindowSnapshot> {
        let window = self.selected_window_value()?;
        self.snapshot_window(window, width, height)
    }
    pub(super) fn snapshot_window(
        &mut self,
        window: Value,
        width: u32,
        height: u32,
    ) -> Result<WindowSnapshot> {
        let root = self.slot("#:vm2-snapshot-window");
        let slot = self.slot("#:vm2-window-buffer");
        self.set_var(root, window);
        self.set_var(slot, self.window(window)?.buffer);
        let outcome = self.snapshot_window_inner(root, slot, width, height);
        self.set_var(root, Value::UNBOUND);
        self.set_var(slot, Value::UNBOUND);
        outcome
    }
    /// init_iterator's line wrap in the current buffer, for a window
    /// COLUMNS wide that is or is not as wide as its frame.
    pub(crate) fn line_wrap(&mut self, full_width: bool, columns: i64) -> Result<romacs_layout_input::LineWrap> {
        use romacs_layout_input::LineWrap;
        use crate::known::Known;
        let mut var = |k: Known| { let slot = self.known_slot(k); self.variable_value(slot) };
        let partial = var(Known::TruncatePartialWidthWindows)?;
        let continued = (full_width || partial == Value::NIL || partial.integer_value().is_some_and(|n| n <= columns))
            && var(Known::TruncateLines)? == Value::NIL;
        Ok(if !continued { LineWrap::Truncate } else if var(Known::WordWrap)? == Value::NIL { LineWrap::Window } else { LineWrap::Word })
    }
    /// WINDOW's line wrap for BUFFER: a horizontally scrolled window
    /// truncates its lines (init_iterator).
    pub(super) fn window_line_wrap(&mut self, window: Value, buffer: Value) -> Result<romacs_layout_input::LineWrap> {
        let w = self.window(window)?;
        if w.hscroll != 0 { return Ok(romacs_layout_input::LineWrap::Truncate); }
        let (x, width) = (w.x, w.width);
        let root = self.root_of(window)?;
        let full_width = self.window(root).is_ok_and(|r| r.x == x && r.width == width);
        let columns = i64::from(width / self.window_state.column.max(1));
        let saved = self.buffer_cell();
        self.set_buffer_cell(buffer);
        let wrap = self.line_wrap(full_width, columns);
        self.set_buffer_cell(saved);
        wrap
    }
    /// BUFFER's `tab-width' as GNU's SANE_TAB_WIDTH: 1 to 1000, else 8.
    pub(crate) fn buffer_tab_width(&mut self, buffer: Value) -> Result<u32> {
        let width = self.buffer_known(buffer, crate::known::Known::TabWidth)?;
        Ok(width.integer_value().filter(|w| (1..=1000).contains(w)).unwrap_or(8) as u32)
    }
    /// Where BUFFER's underlines go (xterm.c x_draw_glyph_string): GNU's C
    /// variables `underline-minimum-offset' (1), `x-underline-at-descent-line'
    /// (nil) and `x-use-underline-position-properties' (t), their buffer's
    /// values, each its C default while unbound.
    fn buffer_underline_rules(&mut self, buffer: Value) -> romacs_layout_input::UnderlineRules {
        let mut value = |name: &str| self.buffer_variable(buffer, name).ok().filter(|v| *v != Value::UNBOUND);
        let minimum = value("underline-minimum-offset");
        let at_descent = value("x-underline-at-descent-line");
        let position = value("x-use-underline-position-properties");
        romacs_layout_input::UnderlineRules {
            minimum_offset: minimum.and_then(|v| v.integer_value()).map_or(1, |v| v.clamp(0, i64::from(u32::MAX)) as u32),
            at_descent_line: at_descent.is_some_and(|v| v != Value::NIL),
            use_position: position.is_none_or(|v| v != Value::NIL),
        }
    }
    /// The value of variable K in BUFFER, its slot not looked up by name.
    pub(crate) fn buffer_known(&mut self, buffer: Value, k: crate::known::Known) -> Result<Value> {
        let saved = self.buffer_cell();
        self.set_buffer_cell(buffer);
        let slot = self.known_slot(k);
        let value = self.variable_value(slot);
        self.set_buffer_cell(saved);
        value
    }
    /// The value of variable NAME in BUFFER (`buffer-local-value').
    pub(crate) fn buffer_variable(&mut self, buffer: Value, name: &str) -> Result<Value> {
        let saved = self.buffer_cell();
        self.set_buffer_cell(buffer);
        let slot = self.slot(name);
        let value = self.variable_value(slot);
        self.set_buffer_cell(saved);
        value
    }
    /// WINDOW's horizontal scroll in pixels for its BUFFER's rows: its
    /// columns times the frame's column width, limited as
    /// window_hscroll_limited limits them; under `auto-hscroll-mode'
    /// `current-line' rows but point's keep `min_hscroll' (init_iterator).
    pub(crate) fn window_hscroll_px(&mut self, window: Value, buffer: Value) -> Result<romacs_layout_input::Hscroll> {
        let w = self.window(window)?;
        let (hscroll, min) = (w.hscroll, w.min_hscroll);
        if hscroll == 0 && min == 0 { return Ok(Default::default()); }
        let column = i64::from(self.window_state.column.max(1));
        let px = |n: i64| u32::try_from(n.saturating_mul(column).clamp(0, i64::from(i32::MAX) / 2)).unwrap_or(0);
        let rows = if self.hscrolls_current_line(window, buffer)? { min } else { hscroll };
        Ok(romacs_layout_input::Hscroll { rows: px(rows), point_row: px(hscroll) })
    }
    /// GNU's hscrolling_current_line_p: WINDOW's BUFFER has
    /// `auto-hscroll-mode' `current-line' and no explicit scroll holds it.
    pub(crate) fn hscrolls_current_line(&mut self, window: Value, buffer: Value) -> Result<bool> {
        if self.window(window)?.suspend_auto_hscroll { return Ok(false); }
        let mode = self.buffer_known(buffer, crate::known::Known::AutoHscrollMode)?;
        Ok(mode == self.known_symbol(crate::known::Known::CurrentLine))
    }
    /// Whether `redisplay-highlight-region-function' leaves WINDOW's region
    /// to the native highlight: it is `romacs--native-region' itself, which
    /// runs no Lisp (`pre_redisplay_has_work'), or the window's last answer,
    /// kept as its `internal-region-overlay', was `romacs--native-region''s,
    /// or no highlight Lisp has answered for the window (a session that
    /// runs none). A wrapper that answered otherwise (rect.el's rectangle,
    /// nil while it shows none) drew the region itself.
    fn native_region_asked(&mut self, window: Value) -> Result<bool> {
        let highlight = self.slot("redisplay-highlight-region-function");
        if self.variable_value(highlight)? == self.display_symbol("romacs--native-region") { return Ok(true); }
        let (key, token) = (self.display_symbol("internal-region-overlay"), self.display_symbol("romacs-native-region"));
        Ok(self.window(window)?.parameters.iter().find(|&&(k, _)| k == key).is_none_or(|&(_, v)| v == token))
    }
    fn snapshot_region(&mut self, window: Value, buffer: Value, point: i64) -> Result<Option<std::ops::Range<usize>>> {
        if window != self.selected_window_value()? { return Ok(None); }
        let saved = self.buffer_cell();
        self.set_buffer_cell(buffer);
        let active = (|| -> Result<bool> {
            let mark = self.known_slot(crate::known::Known::MarkActive);
            let transient = self.known_slot(crate::known::Known::TransientMarkMode);
            Ok(self.variable_value(mark)? != Value::NIL && self.variable_value(transient)? != Value::NIL)
        })();
        self.set_buffer_cell(saved);
        if !active? || !self.native_region_asked(window)? { return Ok(None); }
        let Some(marker) = self.buffer_mark_value(buffer) else { return Ok(None); };
        let Some(Object::Marker(mark)) = self.object_if(marker) else { return Ok(None); };
        if mark.buffer != buffer { return Ok(None); }
        let Some(mark) = self.marker_position_value(marker)?.integer_value() else { return Ok(None); };
        let Ok(b) = self.shown_text(buffer) else { return Ok(None); };
        let accessible = b.accessible();
        let mark = b.byte_of_char(crate::coordinates::CharOffset((mark - 1).max(0) as usize))?.0
            .clamp(accessible.start.0, accessible.end.0);
        let point = b.byte_of_char(crate::coordinates::CharOffset((point - 1).max(0) as usize))?.0
            .clamp(accessible.start.0, accessible.end.0);
        Ok(Some(mark.min(point)..mark.max(point)))
    }
    /// The mini-window's text with its overlay strings spliced in: SHOWN's
    /// text, start and point become what the window shows, and the answer
    /// is how that text maps to the buffer's. None, SHOWN as it was, where
    /// no overlay has a string to show.
    fn splice_mini_window(&mut self, window: Value, buffer: Value, shown: &mut ShownText) -> Result<Option<Vec<mini_window::Segment>>> {
        let spliced = self.splice_overlay_strings(window, buffer, &shown.text.utf8)?;
        if !spliced.has_strings() { return Ok(None); }
        self.note_string();
        let TextSlice { utf8, face_runs, raw, extends } = &shown.text;
        let mut strings = vec![];
        let ft = self.display_state.table(&shown.table);
        for (bytes, value) in &spliced.string_faces {
            strings.push(FaceRun { bytes: bytes.clone(), face: self.face_handle(ft, &mut shown.merged, *value) });
        }
        let runs = mini_window::display_face_runs(face_runs, &spliced.segments, strings);
        // Each buffer segment's raw bytes, where the splice put it.
        let raw = spliced.segments.iter().filter(|s| !s.string).flat_map(|s| {
            let (display, from, len) = (s.display, s.buffer, s.len);
            raw.iter().filter(move |&&p| (from..from + len).contains(&(p as usize))).map(move |&p| p - from as u32 + display as u32)
        }).collect();
        // Each buffer newline's end-of-line face where the splice put
        // it, the end's at the new end, and a string's newlines in
        // the string's face (extend_face_to_end_of_line's `it->s').
        let end = utf8.len() as u32;
        let mut moved: Vec<romacs_layout_input::Extend> = vec![];
        for s in &spliced.segments {
            if s.string {
                for (offset, c) in spliced.text.get(s.display..s.display + s.len).unwrap_or("").char_indices() {
                    let byte = s.display + offset;
                    let face = runs.iter().find(|run| run.bytes.contains(&byte)).map_or(FaceHandle(0), |run| run.face);
                    if c == '\n' && (face != FaceHandle(0) || decorated(&shown.faces.default)) {
                        moved.push(romacs_layout_input::Extend { byte: byte as u32, face });
                    }
                }
            } else {
                let (from, len, display) = (s.buffer as u32, s.len as u32, s.display as u32);
                moved.extend(extends.iter().filter(|e| e.byte != end && (from..from + len).contains(&e.byte))
                    .map(|e| romacs_layout_input::Extend { byte: e.byte - from + display, face: e.face }));
            }
        }
        moved.extend(extends.iter().filter(|e| e.byte == end).map(|e| romacs_layout_input::Extend { byte: spliced.text.len() as u32, face: e.face }));
        moved.sort_by_key(|e| e.byte);
        moved.dedup_by_key(|e| e.byte);
        let (start, point) = (spliced.before_strings(shown.start_byte), spliced.cursor(shown.point_byte));
        shown.text = TextSlice { utf8: spliced.text, face_runs: runs, raw, extends: moved };
        (shown.start_byte, shown.point_byte) = (start, point);
        Ok(Some(spliced.segments))
    }
    fn snapshot_window_inner(
        &mut self,
        root: usize,
        slot: usize,
        width: u32,
        height: u32,
    ) -> Result<WindowSnapshot> {
        match self.reuse_shown(root, slot, width, height)? {
            Some(snapshot) => {
                self.display_state.stats.reused += 1;
                self.check_reuse(self.var(root), height, &snapshot);
                Ok(self.publish_window(snapshot))
            }
            None => self.rebuild_keeping_rows(root, slot, width, height),
        }
    }
    /// The window in ROOT redisplayed in full (`rebuild_window`), the rows
    /// its questions convert kept while it runs and no longer (`shown_rows`).
    fn rebuild_keeping_rows(&mut self, root: usize, slot: usize, width: u32, height: u32) -> Result<WindowSnapshot> {
        let id = self.window(self.var(root))?.id;
        let outer = self.display_state.converting.replace(id);
        self.display_state.walks.remove(&id);
        self.display_state.read.clear();
        self.display_state.read_unknown = false;
        self.display_state.read_strings = false;
        let built = self.rebuild_window(root, slot, width, height);
        self.display_state.walks.remove(&id);
        self.display_state.converting = outer;
        built
    }
    /// The window in ROOT redisplayed in full: its point kept visible, its
    /// text fontified and read, its bands expanded, and the record made
    /// that the next redisplay reuses it by.
    fn rebuild_window(&mut self, root: usize, slot: usize, width: u32, height: u32) -> Result<WindowSnapshot> {
        self.display_state.stats.rebuilt += 1;
        let bands = self.redisplay_and_build_mode_line(root, slot, height, true)?;
        let window = self.var(root);
        let band_face = self.mode_line_face_name(window)?;
        let header_face = self.header_line_face_name(window)?;
        let w = self.window(window)?;
        if !w.live() {
            return Err("window deleted during snapshot".into());
        }
        let (id, buffer, mini, view_generation, picture) = (w.id, w.buffer, w.mini, w.shows, pane_picture(w));
        self.set_var(slot, buffer);
        let mut shown = self.window_text(window, height, None)?;
        // The mini-window shows its overlay strings (icomplete's candidates).
        let segments = if mini { self.splice_mini_window(window, buffer, &mut shown)? } else { shown.segments.take() };
        let ShownText { text: TextSlice { utf8, face_runs, raw, extends }, start_byte, point_byte, faces, base, range: _, at_zv, table, merged: _, segments: _, stretches, images, wrap_flips, line_numbers, marks } = shown;
        self.display_state.bases.insert(id, base);
        match segments {
            Some(segments) => { self.display_state.segments.insert(id, segments); }
            None => { self.display_state.segments.remove(&id); }
        }
        // No version bump here: this runs once per WINDOW, and
        // `display_state.width/height` is frame-wide, so each window's own
        // dimensions looked like a frame resize and every `frame_snapshot`
        // republished all windows as changed -- the same shared-state
        // mistake as the formerly shared `previous` snapshot. A genuine
        // resize is still caught, because width and height are fields of
        // the snapshot and so are compared per window below.
        self.display_state.width = width;
        self.display_state.height = height;
        let (mode_line, header_line, band_stretches) = self.band_slices(root, &table, bands, &band_face, &header_face)?;
        // Before FACES is published: what it asks for is realised as it asks.
        let chrome = self.text_chrome(window, &table, base, at_zv)?;
        let snapshot = WindowSnapshot {
            id,
            width,
            height,
            start_byte,
            point_byte,
            buffer_version: self.display_state.version,
            text: TextSlice { extends, utf8, face_runs, raw },
            mode_line,
            mode_line_face: self.named(self.face_table(&table), &band_face).ok_or("mode-line face required")?,
            header_line,
            header_line_face: self.named(self.face_table(&table), &header_face).ok_or("header-line face required")?,
            vscroll_px: self.window(window)?.vscroll_px,
            hscroll: self.window_hscroll_px(window, buffer)?,
            faces: faces.published(self.face_table(&table)),
            tab_width: self.buffer_tab_width(buffer)?,
            wrap: self.window_line_wrap(window, buffer)?,
            cursor_off: self.window(window)?.cursor_off,
            cursor: self.window_cursor_kinds(window, buffer)?,
            stretches,
            images,
            wrap_flips,
            line_numbers,
            chrome,
            underline_rules: self.buffer_underline_rules(buffer),
            band_stretches,
        };
        let len = snapshot.text.utf8.len();
        let snapshot = self.publish_window(snapshot);
        let point = self.window_point_value(window)?.as_integer()?;
        let key = self.shown_key(window, width, height)?;
        let (read, strings, images) = self.reads_of(&key, &snapshot);
        // The frame on screen names what it named until a frame built with
        // this snapshot is submitted.
        self.display_state.shown.insert(id, Shown { view_generation, text_revision: self.text_revision(self.var(slot)), key, point, mini, len, at_zv, table: table.id(), ended: None, read, strings, images, elements: marks.and_then(|published| self.display_state.walks.get(&id).map(|walk| walk.elements_of(published))), picture: self.display_state.shown.get(&id).and_then(|shown| shown.picture.clone()), built: picture });
        self.display_state.laid.remove(&id);
        Ok(snapshot)
    }
    /// The format WINDOW's mode-line band expands, converted: GNU's
    /// (`window_mode_line_format') for a window that wants one.
    fn window_band_format(&mut self, window: Value) -> Result<Option<Form>> {
        if !self.window_wants_mode_line(window)? { return Ok(None); }
        let value = self.window_mode_line_format(window)?.unwrap_or(Value::NIL);
        Ok(Some(self.band_format_form(value)))
    }
    /// The mode line, or with HEADER the header line, WINDOW paints now
    /// and its face: the last painted band while it still has one, else one
    /// row of the band's face, else none (CURRENT_MODE_LINE_HEIGHT,
    /// CURRENT_HEADER_LINE_HEIGHT).
    pub(crate) fn painted_band(&mut self, window: Value, header: bool) -> Result<(Option<TextSlice>, FaceHandle, Vec<Stretch>)> {
        let w = self.window(window)?;
        let id = w.id;
        let wants = if header {
            crate::window::Windows::new(self).header_line_format(window).map_err(crate::forwarded::fault_text)? != Value::NIL
        } else {
            self.window_wants_mode_line(window)?
        };
        // Its handles index the table it was published with.
        let table = self.window_faces(window)?;
        let current = self.display_state.shown.get(&id).is_some_and(|shown| shown.table == table.id());
        let shown = self.display_state.previous.get(&id).filter(|_| current)
            .map(|p| if header { (p.header_line.clone(), p.header_line_face, p.band_stretches.header_line.clone()) }
                     else { (p.mode_line.clone(), p.mode_line_face, p.band_stretches.mode_line.clone()) });
        Ok(match (wants, shown) {
            (false, shown) => (None, shown.map_or(FaceHandle(0), |(_, face, _)| face), vec![]),
            (true, Some((Some(band), face, stretches))) => (Some(band), face, stretches),
            (true, _) => {
                let name = if header { self.header_line_face_name(window)? } else { self.mode_line_face_name(window)? };
                let face = self.named(self.face_table(&table), &name).ok_or("band face required")?;
                (Some(TextSlice { extends: vec![], utf8: " ".into(), face_runs: vec![], raw: vec![] }), face, vec![])
            }
        })
    }
    /// WINDOW laid out from its start as painting will, with the bands it
    /// paints now (`painted_band`): from its record while what it read
    /// (`ShownKey`) is unchanged, else laid out now and recorded under the
    /// key now, painted or not. None as `lay_out_window`. Runs no Lisp.
    pub(crate) fn window_layout(&mut self, window: Value) -> Result<Option<Laid>> {
        let (width, height) = self.window_body_size(window)?;
        let key = self.shown_key(window, width, height)?;
        let id = self.window(window)?.id;
        if let Some((known, laid)) = self.display_state.laid.get(&id) && *known == key { return Ok(Some(*laid)); }
        let Some((end, shown)) = self.lay_out_window(window)? else { return Ok(None) };
        let byte = shown.base + end.end;
        let b = self.shown_text(self.window(window)?.buffer)?;
        let byte = shown.segments.as_ref().map_or(byte, |segments| shown_end(segments, end.end, b.len_bytes(), |at| b.newline_at(at)));
        let point = self.window_point_byte(window)?;
        let laid = Laid { point: end.point.zip(point).map(|(place, at)| (at, place)),
                          ..laid(&end, byte, shown.base, shown.text.utf8.len(), shown.at_zv, shown.segments.as_deref()) };
        self.display_state.laid.insert(id, (key, laid));
        Ok(Some(laid))
    }
    /// The buffer byte of WINDOW's point, within its accessible text, as
    /// `hscroll_window` reads it; none for a buffer not shown as text.
    fn window_point_byte(&mut self, window: Value) -> Result<Option<usize>> {
        let point = self.window_point_value(window)?.as_integer()?;
        let Ok(b) = self.shown_text(self.window(window)?.buffer) else { return Ok(None) };
        let accessible = b.accessible();
        let byte = b.byte_of_char(coordinates::CharOffset(usize::try_from(point.max(1) - 1).unwrap_or(0)))?.0;
        Ok(Some(byte.clamp(accessible.start.0, accessible.end.0)))
    }
    /// Where point shows in WINDOW's recorded layout (`window_layout`),
    /// while what that read holds, point is still at the byte given, and
    /// its line was laid out from its start (the window's start is not
    /// inside it); none otherwise. Lays nothing out.
    pub(crate) fn laid_point(&mut self, window: Value, point_byte: usize) -> Result<Option<romacs_layout_input::PointPlace>> {
        let (width, height) = self.window_body_size(window)?;
        let key = self.shown_key(window, width, height)?;
        let w = self.window(window)?;
        let (id, buffer, start) = (w.id, w.buffer, w.start);
        let Some(place) = self.display_state.laid.get(&id).filter(|(known, _)| *known == key)
            .and_then(|(_, laid)| laid.point).filter(|&(at, _)| at == point_byte).map(|(_, place)| place) else { return Ok(None) };
        let start = usize::try_from(self.marker_position_value(start)?.integer_value().unwrap_or(1)).unwrap_or(1).max(1);
        let Ok(b) = self.shown_text(buffer) else { return Ok(None) };
        let begv = b.accessible().start.0;
        let start = b.byte_of_char(coordinates::CharOffset(start - 1))?.0;
        let line = crate::window::line_start(b, begv, point_byte);
        Ok((start <= line).then_some(place))
    }
    /// The height of WINDOW's text area as painting lays it out now: its
    /// recorded layout's while its key holds, else its size less its bands
    /// (`painted_band`), laid out alone with no text. None as
    /// `lay_out_window`.
    pub(crate) fn window_text_area_height(&mut self, window: Value) -> Result<Option<f32>> {
        let (width, height) = self.window_body_size(window)?;
        let key = self.shown_key(window, width, height)?;
        let id = self.window(window)?.id;
        if let Some((known, laid)) = self.display_state.laid.get(&id) && *known == key { return Ok(Some(laid.body_height)); }
        if !self.may_lay_out(window)? { return Ok(None); }
        let snapshot = self.alone_snapshot(window, None, None)?;
        let buffer = self.window(window)?.buffer;
        Ok(Some(self.lay_out_alone(snapshot, buffer, Question::default())?.0.body_height))
    }
    /// Whether the end recorded for WINDOW still holds (GNU's Fwindow_end
    /// asks `window_end_valid', `clip_changed' and `window_outdated'):
    /// nothing it showed has changed since, and no `force-window-update'
    /// waits. Point may have moved.
    pub(crate) fn window_end_current(&mut self, window: Value) -> Result<bool> {
        let (width, height) = self.window_body_size(window)?;
        let key = self.shown_key(window, width, height)?;
        let w = self.window(window)?;
        Ok(w.end_valid && self.display_state.previous.contains_key(&w.id)
            && self.display_state.shown.get(&w.id).is_some_and(|shown| shown.ended.as_ref().unwrap_or(&shown.key).same_display(&key)))
    }
    /// Redisplay recorded WINDOW's end from `window_layout' before any
    /// paint: it holds for what the window shows now.
    pub(crate) fn record_end_laid(&mut self, window: Value) -> Result<()> {
        let (width, height) = self.window_body_size(window)?;
        let key = self.shown_key(window, width, height)?;
        let id = self.window(window)?.id;
        if let Some(shown) = self.display_state.shown.get_mut(&id) { shown.ended = Some(key); }
        self.window_mut(window)?.end_valid = true;
        Ok(())
    }
    /// The one entry for row questions: WINDOW's SPAN laid out alone as
    /// painting lays it out, and the text it showed; not recorded. None
    /// with no layout host, and for `Span::Window` until a host lays frames
    /// out (GNU's initial frame counts lines) or for a mini-window not
    /// painted in these faces: its paint splices overlay strings in and
    /// resizes it.
    pub(crate) fn lay_out_rows(&mut self, window: Value, span: Span) -> Result<Option<(romacs_layout_input::WindowEnd, ShownText)>> {
        Ok(self.lay_out_asking(window, span, Ask::default())?.map(|(end, _, shown)| (end, shown)))
    }
    /// `lay_out_rows` as ASK asks, and its answer. Asked at a byte the
    /// text does not show, it answers no cursor.
    pub(crate) fn lay_out_asking(&mut self, window: Value, span: Span, ask: Ask) -> Result<Option<(romacs_layout_input::WindowEnd, Answer, ShownText)>> {
        if !self.has_layout_host() { return Ok(None); }
        let buffer = self.window(window)?.buffer;
        let (mut shown, height) = match span {
            Span::Window => {
                if !self.may_lay_out(window)? { return Ok(None); }
                let (_, height) = self.window_body_size(window)?;
                (self.window_text_kept(window, height, None, true, ask.at)?, None)
            }
            Span::Lines(from, to) | Span::Upto(from, to) => {
                let Ok(b) = self.shown_text(buffer) else { return Ok(None) };
                let zv = b.accessible().end.0;
                let to = match span {
                    Span::Lines(..) if to < zv => b.newline_after(to, zv).map_or(zv, |newline| newline + 1),
                    _ => to.min(zv),
                };
                let mut shown = self.window_text_kept(window, 0, Some(from..to), true, ask.at)?;
                // Unasked, the cursor stands at the text's end: its row says
                // whether the text was truncated there.
                if matches!(span, Span::Upto(..)) && ask.at.is_none() { shown.point_byte = shown.text.utf8.len(); }
                // Taller than all of them: rows of the default face's line or more.
                (shown, Some(1 << 24))
            }
        };
        let unshown = ask.at.is_some_and(|at| at < shown.range.start || at > shown.range.end);
        let mut snapshot = self.alone_snapshot(window, Some(&mut shown), height)?;
        if let Some(width) = ask.width { snapshot.width = width; }
        if let Some(height) = ask.height { snapshot.height = height; }
        let (end, mut answer, snapshot) = self.lay_out_alone(snapshot, buffer, Question { goal: ask.goal })?;
        if unshown { answer.cursor = None; }
        shown.take_back(snapshot);
        Ok(Some((end, answer, shown)))
    }
    /// `lay_out_rows` of WINDOW as it paints itself.
    pub(crate) fn lay_out_window(&mut self, window: Value) -> Result<Option<(romacs_layout_input::WindowEnd, ShownText)>> {
        self.lay_out_rows(window, Span::Window)
    }
    /// Whether `lay_out_window` lays WINDOW out.
    pub(crate) fn may_lay_out(&mut self, window: Value) -> Result<bool> {
        let w = self.window(window)?;
        let (id, mini) = (w.id, w.mini);
        let painted = || self.display_state.previous.contains_key(&id)
            && self.display_state.shown.get(&id).is_some_and(|shown| shown.key.faces == self.display_state.face_revision);
        Ok(self.display_state.hosted && self.has_layout_host() && (!mini || painted()))
    }
    /// WINDOW's snapshot for laying it out alone as painting will: its
    /// width, wrap and fringes, and SHOWN, the text it shows, else none,
    /// moved in (`ShownText::take_back` returns it); its height, vertical
    /// scroll and the bands it paints now (`painted_band`), or with HEIGHT
    /// given that tall, unscrolled and with no bands.
    fn alone_snapshot(&mut self, window: Value, mut shown: Option<&mut ShownText>, height: Option<u32>) -> Result<WindowSnapshot> {
        let (width, body) = self.window_body_size(window)?;
        let w = self.window(window)?;
        let (id, buffer) = (w.id, w.buffer);
        let (bands, height, vscroll) = match height { Some(height) => (false, height, 0), None => (true, body, w.vscroll_px) };
        let (mode_line, mode_line_face, mode_stretches) = if bands { self.painted_band(window, false)? } else { (None, FaceHandle(0), vec![]) };
        let (header_line, header_line_face, header_stretches) = if bands { self.painted_band(window, true)? } else { (None, FaceHandle(0), vec![]) };
        let (tab_width, wrap) = (self.buffer_tab_width(buffer)?, self.window_line_wrap(window, buffer)?);
        // Laying rows out reads the fringes' widths, not their bitmaps.
        let table = self.window_faces(window)?;
        let chrome = self.window_chrome(window, &table, false)?;
        let band_stretches = BandStretches { header_line: header_stretches, mode_line: mode_stretches };
        let faces = if let Some(shown) = shown.as_deref() { shown.faces.published(self.face_table(&shown.table)) } else {
            let t = self.face_table(&table);
            WindowFaces::new(t).published(t)
        };
        let (start_byte, point_byte) = shown.as_deref().map_or((0, 0), |shown| (shown.start_byte, shown.point_byte));
        let empty = || TextSlice { extends: vec![], utf8: String::new(), face_runs: vec![], raw: vec![] };
        let (text, stretches, images, wrap_flips) = match shown.as_deref_mut() {
            Some(s) => (std::mem::replace(&mut s.text, empty()), std::mem::take(&mut s.stretches), std::mem::take(&mut s.images), std::mem::take(&mut s.wrap_flips)),
            None => (empty(), vec![], vec![], vec![]),
        };
        let line_numbers = shown.and_then(|s| s.line_numbers.clone());
        Ok(WindowSnapshot { underline_rules: Default::default(), band_stretches, id, width, height, start_byte, point_byte, buffer_version: 0,
            text, mode_line, mode_line_face, header_line, header_line_face, vscroll_px: vscroll,
            hscroll: self.window_hscroll_px(window, buffer)?, faces, tab_width, wrap, cursor_off: false, cursor: Default::default(),
            stretches, images, wrap_flips, line_numbers, chrome })
    }
    /// GNU's Fwindow_line_height (window.c:2048) for live WINDOW over the
    /// rows painting lays out from its start: LINE nil is point's row,
    /// `header-line' and `mode-line' the bands, an integer the row counted
    /// from the top (from the bottom when negative): (HEIGHT VPOS YPOS
    /// OFFBOT). Nil in batch, before a layout, or with no such row, which
    /// GNU's callers read as "use pos-visible-in-window-p".
    pub(crate) fn window_line_height(&mut self, line: Value, window: Value) -> Result<Value> {
        let noninteractive = self.slot("noninteractive");
        if self.variable_value(noninteractive)? != Value::NIL || !self.display_state.hosted { return Ok(Value::NIL); }
        // Only a window displayed as it now is answers (GNU: its current
        // matrix up to date, its cursor where point is).
        let (width, height) = self.window_body_size(window)?;
        let key = self.shown_key(window, width, height)?;
        let point = self.window_point_value(window)?.as_integer()?;
        let id = self.window(window)?.id;
        if !self.display_state.shown.get(&id).is_some_and(|shown| shown.key.same_display(&key) && shown.point == point) { return Ok(Value::NIL); }
        let Some((end, shown)) = self.lay_out_window(window)? else { return Ok(Value::NIL) };
        let list = |vm: &mut Self, items: [i64; 4]| -> Result<Value> {
            let items = items.map(Value::integer).into_iter().collect::<Result<Vec<_>>>()?;
            Ok(vm.list_value(&items))
        };
        let body = end.body_height;
        // The bands the window last showed.
        let id = self.window(window)?.id;
        let bands = self.display_state.previous.get(&id).map_or((false, false), |s| (s.header_line.is_some(), s.mode_line.is_some()));
        let header = if bands.0 { self.host_band_height(window, true)? } else { 0 };
        if line == self.intern("header-line") {
            return if header > 0 { list(self, [i64::from(header), 0, 0, 0]) } else { Ok(Value::NIL) };
        }
        if line == self.intern("mode-line") {
            if !bands.1 { return Ok(Value::NIL); }
            let height = self.host_band_height(window, false)?;
            return list(self, [i64::from(height), 0, i64::from(header) + body as i64, 0]);
        }
        // Rows past the text's end are empty rows of the default face's
        // height, down to the text area's bottom, as GNU's matrix has them.
        let mut rows: Vec<_> = end.rows.iter().filter(|r| r.y < body).copied().collect();
        // Point's row is a text row, never the filler below the text.
        let cursor = rows.iter().rposition(|r| r.start <= shown.point_byte);
        if shown.at_zv && end.end >= shown.text.utf8.len() {
            // The default face's own height, remapped (text-scale), not the floor.
            let table = self.window_faces(window)?;
            let line = self.face_row_height(vec![self.face_table(&table).face(FaceHandle(0))], vec![0]).unwrap_or_else(|_| self.min_row_height()) as f32;
            let mut y = rows.last().map_or(0.0, |r| r.y + r.height);
            while y < body { rows.push(romacs_layout_input::Row { start: shown.text.utf8.len(), y, height: line }); y += line; }
        }
        let at = if line == Value::NIL {
            match cursor { Some(at) => at, None => return Ok(Value::NIL) }
        } else {
            let Some(n) = line.integer_value() else { return Ok(Value::NIL) };
            let mut i = 0usize;
            while (n < 0 || (i as i64) < n) && i < rows.len() && rows[i].y + rows[i].height < body { i += 1; }
            if i >= rows.len() { return Ok(Value::NIL); }
            match i64::try_from(i).unwrap_or(i64::MAX).checked_add(n + 1) {
                _ if n + 1 >= 0 => i,
                Some(back) if back >= 0 => back as usize,
                _ => return Ok(Value::NIL),
            }
        };
        let row = rows[at];
        let crop = (row.y + row.height - body).max(0.0);
        list(self, [(row.height + row.y.min(0.0) - crop) as i64, at as i64, row.y as i64, crop as i64])
    }
    /// GNU's window_scroll_margin in pixels for WINDOW, whose text area is
    /// BODY pixels tall: `scroll-margin' lines of the frame's, at most a
    /// `maximum-scroll-margin' fraction of the window's lines and less
    /// than half of them.
    pub(crate) fn scroll_margin_px(&mut self, window: Value, body: f32) -> Result<f32> {
        let buffer = self.window(window)?.buffer;
        let margin = self.buffer_variable(buffer, "scroll-margin")?.integer_value().unwrap_or(0);
        if margin <= 0 { return Ok(0.0); }
        let line = self.window_state.line.max(1);
        let lines = (body.max(0.0) as u32 / line) as i64;
        let ratio = self.buffer_variable(buffer, "maximum-scroll-margin")?;
        let ratio = match self.object(ratio) { Ok(Object::Float(f)) => f.clamp(0.0, 0.5), _ => 0.25 };
        let most = ((lines - 1) / 2).min((lines as f64 * ratio) as i64);
        Ok((margin.clamp(0, most.max(0)) * i64::from(line)) as f32)
    }
    /// The buffer bytes point may take in WINDOW without leaving its scroll
    /// margins, at the rows painting lays out from its start (try_window's
    /// and try_cursor_movement's check): from the first row below the top
    /// margin, unless the window starts at BEGV (GNU has no exception for
    /// a window that shows ZV), through the
    /// last row whose top is above the bottom margin, which a partly shown
    /// last row moves up. None without a margin or a layout.
    pub(crate) fn margin_bounds(&mut self, window: Value) -> Result<Option<(usize, usize)>> {
        // Most windows have none: say so before laying anything out.
        let buffer = self.window(window)?.buffer;
        if self.buffer_variable(buffer, "scroll-margin")?.integer_value().is_none_or(|m| m <= 0) { return Ok(None); }
        let Some((end, shown)) = self.lay_out_window(window)? else { return Ok(None) };
        let margin = self.scroll_margin_px(window, end.body_height)?;
        if margin == 0.0 { return Ok(None); }
        let Ok(b) = self.shown_text(self.window(window)?.buffer) else { return Ok(None) };
        let begv = b.accessible().start.0;
        let at_bob = shown.buffer_byte(shown.start_byte) <= begv;
        let body = end.body_height;
        let partial = end.rows.iter().find(|r| r.y < body && r.y + r.height > body).map_or(0.0, |r| body - r.y);
        let byte = |row: Option<&romacs_layout_input::Row>| row.map_or(usize::MAX, |r| shown.buffer_byte(r.start));
        let top = if at_bob { 0 } else { byte(end.rows.iter().find(|r| r.y >= margin)) };
        let bottom = byte(end.rows.iter().find(|r| r.y > body - partial - margin - 1.0));
        Ok(Some((top, bottom)))
    }
    /// The rows WINDOW's buffer shows from the line starting at byte FROM
    /// through the end of byte TO's line, laid out as painting lays them
    /// out in a window as wide as WINDOW and tall enough for them all: each
    /// row's buffer byte, height, and first shown byte. None with no layout
    /// host. The first row starts at FROM, and a row after a
    /// buffer newline just after it, where GNU's motion by lines puts it,
    /// even where invisible text follows; its first shown byte is past that
    /// text, where motion by pixels puts it.
    pub(crate) fn rows_between(&mut self, window: Value, from: usize, to: usize) -> Result<Option<Vec<SpanRow>>> {
        Ok(self.rows_of_span(window, Span::Lines(from, to))?.map(|(rows, _)| rows))
    }
    /// `rows_between` of SPAN, a span of lines, and the window end's point.
    pub(crate) fn rows_of_span(&mut self, window: Value, span: Span) -> Result<Option<(Vec<SpanRow>, Option<romacs_layout_input::PointPlace>)>> {
        let (Span::Lines(from, _) | Span::Upto(from, _)) = span else { return Ok(None) };
        let Some((end, shown)) = self.lay_out_rows(window, span)? else { return Ok(None) };
        let Ok(b) = self.shown_text(self.window(window)?.buffer) else { return Ok(None) };
        let shown_text = shown.text.utf8.as_bytes();
        // A newline of the buffer's characters is the buffer's; one of the
        // elements may be a string's.
        let own = |newline: usize| shown.segments.is_none() || b.newline_at(newline);
        let start = |at: usize| match at.checked_sub(1).filter(|&i| shown_text.get(i) == Some(&b'\n')).map(|i| shown.buffer_byte(i)) {
            Some(newline) if own(newline) => newline + 1,
            None if at == 0 => from,
            _ => shown.buffer_byte(at),
        };
        Ok(Some((end.rows.iter().map(|row| (start(row.start), row.height, shown.buffer_byte(row.start))).collect(), end.point)))
    }
    /// Where point shows on its line in WINDOW, laid out as painting lays
    /// it out (GNU's cursor on its row, which hscroll_window_tree reads).
    /// None without a layout host.
    pub(crate) fn point_place(&mut self, window: Value, point_byte: usize) -> Result<Option<romacs_layout_input::PointPlace>> {
        let Ok(b) = self.shown_text(self.window(window)?.buffer) else { return Ok(None) };
        let begv = b.accessible().start.0;
        let line = crate::window::line_start(b, begv, point_byte);
        // A window's first redisplay places point too.
        Ok(self.lay_out_rows(window, Span::Lines(line, point_byte))?.and_then(|(end, _)| end.point))
    }
    /// What painting SNAPSHOT, which shows BUFFER, alone in a frame of its
    /// size would report, QUESTION's answer, and SNAPSHOT back.
    pub(crate) fn lay_out_alone(&mut self, snapshot: WindowSnapshot, buffer: Value, question: Question) -> Result<(romacs_layout_input::WindowEnd, Answer, WindowSnapshot)> {
        let (width, height) = (snapshot.width, snapshot.height);
        // The alternative families as last observed, unless their conses moved.
        if self.font_alternatives_moved() { self.font_alternative_state()?; }
        let frame = romacs_layout_input::FrameSnapshot { font_selection: self.display_state.font_selection_order,
            font_alternatives: self.display_state.font_alternatives.clone(), fontsets: self.fontset_state(), width, height,
            background_alpha: 1.0, children: vec![], tab_bar: None, chrome: Default::default(), status_bar: None, windows: vec![romacs_layout_input::PlacedWindowSnapshot { buffer_id: None, x: 0, y: 0, snapshot }],
            no_font: self.no_font_display() };
        let (end, answer) = self.host_ask(&frame, buffer, question)?;
        Ok((end, answer, frame.windows.into_iter().next().ok_or("layout host laid out no window")?.snapshot))
    }
    /// The least height a painted row can have: the default face's row
    /// height as the host realizes it, which every row reaches (the frame's
    /// line, set only at a resize, can be taller after the default face
    /// shrinks), else the frame's line. Kept per face revision.
    pub(crate) fn min_row_height(&mut self) -> u32 {
        match self.display_faces() {
            Ok(table) => self.row_floor_of(&table),
            Err(_) => self.window_state.line.max(1),
        }
    }
    /// The least height a row in TABLE's faces can have: its default face's
    /// row height, as `min_row_height'.  Kept per table and face revision.
    pub(crate) fn row_floor_of(&mut self, table: &TableRef) -> u32 {
        let line = self.window_state.line.max(1);
        if !self.has_layout_host() { return line; }
        let revision = self.display_state.face_revision;
        if let Some((known, height)) = self.face_table(table).floor.get() && known == revision { return height; }
        let default = self.face_table(table).face(FaceHandle(0));
        let height = self.face_row_height(vec![default], vec![0]).map_or(line, |height| height.clamp(1, line));
        self.face_table(table).floor.set(Some((revision, height)));
        height
    }
    /// WINDOW's chrome for its text from buffer byte BASE, which reaches
    /// the accessible end when AT_ZV: the boundary indicators' marks.
    fn text_chrome(&mut self, window: Value, table: &TableRef, base: usize, at_zv: bool) -> Result<romacs_layout_input::WindowChrome> {
        let mut chrome = self.window_chrome(window, table, true)?;
        let begv = match self.shown_text(self.window(window)?.buffer) { Ok(b) => b.accessible().start.0, _ => 0 };
        (chrome.indicators.bob, chrome.indicators.eob) = (base <= begv, at_zv);
        Ok(chrome)
    }
    /// WINDOW's text width less its margins, fringes and right divider,
    /// and its height less its bottom divider, as a frame's snapshot gives
    /// them (`snapshot_leaves').
    pub(crate) fn window_text_width(&self, window: Value) -> Result<u32> {
        Ok(self.window_body_size(window)?.0)
    }
    pub(crate) fn window_body_size(&self, window: Value) -> Result<(u32, u32)> {
        let [left, right] = self.window_text_insets(window)?;
        let [_, below] = self.window_dividers(window)?;
        let w = self.window(window)?;
        Ok((w.width.saturating_sub(left + right), w.height.saturating_sub(below)))
    }
    /// The text WINDOW shows from its start, as a snapshot publishes it:
    /// for any window but the mini-window, only the bytes the rows of a
    /// window HEIGHT pixels tall can show, so that a frame costs what its
    /// windows show rather than what their buffers hold. Runs no Lisp.
    /// SPAN, buffer bytes, overrides the start and the rows: the text from
    /// SPAN's start through its end.
    fn window_text(&mut self, window: Value, height: u32, span: Option<std::ops::Range<usize>>) -> Result<ShownText> {
        self.window_text_kept(window, height, span, true, None)
    }
    /// What WINDOW's text asked for HEIGHT and SPAN (`window_text`) is: its
    /// bytes, where it starts and point is, its line labels; and the rows
    /// it has unless a span, the region it highlights and whether it is
    /// the mini-window.
    fn question(&mut self, window: Value, height: u32, span: Option<std::ops::Range<usize>>, at: Option<usize>)
        -> Result<(shown_rows::Question, Option<usize>, Option<std::ops::Range<usize>>, bool)> {
        let w = self.window(window)?;
        let (buffer, start, mini, vscroll) = (w.buffer, w.start, w.mini, w.vscroll_px);
        let start = self
            .marker_position_value(start)?
            .integer_value()
            .unwrap_or(1);
        self.mirror_shown(buffer)?;
        let point = self.window_point_value(window)?.as_integer()?;
        let region = self.snapshot_region(window, buffer, point)?;
        let table = self.display_faces_for(window, buffer)?;
        let floor = self.row_floor_of(&table);
        let (shown, start_byte, start, point_byte, point, at_zv, rows) = {
            let Ok(b) = self.shown_text(buffer) else {
                return Err("Unicode display buffer required".into());
            };
            let (point_byte, point) = match at {
                Some(at) => (at, b.char_of_byte(ByteOffset(at))?.0 as i64 + 1),
                None => (b.byte_of_char(crate::coordinates::CharOffset((point - 1) as usize))?.0, point),
            };
            let start_byte = match &span { Some(span) => span.start, None => b
                .byte_of_char(crate::coordinates::CharOffset((start - 1) as usize))?
                .0 };
            // The mini-window splices overlay strings into its whole buffer.
            // Any other window publishes only the bytes its rows can show, so a
            // frame costs what the window shows, not what its buffer holds.
            let accessible = b.accessible();
            let rows = (span.is_none() && !mini).then(|| height.saturating_add(vscroll).div_ceil(floor) as usize);
            let shown = if let Some(span) = span { span.start.max(accessible.start.0)..span.end.min(accessible.end.0) } else if mini { 0..b.len_bytes() } else {
                crate::window::shown_bytes(b, accessible.start.0..accessible.end.0, start_byte, rows.unwrap_or(0))
            };
            let at_zv = shown.end >= accessible.end.0;
            // The display starts at START_BYTE, SPAN's start when given.
            let start = b.char_of_byte(ByteOffset(start_byte.clamp(accessible.start.0, accessible.end.0)))?.0 as i64 + 1;
            (shown, start_byte, start, point_byte, point, at_zv, rows)
        };
        // Labelled as from START, a span's too: GNU's iterator sizes them
        // from the line it starts on, not from the window's start.
        let labels = if mini { None } else { crate::prim::window_line_numbers(self, window, start).ok().flatten() };
        Ok((shown_rows::Question { shown, start_byte, start, point_byte, point, at_zv, labels }, rows, region, mini))
    }
    /// `window_text`, its rows read from the walk the window keeps when
    /// KEPT (`shown_rows`), else converted afresh; its cursor at buffer
    /// byte AT when given, else at point.
    pub(crate) fn window_text_kept(&mut self, window: Value, height: u32, span: Option<std::ops::Range<usize>>, kept: bool, at: Option<usize>) -> Result<ShownText> {
        let asked = span.clone();
        let (mut question, rows, region, mini) = self.question(window, height, span, at)?;
        let buffer = self.window(window)?.buffer;
        // Where the window shows more than its buffer's characters, it
        // publishes the elements GNU's iterator delivers; where the iterator
        // refuses them, the characters. A window showing line numbers is
        // converted for each question: their width depends on point. A
        // walk is kept only while its window is converted (`keep_walk`):
        // a question outside that keys none.
        let elements = !mini && self.shows_elements(window, buffer, question.shown.clone())?;
        let converting = self.display_state.converting == Some(self.window(window)?.id);
        let keyed = kept && converting && !mini && question.labels.is_none();
        let walk = if elements { self.element_walk(window, &mut question, rows, region.as_ref(), keyed)? } else { None };
        let walk = match walk {
            Some(walk) => walk,
            None => {
                let key = keyed.then(|| self.walk_key(window, region.as_ref(), false)).transpose()?;
                self.walk_over(window, question.shown.clone(), false, region.as_ref(), key)?.ok_or("window text unconverted")?
            }
        };
        let shown = self.shown_from(window, &walk, question)?;
        self.keep_walk(window, walk)?;
        if keyed && self.display_check() { self.check_rows(window, height, asked, &shown)?; }
        Ok(shown)
    }
    /// The element walk QUESTION's rows need, for a window of ROWS rows
    /// unless a span: hidden and replaced newlines end no row, so its text
    /// grows until as many newlines show as the window has rows. None
    /// where GNU's iterator refuses them. Kept by the window when KEYED.
    fn element_walk(&mut self, window: Value, question: &mut shown_rows::Question, rows: Option<usize>, region: Option<&std::ops::Range<usize>>, keyed: bool)
        -> Result<Option<shown_rows::Walk>> {
        let buffer = self.window(window)?.buffer;
        let key = keyed.then(|| self.walk_key(window, region, true)).transpose()?;
        let mut lines = rows.unwrap_or(0);
        loop {
            let Some(walk) = self.walk_over(window, question.shown.clone(), true, region, key.clone())? else { return Ok(None) };
            let Ok(b) = self.shown_text(buffer) else { return Err("Unicode display buffer required".into()) };
            let accessible = b.accessible();
            let to = b.char_of_byte(ByteOffset(question.shown.end))?.0 as i64 + 1;
            let shown = walk.newlines(question, to, question.shown.end >= accessible.end.0);
            let Some(rows) = rows.filter(|&rows| !question.at_zv && shown < rows) else { return Ok(Some(walk)) };
            lines *= 2;
            question.shown = crate::window::shown_bytes(b, accessible.start.0..accessible.end.0, question.start_byte, rows + lines);
            question.at_zv = question.shown.end >= accessible.end.0;
            self.keep_walk(window, walk)?;
        }
    }
    /// produce_stretch_glyph: each RELATIVE space FACTOR times the pixel
    /// width of its glyph C in FACES, among STRETCHES by byte.
    fn relative_stretches(&mut self, relative: Vec<(usize, FaceHandle, char, f64)>, mut faces: Vec<Face>,
                          stretches: &mut Vec<romacs_layout_input::Stretch>) -> Result<()> {
        for (byte, face, c, factor) in relative {
            let input = romacs_layout_input::MeasureInput {
                font_selection: self.display_state.font_selection_order,
                font_alternatives: self.font_alternative_state()?,
                fontsets: self.fontset_state(),
                no_font: self.no_font_display(),
                faces,
                text: TextSlice { extends: vec![], utf8: c.to_string(), face_runs: vec![FaceRun { bytes: 0..c.len_utf8(), face }], raw: vec![] },
            };
            let advance = if self.has_layout_host() { self.host_layout(&input)?.glyphs[0].0 } else { self.window_state.column };
            faces = input.faces;
            let width = romacs_layout_input::StretchWidth::Width { width: (factor * f64::from(advance)) as i64, zero_ok: false };
            let at = stretches.partition_point(|s: &romacs_layout_input::Stretch| s.byte < byte);
            stretches.insert(at, romacs_layout_input::Stretch { byte, width });
        }
        Ok(())
    }
    /// Whether WINDOW shows BUFFER's bytes SHOWN as more than its
    /// characters: text there has a `display' or `invisible' property, maybe
    /// through a category or an alias, or an overlay there has one, or a
    /// string to show.
    fn shows_elements(&mut self, window: Value, buffer: Value, shown: std::ops::Range<usize>) -> Result<bool> {
        use crate::known::Known;
        let display = [Known::Display, Known::Invisible].map(|k| self.known_symbol(k));
        let keys = [Known::Display, Known::Invisible, Known::BeforeString, Known::AfterString].map(|k| self.known_symbol(k));
        let names = [Known::Display, Known::Invisible, Known::Category].map(|k| self.known_symbol(k));
        let Ok(b) = self.shown_text(buffer) else { return Ok(false) };
        let (at, end) = (ByteOffset(shown.start), ByteOffset(shown.end));
        // An overlay ending at the start shows its after-string there, one
        // starting at the end its before-string: the characters around.
        let low = b.char_start_before(shown.start);
        let high = b.byte_at(shown.end).map_or(shown.end, |lead| shown.end + utf8_width(lead));
        let around = ByteOffset(low)..ByteOffset(high);
        for name in names {
            if b.properties.is_empty() { break; }
            let Some(key) = crate::properties::Key::of(name) else { continue };
            if b.properties.get_property(at, key).is_some() || b.properties.next_single_change(at, key, end) < end { return Ok(true); }
        }
        let (aliases, defaults) = self.textget_variables();
        for entry in self.list_values(aliases)? {
            if self.cons_pair(entry).is_ok_and(|(key, _)| display.contains(&key)) { return Ok(true); }
        }
        if defaults != Value::NIL { return Ok(true); }
        let mut found = false;
        let mut overlays = vec![];
        self.visit_overlays_in(buffer, around, |overlay, _| overlays.push(overlay))?;
        for overlay in overlays {
            if !self.overlay_applies_to(overlay, window) { continue; }
            for key in keys { found |= self.overlay_get(overlay, key)? != Value::NIL; }
        }
        // A character GNU shows as an escape, a control sequence, a box or a
        // display table's glyphs: the elements carry them, each glyph in
        // its own face, for the host to paint and measure as GNU shows them.
        if !found {
            // Printable ASCII, newlines and TABs show as themselves: only
            // other bytes, or a display table, need the iterator's look.
            let Ok(b) = self.shown_text(buffer) else { return Ok(false) };
            let plain = b.chunks_in(shown.clone()).all(plain_bytes);
            let tables = [Known::BufferDisplayTable, Known::StandardDisplayTable].into_iter()
                .map(|k| { let slot = self.known_slot(k); self.value_in_buffer(slot, buffer) })
                .any(|v| v.is_ok_and(|v| v != Value::NIL && v != Value::UNBOUND));
            if !plain || tables { found = crate::prim::window_text_shows_glyphs(self, window, shown.start, shown.end).unwrap_or(false); }
        }
        Ok(found)
    }
    /// Record SNAPSHOT as its window's last publication.
    fn publish_window(&mut self, mut snapshot: WindowSnapshot) -> WindowSnapshot {
        // The owned last publication also covers mutation paths with specialised
        // fast dispatch (point moves, regexp, yank), without retaining GC handles.
        // Keyed per window: one shared snapshot made each window compare
        // against whichever window published last, so alternating between
        // two unchanged windows repainted the frame every time.
        let id = snapshot.id;
        if let Some(previous) = self.display_state.previous.get(&id) {
            // A table grows as other windows show faces: that changes nothing here.
            let changed = !previous.lays_out_like(&snapshot) || previous.cursor_off != snapshot.cursor_off;
            if changed {
                self.display_state.version += 1;
            }
        } else {
            // A window's first publication is itself a change.
            self.display_state.version += 1;
        }
        snapshot.buffer_version = self.display_state.version;
        self.display_state.previous.insert(id, snapshot.clone());
        snapshot
    }
    /// The slots of `DISPLAY_VARIABLES`, resolved by name once while no
    /// slot names another symbol (`Vm::special_changes`): every
    /// `shown_key` reads them all.
    fn display_variable_slots(&mut self) -> [usize; DISPLAY_VARIABLES.len()] {
        if let Some((key, slots)) = self.display_state.variable_slots && key == self.special_changes { return slots; }
        let slots = DISPLAY_VARIABLES.map(|name| self.slot(name));
        self.display_state.variable_slots = Some((self.special_changes, slots));
        slots
    }
    /// WINDOW's `KeyHead`.
    fn key_head(&mut self, window: Value) -> Result<KeyHead> {
        let w = self.window(window)?;
        let (buffer, start, shows) = (w.buffer, w.start, w.shows);
        let start = self.marker_position_value(start)?.integer_value().unwrap_or(1);
        let modiff = self.buffer_state(buffer)?.modiff;
        let object = self.object(buffer)?;
        let accessible = crate::text_access::TextRef::of(object).map_or((0, 0), |text| {
            let r = text.accessible();
            (r.start.0, r.end.0)
        });
        let selected = self.selected_window_value()?;
        Ok(KeyHead {
            collections: self.gc_stats.collections,
            overlays: self.overlay_store(buffer).map_or(0, |store| store.overlay_revision),
            hosted: self.display_state.hosted,
            buffer,
            shows,
            selected_id: self.window(selected).map_or(0, |w| w.id),
            selected,
            modiff,
            accessible,
            start,
        })
    }
    /// Whether window ID's published key was built with HEAD.
    fn key_headed(&self, id: u64, head: &KeyHead) -> bool {
        self.display_state.shown.get(&id).is_some_and(|shown| head.heads(&shown.key))
    }
    /// What WINDOW's snapshot reads besides point, cursor and mode line.
    fn shown_key(&mut self, window: Value, width: u32, height: u32) -> Result<ShownKey> {
        let head = self.key_head(window)?;
        self.shown_key_from(head, window, width, height)
    }
    /// Window ID's key, None as soon as its head differs from the one it
    /// was published with: the redisplay trigger's read, which then needs
    /// no display variable.
    fn shown_key_if_headed(&mut self, id: u64, window: Value, width: u32, height: u32) -> Result<Option<ShownKey>> {
        let head = self.key_head(window)?;
        if !self.key_headed(id, &head) { return Ok(None); }
        self.shown_key_from(head, window, width, height).map(Some)
    }
    /// WINDOW's key from its HEAD.
    fn shown_key_from(&mut self, head: KeyHead, window: Value, width: u32, height: u32) -> Result<ShownKey> {
        let w = self.window(window)?;
        let (x, hscroll, vscroll) = (w.x, w.hscroll, w.vscroll_px);
        let (min_hscroll, suspended) = (w.min_hscroll, w.suspend_auto_hscroll);
        let root = self.frame(self.top_frame(w.frame)).map_or(Value::UNBOUND, |f| f.root);
        let root = self.window(root).map_or((0, 0), |r| (r.x, r.width));
        let buffer = head.buffer;
        let mark = match self.buffer_mark_value(buffer) {
            Some(marker) => self.marker_position_value(marker)?,
            None => Value::NIL,
        };
        let terminal = self.terminal_bindings.iter().find(|binding| binding.contains_buffer(buffer))
            .map(|binding| (binding.session, binding.revision));
        let slots = self.display_variable_slots();
        let saved = self.buffer_cell();
        self.set_buffer_cell(buffer);
        let variables = slots.map(|slot| self.variable_value(slot).unwrap_or(Value::UNBOUND));
        self.set_buffer_cell(saved);
        let header = crate::window::Windows::new(self).header_line_format(window).map_err(crate::forwarded::fault_text)?;
        let KeyHead { collections, overlays, hosted, shows, selected_id, selected, modiff, accessible, start, .. } = head;
        Ok(ShownKey {
            collections,
            overlays,
            hosted,
            buffer,
            shows,
            selected_id,
            selected,
            modiff,
            accessible,
            start,
            mark,
            native_region: self.native_region_asked(window)?,
            terminal,
            geometry: (x, width, height, hscroll, vscroll),
            min_hscroll,
            suspended,
            chrome: {
                let top = self.top_frame(self.window(window)?.frame);
                let pane = self.frame_parameter_of(top, "romacs-pane-chrome")?.is_some_and(|v| v != Value::NIL);
                let w = self.window(window)?;
                (self.window_fringe_widths(window)?, [w.left_margin, w.right_margin], w.fringes_outside_margins, pane)
            },
            root,
            metrics: (self.window_state.line, self.window_state.column),
            faces: self.display_state.face_revision,
            table: self.display_faces_for(window, buffer)?.id(),
            tables: self.table_edits(&variables),
            variables,
            header,
        })
    }
    /// The char tables VARIABLES, a key's, name and the tables they inherit
    /// from, each with its edits.
    fn table_edits(&self, variables: &[Value]) -> TableEdits {
        let mut edits = TableEdits::default();
        for index in ROW_TABLES {
            let mut table = variables[index];
            // `set-char-table-parent' refuses a cycle.
            while let Some(Object::CharTable(t)) = self.object_if(table) {
                edits.push(t.edits());
                table = t.parent();
            }
        }
        edits
    }
    /// Note VALUE, a list or vector a window's conversion read, for the
    /// window to be reused only while it is as it was (`read_as_published').
    pub(crate) fn note_read(&mut self, value: Value) {
        let mutable = self.cons_pair(value).is_ok() || matches!(self.object_if(value), Some(Object::Vector(_)));
        if mutable && self.display_state.converting.is_some() {
            self.display_state.read.push(value);
        }
    }
    /// Note that a window's conversion read a form's or a variable's value:
    /// it is not reused.
    pub(crate) fn note_unknown(&mut self) {
        if self.display_state.converting.is_some() { self.display_state.read_unknown = true; }
    }
    /// Note that a window's conversion showed a string: the window is reused
    /// only until some string is written in place. A window that shows none
    /// is reused whatever other code writes.
    pub(crate) fn note_string(&mut self) {
        if self.display_state.converting.is_some() { self.display_state.read_strings = true; }
    }
    /// VALUE, a list or a vector of glyphs, as data: none where it is too
    /// large or holds what no copy compares.
    fn read_copy(&self, value: Value) -> Option<BoundedDatum> {
        match self.object_if(value) {
            Some(Object::Vector(items)) => {
                let items = items.iter().map(|item| BoundedDatum::from_graph(&Graph(self), item.0).ok().map(|d| (*d).clone())).collect::<Option<Vec<_>>>()?;
                BoundedDatum::new(&romacs_face::Datum::List(items)).ok()
            }
            _ => BoundedDatum::from_graph(&Graph(self), value.0).ok(),
        }
    }
    /// Copies of what the conversion under way read (`note_read') and of the
    /// lists KEY's variables name, with their values: none where one has no
    /// copy, and the window is not reused.
    fn read_copies(&mut self, key: &ShownKey) -> Option<Vec<(Value, BoundedDatum)>> {
        let lists: Vec<Value> = ROW_LISTS.iter().map(|&index| key.variables[index]).filter(|&value| self.cons_pair(value).is_ok()).collect();
        let mut read = std::mem::take(&mut self.display_state.read);
        read.sort_unstable_by_key(|value| value.0);
        read.dedup();
        if std::mem::take(&mut self.display_state.read_unknown) { return None; }
        read.into_iter().chain(lists).map(|value| Some((value, self.read_copy(value)?))).collect()
    }
    /// What the conversion that published SNAPSHOT under KEY read that changes
    /// in place: copies of its lists (`read_copies'), and the string writes and
    /// image removals so far where it showed a string or an image.
    fn reads_of(&mut self, key: &ShownKey, snapshot: &WindowSnapshot) -> (Option<Vec<(Value, BoundedDatum)>>, Option<u64>, Option<u64>) {
        let strings = self.display_state.read_strings.then_some(self.display_state.string_writes);
        let images = snapshot.images.iter().any(|image| image.surface == 0).then(|| self.images.removals());
        (self.read_copies(key), strings, images)
    }
    /// What the window's last conversion read in lists, vectors and strings
    /// is as it was. Their values are not rooted: a collection that could have moved
    /// or freed one moved the key (`ShownKey::collections').
    pub(crate) fn read_as_published(&self, id: u64) -> bool {
        self.display_state.shown.get(&id).is_some_and(|shown| shown.strings.is_none_or(|writes| writes == self.display_state.string_writes)
            && shown.images.is_none_or(|removals| removals == self.images.removals())
            && shown.read.as_ref().is_some_and(|read| read.iter().all(|(value, copy)| self.read_copy(*value).as_ref() == Some(copy))))
    }
    /// GNU redisplay's shortcut for the window in ROOT when nothing it shows
    /// changed since its last full snapshot (`ShownKey`) and point is where
    /// it was or inside rows the last layout showed whole: its text, faces
    /// and start stand, and only its mode line is evaluated again, so a
    /// blink or a cursor motion draws only the cursor and the mode line
    /// (try_cursor_movement). None when a full redisplay is due.
    fn reuse_shown(&mut self, root: usize, slot: usize, width: u32, height: u32) -> Result<Option<WindowSnapshot>> {
        let window = self.var(root);
        let w = self.window(window)?;
        let (id, mini, forced, cursor_off) = (w.id, w.mini, w.force_start, w.cursor_off);
        if forced || !self.display_state.previous.contains_key(&id) {
            return Ok(None);
        }
        let Some(shown_point) = self.display_state.shown.get(&id).map(|s| s.point) else {
            return Ok(None);
        };
        let key = self.shown_key(window, width, height)?;
        if self.display_state.shown.get(&id).is_none_or(|s| s.key != key) || !self.read_as_published(id) {
            return Ok(None);
        }
        let point = self.window_point_value(window)?.as_integer()?;
        let mut snapshot = self.display_state.previous[&id].clone();
        snapshot.cursor_off = cursor_off;
        // The frame's `cursor-type' is no part of the key.
        let buffer = self.window(window)?.buffer;
        snapshot.cursor = self.window_cursor_kinds(window, buffer)?;
        if mini {
            // No mode line: a mini-window with point unmoved is as it was.
            return Ok((point == shown_point).then_some(snapshot));
        }
        if point != shown_point {
            let region = key.variables[MARK_ACTIVE] != Value::NIL && key.variables[TRANSIENT_MARK_MODE] != Value::NIL;
            // Line numbers count by what they show there.
            if region || snapshot.line_numbers.is_some() {
                return Ok(None);
            }
            // Point's row must be one the last paint showed whole, and its
            // cursor in the text area: the point-visibility step's checks.
            let Ok(b) = self.shown_text(key.buffer) else { return Ok(None) };
            let byte_of = |pos: i64| b.byte_of_char(crate::coordinates::CharOffset((pos - 1).max(0) as usize)).map(|at| at.0);
            let point_byte = byte_of(point)?;
            let (start_byte, offset) = if self.display_state.segments(id).is_some() {
                // Display elements place the cursor: on an element at point.
                let shown = self.display_state.shown.get(&id).and_then(|shown| shown.elements.as_ref());
                let Some(offset) = shown.and_then(|elements| elements.at_point(point)) else { return Ok(None) };
                (byte_of(key.start)?, offset)
            } else {
                let base = self.display_state.base(id);
                (base + snapshot.start_byte, point_byte.wrapping_sub(base))
            };
            if offset > snapshot.text.utf8.len() || !self.point_on_visible_rows(window, start_byte, point_byte)?
                || self.hscroll_window(window, Some((&snapshot, offset)))? {
                return Ok(None);
            }
            snapshot.point_byte = offset;
        }
        let Some(bands) = self.fresh_bands(root, slot, width, height, &key)? else { return Ok(None) };
        bands.apply(&mut snapshot);
        let picture = pane_picture(self.window(self.var(root))?);
        let Some(shown) = self.display_state.shown.get_mut(&id) else { return Ok(None) };
        (shown.point, shown.built) = (point, picture);
        Ok(Some(snapshot))
    }
    /// The bands of the window in ROOT expanded again over its last full
    /// snapshot's record KEY, as reuse paints them (`reuse_shown'), with
    /// the faces they ask for; None when their Lisp changed what the window
    /// shows or what the record rests on, so a full redisplay is due.
    fn fresh_bands(&mut self, root: usize, slot: usize, width: u32, height: u32, key: &ShownKey) -> Result<Option<FreshBands>> {
        let id = self.window(self.var(root))?.id;
        // Face and font changes, `force-window-update' and new faces advance
        // the display version and drop the records this reuse rests on.
        let version = self.display_state.version;
        let bands = self.redisplay_and_build_mode_line(root, slot, height, false)?;
        // The band's Lisp may have changed what the window shows, or
        // collected and moved the window: only ROOT's traced copy is current.
        if self.gc_stats.collections != key.collections || self.display_state.version != version
            || !self.display_state.previous.contains_key(&id) {
            return Ok(None);
        }
        let window = self.var(root);
        if self.shown_key(window, width, height)? != *key {
            return Ok(None);
        }
        let (face, header_face) = (self.mode_line_face_name(window)?, self.header_line_face_name(window)?);
        let table = self.window_faces(window)?;
        // A remapping changes the table with no change of face: the
        // reused text's handles index the table it was published with.
        if self.display_state.shown.get(&id).map(|shown| shown.table) != Some(table.id()) { return Ok(None); }
        let (mode_line, header_line, band_stretches) = self.band_slices(root, &table, bands, &face, &header_face)?;
        let ft = self.face_table(&table);
        let mode_line_face = self.named(ft, &face).ok_or("mode-line face required")?;
        let header_line_face = self.named(ft, &header_face).ok_or("header-line face required")?;
        // The bands may have asked for faces the published list predates.
        let known = self.display_state.previous.get(&id).map_or(0, |p| p.faces.len());
        let added = ft.faces.borrow().get(known..).unwrap_or(&[]).to_vec();
        Ok(Some(FreshBands { mode_line, header_line, band_stretches, mode_line_face, header_line_face, added }))
    }
    /// The row of FACES for a `face' property VALUE: a face symbol's own
    /// row, and for a list of faces or an attribute list a row merged as
    /// GNU's C merges them (xfaces.c merge_face_ref), added once per value
    /// to FACES and MERGED. What the display cannot realize shows as default.
    fn face_handle(&self, table: &FaceTable,
                   merged: &mut std::collections::HashMap<u64, FaceHandle>, value: Value) -> FaceHandle {
        let graph = Graph(self);
        match graph.view(value.0) {
            NodeView::Symbol(name) => return self.named(table, name).unwrap_or(FaceHandle(0)),
            NodeView::Cons(..) => {}
            _ => return FaceHandle(0),
        }
        if let Some(&handle) = merged.get(&value.0) { return handle; }
        let face = BoundedDatum::from_graph(&graph, value.0).ok()
            .and_then(|datum| romacs_face::remap::parse_face_ref(&datum).ok())
            .and_then(|face_ref| {
                face_of_attrs(&self.realized_ref(table, &face_ref), "merged face").ok()
            });
        let handle = match face {
            Some(face) => table.add(face),
            None => FaceHandle(0),
        };
        merged.insert(value.0, handle);
        handle
    }
    /// prepare_menu_bars's WINDOWS: nil while only the selected window
    /// needs redisplay; else, once a buffer or the selection changed, those
    /// that do (needs_no_redisplay): every window showing that buffer, the
    /// windows selection left and reached, one whose point moved, or all, the
    /// mini-window too, when a window's size did; t for a window not shown
    /// yet, as GNU for a change to the frame.
    pub(crate) fn pre_redisplay_windows(&mut self) -> Result<Value> {
        let (selected, leaves, windows) = (self.selected_window_value()?, self.leaf_windows()?, self.displayed_windows());
        let (mut buffers, mut picked, mut moved, mut all) = (vec![], vec![], vec![], false);
        for &window in &windows {
            let (width, height) = self.window_body_size(window)?;
            let key = self.shown_key(window, width, height)?;
            let point = self.window_point_value(window)?.integer_value();
            let id = self.window(window)?.id;
            let hooked = self.display_state.hooked.as_ref();
            match hooked.unwrap_or(&self.display_state.shown).get(&id) {
                // A collection may have moved what a saved key names.
                Some(shown) if hooked.is_some() && shown.key.collections != key.collections => all = true,
                Some(shown) if !shown.key.same_size(&key) => all = true,
                Some(shown) if shown.key.same_display(&key) => {
                    // Selection flags the window it left and the one it reached.
                    if shown.key.selected_id != key.selected_id && [shown.key.selected_id, key.selected_id].contains(&id) { picked.push(window); }
                    else if point != Some(shown.point) { moved.push(window); }
                }
                Some(_) => buffers.push(key.buffer),
                // A mini-window or child frame's window keeps no record.
                None if !leaves.contains(&window) => {}
                None => return Ok(Value::TRUE),
            }
        }
        // Point alone asks for nothing beyond the selected window.
        if buffers.is_empty() && picked.is_empty() && !all { return Ok(Value::NIL); }
        let list: Vec<Value> = windows.into_iter().filter(|&v| all || picked.contains(&v) || moved.contains(&v)
            || self.window(v).is_ok_and(|w| buffers.contains(&w.buffer))).collect();
        if list.iter().all(|&w| w == selected) { return Ok(Value::NIL); }
        Ok(self.list_value(&list))
    }
    /// Fredisplay's part VM2 does inside a command (VM2-REDISPLAY1): each
    /// live window's point visibility (`keep_point_visible'), its buffer
    /// current and at the text height the next layout gives it, so
    /// `window-start' and `window-end' answer what the screen will show
    /// once the command ends: isearch's lazy highlighting, after `sit-for',
    /// highlights the window the match scrolled into view. Only once a host
    /// lays the frame out; nothing is painted.
    pub(crate) fn redisplay_point_visibility_now(&mut self) -> Result<()> {
        if !self.redisplays() { return Ok(()); }
        let root = self.slot("#:vm2-redisplay-window");
        let saved = self.slot("#:vm2-redisplay-saved-buffer");
        self.set_var(saved, self.buffer_cell());
        let outcome = self.redisplay_point_visibility_windows(root);
        if self.buffer_state(self.var(saved)).is_ok_and(|b| b.live) {
            self.set_buffer_cell(self.var(saved));
        }
        self.set_var(saved, Value::UNBOUND);
        self.set_var(root, Value::UNBOUND);
        outcome
    }
    fn redisplay_point_visibility_windows(&mut self, root: usize) -> Result<()> {
        for v in self.leaf_windows()? {
            // Lisp one window's visibility runs may delete a later one.
            if !matches!(self.object_if(v), Some(Object::Window(w)) if w.live()) { continue; }
            let w = self.window(v)?;
            if w.mini || w.height == 0 { continue; }
            let [_, below] = self.window_dividers(v)?;
            let height = self.window(v)?.height.saturating_sub(below);
            // As redisplay_window_inner: less the mode and header lines.
            let format = self.window_band_format(v)?;
            let header = crate::window::Windows::new(self).header_line_format(v).map_err(crate::forwarded::fault_text)?;
            let bands = self.window_state.line * (u32::from(format.is_some()) + u32::from(header != Value::NIL));
            self.set_var(root, v);
            self.set_buffer_cell(self.window(v)?.buffer);
            self.keep_point_visible(v, height.saturating_sub(bands))?;
        }
        Ok(())
    }
    /// GNU `redisplay_window` order for one window: make its buffer current,
    /// keep point visible, then `display_mode_line` (`src/xdisp.c:28200`)
    /// with that window's own -- possibly buffer-local -- `mode-line-format`.
    /// The window in ROOT's mode line, after its point visibility and
    /// fontification when LAYOUT (its start and text may have changed).
    fn redisplay_and_build_mode_line(&mut self, root: usize, buffer_slot: usize, height: u32, layout: bool) -> Result<Bands> {
        let saved = self.slot("#:vm2-band-saved-current-buffer");
        self.set_var(saved, self.buffer_cell());
        self.set_buffer_cell(self.var(buffer_slot));
        self.display_state.building_band = true;
        let outcome = self.redisplay_window_inner(root, buffer_slot, height, layout);
        self.display_state.building_band = false;
        if self.buffer_state(self.var(saved)).is_ok_and(|b| b.live) {
            self.set_buffer_cell(self.var(saved));
        }
        self.set_var(saved, Value::UNBOUND);
        outcome
    }
    fn redisplay_window_inner(&mut self, root: usize, buffer_slot: usize, height: u32, layout: bool) -> Result<Bands> {
        if self.window(self.var(root))?.mini {
            if !layout { return Ok(Bands::default()); }
            let plan = self.fontify_plan(root, buffer_slot)?;
            return self.redisplay_window_fontify(root, buffer_slot, height, plan, Ahead::Not).map(|_| Bands::default());
        }
        // Convert before entering Lisp: neither traversal tails nor environments
        // are retained as untraced heap Values across a collecting :eval. An
        // object with no source spelling displays as GNU's *invalid* where it
        // is itself an element (`mode_line_form`).
        let window = self.var(root);
        let format = self.window_band_format(window)?;
        // The header line window_wants_header_line gives the window, its
        // parameter's or its buffer's format.
        let header = crate::window::Windows::new(self).header_line_format(window).map_err(crate::forwarded::fault_text)?;
        let header = (header != Value::NIL).then(|| self.mode_line_form(header));
        let band_height = self.window_state.line * (u32::from(format.is_some()) + u32::from(header.is_some()));
        let text_height = height.saturating_sub(band_height);
        if layout {
            // What the window showed from its start is fontified before it
            // is laid out again, as GNU's iterator fontifies what it lays
            // out: one layout then serves point's visibility and the range
            // shown.
            let plan = self.fontify_plan(root, buffer_slot)?;
            let ahead = match plan { Some(Plain::No) => self.fontify_ahead(root, buffer_slot)?, _ => Ahead::Not };
            if matches!(ahead, Ahead::Gone) { return Ok(Bands::default()); }
            self.keep_point_visible(self.var(root), text_height)?;
            if !self.redisplay_window_fontify(root, buffer_slot, text_height, plan, ahead)? {
                return Ok(Bands::default());
            }
        }
        if format.is_none() && header.is_none() { return Ok(Bands::default()); }
        let state = self.mode_line_state(root, buffer_slot, text_height)?;
        let [header_line, mode_line] = self.expand_bands(root, buffer_slot, &state, [header.as_ref(), format.as_ref()])?;
        Ok(Bands { header_line, mode_line })
    }
    /// The mode-line FORMS (header line, mode line) of the window in ROOT
    /// showing the buffer in BUFFER_SLOT, the current one, expanded over
    /// STATE as GNU's display_mode_lines expands them: with the window's
    /// point in its buffer and the window selected.
    fn expand_bands(&mut self, root: usize, buffer_slot: usize, state: &mode_line::SpecState,
                               forms: [Option<&Form>; 2]) -> Result<[Option<mode_line::Band>; 2]> {
        // GNU redisplay_window installs a non-selected window's point before
        // display_mode_lines (xdisp.c:20620-20641), then restores buffer point
        // (21626-21645). Do this after visibility has finalized window-point:
        // that pass can move the window marker for a forced window-start.
        let buffer = self.var(buffer_slot);
        self.mirror_shown(buffer)?;
        let Ok(b) = self.shown_text(buffer) else {
            return Err("Unicode display buffer required".into());
        };
        let begv = b.char_of_byte(b.accessible().start)?.0 + 1;
        let zv = b.char_of_byte(b.accessible().end)?.0 + 1;
        // The buffer's own point, as GNU saves PT: a unibyte buffer's display
        // mirror shows a point past ZV clipped, which must not come back.
        let text = self.text(buffer)?;
        let saved_point = text.char_of_byte(text.point())?;
        let real_selected = self.selected_window_value()?;
        if self.var(root) != real_selected {
            let point = self.window_point_value(self.var(root))?.as_integer()?;
            let point = Value::integer(point.clamp(begv as i64, zv as i64))?;
            self.set_buffer_point_for_window(self.var(root), point)?;
        }
        // GNU display_mode_lines (xdisp.c:28114-28156) selects W only
        // while evaluating its band, without select-window's point effects.
        // The saved selection is a slot root; the temporary selection belongs
        // to the Frame, so both edges move with a collecting :eval.
        let saved = self.slot("#:vm2-band-saved-selected-window");
        self.set_var(saved, real_selected);
        self.frame_mut(self.frame_value_peek())?.selected = self.var(root);
        // display_mode_lines builds the header line before the mode line.
        let outcome = (|| Ok([
            forms[0].map(|form| self.mode_line_band(form, state)).transpose()?,
            forms[1].map(|form| self.mode_line_band(form, state)).transpose()?,
        ]))();
        self.frame_mut(self.frame_value_peek())?.selected = self.var(saved);
        self.set_var(saved, Value::UNBOUND);
        // Resolve the traced buffer again after collecting :eval, restoring
        // by character position if Lisp changed its text. As GNU's restore
        // (xdisp.c redisplay_window) does in either kind of buffer, a saved
        // point before BEGV goes to BEGV and one beyond ZV to the true end, Z.
        let buffer = self.var(buffer_slot);
        let mut text = self.text_mut(buffer)?;
        let read = text.read();
        let accessible = read.accessible();
        let point = if saved_point < read.char_of_byte(accessible.start)? {
            accessible.start
        } else if saved_point > read.char_of_byte(accessible.end)? {
            ByteOffset(read.len_bytes())
        } else {
            read.byte_of_char(saved_point)?
        };
        text.set_point(point);
        // snapshot_window_inner chooses the band face after restoration,
        // using the real selection, not the temporary evaluation context.
        outcome
    }
    /// GNU `handle_fontified_prop` (`xdisp.c:4667`) from START to END of
    /// the current buffer, which WINDOW shows (`fontify_walk`): a signal
    /// from a function is logged and never ends redisplay, and any other
    /// failure becomes a display diagnostic. False when
    /// `fontification-functions` is nil or the walk finds nowhere to call
    /// it (`fontify_next`), so no Lisp ran.
    fn fontify_range(&mut self, window: Value, start: usize, end: usize) -> Result<bool> {
        let functions = self.slot("fontification-functions");
        if self.variable_value(functions)? == Value::NIL {
            return Ok(false);
        }
        let at = |n: usize| i64::try_from(n).unwrap_or(i64::MAX);
        let first = match crate::prim::fontify_next(self, window, at(start), at(end), false) {
            Ok(Some(first)) => first,
            // Nothing to call at: no Lisp runs.
            Ok(None) => return Ok(false),
            Err(_) => {
                self.display_state.diagnostics.get_mut().push("fontification: the walk could not start".into());
                return Ok(false);
            }
        };
        if let Err(error) = self.fontify_walk(window, first, at(end)) {
            self.display_state.diagnostics.get_mut().push(format!("fontification: {error}"));
        }
        // Lisp ran: no row converted before it stands, whatever it touched.
        self.display_state.walks.clear();
        Ok(true)
    }
    /// Fontify the rows the window shows, then re-derive what that Lisp may
    /// have changed: the window's buffer, which becomes current again as GNU
    /// restores it after `fontification-functions`. Text or a window start
    /// the Lisp changed can bring other rows into view, so the whole range
    /// is fontified again, a bounded number of times as GNU's redisplay
    /// retries. Faces alone it changed can show text past the end walked (a
    /// smaller face): that text is fontified as GNU's iterator fontifies
    /// what it reaches, while the end keeps growing, which point-max bounds.
    /// False if Lisp deleted the window.
    /// PLAN is the window's `fontify_plan`; AHEAD, what `fontify_ahead`
    /// walked, its first pass: what follows walks only what the layout shows
    /// past it.
    fn redisplay_window_fontify(&mut self, root: usize, buffer_slot: usize, text_height: u32, plan: Option<Plain>, ahead: Ahead) -> Result<bool> {
        match plan {
            None | Some(Plain::Kept) => return Ok(true),
            Some(Plain::First) => {
                let Some(view) = self.treesit_view_tree(root, buffer_slot, text_height)? else {
                    self.treesit_stopgap(root, text_height)?;
                    return Ok(true);
                };
                let shown = self.redisplay_window_fontify_range(root, buffer_slot, text_height, Ahead::Not);
                Vm::treesit_view_end(view);
                return shown;
            }
            Some(Plain::No) => {}
        }
        self.redisplay_window_fontify_range(root, buffer_slot, text_height, ahead)
    }
    /// Fontify the rows the window in ROOT shows, the walk
    /// `redisplay_window_fontify' describes.
    fn redisplay_window_fontify_range(&mut self, root: usize, buffer_slot: usize, text_height: u32, ahead: Ahead) -> Result<bool> {
        let mut range = self.displayed_range(self.var(root), text_height)?;
        if let (Ahead::Done { start, end, state }, Some((from, to))) = (ahead, range)
            && from == start && self.window_text_state(root)? == state {
            range = (to > end).then_some((end, to));
        }
        let mut tries = 1;
        while let Some((start, end)) = range {
            let shown = self.window_text_state(root)?;
            let ran = self.fontify_range(self.var(root), start, end)?;
            let w = self.window(self.var(root))?;
            if !w.live() {
                return Ok(false);
            }
            let buffer = w.buffer;
            self.set_var(buffer_slot, buffer);
            self.set_buffer_cell(buffer);
            let now = self.window_text_state(root)?;
            if !ran || now == shown {
                break;
            }
            let next = self.displayed_range(self.var(root), text_height)?;
            range = if (now.1, now.2) == (shown.1, shown.2) {
                // Only properties changed: the text now in view past END.
                next.filter(|&(_, later)| later > end).map(|(_, later)| (end, later))
            } else if tries < 3 {
                tries += 1;
                next
            } else {
                None
            };
        }
        Ok(true)
    }
    /// How the window in ROOT fontifies this frame, decided once a frame
    /// (`treesit_parse_pending` keeps count): None when
    /// `fontification-functions` is nil, the text then shown as it is.
    fn fontify_plan(&mut self, root: usize, buffer_slot: usize) -> Result<Option<Plain>> {
        let functions = self.slot("fontification-functions");
        if self.variable_value(functions)? == Value::NIL {
            if let Some(text) = self.treesit_text_of(self.var(buffer_slot))? { text.unshown.fontified(); }
            return Ok(None);
        }
        self.treesit_parse_pending(root, buffer_slot).map(Some)
    }
    /// Fontify ahead of its layout the text the window in ROOT showed when
    /// last laid out (its record, `Laid`) from the same start of the same
    /// buffer in the same size, through that layout's end, where a layout
    /// will answer (`may_lay_out`) and the start stands: forced, or point
    /// within that text. The layout that follows reads the faces it paints
    /// with, so one serves point's visibility and the range shown alike;
    /// with no such record the window fontifies after its layout.
    fn fontify_ahead(&mut self, root: usize, buffer_slot: usize) -> Result<Ahead> {
        let window = self.var(root);
        if !self.may_lay_out(window)? { return Ok(Ahead::Not); }
        let (width, height) = self.window_body_size(window)?;
        let key = self.shown_key(window, width, height)?;
        let w = self.window(window)?;
        let (id, buffer, forced) = (w.id, w.buffer, w.force_start);
        let Some(end) = self.display_state.laid.get(&id).filter(|(known, _)| known.same_view(&key)).map(|(_, laid)| laid.end) else {
            return Ok(Ahead::Not);
        };
        let Ok(b) = self.shown_text(buffer) else { return Ok(Ahead::Not) };
        let start = usize::try_from(key.start).unwrap_or(1).max(1);
        // A byte of the text the record laid out: an edit since can leave
        // it inside a character.
        let mut byte = end.min(b.accessible().end.0);
        if b.byte_at(byte).is_some_and(|c| c & 0xc0 == 0x80) { byte = b.char_start_before(byte); }
        let end = b.char_of_byte(ByteOffset(byte))?.0 + 1;
        let point = usize::try_from(self.window_point_value(window)?.as_integer()?).unwrap_or(0);
        if start >= end || !(forced || (start..=end).contains(&point)) { return Ok(Ahead::Not); }
        let before = self.window_text_state(root)?;
        self.fontify_range(window, start, end)?;
        // Its Lisp may have collected and moved the window and its buffer:
        // only ROOT's and BUFFER_SLOT's traced copies are current.
        let w = self.window(self.var(root))?;
        if !w.live() { return Ok(Ahead::Gone); }
        let (shown, switched) = (w.buffer, w.buffer != self.var(buffer_slot));
        self.set_var(buffer_slot, shown);
        self.set_buffer_cell(shown);
        let after = self.window_text_state(root)?;
        // A walk whose Lisp showed another buffer, or changed the text or
        // the start, is no first pass: the range shown is walked afresh.
        if switched || (after.1, after.2) != (before.1, before.2) { return Ok(Ahead::Not); }
        Ok(Ahead::Done { start, end, state: after })
    }
    /// The view tree the window in ROOT fontifies from while its buffer's
    /// first whole parse runs (`treesit::view`): none when the rows it
    /// shows are fontified already, or its parsers can take none.
    fn treesit_view_tree(&mut self, root: usize, buffer_slot: usize, text_height: u32) -> Result<Option<crate::treesit::view::View>> {
        let window = self.var(root);
        let Some((start, end)) = self.displayed_range(window, text_height)? else { return Ok(None) };
        let at = |n: usize| i64::try_from(n).unwrap_or(i64::MAX);
        if !matches!(crate::prim::fontify_next(self, window, at(start), at(end), false), Ok(Some(_))) {
            return Ok(None);
        }
        let buffer = self.var(buffer_slot);
        let Ok(b) = self.shown_text(buffer) else { return Ok(None) };
        let (from, to) = (b.byte_of_char(crate::coordinates::CharOffset(start - 1))?.0, b.byte_of_char(crate::coordinates::CharOffset(end - 1))?.0);
        self.treesit_view_begin(buffer, from, to)
    }
    /// The window in ROOT, waiting for its first parse, takes the stopgap
    /// faces of the rows it shows (`romacs-treesit--stopgap`,
    /// `lisp/romacs-treesit.el`): lexical faces from the syntax table
    /// and the mode's keywords, which the landing's fontification replaces.
    fn treesit_stopgap(&mut self, root: usize, text_height: u32) -> Result<()> {
        let window = self.var(root);
        let Some((start, end)) = self.displayed_range(window, text_height)? else { return Ok(()) };
        let position = |n: usize| Value::integer(i64::try_from(n).unwrap_or(i64::MAX));
        let args = [window, position(start)?, position(end)?];
        let call = "(lambda (window start end) (when (fboundp 'romacs-treesit--stopgap) (romacs-treesit--stopgap window start end)))";
        // REENTRY(call_prepared_source_raw, clean): the arguments are fixnums and the window, which slots[root] holds and nothing reads back after the call
        if let Err(error) = self.call_prepared_source_raw(call, &args) {
            self.display_state.diagnostics.get_mut().push(format!("fontification: {error}"));
        }
        Ok(())
    }
    /// Whether the window in ROOT fontifies now, keeps the faces it has
    /// for the frame a landing parse wakes (`land_treesit`), or waits for
    /// the first parse of the buffer in BUFFER_SLOT: fontifying would wait
    /// for the parse.
    fn treesit_parse_pending(&mut self, root: usize, buffer_slot: usize) -> Result<Plain> {
        let id = self.window(self.var(root))?.id;
        let buffer = self.var(buffer_slot);
        // A first parse on its thread: the window takes stopgap faces until
        // it lands, as for a visit's early parse.
        if self.treesit_first_running(buffer)? {
            if !self.treesit_plain.contains(&id) {
                self.treesit_plain.push(id);
            }
            return Ok(Plain::First);
        }
        // A reparse on its thread: the window keeps the faces it has, and
        // the landing wakes the frame that fontifies it (`land_treesit').
        if self.treesit_deferred.is_some() && self.treesit_ahead_running(buffer)? {
            if !self.treesit_plain.contains(&id) {
                self.treesit_plain.push(id);
            }
            return Ok(Plain::Kept);
        }
        // Its small edit shows before its parse (`defer_parse').
        if self.treesit_deferred.as_ref().is_some_and(|kept| kept.contains(&id)) {
            return Ok(Plain::Kept);
        }
        // A frame that skips `pre-redisplay-functions' fontifies no buffer
        // still to reparse, its reparse landed or not: fontifying would
        // take the reparse without `treesit--pre-redisplay', and lose the
        // ranges it changed. The window keeps its faces for the next frame:
        // the one a running parse's landing wakes, which defers no more, or
        // with none running the one owed at once (`deferred_parse_done').
        if self.treesit_deferred.is_some() && self.treesit_reparse_pending(buffer)? {
            if !self.treesit_running {
                self.treesit_deferred.iter_mut().for_each(|kept| kept.push(id));
            } else if !self.treesit_plain.contains(&id) {
                self.treesit_plain.push(id);
            }
            return Ok(Plain::Kept);
        }
        let Some(text) = self.treesit_text_of(buffer)? else { return Ok(Plain::No) };
        text.unshown.fontified();
        if self.process_jobs.wake().is_none() {
            self.treesit_view_landed(buffer)?;
            return Ok(Plain::No);
        }
        let pending = self.treesit_early_pending(buffer)?;
        if pending && !self.treesit_plain.contains(&id) {
            self.treesit_plain.push(id);
        }
        if !pending {
            self.treesit_view_landed(buffer)?;
        }
        Ok(if pending { Plain::First } else { Plain::No })
    }
    /// BUFFER's text, its base's for an indirect one; none for a killed buffer.
    pub(crate) fn treesit_text_of(&mut self, buffer: Value) -> Result<Option<&mut crate::annotations::AnnotatedBuffer>> {
        let base = match self.object(buffer)? {
            Object::Buffer(b) if b.base != Value::NIL => b.base,
            Object::Buffer(_) => buffer,
            _ => return Ok(None),
        };
        match self.object_mut(base)? {
            Object::Buffer(text) => Ok(Some(text)),
            _ => Ok(None),
        }
    }
    /// `romacs-treesit-show-before-parse': the largest edit a frame shows
    /// before parsing it, in bytes; nothing is shown so when it is not a
    /// positive number.
    pub(crate) fn treesit_show_limit(&mut self) -> i64 {
        let slot = self.slot("romacs-treesit-show-before-parse");
        self.variable_value(slot).ok().and_then(|limit| limit.integer_value()).unwrap_or(0)
    }
    /// Whether BUFFER's small edit is still due its parse this frame
    /// (`Unshown::small`, `Registry::reparse_due`) once the parse before
    /// the frame (`treesit_parse_now`) had its try. LIMIT holds
    /// `romacs-treesit-show-before-parse' for the frame, read only for a
    /// text edited since a frame last fontified it.
    fn treesit_small_edit_left(&mut self, buffer: Value, limit: &mut Option<i64>) -> Result<bool> {
        if self.treesit_text_of(buffer)?.is_none_or(|text| text.unshown.edited() == 0) {
            return Ok(false);
        }
        let limit = *limit.get_or_insert_with(|| self.treesit_show_limit());
        let shared = self.treesit_shared(buffer)?;
        if !self.treesit_text_of(buffer)?.is_some_and(|text| text.unshown.small(limit) && text.treesit.reparse_due(shared)) {
            return Ok(false);
        }
        let budget = self.treesit_parse_budget();
        Ok(!(budget > 0 && self.treesit_parse_now(buffer, budget)?))
    }
    /// Whether BUFFER, whose text has no parser, shows its small edit before
    /// fontifying it: a buffer that asks so (`romacs-fontify-after-frame',
    /// classic C's) and has fontification functions, its text edited since
    /// a frame last fontified it by LIMIT bytes at most (`Unshown::small`),
    /// by typing: the last command `self-insert-command', whose character
    /// inherits the face it is drawn with. A yank's text has none.
    fn fontify_after_frame(&mut self, buffer: Value, limit: &mut Option<i64>) -> Result<bool> {
        if self.treesit_text_of(buffer)?.is_none_or(|text| text.unshown.edited() == 0) {
            return Ok(false);
        }
        let set = |value: Result<Value>| value.is_ok_and(|value| value != Value::NIL && value != Value::UNBOUND);
        let (asks, functions) = (self.slot("romacs-fontify-after-frame"), self.slot("fontification-functions"));
        if !set(self.value_in_buffer(asks, buffer)) || !set(self.value_in_buffer(functions, buffer)) {
            return Ok(false);
        }
        let (last, typed) = (self.slot("real-last-command"), self.intern("self-insert-command"));
        if self.variable_value(last)? != typed {
            return Ok(false);
        }
        let limit = *limit.get_or_insert_with(|| self.treesit_show_limit());
        Ok(self.treesit_text_of(buffer)?.is_some_and(|text| text.unshown.small(limit)))
    }
    /// `romacs-treesit-parse-budget': the parser's progress checks (a
    /// hundred parser operations each) a frame may spend parsing a small
    /// edit before it shows it; none when it is not a positive number, the
    /// most a parse can count when it is larger.
    fn treesit_parse_budget(&mut self) -> u32 {
        let slot = self.slot("romacs-treesit-parse-budget");
        let budget = self.variable_value(slot).ok().and_then(|budget| budget.integer_value()).unwrap_or(0);
        u32::try_from(budget.max(0)).unwrap_or(u32::MAX)
    }
    /// Parse a small edit due in a shown buffer before the next frame, if
    /// its parse fits `romacs-treesit-parse-budget' (`treesit_parse_now'):
    /// the frame shows it with its final faces. Past the budget, build the
    /// frame without that parse: a typed character reaches the screen while
    /// the parser is still to run, as a first parse's text does
    /// (`land_treesit'). It carries the faces it inherited;
    /// `pre-redisplay-functions', which ask for the parse, and
    /// fontification wait for a later frame: the next, unless keys come
    /// first, whose frames are built so too until their edits pass the
    /// limit. A frame with no edit since parses, so the faces cannot
    /// starve, and tells the hooks every change since the last frame that
    /// ran them.
    ///
    /// Where the session can be woken, the parse of such an edit starts on
    /// a thread here (`treesit::ahead`), and frames keep being built this
    /// way until it lands: the parse then costs the evaluator nothing, and
    /// no key waits for it.
    pub fn defer_parse(&mut self) -> Result<()> {
        use crate::treesit::ahead::State;
        let (mut running, mut kept, mut limit) = (false, Vec::new(), None);
        for window in self.displayed_windows() {
            let buffer = self.window(window)?.buffer;
            // A text with no parser has nothing to parse: it shows first
            // only what its buffer fontifies after the frame.
            if self.treesit_text_of(buffer)?.is_none_or(|text| text.treesit.is_empty()) {
                if self.fontify_after_frame(buffer, &mut limit)? { kept.push(window); }
                continue;
            }
            let due = self.treesit_small_edit_left(buffer, &mut limit)?;
            let treeless = !self.treesit_has_tree(buffer)?;
            match self.treesit_run_ahead(buffer, due)? {
                State::Running => {
                    running = true;
                    // Its landing wakes the frame that runs the hooks this one defers.
                    if treeless {
                        let id = self.window(window)?.id;
                        if !self.treesit_plain.contains(&id) {
                            self.treesit_plain.push(id);
                        }
                    }
                }
                // The trees are there: this frame's parsers take them.
                State::Landed => {}
                State::None if due => kept.push(window),
                State::None => {}
            }
        }
        if !running && kept.is_empty() {
            return Ok(());
        }
        let mut ids = Vec::with_capacity(kept.len());
        for window in kept {
            let buffer = self.window(window)?.buffer;
            if let Some(text) = self.treesit_text_of(buffer)? { text.unshown.kept(); }
            ids.push(self.window(window)?.id);
        }
        self.treesit_deferred = Some(ids);
        self.treesit_running = running;
        let shown = self.display_state.shown.clone();
        self.display_state.hooked.get_or_insert(shown);
        Ok(())
    }
    /// `redisplay' ran the hooks: they have been told what changed so far.
    pub(crate) fn pre_redisplay_ran(&mut self) {
        self.display_state.hooked = None;
    }
    /// The frame `defer_parse' started is out: whether it left a window
    /// unparsed that no running parse's landing wakes, which the next frame
    /// parses unless a key comes first.
    pub fn deferred_parse_done(&mut self) -> bool {
        let Some(windows) = self.treesit_deferred.take() else { return false };
        // Windows waiting for a thread's parse are woken by its landing.
        if windows.is_empty() {
            return false;
        }
        for id in windows {
            self.display_state.repaint_window(id);
        }
        true
    }
    /// Whether a parse landed with windows left plain: they are laid out
    /// again, as an unchanged window is not, and fontify if theirs was it.
    pub fn land_treesit(&mut self) -> bool {
        let landed = !self.treesit_plain.is_empty() && crate::treesit::take_early_landed();
        if landed {
            for id in std::mem::take(&mut self.treesit_plain) {
                self.display_state.repaint_window(id);
            }
        }
        landed
    }
    /// What decides the rows a live window shows: its buffer's edits
    /// (MODIFF, which property changes advance), its character edits
    /// (CHARS_MODIFF) and its start.
    fn window_text_state(&self, root: usize) -> Result<(u64, u64, Value)> {
        let w = self.window(self.var(root))?;
        let start = self.marker_position_value(w.start)?;
        let state = self.buffer_state(w.buffer)?;
        Ok((state.modiff, state.chars_modiff, start))
    }
    // A format can call format-mode-line again from :eval. Each call roots
    // its window, buffer and saved selection in slots of its own depth.
    #[inline(always)]
    fn format_mode_line_roots(&mut self, window: Value, buffer: Value, face: Value) -> Result<[usize; 5]> {
        let depth = (0..).find(|d| { let slot = self.slot(&format!("#:vm2-format-mode-line-{d}")); self.var(slot) == Value::UNBOUND }).unwrap();
        let slots = ["", "-buffer", "-face", "-selected", "-current"]
            .map(|suffix| self.slot(&format!("#:vm2-format-mode-line-{depth}{suffix}")));
        let [root, buffer_slot, face_slot, saved_window, saved_buffer] = slots;
        self.set_var(root, window);
        self.set_var(buffer_slot, buffer);
        self.set_var(face_slot, face);
        let selected = self.selected_window_value()?;
        self.set_var(saved_window, selected);
        self.set_var(saved_buffer, self.buffer_cell());
        Ok(slots)
    }
    /// GNU `Fformat_mode_line` (`src/xdisp.c:29058`): FORMAT expanded as
    /// WINDOW's band (the selected window by default) for BUFFER (WINDOW's
    /// by default), with WINDOW selected and BUFFER current meanwhile, by
    /// the engine that builds the band. FACE nil gives the characters only
    /// the faces their `:propertize' gives; t, the window's mode-line face;
    /// another face, that face where they have none and appended where they
    /// have one; an integer, no properties. Batch formats nothing.
    pub(crate) fn format_mode_line(&mut self, args: &[Value]) -> Result<Value> {
        if args.is_empty() || args.len() > 4 {
            return Err("wrong primitive arity".into());
        }
        let arg = |i: usize| args.get(i).copied().unwrap_or(Value::NIL);
        let (format, face, window, buffer) = (arg(0), arg(1), arg(2), arg(3));
        self.ensure_windows()?;
        let window = if window == Value::NIL { self.selected_window_value()? } else { window };
        if !matches!(self.object_if(window), Some(Object::Window(_))) {
            let predicate = self.intern("windowp");
            return Err(self.signal_error("wrong-type-argument", &[predicate, window], "Wrong type argument: windowp".into()));
        }
        // GNU's `w->contents': an internal window's first child.
        let buffer = if buffer != Value::NIL { buffer } else {
            let w = self.window(window)?;
            w.children.first().copied().unwrap_or(w.buffer)
        };
        if !matches!(self.object_if(buffer), Some(Object::Buffer(_) | Object::ByteBuffer(_))) {
            let predicate = self.intern("bufferp");
            return Err(self.signal_error("wrong-type-argument", &[predicate, buffer], "Wrong type argument: bufferp".into()));
        }
        if !self.buffer_state(buffer)?.live {
            return Err("Attempt to format a mode line for a dead buffer".into());
        }
        let noninteractive = self.slot("noninteractive");
        let target = if face.integer_value().is_some() || matches!(self.object_if(face), Some(Object::Bignum(_))) {
            mode_line::Target::NoProp
        } else {
            mode_line::Target::String
        };
        if format == Value::NIL || self.variable_value(noninteractive)? != Value::NIL {
            return Ok(self.allocate_object(Object::String(Box::new(data::LispString::from_bytes(vec![], false)))));
        }
        let face = if target == mode_line::Target::NoProp || face == Value::NIL || face == self.intern("default") {
            Value::NIL
        } else if face == Value::TRUE {
            let selected = window == self.selected_window_value()?;
            self.intern(if selected { "mode-line-active" } else { "mode-line-inactive" })
        } else {
            face
        };
        let [root, buffer_slot, face_slot, saved_window, saved_buffer] =
            self.format_mode_line_roots(window, buffer, face)?;
        let format = self.mode_line_form(format);
        let outcome = (|| {
            let [_, below] = self.window_dividers(window)?;
            let height = self.window(window)?.height.saturating_sub(self.window_state.line + below);
            // Fselect_window (WINDOW, t): its point becomes its buffer's.
            self.select_window_value(window, false)?;
            self.set_buffer_cell(buffer);
            let state = self.mode_line_state(root, buffer_slot, height)?;
            self.mode_line_expand(&format, &state, target)
        })();
        // unwind_format_mode_line: the old selection, if it lives, then
        // the old current buffer.
        let old = self.var(saved_window);
        if self.window(old).is_ok_and(|w| w.live()) { self.select_window_value(old, false)?; }
        if self.buffer_state(self.var(saved_buffer)).is_ok_and(|b| b.live) {
            self.set_buffer_cell(self.var(saved_buffer));
        }
        let face = self.var(face_slot);
        for slot in [root, buffer_slot, face_slot, saved_window, saved_buffer] { self.set_var(slot, Value::UNBOUND); }
        let band = outcome?;
        let elt_slot = self.slot(mode_line::ELT_RESTARTED);
        self.set_var(elt_slot, Value::integer(band.elt)?);
        self.mode_line_string(&band, face)
    }
    /// BAND's text with GNU's properties: each piece's `mode-line-elt-no'
    /// and face, its `:propertize' face with FACE after it, else FACE.
    /// GNU adds a piece's element number before a FACE it adds but after a
    /// face the piece already had.
    /// BANDS as the window paints them (`band_slice'), each band's text
    /// with the stretches its `(space ...)' displays make, resolved with
    /// the window ROOT holds.
    fn band_slices(&mut self, root: usize, table: &TableRef, bands: Bands, mode_face: &str, header_face: &str) -> Result<(Option<TextSlice>, Option<TextSlice>, BandStretches)> {
        let slice = |vm: &mut Vm, band: Option<mode_line::Band>, base: &str| -> Result<(Option<TextSlice>, Vec<Stretch>)> {
            let Some(band) = band else { return Ok((None, vec![])) };
            let spaces = vm.band_spaces(root, &band)?;
            let (text, stretches) = band_slice(vm, vm.face_table(table), band, base, &spaces);
            Ok((Some(text), stretches))
        };
        let (mode_line, mode) = slice(self, bands.mode_line, mode_face)?;
        let (header_line, header) = slice(self, bands.header_line, header_face)?;
        Ok((mode_line, header_line, BandStretches { header_line: header, mode_line: mode }))
    }
    /// The runs of BAND a `display' property shows as a stretch, each run
    /// of pieces sharing one value once (a display replaces all the text it
    /// covers), its width as GNU's display of the band of the window ROOT
    /// holds computes it (`Leaf::band_stretch'). Another display shows the
    /// text.
    fn band_spaces(&mut self, root: usize, band: &mode_line::Band) -> Result<Vec<(std::ops::Range<usize>, StretchWidth)>> {
        let mut props: Vec<&(std::ops::Range<usize>, mode_line::Projected)> = band.props.iter()
            .filter(|(_, projected)| projected.iter().any(|(name, _)| *name == "display")).collect();
        if props.is_empty() { return Ok(vec![]); }
        props.sort_by_key(|(range, _)| range.start);
        // A run is the adjacent pieces whose value is one object: a string's
        // own property is the object it carries (split at every face or
        // help boundary), a `:propertize''s the datum all its pieces share.
        let identity = |vm: &mut Vm, form: &std::sync::Arc<Form>| -> Result<std::result::Result<Value, *const Form>> {
            Ok(match &**form { Form::Object(object) => Ok(object.value(vm)?), _ => Err(std::sync::Arc::as_ptr(form)) })
        };
        let mut runs: Vec<(std::ops::Range<usize>, &std::sync::Arc<Form>, std::result::Result<Value, *const Form>)> = vec![];
        for (range, projected) in props {
            let Some((_, form)) = projected.iter().find(|(name, _)| *name == "display") else { continue };
            let id = identity(self, form)?;
            match runs.last_mut() {
                // One rendering of one string: never across another element's.
                Some((last, _, last_id)) if last.end == range.start && *last_id == id
                    && band.element_starts.binary_search(&range.start).is_err() => last.end = range.end,
                _ => runs.push((range.clone(), form, id)),
            }
        }
        // Every run's value, in one list rooted while the window's display
        // resolves them all with its geometry read once.
        let slot = self.slot("#:vm2-band-spaces");
        self.set_var(slot, Value::NIL);
        for (_, form, _) in runs.iter().rev() {
            let value = self.ml_prop_value(form)?;
            let cell = self.list_value(&[value]);
            let cell_at = self.writable_cons(cell)?;
            self.conses.set_cdr(cell_at, self.var(slot));
            self.set_var(slot, cell);
        }
        let (window, specs) = (self.var(root), self.var(slot));
        let widths = crate::prim::band_stretches(self, window, specs).unwrap_or_default();
        self.set_var(slot, Value::UNBOUND);
        Ok(runs.into_iter().zip(widths).filter_map(|((range, _, _), width)| Some((range, width?))).collect())
    }
    fn mode_line_string(&mut self, band: &mode_line::Band, face: Value) -> Result<Value> {
        let text = &band.text;
        // VM2 keys string properties by interned name.
        self.intern("mode-line-elt-no");
        let mut string = data::LispString::from_bytes(text.as_bytes().to_vec(), !text.is_ascii());
        let mut bounds: Vec<usize> = band.runs.iter().map(|(r, _)| r).chain(band.elts.iter().map(|(r, _)| r))
            .flat_map(|r| [r.start, r.end]).chain([0, text.len()]).collect();
        bounds.sort_unstable();
        bounds.dedup();
        // Runs and elements are pieces in order, none overlapping: each span's
        // by one search, not a scan of them all.
        let mut runs: Vec<&(std::ops::Range<usize>, String)> = band.runs.iter().collect();
        runs.sort_by_key(|(r, _)| r.start);
        let mut elts: Vec<&(std::ops::Range<usize>, i64)> = band.elts.iter().collect();
        elts.sort_by_key(|(r, _)| r.start);
        fn covering<'a, T>(sorted: &[&'a (std::ops::Range<usize>, T)], at: usize) -> Option<&'a T> {
            let k = sorted.partition_point(|(r, _)| r.start <= at);
            (k > 0 && sorted[k - 1].0.contains(&at)).then(|| &sorted[k - 1].1)
        }
        for span in bounds.windows(2) {
            let range = ByteOffset(span[0])..ByteOffset(span[1]);
            let own = covering(&runs, span[0]).map(|name| self.intern(name));
            let elt = covering(&elts, span[0]).copied();
            let added = match own {
                Some(own) if face != Value::NIL => Some(self.list_value(&[own, face])),
                Some(own) => Some(own),
                None => (face != Value::NIL).then_some(face),
            };
            // A later put lists its property first.
            if own.is_none() && let Some(face) = added { string.properties.put(range.clone(), Key::FACE, face); }
            if let Some(n) = elt { string.properties.put(range.clone(), Key::MODE_LINE_ELT_NO, Value::integer(n)?); }
            if own.is_some() && let Some(face) = added { string.properties.put(range, Key::FACE, face); }
        }
        let string = self.allocate_object(Object::String(Box::new(string)));
        if band.props.is_empty() { return Ok(string); }
        // The projected properties (VM2-G1B). A value may be made by Lisp
        // that collects, so the string is rooted while each is put.
        let slot = self.slot("#:vm2-mode-line-string");
        self.set_var(slot, string);
        let outcome = (|| {
            // A value shared by several pieces (one `:propertize') is made
            // once, so every piece carries the same object, as GNU's do.
            let mut made: std::collections::HashMap<(*const Form, &'static str), Value> = std::collections::HashMap::new();
            for (range, projected) in &band.props {
                for (name, form) in projected.iter() {
                    let property = self.intern_property_key(name);
                    let key = (std::sync::Arc::as_ptr(form), *name);
                    let value = match made.get(&key) {
                        Some(&value) => value,
                        None => { let value = self.ml_prop_value(form)?; made.insert(key, value); value }
                    };
                    let Object::String(s) = self.object_mut(self.var(slot))? else { return Err("mode-line string required".into()) };
                    s.properties.put(ByteOffset(range.start)..ByteOffset(range.end), property, value);
                }
            }
            Ok(())
        })();
        let string = self.var(slot);
        self.set_var(slot, Value::UNBOUND);
        outcome.map(|()| string)
    }
    /// A projected property's value from its form: the object a string
    /// carried, or a `:propertize' plist's datum.
    /// FORM, a projected property's value, as the data it spells, built
    /// without running Lisp: what `(quote FORM)' gives (`Vm::literal'), so a
    /// click's primitive can build the bar's string (`status_bar_target').
    fn ml_prop_value(&mut self, form: &Form) -> Result<Value> {
        match form {
            Form::Object(object) => object.value(self),
            Form::Sym(name) => Ok(self.intern(name)),
            Form::Int(n) => Value::integer(*n),
            Form::String(text) => Ok(self.make_lisp_string(text.clone().into_bytes(), !text.is_ascii())),
            datum => self.literal(datum),
        }
    }
    /// The window and buffer facts `decode_mode_spec` reads, after scrolling.
    fn mode_line_state(&mut self, root: usize, buffer_slot: usize, text_height: u32) -> Result<mode_line::SpecState> {
        let buffer = self.var(buffer_slot);
        self.mirror_shown(buffer)?;
        // `buffer-name', not a search of every symbol for its registry slot.
        let buffer_name = self.buffer_state(buffer)?.name.clone().unwrap_or_default();
        let window = self.var(root);
        let start = self.marker_position_value(self.window(window)?.start)?.integer_value().unwrap_or(1) as usize;
        // A buffer the window does not show (`format-mode-line' BUFFER)
        // stands at its own point.
        let point = if self.window(window)?.buffer == buffer {
            self.window_point_value(window)?.as_integer()? as usize
        } else {
            self.buffer_point_position(buffer)? as usize
        };
        let rule = self.width_rule()?;
        let (_, displayed) = self.window_rows(text_height);
        let frame_width = self.top_geometry(self.top_frame(self.window(window)?.frame))?.width;
        let frame_cols = (frame_width / self.window_state.column.max(1)).max(1) as usize;
        // keyboard.el's Frecursive_edit keeps it.
        let command_loop_level = self.names.get("romacs--command-loop-level")
            .and_then(|&slot| self.var(slot).integer_value())
            .map_or(0, |level| level.max(0) as usize);
        let Ok(b) = self.shown_text(buffer) else {
            return Err("Unicode display buffer required".into());
        };
        let accessible = b.accessible();
        let (begv_byte, zv_byte) = (accessible.start.0, accessible.end.0);
        let char_at = |byte: usize| b.char_of_byte(ByteOffset(byte)).map(|c| c.0 + 1);
        // Another buffer than the window's (format-mode-line's BUFFER) may be shorter.
        let byte_at = |pos: usize| b.byte_of_char(crate::coordinates::CharOffset(pos.clamp(1, b.len_chars() + 1) - 1)).map(|o| o.0.clamp(begv_byte, zv_byte));
        let (start_byte, point_byte) = (byte_at(start)?, byte_at(point)?);
        // Window end: after the last displayed row, as GNU's window_end_pos.
        let found = crate::text::Newlines::newlines_after(b.body(), start_byte, zv_byte, displayed);
        let end_byte = match found.last { Some(last) if found.count == displayed => last + 1, _ if displayed == 0 => start_byte, _ => zv_byte };
        let line_start = crate::window::line_start(b, begv_byte, point_byte);
        // GNU current_column, by the width rule (width_rule.rs).
        let column = b.slice(ByteOffset(line_start)..ByteOffset(point_byte))?.char_indices()
            .fold(0, |column, (at, c)| column + rule.columns(b.column_code(line_start + at, c), column));
        Ok(mode_line::SpecState {
            buffer_name,
            start: char_at(start_byte)?,
            end: char_at(end_byte)?,
            begv: char_at(begv_byte)?,
            zv: char_at(zv_byte)?,
            z: b.len_chars() + 1,
            line: b.line_of_byte(ByteOffset(point_byte))? - b.line_of_byte(accessible.start)? + 1,
            column,
            modified: b.state.modified(),
            frame_cols,
            command_loop_level,
            clip: None,
            marks: false,
        })
    }
    /// GNU's `CURRENT_MODE_LINE_ACTIVE_FACE_ID`: the selected window
    /// (`real_selected_window`) draws `mode-line-active`, others `mode-line-inactive` while
    /// `mode-line-in-non-selected-windows` is non-nil (its C default). Without
    /// faces.el's definitions a missing face falls back to `mode-line`.
    fn mode_line_face_name(&mut self, window: Value) -> Result<String> {
        let selected = window == self.real_selected_window()?;
        let slot = self.slot("mode-line-in-non-selected-windows");
        let distinguish = self.variable_value(slot)? != Value::NIL;
        let wanted = if selected || !distinguish { "mode-line-active" } else { "mode-line-inactive" };
        let table = self.display_faces()?;
        let defined = self.named(self.face_table(&table), wanted).is_some();
        Ok(if defined { wanted } else { "mode-line" }.to_owned())
    }
    /// CURRENT_HEADER_LINE_ACTIVE_FACE_ID (dispextern.h): `header-line-active'
    /// or `-inactive' as the mode line chooses, else the `header-line' they
    /// inherit, else the mode line's face.
    fn header_line_face_name(&mut self, window: Value) -> Result<String> {
        let selected = window == self.real_selected_window()?;
        let slot = self.slot("mode-line-in-non-selected-windows");
        let distinguish = self.variable_value(slot)? != Value::NIL;
        let wanted = if selected || !distinguish { "header-line-active" } else { "header-line-inactive" };
        let table = self.display_faces()?;
        let ft = self.face_table(&table);
        if self.named(ft, wanted).is_some() { return Ok(wanted.to_owned()); }
        if self.named(ft, "header-line").is_some() { return Ok("header-line".to_owned()); }
        self.mode_line_face_name(window)
    }
    /// The frame whose faces the display paints: a child frame shows its
    /// top-level frame's (VM2-CHILD-FRAME), and the selected frame's
    /// top-level frame is the one painted.
    fn painted_frame(&self) -> Value {
        self.selected_top_frame()
    }
    /// The lface vector FACE paints from, without touching the tables.
    fn painted_lface(&self, face: Value) -> Option<Value> {
        let tables = self.names.get("#:vm2-frame-face-tables").map(|&slot| self.var(slot))?;
        let local = self.eq_hash_get(tables, self.painted_frame())?;
        self.eq_hash_get(local, face)
    }
    /// The definition the lface vector LFACE of the face NAME holds. A value
    /// the model cannot represent stays in Lisp and is reported, never
    /// signalled.
    fn lface_definition(&self, name: &str, lface: Value) -> FaceDef {
        use crate::prim::FaceKeys;
        let keys: FaceKeys = self.face_keys;
        let mut def = FaceDef::default();
        let Some(data::Object::Vector(slots)) = self.object_if(lface) else { return def };
        for (index, keyword) in romacs_face::registry::LFACE_ATTRIBUTES.iter().enumerate() {
            let Some(&value) = slots.get(index + 1) else { continue };
            if value == keys.unspecified || value == keys.ignore_defface { continue; }
            // faces.el gives a frame without a window system the terminal's
            // own colours; these realize as the base colours.
            if self.str_view(value).is_some_and(|v| matches!(v.bytes(), b"unspecified-fg" | b"unspecified-bg")) { continue; }
            let is_height = *keyword == ":height" && value.integer_value().is_none() && !matches!(self.object_if(value), Some(data::Object::Float(_)));
            let datum = if is_height {
                match self.display_state.face_heights.get(name) {
                    Some(height) => BoundedDatum::parse(&height.to_string()),
                    None => continue,
                }
            } else { BoundedDatum::from_graph(&Graph(self), value.0) };
            let set = datum.map_err(|error| error.to_string())
                .and_then(|datum| def.set(name, keyword, &datum).map_err(|error| error.to_string()));
            if let Err(error) = set { self.display_state.diagnostics.borrow_mut().push(format!("face {name} {keyword}: {error}")); }
        }
        if name == "default" { def.reset_default(); }
        def
    }
    /// Give VIEW the faces NAMES and all they inherit, read from the lface
    /// vectors. What is known already is not read again.
    fn define_faces(&self, view: &mut LiveView, names: Vec<std::sync::Arc<str>>) {
        let mut work = names;
        while let Some(name) = work.pop() {
            if view.known(&name) { continue; }
            let symbol = self.names.get(&*name).map(|&slot| Value::reference(slot + 1, 7));
            let alias = symbol.and_then(|s| self.symbol_property(s, self.face_keys.face_alias).ok()).filter(|&v| v != Value::NIL);
            if let Some(alias) = alias.and_then(|a| match Graph(self).view(a.0) { NodeView::Symbol(target) => Some(std::sync::Arc::<str>::from(target)), _ => None }) {
                view.alias(name, alias.clone());
                work.push(alias);
                continue;
            }
            match symbol.and_then(|s| self.painted_lface(s)) {
                Some(lface) => {
                    let def = self.lface_definition(&name, lface);
                    work.extend(def.inherit().unwrap_or(&[]).iter().cloned());
                    view.define(name, Some(def));
                }
                None => {
                    // What a VM without faces.el paints: its two basic faces.
                    let def = match &*name {
                        "default" => { let mut def = FaceDef::default(); def.reset_default(); Some(def) }
                        "mode-line" => {
                            let mut def = FaceDef::default();
                            let colour = BoundedDatum::parse("\"#303030\"").expect("a colour");
                            def.set("mode-line", ":background", &colour).expect("a colour");
                            Some(def)
                        }
                        _ => None,
                    };
                    view.define(name, def);
                }
            }
        }
    }
    /// A table of `default' under REMAP, the face height rounded as a font
    /// rounds it first where ROUNDED: relative heights in a remapping
    /// multiply what the frame shows (font.c POINT_TO_PIXEL, PIXEL_TO_POINT).
    fn face_table_for(&self, id: u64, remap: &std::sync::Arc<romacs_face::Remap>, rounded: bool) -> Result<FaceTable> {
        let mut view = LiveView::new(&self.display_state.base);
        let mut names = remap.names();
        names.push("default".into());
        self.define_faces(&mut view, names);
        if rounded {
            view.bind(&romacs_face::Remap::empty()).map_err(|e| e.to_string())?;
            if let FaceSlot::Set(FaceValue::Height(romacs_face::Height::Absolute(height))) = view.realize("default").get(Attribute::Height) {
                let pixels = ((*height as f64 / 10.0) * 96.0 / 72.0 + 0.5).floor();
                let realized = (pixels * 10.0 * 72.0 / 96.0 + 0.5).floor() as i64;
                if realized != *height {
                    let mut def = romacs_face::FaceSource::def(&view, "default").cloned().unwrap_or_default();
                    if let Ok(value) = BoundedDatum::parse(&realized.to_string()) && def.set("default", ":height", &value).is_ok() {
                        view.define("default".into(), Some(def));
                    }
                }
            }
        }
        // A remapping that cannot bind paints as none (VM2-FACE-REMAP).
        if view.bind(remap).is_err() { view.bind(&romacs_face::Remap::empty()).map_err(|e| e.to_string())?; }
        let default = face_of_attrs(&view.realize("default"), "default")?;
        Ok(FaceTable {
            faces: std::cell::RefCell::new(vec![default]),
            index: std::cell::RefCell::new(std::iter::once(("default".to_owned(), Some(0))).collect()),
            over: Default::default(),
            merged: Default::default(),
            view: std::cell::RefCell::new(view),
            id,
            floor: Default::default(),
        })
    }
    /// The handle of the face NAME in TABLE, realised the first time
    /// something shows it; None for no such face, and the default row for
    /// one that sets nothing.
    pub(crate) fn named(&self, table: &FaceTable, name: &str) -> Option<FaceHandle> {
        if let Some(known) = table.index.borrow().get(name) { return known.map(FaceHandle); }
        let handle = {
            let mut view = table.view.borrow_mut();
            self.define_faces(&mut view, vec![name.into()]);
            if !view.contains(name) { None }
            else if view.blank(name) { Some(0) }
            else {
                face_of_attrs(&view.realize(name), name).ok().map(|face| {
                    let mut faces = table.faces.borrow_mut();
                    faces.push(face);
                    faces.len() as u32 - 1
                })
            }
        };
        table.index.borrow_mut().insert(name.to_owned(), handle);
        handle.map(FaceHandle)
    }
    /// The handle of the face NAME for text in a band of the face BASE,
    /// which gives what NAME leaves unset; None where BASE shows as it is:
    /// no such face, or one that sets nothing.
    pub(crate) fn band_face(&self, table: &FaceTable, name: &str, base: &str) -> Option<FaceHandle> {
        self.named(table, name).filter(|handle| handle.0 != 0 || name == "default")?;
        if let Some(known) = table.over.borrow().get(base).and_then(|names| names.get(name)) { return known.map(FaceHandle); }
        let face = {
            let mut view = table.view.borrow_mut();
            self.define_faces(&mut view, vec![base.into()]);
            face_of_attrs(&view.realize_over(name, base), name).ok()
        };
        let handle = face.map(|face| table.add(face).0);
        table.over.borrow_mut().entry(base.to_owned()).or_default().insert(name.to_owned(), handle);
        handle.map(FaceHandle)
    }
    /// FACE_REF's face in TABLE, its faces read first.
    fn realized_ref(&self, table: &FaceTable, face_ref: &romacs_face::FaceRef) -> romacs_face::Attrs {
        let mut view = table.view.borrow_mut();
        self.define_faces(&mut view, face_ref.names());
        view.realize_ref(face_ref)
    }
    /// The face table TABLE names.
    pub(crate) fn face_table(&self, table: &TableRef) -> &FaceTable {
        self.display_state.table(table)
    }
    /// Whether TABLE takes more faces: it is under its limit, or rows kept
    /// for the redisplay under way show in it (`shown_rows').
    fn table_serves(&self, table: &TableRef) -> bool {
        self.display_state.table(table).len() < FACE_TABLE_LIMIT
            || self.display_state.walks.values().any(|walk| walk.shows_in(table))
    }
    /// The faces shown so far, with no remapping.
    pub(crate) fn display_faces(&mut self) -> Result<TableRef> {
        if let Some(table) = &self.display_state.face_table {
            if self.table_serves(table) { return Ok(table.clone()); }
        }
        self.display_state.table_ids += 1;
        let id = self.display_state.table_ids;
        let table = self.face_table_for(id, &romacs_face::Remap::empty(), false)?;
        let table = self.display_state.adopt(table);
        if let Some(full) = self.display_state.face_table.replace(table.clone()) { self.display_state.release(full); }
        Ok(table)
    }
    /// The faces WINDOW shows BUFFER in: the plain table, or with the
    /// buffer's `face-remapping-alist' one realized through it (xfaces.c
    /// lookup_basic_face and get_lface_attributes remap every face, the
    /// default one included), its `:filtered' faces as WINDOW's parameters
    /// select them (filter_face_ref).  Realized once per face revision,
    /// remapping and filter values, not per redisplay.
    pub(crate) fn display_faces_for(&mut self, window: Value, buffer: Value) -> Result<TableRef> {
        let alist = self.buffer_known(buffer, crate::known::Known::FaceRemappingAlist)?;
        if alist == Value::NIL || alist == Value::UNBOUND { return self.plain_faces_for(buffer); }
        // A remapping the faces cannot read paints as none (VM2-FACE-REMAP).
        let Ok(datum) = BoundedDatum::from_graph(&Graph(self), alist.0) else { return self.plain_faces_for(buffer) };
        let Ok(remap) = romacs_face::Remap::from_alist(&datum) else { return self.plain_faces_for(buffer) };
        let parameters = remap.filter_parameters();
        let values: Vec<Option<romacs_face::Datum>> = parameters.iter().map(|name| self.window_parameter_datum(window, name)).collect();
        let revision = self.display_state.face_revision;
        if let Some(at) = self.display_state.remapped.iter().position(|(r, d, v, _)| *r == revision && *d == datum && *v == values) {
            let table = self.display_state.remapped[at].3.clone();
            if self.table_serves(&table) { return Ok(table); }
            let (.., full) = self.display_state.remapped.remove(at);
            self.display_state.release(full);
        }
        // evaluate_face_filter compares with EQ: only a symbol, a fixnum, nil or
        // t can be the window's own value; a string or list never is (another
        // object), however equal.
        let eq = |a: &romacs_face::Datum, b: &romacs_face::Datum| a == b && matches!(a,
            romacs_face::Datum::Nil | romacs_face::Datum::T | romacs_face::Datum::Int(_) | romacs_face::Datum::Symbol(_));
        let remap = if parameters.is_empty() { remap } else {
            remap.for_window(&|name, value| parameters.iter().position(|p| &**p == name).and_then(|i| values[i].as_ref()).is_some_and(|v| eq(v, value)))
        };
        self.display_state.table_ids += 1;
        let table = self.face_table_for(self.display_state.table_ids, &remap, true)?;
        let table = self.display_state.adopt(table);
        self.display_state.remapped.insert(0, (revision, datum, values, table.clone()));
        for (.., old) in self.display_state.remapped.split_off(8.min(self.display_state.remapped.len())) {
            self.display_state.release(old);
        }
        Ok(table)
    }
    /// BUFFER's faces with no remapping: the shared table, or a terminal's
    /// own, since any colour a program prints makes a row there.
    fn plain_faces_for(&mut self, buffer: Value) -> Result<TableRef> {
        let Some(session) = self.buffer_state(buffer).ok().and_then(|state| state.terminal) else {
            return self.display_faces();
        };
        if let Some(table) = self.display_state.terminal_tables.get(&session)
            && self.table_serves(table) {
            return Ok(table.clone());
        }
        self.display_state.table_ids += 1;
        let table = self.face_table_for(self.display_state.table_ids, &romacs_face::Remap::empty(), false)?;
        let table = self.display_state.adopt(table);
        if let Some(full) = self.display_state.terminal_tables.insert(session, table.clone()) { self.display_state.release(full); }
        Ok(table)
    }
    /// SESSION no longer shows in BUFFER, which may be dead.
    pub(crate) fn terminal_ended(&mut self, session: u64, buffer: Value) {
        if let Ok(state) = self.buffer_state_mut(buffer) { state.terminal = None; }
        if let Some(table) = self.display_state.terminal_tables.remove(&session) { self.display_state.release(table); }
    }
    /// The current buffer's default face in WINDOW where its
    /// `face-remapping-alist' remaps faces, else None.
    pub(crate) fn remapped_default_face(&mut self, window: Value) -> Result<Option<Face>> {
        let buffer = self.buffer_cell();
        let alist = self.buffer_known(buffer, crate::known::Known::FaceRemappingAlist)?;
        if alist == Value::NIL || alist == Value::UNBOUND { return Ok(None); }
        let table = self.display_faces_for(window, buffer)?;
        Ok(Some(self.display_state.table(&table).face(FaceHandle(0))))
    }
    /// The faces of WINDOW's buffer, as `display_faces_for'.
    pub(crate) fn window_faces(&mut self, window: Value) -> Result<TableRef> {
        let buffer = self.window(window)?.buffer;
        self.display_faces_for(window, buffer)
    }
    /// The faces of the current buffer in WINDOW, else the selected window.
    fn current_faces(&mut self, window: Option<Value>) -> Result<TableRef> {
        let window = match window { Some(window) => window, None => self.selected_window_value()? };
        let buffer = self.buffer_cell();
        self.display_faces_for(window, buffer)
    }
    /// WINDOW's parameter NAME's value, as a face filter compares it.
    fn window_parameter_datum(&self, window: Value, name: &str) -> Option<romacs_face::Datum> {
        let w = self.window(window).ok()?;
        let (_, value) = w.parameters.iter().find(|(key, _)| matches!(Graph(self).view(key.0), NodeView::Symbol(n) if n == name))?;
        BoundedDatum::from_graph(&Graph(self), value.0).ok().map(|d| (*d).clone())
    }
    /// The host geometry of display elements of WINDOW's buffer, current:
    /// each element's character in the face a snapshot paints it with
    /// (VM2-WTPS1).
    pub(crate) fn host_measure_elements(&mut self, window: Value, shown: &[(char, crate::prim::FaceKey)]) -> Result<romacs_layout_input::Measured> {
        let table = self.current_faces(Some(window))?;
        let buffer = self.buffer_cell();
        let span = match self.shown_text(buffer) {
            Ok(b) => {
                let byte = |pos: i64| b.byte_of_char(crate::coordinates::CharOffset((pos - 1).max(0) as usize)).map(|b| b.0);
                let charpos = |key: &crate::prim::FaceKey| match *key { crate::prim::FaceKey::Buffer(p) | crate::prim::FaceKey::String { charpos: p, .. } | crate::prim::FaceKey::Glyph { charpos: p, .. } => p };
                let (low, high) = shown.iter().map(|(_, key)| charpos(key)).fold((i64::MAX, 0), |(l, h), p| (l.min(p), h.max(p)));
                byte(low.min(high))?..byte(high + 1).unwrap_or(b.accessible().end.0).min(b.accessible().end.0)
            }
            _ => return Err("Unicode display buffer required".into()),
        };
        let mut sources = ElementFaces::new(self, window, buffer, span)?;
        let ft = self.face_table(&table);
        let faces = WindowFaces::new(ft);
        let escape = self.named(ft, "escape-glyph");
        let mut text = String::with_capacity(shown.len());
        let mut face_runs: Vec<FaceRun> = vec![];
        for &(c, key) in shown {
            let mut face = self.element_face(ft, &mut sources, key, None)?;
            // As painting does, a control character shows as its escape.
            if c.is_control() && c != '\n' && c != '\t' && let Some(escape) = escape { face = escape; }
            let start = text.len();
            text.push(c);
            match face_runs.last_mut() {
                Some(last) if last.face == face => last.bytes.end = text.len(),
                _ => face_runs.push(FaceRun { bytes: start..text.len(), face }),
            }
        }
        let published = faces.published(ft);
        let input = romacs_layout_input::MeasureInput {
            font_selection: self.display_state.font_selection_order,
            font_alternatives: self.font_alternative_state()?,
            fontsets: self.fontset_state(),
            no_font: self.no_font_display(),
            faces: published,
            text: TextSlice { extends: vec![], utf8: text, face_runs, raw: vec![] },
        };
        self.host_layout(&input)
    }
    /// The face a display element shows in: KEY's, or at buffer byte AT
    /// when given (GNU face_at_buffer_position: the text's `face' under
    /// the faces of the overlays there, the higher priority first; and
    /// face_at_string_position: a string's `face' over that, or for an
    /// overlay's string over the text's alone, face_for_overlay_string).
    fn element_face(&self, table: &FaceTable, sources: &mut ElementFaces,
                    key: crate::prim::FaceKey, at: Option<usize>) -> Result<FaceHandle> {
        let (string, charpos, glyph) = match key {
            crate::prim::FaceKey::Buffer(charpos) => (None, charpos, Value::NIL),
            crate::prim::FaceKey::String { string, strpos, charpos, overlay, glyph } => (Some((string, strpos, overlay)), charpos, glyph),
            crate::prim::FaceKey::Glyph { face, charpos } => (None, charpos, face),
        };
        let at = match at {
            Some(at) => at,
            None => match self.shown_text(sources.buffer) {
                Ok(b) => {
                    // Elements come in order: step from the last one's byte.
                    let (pos, byte) = sources.cursor;
                    let at = if pos > 0 && (pos..pos + 64).contains(&charpos) { byte_ahead(b, byte, (charpos - pos) as usize) } else {
                        b.byte_of_char(crate::coordinates::CharOffset((charpos - 1).max(0) as usize))?.0
                    };
                    sources.cursor = (charpos, at);
                    at
                }
                _ => return Err("Unicode display buffer required".into()),
            },
        };
        if !(sources.run.0..sources.run.1).contains(&at) {
            // face_at_buffer_position sorts the overlays covering AT.
            let (mut layers, mut next) = sources.layers_at(at);
            // Only keys consulted for this face can end its run.
            let text_face = if at < sources.end {
                use crate::properties::{Plist, RunAt};
                let b = self.shown_text(sources.buffer)?;
                let raw = RunAt::new(&b.properties, ByteOffset(at), next);
                let face = if sources.plain && raw.property(Key::CATEGORY).is_none() {
                    raw.property(Key::FACE).unwrap_or(Value::NIL)
                } else { self.annotation_resolve(&raw, sources.face)? };
                next = raw.end();
                // The unibyte buffer owns its property runs in its original byte coordinates.
                if matches!(self.object_if(sources.buffer), Some(Object::ByteBuffer(_))) {
                    next = self.next_property_boundary(sources.buffer, ByteOffset(at), ByteOffset(next))?.0.max(at + 1);
                }
                face
            } else { Value::NIL };
            layers.push(text_face);
            let handle = self.layered_face(table, sources, &layers);
            sources.run = (at, next, handle, layers);
        }
        let Some((string, strpos, overlay)) = string else {
            if glyph == Value::NIL { return Ok(sources.run.2); }
            let layers: Vec<Value> = std::iter::once(glyph).chain(sources.run.3.iter().copied()).collect();
            return Ok(self.layered_face(table, sources, &layers));
        };
        let own = self.property_textget(string, strpos as i64, sources.face).map_err(crate::forwarded::fault_text)?;
        let base = if overlay { &sources.run.3[sources.run.3.len() - 1..] } else { &sources.run.3[..] };
        if own == Value::NIL && !overlay && glyph == Value::NIL { return Ok(sources.run.2); }
        // A string's glyph shows in its own face over the string's.
        let layers: Vec<Value> = (glyph != Value::NIL).then_some(glyph).into_iter().chain(std::iter::once(own)).chain(base.iter().copied()).collect();
        Ok(self.layered_face(table, sources, &layers))
    }
    /// The face of the face references LAYERS, the first taking precedence.
    fn layered_face(&self, table: &FaceTable, sources: &mut ElementFaces, layers: &[Value]) -> FaceHandle {
        let layers: Vec<Value> = layers.iter().copied().filter(|&v| v != Value::NIL).collect();
        match layers.as_slice() {
            [] => return FaceHandle(0),
            [one] => return self.face_handle(table, &mut sources.merged, *one),
            _ => {}
        }
        let key: Vec<u64> = layers.iter().map(|v| v.0).collect();
        if let Some(&handle) = sources.layered.get(&key) { return handle; }
        let graph = Graph(self);
        let face = layers.iter().map(|v| BoundedDatum::from_graph(&graph, v.0).ok().map(|d| (*d).clone())).collect::<Option<Vec<_>>>()
            .and_then(|items| BoundedDatum::new(&romacs_face::Datum::List(items)).ok())
            .and_then(|datum| romacs_face::remap::parse_face_ref(&datum).ok())
            .and_then(|face_ref| {
                face_of_attrs(&self.realized_ref(table, &face_ref), "merged face").ok()
            });
        let handle = match face {
            Some(face) => table.add(face),
            None => FaceHandle(0),
        };
        sources.layered.insert(key, handle);
        handle
    }
    /// xdisp.c extend_face_to_end_of_line's face for a row that ends at a
    /// newline shown in LAYERS (overlay faces first, the text's last), its
    /// face not the default: `face_at_pos' with the `:extend' filter, the
    /// merge of only those faces whose own realised `:extend' is non-nil
    /// (a list of faces filtered face by face), or none.
    fn extend_face(&self, table: &FaceTable, sources: &mut ElementFaces, layers: &[Value]) -> Option<FaceHandle> {
        let key: Vec<u64> = layers.iter().map(|v| v.0).collect();
        if let Some(&handle) = sources.extended.get(&key) { return handle; }
        let graph = Graph(self);
        let extends = |datum: &romacs_face::Datum| -> bool {
            BoundedDatum::new(datum).ok().and_then(|d| romacs_face::remap::parse_face_ref(&d).ok())
                // The face's own `:extend', through its inheritance, never the
                // default face's (merge_face_ref's attribute filter).
                .is_some_and(|face_ref| {
                    let mut view = table.view.borrow_mut();
                    self.define_faces(&mut view, face_ref.names());
                    matches!(view.effective_ref(&face_ref).get(Attribute::Extend), FaceSlot::Set(FaceValue::Bool(true)))
                })
        };
        let mut kept = vec![];
        for layer in layers.iter().filter(|&&v| v != Value::NIL) {
            let Ok(datum) = BoundedDatum::from_graph(&graph, layer.0) else { continue };
            // A list of faces, not one face's plist, is filtered face by face.
            match &*datum {
                romacs_face::Datum::List(items) if !matches!(items.first(), Some(romacs_face::Datum::Symbol(s)) if s.starts_with(':')) =>
                    kept.extend(items.iter().filter(|item| extends(item)).cloned()),
                one => if extends(one) { kept.push(one.clone()) },
            }
        }
        let handle = (!kept.is_empty()).then(|| romacs_face::Datum::List(kept))
            .and_then(|list| BoundedDatum::new(&list).ok())
            .and_then(|datum| romacs_face::remap::parse_face_ref(&datum).ok())
            .and_then(|face_ref| face_of_attrs(&self.realized_ref(table, &face_ref), "extended face").ok())
            .map(|face| table.add(face));
        sources.extended.insert(key, handle);
        handle
    }
    /// The host advance of C in the default face, and that face's row height.
    pub(crate) fn host_default_advance(&mut self, c: char) -> Result<(u32, u32)> {
        self.host_face_advance_in(None, "default", c)
    }
    /// The host advance of C in the face NAME as the current buffer shows it
    /// in WINDOW (else the selected window), remapped, and its row height.
    pub(crate) fn host_face_advance_in(&mut self, window: Option<Value>, name: &str, c: char) -> Result<(u32, u32)> {
        let table = self.current_faces(window)?;
        let ft = self.face_table(&table);
        let face = self.named(ft, name).map(|h| ft.face(h)).ok_or("unknown face")?;
        let input = romacs_layout_input::MeasureInput {
            font_selection: self.display_state.font_selection_order,
            font_alternatives: self.font_alternative_state()?,
            fontsets: self.fontset_state(),
            no_font: self.no_font_display(),
            faces: vec![face],
            text: TextSlice { extends: vec![], utf8: c.to_string(), face_runs: vec![], raw: vec![] },
        };
        let measured = self.host_layout(&input)?;
        Ok((measured.glyphs[0].0, measured.face_heights[0]))
    }
    /// The height the host gives WINDOW's mode line, or with HEADER its
    /// header line: GNU's CURRENT_MODE_LINE_HEIGHT and
    /// CURRENT_HEADER_LINE_HEIGHT (dispextern.h), the last displayed band's,
    /// else an estimate from the band's face.
    pub(crate) fn host_band_height(&mut self, window: Value, header: bool) -> Result<u32> {
        let id = self.window(window)?.id;
        let shown = self.display_state.previous.get(&id).and_then(|snapshot| {
            let (band, face) = if header { (&snapshot.header_line, snapshot.header_line_face) } else { (&snapshot.mode_line, snapshot.mode_line_face) };
            band.as_ref().map(|band| (snapshot, band, face))
        });
        let (faces, runs) = match shown {
            Some((snapshot, band, face)) => (snapshot.faces.clone(), std::iter::once(face.0 as usize)
                .chain(band.face_runs.iter().map(|run| run.face.0 as usize)).collect::<Vec<_>>()),
            None => {
                let table = self.window_faces(window)?;
                let band = if header { self.header_line_face_name(window)? } else { self.mode_line_face_name(window)? };
                let ft = self.face_table(&table);
                let index = self.named(ft, &band).ok_or("band face required")?.0 as usize;
                (ft.faces.borrow().clone(), vec![index])
            }
        };
        self.face_row_height(faces, runs)
    }
    /// The height of a row in FACES whose characters are in the faces RUNS
    /// index: a space in each face asks the host for that face's row height.
    pub(crate) fn face_row_height(&mut self, faces: Vec<Face>, mut runs: Vec<usize>) -> Result<u32> {
        runs.sort_unstable();
        runs.dedup();
        let face_runs = runs.iter().enumerate().map(|(at, &face)| FaceRun { bytes: at..at + 1, face: FaceHandle(face as u32) }).collect();
        let input = romacs_layout_input::MeasureInput {
            font_selection: self.display_state.font_selection_order,
            font_alternatives: self.font_alternative_state()?,
            fontsets: self.fontset_state(),
            no_font: self.no_font_display(),
            faces,
            text: TextSlice { extends: vec![], utf8: " ".repeat(runs.len()), face_runs, raw: vec![] },
        };
        let heights = self.host_layout(&input)?.face_heights;
        Ok(runs.into_iter().map(|i| heights[i]).max().unwrap_or(0))
    }
    fn snapshot_face(&self, name: &str) -> Result<Face> {
        let fresh;
        let table = match &self.display_state.face_table {
            Some(table) => self.display_state.table(table),
            None => { fresh = self.face_table_for(0, &romacs_face::Remap::empty(), false)?; &fresh }
        };
        self.named(table, name).map(|handle| table.face(handle)).ok_or_else(|| "unknown face".into())
    }
}

/// The display's face for realized ATTRS of the face NAME.
/// The box a face's `:box' value draws, as xfaces.c realize_gui_face reads
/// it: N (t is 1), N pixels high above and below and |N| wide at the
/// sides; (VWIDTH . HWIDTH), the sides' and the top and bottom's own; a
/// colour, 1 pixel in it; a plist of `:line-width' (either form), `:color'
/// and `:style' (`released-button', `pressed-button', or `flat-button', a
/// line in the face's BACKGROUND unless `:color' gives one).  Widths are
/// GNU's, limited to 1000.
fn face_box(slot: &FaceSlot, background: [u8; 3]) -> Option<romacs_layout_input::BoxLine> {
    use romacs_face::Datum;
    use romacs_layout_input::BoxLine;
    let named = |name: &str| romacs_display_protocol::x11_color_value(name).map(|(r, g, b)| [r, g, b]);
    let width = |n: i64| n.clamp(-1000, 1000) as i16;
    // A scalar width: |N| at the sides, N above and below.
    let scalar = |n: i64| (width(n).saturating_abs(), width(n));
    let pair = |head: &[Datum], tail: &Datum| match (head, tail) {
        ([Datum::Int(v)], Datum::Int(h)) => Some((width(*v), width(*h))),
        _ => None,
    };
    let line = |(vertical, horizontal): (i16, i16)| BoxLine { vertical, horizontal, color: None, style: 1 };
    let boxed = match slot {
        FaceSlot::Set(FaceValue::Int(n)) if *n != 0 => line(scalar(*n)),
        FaceSlot::Set(FaceValue::Str(name)) => BoxLine { color: named(name), ..line((1, 1)) },
        FaceSlot::Set(FaceValue::Structured(datum)) => match &**datum {
            Datum::Dotted(head, tail) => line(pair(head, tail)?),
            Datum::List(items) => {
                let mut boxed = line((1, 1));
                let mut flat = false;
                for item in items.chunks(2) {
                    match item {
                        [Datum::Symbol(key), Datum::Int(n)] if &**key == ":line-width" => {
                            (boxed.vertical, boxed.horizontal) = scalar(*n);
                        }
                        [Datum::Symbol(key), Datum::Dotted(head, tail)] if &**key == ":line-width" => {
                            if let Some(widths) = pair(head, tail) { (boxed.vertical, boxed.horizontal) = widths; }
                        }
                        [Datum::Symbol(key), Datum::Str(name)] if &**key == ":color" => boxed.color = named(name),
                        [Datum::Symbol(key), Datum::Symbol(style)] if &**key == ":style" => match &**style {
                            "released-button" => boxed.style = 2,
                            "pressed-button" => boxed.style = 3,
                            "flat-button" => flat = true,
                            _ => {}
                        },
                        _ => {}
                    }
                }
                // A flat button is a plain line, in the background unless
                // its colour is given.
                if flat { boxed.style = 1; boxed.color = boxed.color.or(Some(background)); }
                boxed
            }
            _ => line((1, 1)),
        },
        _ => return None,
    };
    (boxed.vertical != 0 || boxed.horizontal != 0).then_some(boxed)
}

/// Whether FACE draws a line: what extending the default face paints, its
/// background being the frame's.
/// The byte AHEAD characters past byte BYTE of TEXT, read where it lies;
/// its end when fewer follow.
fn byte_ahead(text: &crate::text::TextBody, byte: usize, ahead: usize) -> usize {
    text.chunks_in(byte..text.len_bytes()).flat_map(|chunk| chunk.iter()).enumerate()
        .filter(|&(_, &c)| c & 0xc0 != 0x80).nth(ahead).map_or(text.len_bytes(), |(i, _)| byte + i)
}

/// The bytes of the UTF-8 character LEAD starts.
pub(crate) fn utf8_width(lead: u8) -> usize {
    match lead { 0x00..0x80 => 1, 0xc0..0xe0 => 2, 0xe0..0xf0 => 3, _ => 4 }
}

fn decorated(face: &Face) -> bool {
    face.decor != romacs_layout_input::Decor::default()
}

/// The line a face's `:underline' (UNDERLINE), `:overline' or
/// `:strike-through' value draws, as xfaces.c realize_gui_face reads it:
/// t, the face's foreground; a colour, that colour; for an underline a
/// plist of `:color' (a colour, or `foreground-color') and `:style'
/// (`line', `double-line', `wave', `dots', `dashes').  An unknown colour
/// is the foreground, as GNU's is when it cannot be loaded.
fn face_line(slot: &FaceSlot, underline: bool) -> Option<romacs_layout_input::Line> {
    use romacs_layout_input::Line;
    let named = |name: &str| romacs_display_protocol::x11_color_value(name).map(|(r, g, b)| [r, g, b]);
    match slot {
        FaceSlot::Set(FaceValue::Bool(true)) => Some(Line { style: 1, color: None, position: None }),
        FaceSlot::Set(FaceValue::Str(name)) => Some(Line { style: 1, color: named(name), position: None }),
        FaceSlot::Set(FaceValue::Structured(datum)) if underline => {
            let romacs_face::Datum::List(items) = &**datum else { return Some(Line { style: 1, color: None, position: None }) };
            let (mut style, mut color, mut position) = (1, None, None);
            for pair in items.chunks(2) {
                match pair {
                    [romacs_face::Datum::Symbol(key), romacs_face::Datum::Str(name)] if &**key == ":color" => color = named(name),
                    [romacs_face::Datum::Symbol(key), romacs_face::Datum::Symbol(value)] if &**key == ":style" => {
                        style = match &**value { "double-line" => 2, "wave" => 3, "dots" => 4, "dashes" => 5, _ => 1 };
                    }
                    // `:position t' puts it at the descent line, N that many
                    // pixels above it.
                    [romacs_face::Datum::Symbol(key), romacs_face::Datum::T] if &**key == ":position" => position = Some(0),
                    [romacs_face::Datum::Symbol(key), romacs_face::Datum::Int(n)] if &**key == ":position" =>
                        position = Some((*n).clamp(0, i64::from(u16::MAX)) as u16),
                    _ => {}
                }
            }
            Some(Line { style, color, position })
        }
        FaceSlot::Set(FaceValue::Structured(_)) => Some(Line { style: 1, color: None, position: None }),
        _ => None,
    }
}

/// THEME with its `default' face's height the point size of the font it
/// opens, as GNU's frame keeps it (xfaces.c set_lface_from_font: a height of
/// 140 opens 19 pixels at 96 dpi, which is 143): the height a remapping's
/// relative `:height' scales (text-scale-mode, face-remap-add-relative).
fn face_of_attrs(attrs: &romacs_face::Attrs, name: &str) -> Result<Face> {
    let string = |a| match attrs.get(a) {
        FaceSlot::Set(FaceValue::Str(s)) => Ok(s.to_string()),
        _ => Err("face string required".to_owned()),
    };
    let color = |a| -> Result<[u8; 3]> {
        let s = string(a)?;
        let (red, green, blue) = romacs_display_protocol::x11_color_value(&s)
            .ok_or_else(|| format!("invalid face colour {s:?} for {name}"))?;
        Ok([red, green, blue])
    };
    let size = match attrs.get(Attribute::Height) {
        FaceSlot::Set(FaceValue::Height(romacs_face::Height::Absolute(h))) => {
            *h as f32 * 96.0 / 720.0
        }
        _ => return Err("absolute face height required".into()),
    };
    let symbol = |a| match attrs.get(a) { FaceSlot::Set(FaceValue::Symbol(s)) => Some(s.to_string()), _ => None };
    // xfaces.c realize_gui_face: inverse video swaps the realised colours.
    let inverse = matches!(attrs.get(Attribute::InverseVideo), FaceSlot::Set(FaceValue::Bool(true)));
    let (foreground, background) = (color(Attribute::Foreground)?, color(Attribute::Background)?);
    let (foreground, background) = if inverse { (background, foreground) } else { (foreground, background) };
    let decor = romacs_layout_input::Decor {
        underline: face_line(attrs.get(Attribute::Underline), true),
        overline: face_line(attrs.get(Attribute::Overline), false),
        strike: face_line(attrs.get(Attribute::StrikeThrough), false),
        boxed: face_box(attrs.get(Attribute::Box), background),
    };
    Ok(Face {
        decor,
        foreground,
        background,
        family: string(Attribute::Family)?,
        pixel_size: size,
        weight: symbol(Attribute::Weight).map_or(400, |w| romacs_face::attr::css_weight(&w)),
        italic: symbol(Attribute::Slant).is_some_and(|s| matches!(s.as_str(), "italic" | "i" | "ot" | "oblique" | "o")),
        width: symbol(Attribute::Width).map_or(5, |w| romacs_face::attr::width_class(&w)),
    })
}

/// The `Laid' painting reported in END for text published from buffer
/// byte BASE, LEN bytes long, through ZV when AT_ZV. Text that ran out
/// short of ZV leaves its end position unknown: its last fully visible
/// row ends there, never past.
/// The buffer byte a display's byte DISPLAY shows (SEGMENTS'), past them
/// the end of their text.
fn shown_byte(segments: &[mini_window::Segment], display: usize) -> usize {
    let end = segments.last().map_or(0, |s| if s.string { s.buffer } else { s.buffer + s.len });
    buffer_of(segments, display, end)
}

/// The record of END, a layout of LEN display bytes ending at the buffer
/// byte given, with no point placed: where a display byte is a buffer one
/// is ambiguous at a hidden stretch's edge, so `window_layout` places it.
fn laid(end: &romacs_layout_input::WindowEnd, byte_end: usize, base: usize, len: usize, at_zv: bool, segments: Option<&[mini_window::Segment]>) -> Laid {
    let byte = |display: usize| segments.map_or(base + display, |s| shown_byte(s, display));
    let visible_end = match end.visible_end > len { true if at_zv => usize::MAX, true => byte(len), false => byte(end.visible_end) };
    Laid { end: byte_end, visible_end, body_height: end.body_height, point: None }
}

#[cfg(test)]
mod table_tests {
    use super::*;

    /// A face change lets the cached tables go: one nothing holds goes at once;
    /// one display code still holds stays the same table until it lets go, then
    /// goes when the next table is made (lanes/s2-send S8d).
    #[test]
    fn a_face_table_lives_while_held_and_no_longer() {
        let mut vm = Vm::new();
        vm.set_gc_stress(0);
        let unheld = vm.display_faces().unwrap().id();
        vm.display_state.faces_changed();
        assert!(!vm.display_state.tables.iter().any(|(own, _)| own.id() == unheld), "a table nothing holds goes with the cache");
        let held = vm.display_faces().unwrap();
        let handle = vm.named(vm.face_table(&held), "default").unwrap();
        vm.display_state.faces_changed();
        assert_eq!(vm.face_table(&held).face(handle), vm.face_table(&held).face(FaceHandle(0)), "the held table stays itself");
        let id = held.id();
        drop(held);
        let next = vm.display_faces().unwrap();
        assert_ne!(next.id(), id);
        assert!(!vm.display_state.tables.iter().any(|(own, _)| own.id() == id), "let go, it goes when the next table is made");
        // However often faces change between frames, only what is held stays.
        drop(next);
        for _ in 0..100 {
            let _table = vm.display_faces().unwrap();
            vm.display_state.faces_changed();
        }
        assert_eq!((vm.display_state.tables.len(), vm.display_state.retired.len()), (1, 1), "only the last, held as faces changed");
        let _next = vm.display_faces().unwrap();
        assert_eq!((vm.display_state.tables.len(), vm.display_state.retired.len()), (1, 0), "the next table reaps it");
    }
}
