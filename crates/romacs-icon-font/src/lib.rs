//! Romacs Icons, Romacs's icon font, as build.rs builds it: every glyph of
//! Symbols Nerd Font Mono 3.4.0 at Nerd Fonts' own codepoints, one text
//! column wide, the R of Romacs's mark at `ROMACS` and a one-column
//! ellipsis at `ELLIPSIS`; and the glyphs'
//! Nerd Fonts names (`glyph`).

use std::path::{Path, PathBuf};

include!("family.rs");
include!(concat!(env!("OUT_DIR"), "/names.rs"));

/// The font file's bytes.
pub const TTF: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/RomacsIcons.ttf"));

/// The codepoint of the glyph Nerd Fonts names NAME (`nf-md-folder`, or
/// without its `nf-`), or `None` where no glyph has that name. A few names
/// are of characters outside the Private Use Areas, which Romacs Icons does
/// not draw.
#[must_use]
pub fn glyph(name: &str) -> Option<char> {
    let name = name.strip_prefix("nf-").unwrap_or(name);
    let at = NAMES.binary_search_by(|(entry, _)| (*entry).cmp(name)).ok()?;
    char::from_u32(NAMES[at].1)
}

/// The names, without `nf-`, of the glyphs whose name starts with PREFIX
/// (without `nf-`), in order.
pub fn names(prefix: &str) -> impl Iterator<Item = &'static str> + '_ {
    let start = NAMES.partition_point(|(name, _)| *name < prefix);
    NAMES[start..].iter().map(|(name, _)| *name).take_while(move |name| name.starts_with(prefix))
}

/// The calls of `file_in` in this process, which name their temporary files.
static CALLS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// The font as a file in DIR, for a catalog that reads fonts from files:
/// named by its contents (FNV-1a), so binaries with other drawings keep
/// their own, and written once, through a temporary name of this call's
/// own, so no reader, and no other writer, finds part of it.
///
/// # Errors
///
/// When DIR cannot be made or written.
pub fn file_in(dir: &Path) -> std::io::Result<PathBuf> {
    let digest = TTF.iter().fold(0xcbf2_9ce4_8422_2325_u64, |hash, &byte| (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3));
    let path = dir.join(format!("RomacsIcons-{digest:016x}.ttf"));
    if std::fs::read(&path).is_ok_and(|bytes| bytes == TTF) {
        return Ok(path);
    }
    std::fs::create_dir_all(dir)?;
    let call = CALLS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let partial = dir.join(format!(".RomacsIcons-{}-{call}.partial", std::process::id()));
    std::fs::write(&partial, TTF)?;
    std::fs::rename(&partial, &path)?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_finds_its_glyph_with_or_without_nf() {
        assert_eq!(glyph("nf-md-folder_outline"), Some('\u{F0256}'));
        assert_eq!(glyph("dev-rust"), Some('\u{E7A8}'));
        assert_eq!(glyph("nf-no-such-glyph"), None);
        assert!(NAMES.windows(2).all(|pair| pair[0].0 < pair[1].0), "sorted, no name twice");
        assert!(names("md-folder_").all(|name| name.starts_with("md-folder_")));
        assert!(names("md-folder_").any(|name| name == "md-folder_outline"));
        assert_eq!(names("").count(), NAMES.len());
    }
}
