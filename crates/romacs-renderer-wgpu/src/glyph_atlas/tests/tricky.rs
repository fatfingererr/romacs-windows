//! Faces `FreeType` calls tricky (`FT_FACE_FLAG_TRICKY`: `DFKai-SB`, `MingLiU`
//! and the other `DynaLab` faces) put their glyphs together with their own
//! instructions, horizontal moves included: they are hinted with the
//! interpreter in mono mode, as `FreeType` hints them, not in the smooth mode
//! that drops those moves (G4 F1, `crates/vendor/swash/ROMACS.md`).

use super::super::outline::{OutlineRequest, render_outline};
use super::super::RasterGlyphImage;
use swash::scale::ScaleContext;
use swash::zeno::Format;

fn draw(context: &mut ScaleContext, data: &[u8], ch: char) -> RasterGlyphImage {
    let font = swash::FontRef::from_index(data, 0).expect("a font");
    let glyph_id = font.charmap().map(ch);
    assert_ne!(glyph_id, 0, "the font has {ch:?}");
    let request = OutlineRequest {
        glyph_id,
        px_size: 16.0,
        variations: &[],
        requested_weight: 400,
        face_weight: 400,
        fake_italic: false,
        hint: true,
        pixel_font: false,
        format: Format::Alpha,
    };
    render_outline(context, font, &request).expect("a glyph image")
}

fn picture(image: &RasterGlyphImage) -> String {
    image.data.chunks(image.width as usize).map(|row| row.iter().map(|&c| match c { 0..=63 => '.', 64..=191 => '+', _ => '#' }).collect::<String>()).collect::<Vec<_>>().join("\n")
}

/// DFKai-SB itself, where the system has it (Windows's kaiu.ttf, or the file
/// `ROMACS_TEST_TRICKY_FONT` names, as WSL's /mnt/c/Windows/Fonts/kaiu.ttf):
/// 中's long stroke stands in the middle of its box, as the instructions
/// place it; the smooth mode left it beside the box.
#[test]
fn dfkai_sb_draws_its_han_whole_where_the_system_has_it() {
    let path = std::env::var("ROMACS_TEST_TRICKY_FONT").unwrap_or_else(|_| r"C:\Windows\Fonts\kaiu.ttf".into());
    let Ok(data) = std::fs::read(&path) else {
        eprintln!("no {path} here: skipped");
        return;
    };
    eprintln!("drawing DFKai-SB from {path}");
    let mut context = ScaleContext::new();
    for ch in ['國', '文', '中'] {
        let image = draw(&mut context, &data, ch);
        let width = image.width as usize;
        let inked: Vec<i32> = (0..width).filter(|&x| image.data.chunks(width).any(|row| row[x] > 63))
            .map(|x| image.left + i32::try_from(x).unwrap()).collect();
        // Its ink within its 16 px advance, from the pen.
        assert!(inked.first().is_some_and(|&x| x >= -1) && inked.last().is_some_and(|&x| x <= 17),
                "{ch} at 16 px, left {}:\n{}", image.left, picture(&image));
    }
    let image = draw(&mut context, &data, '中');
    let width = image.width as usize;
    let column = |x: usize| image.data.chunks(width).map(|row| u32::from(row[x])).sum::<u32>();
    let stroke = (0..width).max_by_key(|&x| column(x)).unwrap();
    let ink: Vec<usize> = (0..width).filter(|&x| column(x) > 0).collect();
    let middle = ink[0].midpoint(ink[ink.len() - 1]);
    assert!(stroke.abs_diff(middle) <= 1 && image.height >= 12, "中 at 16 px:\n{}", picture(&image));
}
