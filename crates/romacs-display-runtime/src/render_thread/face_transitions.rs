//! Face transitions: text that changes face where it stands (a keyword
//! fontified, Org `*bold*` closed, a link recoloured) eases into its new
//! colour over `MotionConfig::face_transition_ms` instead of snapping.
//!
//! Pure render-thread state, driven by explicit instants: `observe` compares
//! each committed frame's text cells with the last one's, `paint` recolours
//! the transitioning cells of the copy about to be drawn, and `tick` and
//! `deadline` pace the redraws until every transition has settled.  No Lisp
//! runs and the evaluator never waits.
//!
//! A cell transitions only when the same character stayed at the same place
//! in the same window, on the same background, and its foreground, weight or
//! slant changed.  A background change (hl-line, region, isearch) stays
//! instant, and so does a frame that changed too much to be a recolouring:
//! a window whose text mostly moved (scrolling, another buffer) or more than
//! `MAX_BULK_CELLS` cells changing at once (a theme, a whole refontification).
//!
//! A transitioning cell is drawn in a copy of its face with an eased
//! foreground.  The copy's id is derived from the face and the quantized
//! colour, so it means the same face in every frame that names it and a
//! retained root picture repaints just the cells that changed.
use romacs_display_protocol::font::CharFontTable;
use romacs_display_protocol::{Color, FaceAttributes, FaceId, FrameFaceMap, FrameGlyph, FrameGlyphBuffer, GlyphRowRole};
use rustc_hash::FxHashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// How often a transitioning frame is redrawn.
const FRAME: Duration = Duration::from_micros(16_667);

/// Past this many cells changing face in one frame, the change is instant.
const MAX_BULK_CELLS: usize = 160;

/// The share of a window's cells, as a fraction, that must keep their
/// character in place for its changes to read as recolouring rather than
/// new text: three quarters.
const STABLE_SHARE: (usize, usize) = (3, 4);

/// How far towards its background a cell that changed only weight or slant
/// starts, so the new shape settles in rather than popping.
const RESTYLE_SOFTEN: f32 = 0.2;

/// Synthesized face ids live at and above this one; layout's are far below.
const SYNTHETIC_FACES: u32 = 0x8000_0000;

/// Steps per colour channel a transition is drawn in.
const LEVELS: f32 = 4095.0;

/// Where a text cell is drawn: its window, then its y and x bits.
type CellKey = (i64, u32, u32);

/// A colour quantized to `LEVELS` steps a channel, alpha last.
type Ink = [u16; 4];

/// What a text cell shows, as far as a transition cares.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Cell {
    ch: char,
    fg: Color,
    bg: Color,
    weight: u16,
    italic: bool,
}

#[derive(Clone, Copy, Debug)]
struct Transition {
    ch: char,
    from: Color,
    to: Color,
    start: Instant,
    duration: Duration,
}

impl Transition {
    /// Its colour at NOW, cubic ease-out.
    fn color(&self, now: Instant) -> Color {
        let span = self.duration.as_secs_f32().max(f32::EPSILON);
        let u = (now.saturating_duration_since(self.start).as_secs_f32() / span).clamp(0.0, 1.0);
        lerp(self.from, self.to, 1.0 - (1.0 - u).powi(3))
    }

    fn settled(&self, now: Instant) -> bool {
        now >= self.start + self.duration
    }
}

/// How a cell that kept its character changed between two frames.
enum Fate {
    /// Not something to ease: its background changed.
    Instant,
    /// Unchanged.
    Same,
    /// Changed face: ease in from this colour.
    From(Color),
}

/// What comparing two frames found.
struct Changes {
    /// Transitions to start, at most `MAX_BULK_CELLS` + 1 of them, all in
    /// stable windows.
    started: Vec<(CellKey, Transition)>,
    /// Running transitions whose cells still show their target.
    kept: Vec<(CellKey, Transition)>,
    /// More than `MAX_BULK_CELLS` cells would ease at once, running and
    /// new together: none does.
    bulk: bool,
}

