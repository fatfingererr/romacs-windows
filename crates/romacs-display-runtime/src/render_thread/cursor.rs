//! The active cursor's place, its frame's focus and its streak. The cursor
//! is drawn where the frame puts it, the frame it arrives in: nothing here
//! moves it between frames. A jump within its window leaves a streak in the
//! frames after (`romacs-cursor-streak-*`). Blinking is Lisp's: GNU's
//! blink-cursor-mode turns a window's cursor off in the frame.

use std::time::Duration;

use romacs_display_protocol::CursorStreakConfig;
use romacs_display_protocol::frame_glyphs::FrameGlyphBuffer;
use romacs_display_protocol::frame_time::EventTime;
use romacs_display_protocol::presentation_origin::BufferModiff;
use romacs_display_protocol::types::Rect;
use romacs_renderer_wgpu::CursorStreak;

/// Where the active cursor stands: the IME's anchor and the chrome's.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct CursorTarget {
    pub(super) window_id: i64,
    pub(super) x: f32,
    pub(super) y: f32,
    /// The width of the cell it stands on.
    pub(super) cell: f32,
    pub(super) height: f32,
    /// Which frame owns this cursor (0 = root frame, non-zero = child frame_id)
    pub(super) frame_id: u64,
}

impl CursorTarget {
    /// A cursor on the cell at X, Y, CELL by HEIGHT.
    pub(super) fn new(window_id: i64, (x, y, cell, height): (f32, f32, f32, f32), frame_id: u64) -> Self {
        Self { window_id, x, y, cell, height, frame_id }
    }
}

/// Where the active cursor landed and what its window showed then: what
/// decides whether its next landing is a jump.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Landing {
    window_id: i64,
    buffer_id: u64,
    window_start: i64,
    modiff: BufferModiff,
    rect: Rect,
}

impl Landing {
    /// TARGET's landing in FRAME, the root frame ROOT's: none for a cursor
    /// in a child frame or in a window FRAME says nothing of.
    pub(super) fn of(frame: &FrameGlyphBuffer, target: &CursorTarget, root: u64) -> Option<Self> {
        if target.frame_id != root {
            return None;
        }
        let window = frame.window_infos.iter().find(|w| w.window_id.get() == target.window_id)?;
        Some(Self {
            window_id: target.window_id,
            buffer_id: window.buffer_id,
            window_start: window.window_start,
            modiff: window.buffer_modiff,
            rect: Rect::new(target.x, target.y, target.cell, target.height),
        })
    }

    /// Whether the cursor went from SELF to TO in a jump: ROWS lines or
    /// more within one window that shows the same text from the same start,
    /// so neither an edit nor a scroll nor another window.
    fn jumps_to(&self, to: &Self, rows: u32) -> bool {
        let threshold = (rows.max(1) as f32 - 0.5) * to.rect.height.max(1.0);
        self.window_id == to.window_id
            && self.buffer_id == to.buffer_id
            && self.window_start == to.window_start
            && self.modiff == to.modiff
            && (to.rect.y - self.rect.y).abs() >= threshold
    }
}

/// A streak from FROM into TO, fading over DURATION from SINCE: the time of
/// the frame that first showed the cursor at TO, none until that is drawn.
#[derive(Clone, Copy, Debug)]
struct Streak {
    from: Rect,
    to: Rect,
    duration: Duration,
    since: Option<EventTime>,
}

/// A frame window's active cursor, whether the frame has the focus, which
/// `romacs-cursor-look' shows as a lit or a ghosted cursor, and the streak
/// a jump leaves.
#[derive(Debug)]
pub(super) struct CursorState {
    target: Option<CursorTarget>,
    focused: bool,
    landing: Option<Landing>,
    streak: Option<Streak>,
}

impl Default for CursorState {
    fn default() -> Self {
        Self { target: None, focused: true, landing: None, streak: None }
    }
}

impl CursorState {
    /// Put the cursor at TARGET; whether it changed (needs redraw).
    pub(super) fn set_target(&mut self, target: CursorTarget) -> bool {
        let changed = self.target.as_ref() != Some(&target);
        self.target = Some(target);
        changed
    }

    pub(super) fn target_cloned(&self) -> Option<CursorTarget> {
        self.target.clone()
    }

    pub(super) fn clear_target(&mut self) {
        self.target = None;
    }

    /// The cursor landed at LANDING (none: in no window it can streak in):
    /// under CONFIG a jump within its window starts a streak, and any other
    /// move ends one.  The same landing again changes nothing.
    pub(super) fn land(&mut self, landing: Option<Landing>, config: &CursorStreakConfig) {
        if self.landing == landing {
            return;
        }
        let previous = std::mem::replace(&mut self.landing, landing);
        self.streak = match (previous, landing) {
            (Some(from), Some(to)) if config.enabled && from.jumps_to(&to, config.rows) => {
                Some(Streak { from: from.rect, to: to.rect, duration: config.duration, since: None })
            }
            _ => None,
        };
    }

    /// The streak to draw in the frame drawn AT.  The frame that first shows
    /// the cursor where it landed draws none and starts the streak's time,
    /// so the cursor never waits for it; the frames after draw it until its
    /// time is up, and the first one after draws none and ends it.
    pub(super) fn streak_for_frame(&mut self, at: EventTime) -> Option<CursorStreak> {
        let streak = self.streak.as_mut()?;
        let Some(since) = streak.since else {
            streak.since = Some(at);
            return None;
        };
        let elapsed = at.saturating_since(since).as_secs_f32();
        let progress = if streak.duration.is_zero() { 1.0 } else { elapsed / streak.duration.as_secs_f32() };
        if progress >= 1.0 {
            self.streak = None;
            return None;
        }
        Some(CursorStreak { from: streak.from, to: streak.to, progress })
    }

    /// Whether a streak is set to start or still showing: it needs frames.
    pub(super) fn streak_running(&self) -> bool {
        self.streak.is_some()
    }

    /// Whether the frame has the focus as its cursor shows it.
    pub(super) fn focused(&self) -> bool {
        self.focused
    }

    /// The frame gained or lost the focus; whether that changed (needs
    /// redraw). A window made without the focus is told so as it appears.
    pub(super) fn set_focused(&mut self, focused: bool) -> bool {
        let changed = focused != self.focused;
        self.focused = focused;
        changed
    }
}

#[cfg(test)]
mod tests;
