//! A Lisp input event as a key press on a web page
//! (`romacs-browser--key`): the Windows key code Chromium reads, the
//! modifiers, and the text it types. The event is read as romacs-term
//! reads it (`terminal_keys`); a US layout names each character's key.

use crate::BrowserKey;
use crate::terminal_keys::{Base, KeyEvent};

/// The Windows key code of the US-layout key that types C, and whether
/// it takes Shift; 0 for a character no key types.
fn character_key(c: char) -> (u16, bool) {
    const SHIFTED_DIGITS: &str = ")!@#$%^&*(";
    const PUNCTUATION: [(char, char, u16); 11] = [
        (';', ':', 0xBA), ('=', '+', 0xBB), (',', '<', 0xBC), ('-', '_', 0xBD), ('.', '>', 0xBE), ('/', '?', 0xBF),
        ('`', '~', 0xC0), ('[', '{', 0xDB), ('\\', '|', 0xDC), (']', '}', 0xDD), ('\'', '"', 0xDE),
    ];
    let ascii = u16::try_from(u32::from(c)).unwrap_or(0);
    match c {
        'a'..='z' => (ascii - 0x20, false),
        'A'..='Z' | '0'..='9' | ' ' => (ascii, c.is_ascii_uppercase()),
        _ => {
            if let Some(digit) = SHIFTED_DIGITS.find(c) {
                return (0x30 + u16::try_from(digit).unwrap_or(0), true);
            }
            PUNCTUATION.iter().find_map(|&(plain, shifted, key)| {
                (c == plain || c == shifted).then_some((key, c == shifted))
            }).unwrap_or((0, false))
        }
    }
}

/// The Windows key code of the function key NAME and the text it types.
fn function_key(name: &str) -> Option<(u16, &'static str)> {
    Some(match name {
        "return" => (0x0D, "\r"), "tab" | "backtab" => (0x09, "\t"), "backspace" => (0x08, ""), "escape" => (0x1B, ""),
        "prior" => (0x21, ""), "next" => (0x22, ""), "end" => (0x23, ""), "home" => (0x24, ""),
        "left" => (0x25, ""), "up" => (0x26, ""), "right" => (0x27, ""), "down" => (0x28, ""),
        "insert" => (0x2D, ""), "delete" | "deletechar" => (0x2E, ""),
        _ => {
            let number: u16 = name.strip_prefix('f')?.parse().ok().filter(|n| (1..=24).contains(n))?;
            (0x6F + number, "")
        }
    })
}

/// The press of a character C as Emacs reads it: a control character
/// (`C-a` is 1, RET 13, DEL 127) is its key with Control, or the key a
/// terminal sends it as.
fn character_press(c: char, event: KeyEvent<'_>) -> Result<BrowserKey, String> {
    let named = match u32::from(c) {
        9 => Some("tab"),
        13 => Some("return"),
        27 => Some("escape"),
        127 => Some("backspace"),
        _ => None,
    };
    if let Some(name) = named {
        return named_press(name, event);
    }
    let (c, control) = match u32::from(c) {
        0 => (' ', true),
        code @ 1..=26 => (char::from_u32(code + 0x60).unwrap_or('a'), true),
        28..=31 => (char::from_u32(u32::from(c) + 0x40).unwrap_or('\\'), true),
        _ => (c, event.control),
    };
    let (code, shifted) = character_key(c);
    let types = !control && !event.meta;
    Ok(BrowserKey { code, shift: event.shift || shifted, control, alt: event.meta, text: if types { c.to_string() } else { String::new() } })
}

fn named_press(name: &str, event: KeyEvent<'_>) -> Result<BrowserKey, String> {
    let (code, text) = function_key(name).ok_or_else(|| format!("No page key for {name}"))?;
    let types = !event.control && !event.meta;
    Ok(BrowserKey { code, shift: event.shift || name == "backtab", control: event.control, alt: event.meta,
                    text: if types { text.to_owned() } else { String::new() } })
}

