use super::{GeometricBitmap, is_geometric_char, rasterize_geometric_sprite};

const TEST_SIZES: [(u32, u32); 4] = [(8, 16), (9, 19), (14, 28), (20, 40)];

fn pixel(bm: &GeometricBitmap, x: u32, y: u32) -> u8 {
    bm.pixels[(y * bm.width + x) as usize]
}

fn col_lit_rows(bm: &GeometricBitmap, x: u32) -> Vec<u32> {
    (0..bm.height).filter(|&y| pixel(bm, x, y) > 0).collect()
}

fn row_lit_cols(bm: &GeometricBitmap, y: u32) -> Vec<u32> {
    (0..bm.width).filter(|&x| pixel(bm, x, y) > 0).collect()
}

fn total_coverage(bm: &GeometricBitmap) -> u64 {
    bm.pixels.iter().map(|&p| u64::from(p)).sum()
}

fn lit_pixels(bm: &GeometricBitmap) -> usize {
    bm.pixels.iter().filter(|&&p| p > 0).count()
}

#[test]
fn supported_codepoint_ranges_are_classified_accurately() {
    for cp in 0x2500..=0x257F {
        assert!(is_geometric_char(char::from_u32(cp).unwrap()));
    }
    for cp in 0x2580..=0x259F {
        assert!(is_geometric_char(char::from_u32(cp).unwrap()));
    }
    for cp in 0x2800..=0x28FF {
        assert!(is_geometric_char(char::from_u32(cp).unwrap()));
    }
    for cp in 0xE0B0..=0xE0B3 {
        assert!(is_geometric_char(char::from_u32(cp).unwrap()));
    }
    for non_geo in [u32::from('A'), u32::from(' '), 0x24FF, 0x25A0, 0x27FF, 0x2900, 0xE0AF, 0xE0B4] {
        if let Some(ch) = char::from_u32(non_geo) {
            assert!(!is_geometric_char(ch), "U+{non_geo:04X} must not match");
            assert!(rasterize_geometric_sprite(ch, 8, 16).is_none());
        }
    }
}

#[test]
fn degenerate_dimensions_return_none() {
    assert!(rasterize_geometric_sprite('─', 0, 16).is_none());
    assert!(rasterize_geometric_sprite('─', 8, 0).is_none());
    assert!(rasterize_geometric_sprite('─', 0, 0).is_none());
    assert!(rasterize_geometric_sprite('─', 5000, 16).is_none());
}

#[test]
fn every_geometric_codepoint_rasterizes_cleanly_within_bounds() {
    let ranges = [0x2500..=0x257F, 0x2580..=0x259F, 0x2800..=0x28FF, 0xE0B0..=0xE0B3];
    for &(w, h) in &TEST_SIZES {
        for range in &ranges {
            for cp in range.clone() {
                let ch = char::from_u32(cp).unwrap();
                let bm = rasterize_geometric_sprite(ch, w, h)
                    .unwrap_or_else(|| panic!("U+{cp:04X} failed at {w}x{h}"));
                assert_eq!(bm.width, w);
                assert_eq!(bm.height, h);
                assert_eq!(bm.pixels.len(), (w * h) as usize);
                if cp == 0x2800 {
                    assert_eq!(
                        total_coverage(&bm),
                        0,
                        "U+2800 blank braille must have zero coverage at {w}x{h}"
                    );
                } else {
                    assert!(
                        lit_pixels(&bm) > 0,
                        "U+{cp:04X} ({ch}) produced empty coverage at {w}x{h}"
                    );
                }
            }
        }
    }
}

