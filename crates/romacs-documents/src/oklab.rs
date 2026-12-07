//! Dark pages that keep their colours: each pixel's `OKLab` lightness is
//! inverted (`L -> 1 - L`) and its hue kept, its chroma reduced only as far
//! as sRGB needs to show it. White paper turns black and black ink white,
//! while a red artery stays red, a blue vein blue and a yellow nerve yellow.
//! Pure; colours are sRGB bytes.

/// How many chroma halvings find the most chroma sRGB shows.
const GAMUT_STEPS: u32 = 12;
/// Slots of the per-render memo: plates repeat few colours.
const MEMO_SLOTS: usize = 4096;

/// Inverts one render's pixels, remembering the colours it has inverted.
pub(crate) struct Inverter {
    grey: [u8; 256],
    memo: Vec<(u32, [u8; 3])>,
}

impl Inverter {
    pub(crate) fn new() -> Self {
        let mut grey = [0; 256];
        for (value, slot) in (0..=255u8).zip(grey.iter_mut()) {
            *slot = invert([value; 3])[0];
        }
        Self { grey, memo: vec![(u32::MAX, [0; 3]); MEMO_SLOTS] }
    }

    /// `rgb` with its lightness inverted.
    pub(crate) fn pixel(&mut self, [r, g, b]: [u8; 3]) -> [u8; 3] {
        if r == g && g == b {
            return [self.grey[usize::from(r)]; 3];
        }
        let key = u32::from_be_bytes([0, r, g, b]);
        let slot = (key.wrapping_mul(2_654_435_761) >> 20) as usize % MEMO_SLOTS;
        if self.memo[slot].0 != key {
            self.memo[slot] = (key, invert([r, g, b]));
        }
        self.memo[slot].1
    }
}

/// `rgb` with its `OKLab` lightness inverted, its hue kept.
pub(crate) fn invert(rgb: [u8; 3]) -> [u8; 3] {
    let [l, a, b] = to_oklab(rgb.map(to_linear));
    let lightness = 1.0 - l;
    let chroma = fit_chroma(lightness, a, b);
    to_oklab_inverse([lightness, a * chroma, b * chroma]).map(to_srgb)
}

/// The largest share of chroma (a, b) at `lightness` that sRGB shows.
fn fit_chroma(lightness: f32, a: f32, b: f32) -> f32 {
    let shown = |k: f32| in_gamut(to_oklab_inverse([lightness, a * k, b * k]));
    if shown(1.0) {
        return 1.0;
    }
    let (mut low, mut high) = (0.0, 1.0);
    for _ in 0..GAMUT_STEPS {
        let middle = f32::midpoint(low, high);
        if shown(middle) { low = middle } else { high = middle }
    }
    low
}

fn in_gamut(linear: [f32; 3]) -> bool {
    const SLACK: f32 = 1e-4;
    linear.iter().all(|&c| (-SLACK..=1.0 + SLACK).contains(&c))
}

fn to_linear(byte: u8) -> f32 {
    let c = f32::from(byte) / 255.0;
    if c <= 0.040_45 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "clamped to 0..=255 first"
)]
fn to_srgb(linear: f32) -> u8 {
    let c = linear.clamp(0.0, 1.0);
    let c = if c <= 0.003_130_8 { c * 12.92 } else { 1.055 * c.powf(1.0 / 2.4) - 0.055 };
    (c * 255.0).round().clamp(0.0, 255.0) as u8
}

/// Linear sRGB to `OKLab` (Björn Ottosson's matrices).
#[expect(clippy::many_single_char_names, reason = "the colour spaces' own names for their components")]
fn to_oklab([r, g, b]: [f32; 3]) -> [f32; 3] {
    let l = (0.412_221_46 * r + 0.536_332_55 * g + 0.051_445_995 * b).cbrt();
    let m = (0.211_903_5 * r + 0.680_699_5 * g + 0.107_396_96 * b).cbrt();
    let s = (0.088_302_46 * r + 0.281_718_85 * g + 0.629_978_7 * b).cbrt();
    [
        0.210_454_26 * l + 0.793_617_8 * m - 0.004_072_047 * s,
        1.977_998_5 * l - 2.428_592_2 * m + 0.450_593_7 * s,
        0.025_904_037 * l + 0.782_771_77 * m - 0.808_675_77 * s,
    ]
}

/// `OKLab` to linear sRGB, unclamped.
#[expect(clippy::many_single_char_names, reason = "the colour spaces' own names for their components")]
fn to_oklab_inverse([lightness, a, b]: [f32; 3]) -> [f32; 3] {
    let l = (lightness + 0.396_337_78 * a + 0.215_803_76 * b).powi(3);
    let m = (lightness - 0.105_561_346 * a - 0.063_854_17 * b).powi(3);
    let s = (lightness - 0.089_484_18 * a - 1.291_485_5 * b).powi(3);
    [
        4.076_741_7 * l - 3.307_711_6 * m + 0.230_969_94 * s,
        -1.268_438 * l + 2.609_757_4 * m - 0.341_319_38 * s,
        -0.004_196_086_3 * l - 0.703_418_6 * m + 1.707_614_7 * s,
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hue(rgb: [u8; 3]) -> f32 {
        let [_, a, b] = to_oklab(rgb.map(to_linear));
        b.atan2(a).to_degrees()
    }

    fn lightness(rgb: [u8; 3]) -> f32 {
        to_oklab(rgb.map(to_linear))[0]
    }

    #[test]
    fn white_and_black_swap() {
        assert_eq!(invert([255, 255, 255]), [0, 0, 0]);
        assert_eq!(invert([0, 0, 0]), [255, 255, 255]);
    }

    #[test]
    fn greys_invert_their_lightness() {
        let mid = invert([119, 119, 119]);
        assert_eq!(mid[0], mid[1]);
        assert_eq!(mid[1], mid[2]);
        assert!((lightness(mid) - (1.0 - lightness([119; 3]))).abs() < 0.01);
    }

    #[test]
    fn anatomy_colours_keep_their_hue() {
        // An artery's red, a vein's blue, a nerve's yellow, a muscle's pink.
        for colour in [[200, 30, 40], [40, 70, 200], [235, 210, 40], [220, 120, 120]] {
            let dark = invert(colour);
            let turn = (hue(dark) - hue(colour) + 540.0).rem_euclid(360.0) - 180.0;
            assert!(turn.abs() < 4.0, "{colour:?} -> {dark:?} turned {turn} degrees");
            let flipped = 1.0 - lightness(colour);
            assert!((lightness(dark) - flipped).abs() < 0.02, "{colour:?} -> {dark:?}");
        }
    }

    #[test]
    fn red_stays_red_not_cyan() {
        let [r, g, b] = invert([220, 20, 30]);
        assert!(r > g && r > b, "got {r} {g} {b}");
    }

    #[test]
    fn the_inverter_matches_the_function() {
        let mut inverter = Inverter::new();
        for colour in [[200, 30, 40], [7, 7, 7], [200, 30, 40], [0, 128, 255]] {
            assert_eq!(inverter.pixel(colour), invert(colour));
        }
    }
}
