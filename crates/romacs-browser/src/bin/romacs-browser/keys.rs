//! A session's key press as CEF's key events: one logical press becomes
//! RAWKEYDOWN, CHAR when it types text CEF can carry in one UTF-16 unit,
//! and KEYUP; other text is inserted through CDP `Input.insertText`. A
//! press carrying Chromium editing commands goes through CDP
//! `Input.dispatchKeyEvent`.

use cef::{BrowserHost, ImplBrowserHost, KeyEvent, KeyEventType};
use romacs_browser_proto::modifier;

/// CEF's event flags for a press's MODS.
pub fn flags(mods: u8) -> u32 {
    let flag = |bit: u8, cef: u32| if mods & bit != 0 { cef } else { 0 };
    // EVENTFLAG_SHIFT_DOWN, EVENTFLAG_CONTROL_DOWN, EVENTFLAG_ALT_DOWN.
    flag(modifier::SHIFT, 2) | flag(modifier::CONTROL, 4) | flag(modifier::ALT, 8)
}

/// The X11 keycode (evdev's plus 8) of the US-layout key with the Windows
/// key code KEY, 0 for a key with none; Chromium reads the physical key
/// (the DOM `code`) from it.
fn native_code(key: u16) -> i32 {
    const LETTERS: [i32; 26] = [30, 48, 46, 32, 18, 33, 34, 35, 23, 36, 37, 38, 50, 49, 24, 25, 16, 19, 31, 20, 22, 47, 17, 45, 21, 44];
    let evdev = match key {
        0x41..=0x5A => LETTERS[usize::from(key - 0x41)],
        0x31..=0x39 => i32::from(key - 0x31) + 2,
        0x30 => 11,
        0x70..=0x79 => i32::from(key - 0x70) + 59,
        0x7A => 87, 0x7B => 88,
        0x08 => 14, 0x09 => 15, 0x0D => 28, 0x1B => 1, 0x20 => 57,
        0x21 => 104, 0x22 => 109, 0x23 => 107, 0x24 => 102,
        0x25 => 105, 0x26 => 103, 0x27 => 106, 0x28 => 108, 0x2D => 110, 0x2E => 111,
        0xBA => 39, 0xBB => 13, 0xBC => 51, 0xBD => 12, 0xBE => 52, 0xBF => 53, 0xC0 => 41,
        0xDB => 26, 0xDC => 43, 0xDD => 27, 0xDE => 40,
        _ => return 0,
    };
    evdev + 8
}

/// Press KEY with MODS on PAGE's HOST, typing TEXT.
pub fn press(page: u64, host: &BrowserHost, key: u16, mods: u8, text: &str) {
    let units: Vec<u16> = text.encode_utf16().collect();
    let character = match units.as_slice() { [unit] => *unit, _ => 0 };
    let mut event = KeyEvent {
        type_: KeyEventType::RAWKEYDOWN,
        modifiers: flags(mods),
        windows_key_code: i32::from(key),
        native_key_code: native_code(key),
        character,
        unmodified_character: character,
        ..KeyEvent::default()
    };
    host.send_key_event(Some(&event));
    if character != 0 {
        event.type_ = KeyEventType::CHAR;
        host.send_key_event(Some(&event));
    } else if !text.is_empty() {
        commit(page, host, text);
    }
    event.type_ = KeyEventType::KEYUP;
    host.send_key_event(Some(&event));
}

/// CDP `Input.dispatchKeyEvent` modifier bits: Alt=1, Ctrl=2, Meta=4, Shift=8.
fn cdp_modifiers(mods: u8) -> u8 {
    let bit = |m: u8, cdp: u8| if mods & m != 0 { cdp } else { 0 };
    bit(modifier::ALT, 1) | bit(modifier::CONTROL, 2) | bit(modifier::SHIFT, 8)
}

/// Press KEY with MODS on HOST carrying Blink editing COMMANDS, through
/// CDP `Input.dispatchKeyEvent` (`rawKeyDown`, then `keyUp`).
pub fn press_commands(host: &BrowserHost, ids: (i32, i32), key: u16, mods: u8, commands: &[String]) {
    let (modifiers, native) = (cdp_modifiers(mods), native_code(key));
    let down = serde_json::json!({
        "id": ids.0, "method": "Input.dispatchKeyEvent",
        "params": { "type": "rawKeyDown", "modifiers": modifiers, "windowsVirtualKeyCode": key,
                    "nativeVirtualKeyCode": native, "commands": commands }
    }).to_string();
    let up = serde_json::json!({
        "id": ids.1, "method": "Input.dispatchKeyEvent",
        "params": { "type": "keyUp", "modifiers": modifiers, "windowsVirtualKeyCode": key,
                    "nativeVirtualKeyCode": native }
    }).to_string();
    let _ = host.send_dev_tools_message(Some(down.as_bytes()));
    let _ = host.send_dev_tools_message(Some(up.as_bytes()));
}

/// Insert TEXT into PAGE's focused element on HOST via CDP `Input.insertText`,
/// restoring browser focus so password fields and unfocused pages accept it.
pub fn commit(page: u64, host: &BrowserHost, text: &str) {
    host.set_focus(1);
    crate::adblock_cef::send_internal(
        host,
        "Input.insertText",
        &serde_json::json!({ "text": text }),
        crate::adblock_cef::InternalCall::Ignore(page),
    );
}