#[test]
fn box_drawing_seam_continuity_across_cell_sizes() {
    for &(w, h) in &TEST_SIZES {
        let horiz = rasterize_geometric_sprite('─', w, h).unwrap();
        let vert = rasterize_geometric_sprite('│', w, h).unwrap();
        let tl = rasterize_geometric_sprite('┌', w, h).unwrap();
        let tr = rasterize_geometric_sprite('┐', w, h).unwrap();
        let bl = rasterize_geometric_sprite('└', w, h).unwrap();
        let br = rasterize_geometric_sprite('┘', w, h).unwrap();

        // ─ + ─ touches x=0 and x=w-1 on the exact same rows
        let h_left = col_lit_rows(&horiz, 0);
        let h_right = col_lit_rows(&horiz, w - 1);
        assert!(!h_left.is_empty());
        assert_eq!(h_left, h_right, "horizontal self-join mismatch at {w}x{h}");

        // │ + │ touches y=0 and y=h-1 on the exact same columns
        let v_top = row_lit_cols(&vert, 0);
        let v_bot = row_lit_cols(&vert, h - 1);
        assert!(!v_top.is_empty());
        assert_eq!(v_top, v_bot, "vertical self-join mismatch at {w}x{h}");

        // ┌ + ─ + ┐ join seamlessly on horizontal edges
        assert_eq!(col_lit_rows(&tl, w - 1), h_left, "┌ + ─ mismatch at {w}x{h}");
        assert_eq!(col_lit_rows(&tr, 0), h_right, "─ + ┐ mismatch at {w}x{h}");

        // │ + └ and │ + ┘ join seamlessly on vertical edges
        assert_eq!(row_lit_cols(&tl, h - 1), v_top, "┌ + │ mismatch at {w}x{h}");
        assert_eq!(row_lit_cols(&bl, 0), v_bot, "│ + └ mismatch at {w}x{h}");
        assert_eq!(row_lit_cols(&br, 0), v_bot, "│ + ┘ mismatch at {w}x{h}");
        assert_eq!(col_lit_rows(&bl, w - 1), h_left, "└ + ─ mismatch at {w}x{h}");
        assert_eq!(col_lit_rows(&br, 0), h_right, "─ + ┘ mismatch at {w}x{h}");

        // Rounded corners ╭╮╯╰ join ─ and │ on exact same boundary rows/columns
        let arc_top_left = rasterize_geometric_sprite('╭', w, h).unwrap();
        let arc_top_right = rasterize_geometric_sprite('╮', w, h).unwrap();
        let arc_bot_left = rasterize_geometric_sprite('╰', w, h).unwrap();
        let arc_bot_right = rasterize_geometric_sprite('╯', w, h).unwrap();
        assert_eq!(col_lit_rows(&arc_top_left, w - 1), h_left, "╭ + ─ mismatch at {w}x{h}");
        assert_eq!(col_lit_rows(&arc_top_right, 0), h_right, "─ + ╮ mismatch at {w}x{h}");
        assert_eq!(row_lit_cols(&arc_top_left, h - 1), v_top, "╭ + │ mismatch at {w}x{h}");
        assert_eq!(row_lit_cols(&arc_bot_left, 0), v_bot, "│ + ╰ mismatch at {w}x{h}");
        assert_eq!(row_lit_cols(&arc_bot_right, 0), v_bot, "│ + ╯ mismatch at {w}x{h}");

        // Double lines ╔ + ═ + ╗ and ║ + ╚ join on exact same double rails
        let dbl_horiz = rasterize_geometric_sprite('═', w, h).unwrap();
        let dbl_vert = rasterize_geometric_sprite('║', w, h).unwrap();
        let dbl_top_left = rasterize_geometric_sprite('╔', w, h).unwrap();
        let dbl_top_right = rasterize_geometric_sprite('╗', w, h).unwrap();
        let dbl_bot_left = rasterize_geometric_sprite('╚', w, h).unwrap();
        assert_eq!(col_lit_rows(&dbl_top_left, w - 1), col_lit_rows(&dbl_horiz, 0));
        assert_eq!(col_lit_rows(&dbl_top_right, 0), col_lit_rows(&dbl_horiz, w - 1));
        assert_eq!(row_lit_cols(&dbl_top_left, h - 1), row_lit_cols(&dbl_vert, 0));
        assert_eq!(row_lit_cols(&dbl_bot_left, 0), row_lit_cols(&dbl_vert, h - 1));
    }
}