/// EVENT as a press on a page: none for a key with Super, Hyper or Alt,
/// which stays Romacs's; an error for a symbol that names no key (a
/// mouse event's).
pub(crate) fn page_key(event: KeyEvent<'_>) -> Result<Option<BrowserKey>, String> {
    if event.other {
        return Ok(None);
    }
    let press = match event.base {
        Base::Char(c) => character_press(c, event),
        Base::Key(name) => {
            let mut chars = name.chars();
            match (chars.next(), chars.next()) {
                // `C-m` and the GUI's other control keys are their letter's.
                (Some(c), None) => character_press(c, event),
                _ => named_press(name, event),
            }
        }
    };
    press.map(Some)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::terminal_keys::{character_event, symbol_event};

    /// CODE pressed with MODS (`S`, `C`, `M` for Shift, Control, Alt) typing TEXT.
    fn key(code: u16, mods: &str, text: &str) -> BrowserKey {
        BrowserKey { code, shift: mods.contains('S'), control: mods.contains('C'), alt: mods.contains('M'), text: text.into() }
    }
    fn chr(code: i64) -> BrowserKey { page_key(character_event(code).unwrap()).unwrap().unwrap() }
    fn sym(name: &str) -> BrowserKey { page_key(symbol_event(name)).unwrap().unwrap() }

    #[test]
    fn characters_press_their_us_keys() {
        assert_eq!(chr('a' as i64), key(0x41, "", "a"));
        assert_eq!(chr('A' as i64), key(0x41, "S", "A"));
        assert_eq!(chr('7' as i64), key(0x37, "", "7"));
        assert_eq!(chr('!' as i64), key(0x31, "S", "!"));
        assert_eq!(chr('?' as i64), key(0xBF, "S", "?"));
        assert_eq!(chr(' ' as i64), key(0x20, "", " "));
        assert_eq!(chr('λ' as i64), key(0, "", "λ"));
        assert_eq!(chr('🙂' as i64), key(0, "", "🙂"));
    }

    #[test]
    fn control_and_meta_type_nothing() {
        assert_eq!(chr(1), key(0x41, "C", ""));
        assert_eq!(chr(0), key(0x20, "C", ""));
        assert_eq!(chr(0x800_0000 | 'f' as i64), key(0x46, "M", ""));
        assert_eq!(chr(0x400_0000 | '%' as i64), key(0x35, "SC", ""));
        assert_eq!(sym("C-m"), key(0x4D, "C", ""));
    }

    #[test]
    fn control_characters_are_their_keys() {
        assert_eq!(chr(13), key(0x0D, "", "\r"));
        assert_eq!(chr(9), key(0x09, "", "\t"));
        assert_eq!(chr(27), key(0x1B, "", ""));
        assert_eq!(chr(127), key(0x08, "", ""));
    }

    #[test]
    fn function_keys_press_their_codes() {
        assert_eq!(sym("down"), key(0x28, "", ""));
        assert_eq!(sym("next"), key(0x22, "", ""));
        assert_eq!(sym("return"), key(0x0D, "", "\r"));
        assert_eq!(sym("S-tab"), key(0x09, "S", "\t"));
        assert_eq!(sym("backtab"), key(0x09, "S", "\t"));
        assert_eq!(sym("C-M-left"), key(0x25, "CM", ""));
        assert_eq!(sym("f5"), key(0x74, "", ""));
        assert_eq!(sym("f24"), key(0x87, "", ""));
    }

    #[test]
    fn keys_a_page_lacks_are_romacs_or_errors() {
        assert_eq!(page_key(symbol_event("s-a")), Ok(None));
        assert_eq!(page_key(character_event(0x80_0000 | 'a' as i64).unwrap()), Ok(None));
        assert!(page_key(symbol_event("mouse-1")).is_err());
        assert!(page_key(symbol_event("f25")).is_err());
    }
}
