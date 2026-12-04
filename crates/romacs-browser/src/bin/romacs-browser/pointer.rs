//! A session's pointer action as CEF's mouse events. A button held down
//! stays in the flags of the events after it until it comes up, so a move
//! to a drag's end extends a selection.

use cef::{BrowserHost, ImplBrowserHost, MouseButtonType, MouseEvent};
use romacs_browser_proto::{Button, Mouse};

/// CEF's flag of BUTTON held down (`EVENTFLAG_*_MOUSE_BUTTON`).
fn held_flag(button: Button) -> u32 {
    match button {
        Button::Left => 16,
        Button::Middle => 32,
        Button::Right => 64,
    }
}

fn button_type(button: Button) -> MouseButtonType {
    match button {
        Button::Left => MouseButtonType::LEFT,
        Button::Middle => MouseButtonType::MIDDLE,
        Button::Right => MouseButtonType::RIGHT,
    }
}

/// The buttons held after ACTION, from HELD before it.
#[must_use]
pub fn held_after(held: u32, action: Mouse) -> u32 {
    match action {
        Mouse::Down { button, .. } => held | held_flag(button),
        Mouse::Up { button, .. } => held & !held_flag(button),
        Mouse::Leave => 0,
        Mouse::Move | Mouse::Wheel { .. } => held,
    }
}

/// Do ACTION on HOST at (X, Y) with MODS, HELD the buttons down before it.
pub fn act(host: &BrowserHost, action: Mouse, (x, y): (i32, i32), mods: u8, held: u32) {
    let event = MouseEvent { x, y, modifiers: crate::keys::flags(mods) | held };
    match action {
        Mouse::Move => host.send_mouse_move_event(Some(&event), 0),
        Mouse::Leave => host.send_mouse_move_event(Some(&event), 1),
        Mouse::Down { button, clicks } => host.send_mouse_click_event(Some(&event), button_type(button), 0, i32::from(clicks.max(1))),
        Mouse::Up { button, clicks } => host.send_mouse_click_event(Some(&event), button_type(button), 1, i32::from(clicks.max(1))),
        Mouse::Wheel { dx, dy } => host.send_mouse_wheel_event(Some(&event), dx, dy),
    }
}