#[test]
fn heavy_strokes_are_strictly_thicker_than_light_strokes() {
    for &(w, h) in &TEST_SIZES {
        let light_h = rasterize_geometric_sprite('─', w, h).unwrap();
        let heavy_h = rasterize_geometric_sprite('━', w, h).unwrap();
        assert!(
            col_lit_rows(&heavy_h, w / 2).len() > col_lit_rows(&light_h, w / 2).len(),
            "━ must be thicker than ─ at {w}x{h}"
        );

        let light_v = rasterize_geometric_sprite('│', w, h).unwrap();
        let heavy_v = rasterize_geometric_sprite('┃', w, h).unwrap();
        assert!(
            row_lit_cols(&heavy_v, h / 2).len() > row_lit_cols(&light_v, h / 2).len(),
            "┃ must be thicker than │ at {w}x{h}"
        );
    }
}

#[test]
fn double_lines_have_clear_gap_between_parallel_strokes() {
    for &(w, h) in &TEST_SIZES {
        let dh = rasterize_geometric_sprite('═', w, h).unwrap();
        let h_rows = col_lit_rows(&dh, w / 2);
        let h_has_gap = h_rows.windows(2).any(|pair| pair[1] > pair[0] + 1);
        assert!(h_has_gap, "═ must have a clear vertical gap at {w}x{h}: {h_rows:?}");

        let dv = rasterize_geometric_sprite('║', w, h).unwrap();
        let v_cols = row_lit_cols(&dv, h / 2);
        let v_has_gap = v_cols.windows(2).any(|pair| pair[1] > pair[0] + 1);
        assert!(v_has_gap, "║ must have a clear horizontal gap at {w}x{h}: {v_cols:?}");

        // Double cross ╬ keeps its center hollow
        let cross = rasterize_geometric_sprite('╬', w, h).unwrap();
        let gap_x = (v_cols.first().copied().unwrap()..=v_cols.last().copied().unwrap())
            .find(|c| !v_cols.contains(c))
            .expect("gap column");
        let gap_y = (h_rows.first().copied().unwrap()..=h_rows.last().copied().unwrap())
            .find(|r| !h_rows.contains(r))
            .expect("gap row");
        assert_eq!(pixel(&cross, gap_x, gap_y), 0, "╬ center must be hollow at {w}x{h}");
    }
}

#[test]
fn braille_bitmask_maps_all_eight_dots_to_expected_quadrants() {
    // (bit, expected col 0..2, expected row 0..4)
    let expected = [
        (0x01_u32, 0_u32, 0_u32),
        (0x02, 0, 1),
        (0x04, 0, 2),
        (0x40, 0, 3),
        (0x08, 1, 0),
        (0x10, 1, 1),
        (0x20, 1, 2),
        (0x80, 1, 3),
    ];

    for &(w, h) in &TEST_SIZES {
        let full = rasterize_geometric_sprite('\u{28FF}', w, h).unwrap();
        let mut union_pixels = vec![0_u8; (w * h) as usize];

        for &(bit, col, row) in &expected {
            let ch = char::from_u32(0x2800 + bit).unwrap();
            let bm = rasterize_geometric_sprite(ch, w, h).unwrap();
            assert!(lit_pixels(&bm) > 0, "braille dot 0x{bit:02X} empty at {w}x{h}");

            let x_min = (col * w) / 2;
            let x_max = ((col + 1) * w) / 2;
            let y_min = (row * h) / 4;
            let y_max = ((row + 1) * h) / 4;
            for y in 0..h {
                for x in 0..w {
                    let p = pixel(&bm, x, y);
                    if p > 0 {
                        assert!(
                            x >= x_min && x < x_max && y >= y_min && y < y_max,
                            "dot 0x{bit:02X} lit pixel ({x},{y}) outside ({x_min}..{x_max}, {y_min}..{y_max}) at {w}x{h}"
                        );
                        let idx = (y * w + x) as usize;
                        assert_eq!(union_pixels[idx], 0, "braille dots overlapped at ({x},{y})");
                        union_pixels[idx] = p;
                    }
                }
            }
        }
        assert_eq!(
            union_pixels, full.pixels,
            "U+28FF must be the exact union of all 8 individual dots at {w}x{h}"
        );
    }
}

