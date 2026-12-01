//! The cursor's look (`romacs-cursor-look-*`): how much of a cursor shows
//! and the light around it, from the look, whether it is its frame's active
//! cursor, and whether its frame has the focus.  Pure: the cursor emitter draws what
//! this decides, so every path that draws a cursor shows the same one.

use romacs_display_protocol::types::Rect;
use romacs_display_protocol::{CursorLookConfig, CursorLookStyle, CursorStyle};

/// One cursor's light.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct CursorLight {
    /// The cursor's opacity, 1 for a lit cursor, the ghost's for an
    /// unselected or unfocused one.
    pub(super) body: f32,
    /// The glow's opacity around a bar or hbar; 0 draws none.
    pub(super) glow: f32,
    /// A filled box drawn as its outline: an unfocused frame's cursor, as
    /// GNU draws it hollow.
    pub(super) hollow_box: bool,
}

/// How far beyond a cursor's own rect its look may touch pixels: the
/// glow's reach and the one pixel its quad's edge shades; none for
/// `plain'.  The cursor layer's footprint is the cursor's rect grown by
/// this on every side, and the glow is drawn within it (its quad is padded
/// by exactly this, `glow_reach' + 1).
pub fn cursor_light_outset(look: &CursorLookConfig) -> f32 {
    if look.style == CursorLookStyle::Plain { 0.0 } else { glow_reach(look) + 1.0 }
}

/// How far the glow around a lit bar reaches.
pub(super) fn glow_reach(look: &CursorLookConfig) -> f32 {
    look.glow_reach.max(0.0)
}

/// The light of a cursor of STYLE under LOOK: lit when ACTIVE, its
/// frame's selected window's cursor, and its frame FOCUSED; a ghost else.
pub(super) fn cursor_light(look: &CursorLookConfig, style: CursorStyle, active: bool, focused: bool) -> CursorLight {
    if look.style == CursorLookStyle::Plain {
        return CursorLight { body: 1.0, glow: 0.0, hollow_box: false };
    }
    let lit = active && focused;
    let line = matches!(style, CursorStyle::Bar(_) | CursorStyle::Hbar(_));
    CursorLight {
        body: if lit { 1.0 } else { look.ghost_opacity.clamp(0.0, 1.0) },
        glow: if lit && line { look.glow_opacity.clamp(0.0, 1.0) } else { 0.0 },
        hollow_box: matches!(style, CursorStyle::FilledBox) && !lit,
    }
}

/// What the compositor tells the renderer of the cursor before each frame:
/// whether its frame has the focus, which lights it, and a jump's streak
/// (`romacs-cursor-streak-*'), drawn under the text.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CursorFrame {
    pub focused: bool,
    pub streak: Option<CursorStreak>,
}

impl Default for CursorFrame {
    fn default() -> Self {
        Self { focused: true, streak: None }
    }
}

/// How strong a streak is, against its cursor, as it starts.
const STREAK_OPACITY: f32 = 0.5;

/// A cursor's streak this frame: from where it was (FROM) into where it
/// landed (TO), PROGRESS (0 to 1) of the way through its fade.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CursorStreak {
    pub from: Rect,
    pub to: Rect,
    pub progress: f32,
}

