//! Complete user-facing visual configuration snapshot.
//!
//! Cursor behavior, window and child-frame animations share one control
//! plane even though the renderer stores and executes them in different
//! subsystems.  Keeping that distinction behind `VisualConfig` gives Elisp a
//! single named, typed, atomic interface without flattening the runtime model.

use crate::window_animation::{
    WindowAnimation, WindowAnimationsConfig, default_window_close, default_window_movement,
    default_window_open, default_window_resize,
};
use std::time::Duration;

/// How the cursor is drawn (`CursorLookStyle`), with its light: a glow
/// GLOW_REACH pixels around the selected cursor at GLOW_OPACITY, and an
/// unselected or unfocused cursor at GHOST_OPACITY.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct CursorLookConfig {
    pub style: crate::CursorLookStyle,
    pub glow_reach: f32,
    pub glow_opacity: f32,
    pub ghost_opacity: f32,
}

impl Default for CursorLookConfig {
    fn default() -> Self {
        Self {
            style: crate::CursorLookStyle::Soft,
            glow_reach: 6.0,
            glow_opacity: 0.35,
            ghost_opacity: 0.35,
        }
    }
}

/// The streak a cursor leaves when it jumps within its window: ENABLED, a
/// jump of ROWS lines or more, the window showing the same text from the
/// same start, draws a tapered streak from where the cursor was into it,
/// fading over DURATION once the cursor shows where it landed.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct CursorStreakConfig {
    pub enabled: bool,
    pub rows: u32,
    pub duration: Duration,
}

impl Default for CursorStreakConfig {
    fn default() -> Self {
        Self { enabled: true, rows: 5, duration: Duration::from_millis(100) }
    }
}

/// Motion as a whole: REDUCED turns every animation off, the cursor's
/// streak, windows' and layers', for the user or the desktop that asks for
/// less motion.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct MotionConfig {
    pub reduced: bool,
}

/// Desired visual configuration owned by the evaluator and published as one
/// snapshot to the render thread.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct VisualConfig {
    #[serde(default)]
    pub cursor_look: CursorLookConfig,
    #[serde(default)]
    pub cursor_streak: CursorStreakConfig,
    #[serde(default)]
    pub motion: MotionConfig,
    /// Global controls over every window-animation slot below.
    #[serde(default)]
    pub window_animations: WindowAnimationsConfig,
    /// A window appearing: `split-window` and anything else that adds one.
    #[serde(default = "default_window_open")]
    pub window_open: WindowAnimation,
    /// A window going away: `delete-window`, `delete-other-windows`.
    #[serde(default = "default_window_close")]
    pub window_close: WindowAnimation,
    /// A surviving window whose *size* changes. Drives geometry.
    #[serde(default = "default_window_resize")]
    pub window_resize: WindowAnimation,
    /// A surviving window that only moves. Drives geometry.
    #[serde(default = "default_window_movement")]
    pub window_movement: WindowAnimation,
}

/// Written out rather than derived, because the four window-animation slots do
/// not share a default: opening and closing are easings, resizing and moving
/// are springs, and closing ships disabled. A `#[derive(Default)]` would give
/// all four the same value and silently ignore the `#[serde(default = ...)]`
/// attributes above, which only apply to deserialization.
impl Default for VisualConfig {
    fn default() -> Self {
        Self {
            cursor_look: CursorLookConfig::default(),
            cursor_streak: CursorStreakConfig::default(),
            motion: MotionConfig::default(),
            window_animations: WindowAnimationsConfig::default(),
            window_open: default_window_open(),
            window_close: default_window_close(),
            window_resize: default_window_resize(),
            window_movement: default_window_movement(),
        }
    }
}

// The behavioural slots publish their schema too. Hand-written rather than
// macro-declared because their defaults differ per instance, but a widget needs
// the same description of them either way.
crate::effect_schema!(CursorLookConfig {
    style: crate::CursorLookStyle,
    glow_reach: f32,
    glow_opacity: f32,
    ghost_opacity: f32,
});
crate::effect_schema!(CursorStreakConfig { enabled: bool, rows: u32, duration: Duration });
crate::effect_schema!(MotionConfig { reduced: bool });