#[test]
fn fractional_blocks_and_shades_are_monotonic_and_partition_cleanly() {
    for &(w, h) in &TEST_SIZES {
        // Lower 1/8 .. 8/8 strictly increase
        let lower_counts: Vec<usize> = (0x2581..=0x2588)
            .map(|cp| lit_pixels(&rasterize_geometric_sprite(char::from_u32(cp).unwrap(), w, h).unwrap()))
            .collect();
        for pair in lower_counts.windows(2) {
            assert!(pair[1] > pair[0], "lower eighths not strictly increasing at {w}x{h}: {lower_counts:?}");
        }
        assert_eq!(*lower_counts.last().unwrap(), (w * h) as usize);

        // Left 1/8 (258F) .. 7/8 (2589) .. full (2588) strictly increase
        let left_counts: Vec<usize> = (0x2588..=0x258F)
            .rev()
            .map(|cp| lit_pixels(&rasterize_geometric_sprite(char::from_u32(cp).unwrap(), w, h).unwrap()))
            .collect();
        for pair in left_counts.windows(2) {
            assert!(pair[1] > pair[0], "left eighths not strictly increasing at {w}x{h}: {left_counts:?}");
        }

        // Shades ░ < ▒ < ▓ < █ strictly increase in total coverage
        let shades: Vec<u64> = ['░', '▒', '▓', '█']
            .into_iter()
            .map(|ch| total_coverage(&rasterize_geometric_sprite(ch, w, h).unwrap()))
            .collect();
        for pair in shades.windows(2) {
            assert!(pair[1] > pair[0], "shades not strictly increasing at {w}x{h}: {shades:?}");
        }

        // Complementary partitions: ▀ + ▄ == █, ▌ + ▐ == █, ▖ + ▗ + ▘ + ▝ == █
        let full = rasterize_geometric_sprite('█', w, h).unwrap();
        let upper = rasterize_geometric_sprite('▀', w, h).unwrap();
        let lower = rasterize_geometric_sprite('▄', w, h).unwrap();
        for i in 0..full.pixels.len() {
            assert_eq!(u16::from(upper.pixels[i]) + u16::from(lower.pixels[i]), 255);
        }

        let left = rasterize_geometric_sprite('▌', w, h).unwrap();
        let right = rasterize_geometric_sprite('▐', w, h).unwrap();
        for i in 0..full.pixels.len() {
            assert_eq!(u16::from(left.pixels[i]) + u16::from(right.pixels[i]), 255);
        }

        let quads: Vec<GeometricBitmap> = ['▖', '▗', '▘', '▝']
            .into_iter()
            .map(|ch| rasterize_geometric_sprite(ch, w, h).unwrap())
            .collect();
        for i in 0..full.pixels.len() {
            let sum: u16 = quads.iter().map(|q| u16::from(q.pixels[i])).sum();
            assert_eq!(sum, 255, "quadrants must partition cell cleanly at {w}x{h}");
        }
    }
}

#[test]
fn powerline_separators_reach_all_cell_edges_and_mirror_symmetrically() {
    for &(w, h) in &TEST_SIZES {
        let solid_r = rasterize_geometric_sprite('\u{E0B0}', w, h).unwrap();
        let solid_l = rasterize_geometric_sprite('\u{E0B2}', w, h).unwrap();
        let thin_r = rasterize_geometric_sprite('\u{E0B1}', w, h).unwrap();
        let thin_l = rasterize_geometric_sprite('\u{E0B3}', w, h).unwrap();

        for (label, bm) in [
            ("E0B0", &solid_r),
            ("E0B1", &thin_r),
            ("E0B2", &solid_l),
            ("E0B3", &thin_l),
        ] {
            assert!(!col_lit_rows(bm, 0).is_empty(), "{label} must touch x=0 at {w}x{h}");
            assert!(!col_lit_rows(bm, w - 1).is_empty(), "{label} must touch x=w-1 at {w}x{h}");
            assert!(!row_lit_cols(bm, 0).is_empty(), "{label} must touch y=0 at {w}x{h}");
            assert!(!row_lit_cols(bm, h - 1).is_empty(), "{label} must touch y=h-1 at {w}x{h}");
        }

        // Solid right triangle flat edge (x=0 interior) is 100% opaque
        for y in 1..(h - 1) {
            assert_eq!(pixel(&solid_r, 0, y), 255, "E0B0 flat left edge seam at y={y} ({w}x{h})");
        }

        // Exact horizontal mirror symmetry between right and left variants
        for y in 0..h {
            for x in 0..w {
                assert_eq!(
                    pixel(&solid_r, x, y),
                    pixel(&solid_l, w - 1 - x, y),
                    "E0B0/E0B2 mirror mismatch at ({x},{y}) for {w}x{h}"
                );
                assert_eq!(
                    pixel(&thin_r, x, y),
                    pixel(&thin_l, w - 1 - x, y),
                    "E0B1/E0B3 mirror mismatch at ({x},{y}) for {w}x{h}"
                );
            }
        }
    }
}