#[derive(Default)]
pub(crate) struct FaceTransitions {
    /// The last observed frame's text cells, sorted by key.
    cells: Vec<(CellKey, Cell)>,
    /// The cells of the frame being observed; its allocation is kept.
    scratch: Vec<(CellKey, Cell)>,
    active: FxHashMap<CellKey, Transition>,
    /// When the next redraw is due, while one is owed.
    next_frame: Option<Instant>,
    unfocused: bool,
    occluded: bool,
}

impl FaceTransitions {
    /// Compare FRAME, committed at NOW, with the last frame, and start a
    /// transition over DURATION for each cell that changed face in place.
    pub(crate) fn observe(&mut self, frame: &FrameGlyphBuffer, now: Instant, duration: Duration) {
        if duration.is_zero() || self.halted() {
            self.settle();
            return;
        }
        // Finished ones neither go on nor count towards the cap.
        self.prune(now);
        snapshot(frame, &mut self.scratch);
        let Changes { started, kept, bulk } = self.compare(now, duration);
        std::mem::swap(&mut self.cells, &mut self.scratch);
        self.active = kept.into_iter().collect();
        if bulk {
            self.active.clear();
        } else if !started.is_empty() {
            self.active.extend(started);
            self.next_frame = Some(now + FRAME);
        }
    }

    /// What changed from the last cells to the new (`scratch`) at NOW, in
    /// windows that kept their text in place: only their cells count
    /// towards the bulk cap, and no more than it plus one are collected.
    fn compare(&self, now: Instant, duration: Duration) -> Changes {
        let stable = stable_windows(&self.cells, &self.scratch);
        let mut changes = Changes { started: Vec::new(), kept: Vec::new(), bulk: false };
        join(&self.cells, &self.scratch, |key, prev, new| {
            if !stable.contains(&key.0) { return; }
            let Some(prev) = prev.filter(|prev| prev.ch == new.ch) else { return };
            let running = if self.active.is_empty() { None } else { self.active.get(&key) };
            match fate(prev, new) {
                Fate::Instant => {}
                Fate::Same => changes.kept.extend(running.filter(|t| t.to == new.fg).map(|t| (key, *t))),
                Fate::From(_) if changes.started.len() > MAX_BULK_CELLS => {}
                Fate::From(from) => {
                    let from = running.map_or(from, |t| t.color(now));
                    changes.started.push((key, Transition { ch: new.ch, from, to: new.fg, start: now, duration }));
                }
            }
        });
        // Running and new together: more than the cap easing at once is bulk.
        changes.bulk = changes.started.len() + changes.kept.len() > MAX_BULK_CELLS;
        changes
    }

    /// Recolour FRAME, a frame about to be drawn, where its cells are
    /// transitioning at NOW.  FRAME is copied only when one is drawn; whether
    /// one was.  Every draw comes here: one that finds every transition
    /// settled draws the settled colours itself, so no further redraw is
    /// owed.
    pub(crate) fn paint(&mut self, frame: &mut Arc<FrameGlyphBuffer>, now: Instant) -> bool {
        self.prune(now);
        if self.active.is_empty() {
            self.next_frame = None;
            return false;
        }
        let frame = Arc::make_mut(frame);
        let FrameGlyphBuffer { rows, faces, char_fonts, .. } = frame;
        let mut made: FxHashMap<(FaceId, Ink), Option<FaceId>> = FxHashMap::default();
        let mut changed = false;
        rows.update(0..usize::MAX, |_, glyph| {
            let FrameGlyph::Char { window_id, row_role: GlyphRowRole::Text, composed: None, x, y, char, face_id, .. } = glyph else {
                return;
            };
            let Some(t) = self.active.get(&(window_id.get(), y.to_bits(), x.to_bits())) else { return };
            if t.ch != *char || faces.get(face_id).is_none_or(|face| face.foreground != t.to) {
                return;
            }
            let ink = quantize(t.color(now));
            let Some(id) = *made.entry((*face_id, ink)).or_insert_with(|| synthesize(faces, *face_id, ink)) else {
                return;
            };
            mirror_char_font(char_fonts, *face_id, id, *char);
            *face_id = id;
            changed = true;
        });
        if changed {
            // Its glyphs are no longer the producer's: a retained picture of
            // the same layout must not stand in for it.
            frame.layout_identity = 0;
        }
        changed
    }

