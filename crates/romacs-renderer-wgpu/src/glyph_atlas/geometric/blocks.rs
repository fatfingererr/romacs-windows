//! Procedural rasterizer for Unicode Block Elements (`U+2580..=U+259F`).

use super::Canvas;

const UL: u8 = 0b0001;
const UR: u8 = 0b0010;
const LL: u8 = 0b0100;
const LR: u8 = 0b1000;

/// Quadrant masks for `U+2596..=U+259F`.
const QUADRANTS: [u8; 10] = [
    LL,            // 2596 ▖
    LR,            // 2597 ▗
    UL,            // 2598 ▘
    UL | LL | LR,  // 2599 ▙
    UL | LR,       // 259A ▚
    UL | UR | LL,  // 259B ▛
    UL | UR | LR,  // 259C ▜
    UR,            // 259D ▝
    UR | LL,       // 259E ▞
    UR | LL | LR,  // 259F ▟
];

/// Draws a Block Elements character (`U+2580..=U+259F`) onto `canvas`.
pub(super) fn draw(cp: u32, canvas: &mut Canvas) {
    let w = canvas.width();
    let h = canvas.height();
    let mid_x = half_x(w);
    let mid_y = half_y(h);
    match cp {
        0x2580 => canvas.fill_rect(0, 0, w, mid_y.max(1), 255),
        0x2581..=0x2588 => {
            let fill_h = eighth(h, cp - 0x2580);
            canvas.fill_rect(0, h.saturating_sub(fill_h), w, h, 255);
        }
        0x2589..=0x258F => {
            let fill_w = eighth(w, 8 - (cp - 0x2588));
            canvas.fill_rect(0, 0, fill_w, h, 255);
        }
        0x2590 => {
            let start = if w <= 1 { 0 } else { mid_x };
            canvas.fill_rect(start, 0, w, h, 255);
        }
        0x2591 => canvas.fill_rect(0, 0, w, h, 64),
        0x2592 => canvas.fill_rect(0, 0, w, h, 128),
        0x2593 => canvas.fill_rect(0, 0, w, h, 192),
        0x2594 => canvas.fill_rect(0, 0, w, eighth(h, 1), 255),
        0x2595 => canvas.fill_rect(w.saturating_sub(eighth(w, 1)), 0, w, h, 255),
        0x2596..=0x259F => {
            if let Ok(index) = usize::try_from(cp - 0x2596)
                && let Some(&mask) = QUADRANTS.get(index)
            {
                draw_quadrants(canvas, mask, mid_x, mid_y);
            }
        }
        _ => {}
    }
}

/// Shared horizontal half-cell split used by `▌`/`▐` and all quadrants so
/// stacked half blocks and quadrants align with zero 1px notch on odd widths.
const fn half_x(width: u32) -> u32 {
    eighth(width, 4)
}

/// Shared vertical half-cell split used by `▀`/`▄` and all quadrants so
/// adjacent half blocks and quadrants align with zero 1px notch on odd heights.
const fn half_y(height: u32) -> u32 {
    height.saturating_sub(eighth(height, 4))
}

/// Computes `round(axis_len * num / 8)` clamped to `1..=axis_len`.
const fn eighth(axis_len: u32, num: u32) -> u32 {
    if axis_len == 0 {
        return 0;
    }
    let rounded = (axis_len.saturating_mul(num) + 4) / 8;
    if rounded == 0 {
        1
    } else if rounded > axis_len {
        axis_len
    } else {
        rounded
    }
}

fn draw_quadrants(canvas: &mut Canvas, mask: u8, mid_x: u32, mid_y: u32) {
    let w = canvas.width();
    let h = canvas.height();
    let left_end = mid_x.max(1);
    let right_start = if w <= 1 { 0 } else { mid_x };
    let top_end = mid_y.max(1);
    let bot_start = if h <= 1 { 0 } else { mid_y };
    if mask & UL != 0 {
        canvas.fill_rect(0, 0, left_end, top_end, 255);
    }
    if mask & UR != 0 {
        canvas.fill_rect(right_start, 0, w, top_end, 255);
    }
    if mask & LL != 0 {
        canvas.fill_rect(0, bot_start, left_end, h, 255);
    }
    if mask & LR != 0 {
        canvas.fill_rect(right_start, bot_start, w, h, 255);
    }
}
