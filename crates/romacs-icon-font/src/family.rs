// What build.rs and the library both say of the font (each `include!`s it).

/// The font's family name, as Fontconfig and a face's `:family` know it.
pub const FAMILY: &str = "Romacs Icons";

/// The codepoint of the R of Romacs's mark, in the Supplementary Private
/// Use Area-A, which no Nerd Fonts glyph uses.
pub const ROMACS: u32 = 0xFE038;