#[test]
fn narrow_quadruple_dashes_stay_distinct_from_solid_lines_at_seven_px_width() {
    let solid = rasterize_geometric_sprite('─', 7, 14).unwrap();
    let quad_dash = rasterize_geometric_sprite('┈', 7, 14).unwrap();
    let triple_dash = rasterize_geometric_sprite('┄', 5, 14).unwrap();
    let solid_five = rasterize_geometric_sprite('─', 5, 14).unwrap();

    assert_ne!(quad_dash.pixels, solid.pixels, "┈ must not collapse to solid ─ at 7px width");
    assert!(
        total_coverage(&quad_dash) > 0 && total_coverage(&quad_dash) < total_coverage(&solid),
        "┈ at 7px must have partial coverage between 0 and solid ─"
    );
    let mid_row = col_lit_rows(&solid, 0)[0];
    let row_alphas: Vec<u8> = (0..7).map(|x| pixel(&quad_dash, x, mid_row)).collect();
    let min_alpha = row_alphas.iter().copied().min().unwrap();
    let max_alpha = row_alphas.iter().copied().max().unwrap();
    assert!(
        min_alpha < max_alpha,
        "┈ at 7px must preserve visible dash modulation across pixels: {row_alphas:?}"
    );

    assert_ne!(triple_dash.pixels, solid_five.pixels, "┄ must not collapse to solid ─ at 5px width");
    assert!(total_coverage(&triple_dash) > 0 && total_coverage(&triple_dash) < total_coverage(&solid_five));
}

#[test]
fn half_blocks_and_quadrants_share_exact_midpoint_on_odd_cells() {
    for &(w, h) in &[(9_u32, 19_u32), (7, 15), (11, 23)] {
        let left_half = rasterize_geometric_sprite('▌', w, h).unwrap();
        let right_half = rasterize_geometric_sprite('▐', w, h).unwrap();
        let upper_half = rasterize_geometric_sprite('▀', w, h).unwrap();
        let lower_half = rasterize_geometric_sprite('▄', w, h).unwrap();
        let upper_left = rasterize_geometric_sprite('▘', w, h).unwrap();
        let upper_right = rasterize_geometric_sprite('▝', w, h).unwrap();
        let lower_left = rasterize_geometric_sprite('▖', w, h).unwrap();
        let lower_right = rasterize_geometric_sprite('▗', w, h).unwrap();
        let l_shape = rasterize_geometric_sprite('▙', w, h).unwrap();

        // Stacking ▌ over ▙ must align at the exact same horizontal midpoint (no 1px notch)
        assert_eq!(
            row_lit_cols(&left_half, 0),
            row_lit_cols(&l_shape, 0),
            "▌ and ▙ upper row must share exact horizontal midpoint at {w}x{h}"
        );
        // Quadrants compose cleanly into all four half-blocks with zero seam or overlap
        for i in 0..left_half.pixels.len() {
            assert_eq!(u16::from(upper_left.pixels[i]) + u16::from(lower_left.pixels[i]), u16::from(left_half.pixels[i]));
            assert_eq!(u16::from(upper_right.pixels[i]) + u16::from(lower_right.pixels[i]), u16::from(right_half.pixels[i]));
            assert_eq!(u16::from(upper_left.pixels[i]) + u16::from(upper_right.pixels[i]), u16::from(upper_half.pixels[i]));
            assert_eq!(u16::from(lower_left.pixels[i]) + u16::from(lower_right.pixels[i]), u16::from(lower_half.pixels[i]));
        }
    }
}
