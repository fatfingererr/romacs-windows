//! The names of what a page asks permission for, as the session reads
//! them, from CEF's bits: `cef_media_access_permission_types_t` for a
//! media request, `cef_permission_request_types_t` for a prompt. A bit
//! this table does not know is named by its value.

/// A media request's devices.
const MEDIA: [(u32, &str); 4] = [(1, "microphone"), (2, "camera"), (4, "screen-audio"), (8, "screen")];

/// A permission prompt's requests.
const PROMPT: [(u32, &str); 29] = [
    (1, "ar-session"), (1 << 1, "camera-pan-tilt-zoom"), (1 << 2, "camera"), (1 << 3, "captured-surface-control"),
    (1 << 4, "clipboard"), (1 << 5, "top-level-storage-access"), (1 << 6, "disk-quota"), (1 << 7, "local-fonts"),
    (1 << 8, "geolocation"), (1 << 9, "hand-tracking"), (1 << 10, "identity-provider"), (1 << 11, "idle-detection"),
    (1 << 12, "microphone"), (1 << 13, "midi-sysex"), (1 << 14, "multiple-downloads"), (1 << 15, "notifications"),
    (1 << 16, "keyboard-lock"), (1 << 17, "pointer-lock"), (1 << 18, "protected-media-identifier"),
    (1 << 19, "register-protocol-handler"), (1 << 20, "storage-access"), (1 << 21, "vr-session"),
    (1 << 22, "web-app-installation"), (1 << 23, "window-management"), (1 << 24, "file-system-access"),
    (1 << 25, "local-network-access"), (1 << 26, "local-network"), (1 << 27, "loopback-network"), (1 << 28, "sensors"),
];

fn names(table: &[(u32, &str)], bits: u32) -> Vec<String> {
    (0..32).map(|shift| 1_u32 << shift).filter(|bit| bits & bit != 0)
        .map(|bit| table.iter().find(|(known, _)| *known == bit).map_or_else(|| format!("permission-{bit}"), |(_, name)| (*name).to_owned()))
        .collect()
}

/// The devices a media request's BITS ask for.
#[must_use]
pub fn media(bits: u32) -> Vec<String> { names(&MEDIA, bits) }

/// What a permission prompt's BITS ask for.
#[must_use]
pub fn prompt(bits: u32) -> Vec<String> { names(&PROMPT, bits) }

#[cfg(test)]
mod tests {
    #[test]
    fn bits_are_named_in_order_and_unknown_ones_by_value() {
        assert_eq!(super::media(1 | 2), ["microphone", "camera"]);
        assert_eq!(super::prompt((1 << 8) | (1 << 15)), ["geolocation", "notifications"]);
        assert_eq!(super::prompt(1 << 31), ["permission-2147483648"]);
        assert!(super::media(0).is_empty());
    }
}