    /// Whether a transition runs: whether `paint` may change a frame.
    pub(crate) fn is_active(&self) -> bool {
        !self.active.is_empty()
    }

    /// Whether a redraw is due at NOW: one while transitions run, and one
    /// more once they have settled unless a draw already showed that.
    pub(crate) fn tick(&mut self, now: Instant) -> bool {
        if self.next_frame.is_none_or(|due| now < due) {
            return false;
        }
        self.prune(now);
        self.next_frame = self.is_active().then(|| now + FRAME);
        true
    }

    /// When the next redraw is due; None once everything has settled.
    pub(crate) fn deadline(&self) -> Option<Instant> {
        self.next_frame
    }

    pub(crate) fn focus(&mut self, focused: bool) {
        self.unfocused = !focused;
        if !focused { self.settle(); }
    }

    pub(crate) fn occlude(&mut self, occluded: bool) {
        self.occluded = occluded;
        if occluded { self.settle(); }
    }

    fn halted(&self) -> bool {
        self.unfocused || self.occluded
    }

    /// Settle every transition now and forget the frame they started from:
    /// transitions were turned off or the window stopped showing motion.  A
    /// redraw owed by one that ran still comes, and shows the settled colours.
    pub(crate) fn settle(&mut self) {
        self.active.clear();
        self.cells.clear();
    }

    fn prune(&mut self, now: Instant) {
        self.active.retain(|_, t| !t.settled(now));
    }
}

/// FRAME's plain text cells into CELLS, sorted by key.
fn snapshot(frame: &FrameGlyphBuffer, cells: &mut Vec<(CellKey, Cell)>) {
    cells.clear();
    // The last face looked up, as a cell of no character: runs of one face
    // look it up once.
    let mut last: Option<(FaceId, Option<Cell>)> = None;
    for glyph in frame.glyphs() {
        let FrameGlyph::Char { window_id, row_role: GlyphRowRole::Text, composed: None, x, y, char, face_id, .. } = &glyph else {
            continue;
        };
        let look = match last {
            Some((id, look)) if id == *face_id => look,
            _ => {
                let look = frame.faces.get(face_id).map(|face| Cell {
                    ch: '\0',
                    fg: face.foreground,
                    bg: face.background,
                    weight: face.font_weight,
                    italic: face.attributes.contains(FaceAttributes::ITALIC),
                });
                last = Some((*face_id, look));
                look
            }
        };
        let Some(look) = look else { continue };
        cells.push(((window_id.get(), y.to_bits(), x.to_bits()), Cell { ch: *char, ..look }));
    }
    if !cells.is_sorted_by_key(|(key, _)| *key) {
        cells.sort_unstable_by_key(|(key, _)| *key);
    }
}

/// Visit each of NEW's cells with OLD's cell at its key, if any.  Both are
/// sorted by key.
fn join(old: &[(CellKey, Cell)], new: &[(CellKey, Cell)], mut visit: impl FnMut(CellKey, Option<&Cell>, &Cell)) {
    let mut i = 0;
    for (key, cell) in new {
        while old.get(i).is_some_and(|(k, _)| k < key) {
            i += 1;
        }
        visit(*key, old.get(i).filter(|(k, _)| k == key).map(|(_, c)| c), cell);
    }
}

/// How NEW differs from PREV, the same character at its place in the last
/// frame.
fn fate(prev: &Cell, new: &Cell) -> Fate {
    if prev.bg != new.bg {
        Fate::Instant
    } else if prev.fg != new.fg {
        Fate::From(prev.fg)
    } else if prev.weight != new.weight || prev.italic != new.italic {
        Fate::From(lerp(new.fg, new.bg, RESTYLE_SOFTEN))
    } else {
        Fate::Same
    }
}