/// STREAK's quad, [tail, head, head, tail] corners round its axis, and its
/// opacity against its cursor's: as wide as the cursor where it lands,
/// narrowing to a point at its tail, which runs into the cursor as it fades,
/// both on one ease-out curve.  None once nothing of it is left.
pub(super) fn streak_quad(streak: &CursorStreak) -> Option<([(f32, f32); 4], f32)> {
    let eased = 1.0 - (1.0 - streak.progress.clamp(0.0, 1.0)).powi(3);
    let center = |r: Rect| (r.x + r.width / 2.0, r.y + r.height / 2.0);
    let (head, from) = (center(streak.to), center(streak.from));
    let tail = (from.0 + (head.0 - from.0) * eased, from.1 + (head.1 - from.1) * eased);
    let (dx, dy) = (head.0 - tail.0, head.1 - tail.1);
    let length = dx.hypot(dy);
    if length < 1.0 || eased >= 1.0 {
        return None;
    }
    let (nx, ny) = (-dy / length, dx / length);
    let (head_half, tail_half) = (streak.to.width / 2.0, 0.5);
    Some((
        [
            (tail.0 + nx * tail_half, tail.1 + ny * tail_half),
            (head.0 + nx * head_half, head.1 + ny * head_half),
            (head.0 - nx * head_half, head.1 - ny * head_half),
            (tail.0 - nx * tail_half, tail.1 - ny * tail_half),
        ],
        STREAK_OPACITY * (1.0 - eased),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_footprint_grows_by_the_glow_and_not_at_all_for_plain() {
        let soft = CursorLookConfig::default();
        assert_eq!(cursor_light_outset(&soft), soft.glow_reach + 1.0);
        let plain = CursorLookConfig { style: CursorLookStyle::Plain, ..Default::default() };
        assert_eq!(cursor_light_outset(&plain), 0.0);
    }

    #[test]
    fn plain_draws_every_cursor_whole_and_unlit() {
        let look = CursorLookConfig { style: CursorLookStyle::Plain, ..Default::default() };
        for (style, active, focused) in [(CursorStyle::Bar(2.0), true, false), (CursorStyle::FilledBox, false, true)] {
            assert_eq!(cursor_light(&look, style, active, focused), CursorLight { body: 1.0, glow: 0.0, hollow_box: false });
        }
    }

    #[test]
    fn soft_lights_the_focused_cursor_and_ghosts_the_rest() {
        let look = CursorLookConfig::default();
        let lit = cursor_light(&look, CursorStyle::Bar(2.0), true, true);
        assert_eq!((lit.body, lit.glow, lit.hollow_box), (1.0, look.glow_opacity, false));
        let unselected = cursor_light(&look, CursorStyle::Bar(1.0), false, true);
        assert_eq!((unselected.body, unselected.glow), (look.ghost_opacity, 0.0));
        let unfocused = cursor_light(&look, CursorStyle::FilledBox, true, false);
        assert_eq!((unfocused.body, unfocused.hollow_box), (look.ghost_opacity, true));
        let unfocused_bar = cursor_light(&look, CursorStyle::Bar(2.0), true, false);
        assert_eq!((unfocused_bar.body, unfocused_bar.glow), (look.ghost_opacity, 0.0));
        assert_eq!(cursor_light(&look, CursorStyle::FilledBox, true, true).glow, 0.0, "a block is not lit");
    }

    fn streak(progress: f32) -> CursorStreak {
        CursorStreak { from: Rect::new(10.0, 0.0, 8.0, 16.0), to: Rect::new(10.0, 160.0, 8.0, 16.0), progress }
    }

    #[test]
    fn a_streak_runs_from_the_old_spot_into_the_cursor_and_narrows_to_its_tail() {
        let (quad, opacity) = streak_quad(&streak(0.0)).expect("a streak as it starts");
        assert_eq!(opacity, STREAK_OPACITY);
        let ys = quad.map(|(_, y)| y);
        assert_eq!((ys[0], ys[1]), (8.0, 168.0), "tail at the old cell's centre, head at the cursor's");
        let width = |a: (f32, f32), b: (f32, f32)| (a.0 - b.0).hypot(a.1 - b.1);
        assert!((width(quad[1], quad[2]) - 8.0).abs() < 1e-3, "as wide as the cursor where it lands");
        assert!((width(quad[0], quad[3]) - 1.0).abs() < 1e-3, "a point at its tail");
    }

    #[test]
    fn a_streak_retracts_and_fades_on_one_curve_and_then_is_gone() {
        let (half, fading) = streak_quad(&streak(0.5)).unwrap();
        assert!(half[0].1 > 8.0 + 0.8 * 160.0, "ease-out: most of the way at half time: {half:?}");
        assert!(fading < STREAK_OPACITY && fading > 0.0);
        assert_eq!(streak_quad(&streak(1.0)), None);
        let still = CursorStreak { from: Rect::new(10.0, 160.0, 8.0, 16.0), ..streak(0.0) };
        assert_eq!(streak_quad(&still), None, "no streak where the cursor did not move");
    }
}
