//! The VM's pointer action on a page as the helper's request
//! (`browser_service.rs` sends it).

use romacs_browser_proto::{Button, Mouse, Request, modifier};
use romacs_vm::{BrowserButton, BrowserMouse, BrowserPointer};

fn button(button: BrowserButton) -> Button {
    match button {
        BrowserButton::Left => Button::Left,
        BrowserButton::Middle => Button::Middle,
        BrowserButton::Right => Button::Right,
    }
}

fn action(action: BrowserPointer) -> Mouse {
    match action {
        BrowserPointer::Move => Mouse::Move,
        BrowserPointer::Down { button: b, clicks } => Mouse::Down { button: button(b), clicks },
        BrowserPointer::Up { button: b, clicks } => Mouse::Up { button: button(b), clicks },
        BrowserPointer::Wheel { dx, dy } => Mouse::Wheel { dx, dy },
        BrowserPointer::Leave => Mouse::Leave,
    }
}

/// MOUSE on the helper's PAGE.
pub fn request(page: u64, mouse: &BrowserMouse) -> Request {
    let mods = [(mouse.shift, modifier::SHIFT), (mouse.control, modifier::CONTROL), (mouse.alt, modifier::ALT)]
        .into_iter().filter(|(on, _)| *on).fold(0, |mods, (_, bit)| mods | bit);
    Request::Mouse { page, action: action(mouse.action), x: mouse.x, y: mouse.y, mods }
}