/// The windows of NEW that kept most of OLD's characters in place.
fn stable_windows(old: &[(CellKey, Cell)], new: &[(CellKey, Cell)]) -> Vec<i64> {
    let mut counts: Vec<WindowCount> = Vec::new();
    for ((window, ..), _) in old {
        window_count(&mut counts, *window).before += 1;
    }
    join(old, new, |(window, ..), prev, cell| {
        let count = window_count(&mut counts, window);
        count.now += 1;
        count.kept += usize::from(prev.is_some_and(|prev| prev.ch == cell.ch));
    });
    counts.iter().filter(|c| c.stable()).map(|c| c.window).collect()
}

/// A window's text cells in the last frame and this one, and how many kept
/// their character in place.
struct WindowCount {
    window: i64,
    before: usize,
    now: usize,
    kept: usize,
}

impl WindowCount {
    /// Whether most of its characters stayed in place: its changes are
    /// recolouring, not scrolling or another buffer.
    fn stable(&self) -> bool {
        let (part, whole) = STABLE_SHARE;
        self.kept * whole >= self.before.max(self.now) * part
    }
}

/// WINDOW's count in COUNTS, added if missing; cells come window by window,
/// so the last is the likeliest.
fn window_count(counts: &mut Vec<WindowCount>, window: i64) -> &mut WindowCount {
    let at = counts.iter().rposition(|c| c.window == window).unwrap_or_else(|| {
        counts.push(WindowCount { window, before: 0, now: 0, kept: 0 });
        counts.len() - 1
    });
    &mut counts[at]
}

/// A copy of face BASE drawn in INK, added to FACES; its id.  None when
/// FACES has no BASE.
fn synthesize(faces: &mut FrameFaceMap, base: FaceId, ink: Ink) -> Option<FaceId> {
    let mut face = faces.get(&base)?.clone();
    let mut id = synthetic_id(base, ink);
    while faces.contains_key(&FaceId::new(id)) {
        id = SYNTHETIC_FACES | id.wrapping_add(1);
    }
    face.id = FaceId::new(id);
    face.foreground = dequantize(ink);
    faces.insert(face.id, face);
    Some(FaceId::new(id))
}

/// The id of face BASE drawn in INK: the same in every frame.
fn synthetic_id(base: FaceId, ink: Ink) -> u32 {
    use std::hash::{Hash, Hasher};
    let mut hasher = rustc_hash::FxHasher::default();
    (base.get(), ink).hash(&mut hasher);
    SYNTHETIC_FACES | u32::try_from(hasher.finish() >> 33).unwrap_or_default()
}

/// Give face ID the font layout resolved for CH under face BASE.
fn mirror_char_font(char_fonts: &mut CharFontTable, base: FaceId, id: FaceId, ch: char) {
    if let Some(glyph) = char_fonts.get(&base).and_then(|by_char| by_char.get(&ch)).copied() {
        char_fonts.entry(id).or_default().insert(ch, glyph);
    }
}

fn lerp(from: Color, to: Color, t: f32) -> Color {
    let mix = |a: f32, b: f32| a + (b - a) * t;
    Color::new(mix(from.r, to.r), mix(from.g, to.g), mix(from.b, to.b), mix(from.a, to.a))
}

#[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss, reason = "clamped to 0..=1 first, so the step fits a u16")]
fn quantize(color: Color) -> Ink {
    [color.r, color.g, color.b, color.a].map(|c| (c.clamp(0.0, 1.0) * LEVELS).round() as u16)
}

fn dequantize(ink: Ink) -> Color {
    let [r, g, b, a] = ink.map(|c| f32::from(c) / LEVELS);
    Color::new(r, g, b, a)
}

#[cfg(test)]
mod tests;
