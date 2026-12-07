//! Dark pages that keep their colours: each pixel's `OKLab` lightness is
//! inverted (`L -> 1 - L`) and its hue kept, its chroma reduced only as far
//! as sRGB needs to show it. White paper turns black and black ink white,
//! while a red artery stays red, a blue vein blue and a yellow nerve yellow.
//! Pure; colours are sRGB bytes.

use std::sync::OnceLock;

/// How many chroma halvings find the most chroma sRGB shows.
const GAMUT_STEPS: u32 = 12;
/// Points along each axis of the lattice colours are interpolated in.
const LATTICE: usize = 33;
/// How much denser the lattice is near 0, where lightness turns fastest:
/// point `i` sits near `255 * (i / 32) ^ SPACING`.
const SPACING: f32 = 1.5;

/// Inverts pixels: greys exactly, colours by trilinear interpolation in a
/// lattice of exact inversions made once a process, so a page of
/// continuous tone costs table lookups rather than colour science.
pub(crate) struct Inverter(&'static Tables);

struct Tables {
    grey: [u8; 256],
    /// Each byte's cell along an axis and how far into it, in 256ths.
    place: [(usize, u32); 256],
    /// The inversions of the lattice's points, r outermost, b innermost.
    lattice: Vec<[u8; 3]>,
}

impl Inverter {
    pub(crate) fn new() -> Self {
        static TABLES: OnceLock<Tables> = OnceLock::new();
        Self(TABLES.get_or_init(Tables::new))
    }

    /// `rgb` with its lightness inverted.
    pub(crate) fn pixel(&self, [r, g, b]: [u8; 3]) -> [u8; 3] {
        let Tables { grey, place, lattice } = self.0;
        if r == g && g == b {
            return [grey[usize::from(r)]; 3];
        }
        let ((r, tr), (g, tg), (b, tb)) = (place[usize::from(r)], place[usize::from(g)], place[usize::from(b)]);
        let at = (r * LATTICE + g) * LATTICE + b;
        let corners = [0, LATTICE, LATTICE * LATTICE, LATTICE * LATTICE + LATTICE]
            .map(|offset| [lattice[at + offset], lattice[at + offset + 1]]);
        std::array::from_fn(|c| {
            let along_b = corners.map(|[low, high]| u32::from(low[c]) * (256 - tb) + u32::from(high[c]) * tb);
            let along_g = [(along_b[0], along_b[1]), (along_b[2], along_b[3])]
                .map(|(low, high)| (low * (256 - tg) + high * tg) >> 8);
            let value = (along_g[0] * (256 - tr) + along_g[1] * tr) >> 8;
            u8::try_from((value + 128) >> 8).unwrap_or(u8::MAX)
        })
    }
}

impl Tables {
    fn new() -> Self {
        let points = points();
        Self {
            grey: std::array::from_fn(|v| invert([u8::try_from(v).unwrap_or(u8::MAX); 3])[0]),
            place: std::array::from_fn(|v| place(&points, u32::try_from(v).unwrap_or(u32::MAX))),
            lattice: (0..LATTICE.pow(3))
                .map(|n| invert([points[n / (LATTICE * LATTICE)], points[n / LATTICE % LATTICE], points[n % LATTICE]]))
                .collect(),
        }
    }
}

/// The bytes the lattice's points sit at along each axis, from 0 to 255,
/// each at least one above the last.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss,
    reason = "small counts, and a share of 255 rounded"
)]
fn points() -> [u8; LATTICE] {
    let mut points = [0_u8; LATTICE];
    for i in 1..LATTICE {
        let share = (i as f32 / (LATTICE - 1) as f32).powf(SPACING);
        points[i] = ((255.0 * share).round() as u8).max(points[i - 1].saturating_add(1));
    }
    points
}

/// Where byte `v` falls among `points`: the cell below it and how far into
/// the cell, in 256ths; the last point's cell is the one below it.
fn place(points: &[u8; LATTICE], v: u32) -> (usize, u32) {
    let cell = points[1..LATTICE - 1].iter().take_while(|&&p| u32::from(p) <= v).count();
    let (low, high) = (u32::from(points[cell]), u32::from(points[cell + 1]));
    (cell, (v - low) * 256 / (high - low))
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

    /// The most any channel of `inverter.pixel` strays from `invert` over `colours`.
    fn worst(inverter: &Inverter, colours: impl Iterator<Item = [u8; 3]>) -> u8 {
        colours
            .map(|rgb| {
                let (near, exact) = (inverter.pixel(rgb), invert(rgb));
                (0..3).map(|c| near[c].abs_diff(exact[c])).max().unwrap_or(0)
            })
            .max()
            .unwrap_or(0)
    }

    #[test]
    fn the_inverter_is_exact_on_greys_and_close_on_colours() {
        let inverter = Inverter::new();
        for value in 0..=255 {
            assert_eq!(inverter.pixel([value; 3]), invert([value; 3]));
        }
        let grid = (0..=255).step_by(5).flat_map(|r| {
            (0..=255).step_by(7).flat_map(move |g| (0..=255).step_by(11).map(move |b| [r, g, b]))
        });
        // Near black, where lightness turns fastest; and near-greys, as
        // scanned ink is, all along the grey axis.
        let dark = (0..=16).flat_map(|r| (0..=16).flat_map(move |g| (0..=16).map(move |b| [r, g, b])));
        let near_grey = (0..=255_u8).flat_map(|v| {
            (0..=2).flat_map(move |dr| (0..=2).map(move |dg| [v.saturating_add(dr), v.saturating_add(dg), v]))
        });
        // The worst strays sit where a channel clips at 0 inside a cell: a
        // dark channel of a saturated colour a few levels too light.
        let strays = [worst(&inverter, grid), worst(&inverter, dark), worst(&inverter, near_grey)];
        assert!(strays[0] <= 10 && strays[1] <= 4 && strays[2] <= 4, "strays (all, near black, near grey): {strays:?}");
    }

    #[test]
    fn rendered_anatomy_colours_keep_their_hue() {
        let inverter = Inverter::new();
        for colour in [[200, 30, 40], [40, 70, 200], [235, 210, 40], [220, 120, 120], [220, 20, 30]] {
            let dark = inverter.pixel(colour);
            let turn = (hue(dark) - hue(colour) + 540.0).rem_euclid(360.0) - 180.0;
            assert!(turn.abs() < 6.0, "{colour:?} -> {dark:?} turned {turn} degrees");
        }
    }
}
