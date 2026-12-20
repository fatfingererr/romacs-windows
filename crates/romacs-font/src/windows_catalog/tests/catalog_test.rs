//! The Windows catalog: Fontconfig numerics, coverage ranges, the generic and
//! script preference lists, which names are listed, and fallback orders over
//! the installed fonts.
use super::*;

#[test]
fn fontconfig_numerics_round_trip_through_the_style_buckets() {
    for css in [100u16, 200, 300, 400, 500, 600, 700, 800, 900] {
        assert_eq!(crate::style::css_weight_from_fontconfig(fontconfig_weight(css)), css, "weight {css}");
    }
    for class in 1u16..=9 {
        assert_eq!(crate::style::width_class_from_fontconfig(fontconfig_width(class)), class, "width {class}");
    }
    assert_eq!(fontconfig_slant(FontSlantKind::Italic), 100);
    assert_eq!(fontconfig_slant(FontSlantKind::Oblique), 110);
}

#[test]
fn coverage_answers_inside_and_between_ranges() {
    let coverage = Coverage(vec![(0x20, 0x7E), (0x4E00, 0x4E10)], Spacing::default());
    assert!(coverage.has(0x41));
    assert!(coverage.has(0x4E00) && coverage.has(0x4E10));
    assert!(!coverage.has(0x7F) && !coverage.has(0x1F) && !coverage.has(0x4E11));
}

#[test]
fn spacing_is_measured_as_fontconfig_does() {
    let of = |advances: &[u16]| {
        let mut spacing = Spacing::default();
        advances.iter().for_each(|&advance| spacing.add(advance));
        spacing.fontconfig()
    };
    assert_eq!(of(&[600, 0, 600, 615]), Some(100), "one width; none and a near one do not count");
    assert_eq!(of(&[500, 1000, 500]), Some(90), "one width and its double");
    assert_eq!(of(&[500, 800]), None);
    assert_eq!(of(&[500, 1000, 250]), None);
    assert_eq!(of(&[]), Some(100), "no outline's advance at all");
}

/// What Fontconfig 2.13.1 says of the same files: their `post` tables say the
/// opposite of both.
#[test]
fn the_bundled_font_is_dual_width_and_a_nerd_font_is_one_width() {
    let spacing = |file: &std::path::Path| Coverage::read(&faces::file_faces(file)[0]).1.fontconfig();
    assert_eq!(spacing(&romacs_test_fonts::bundled_iosevka()[0]), Some(90));
    assert_eq!(spacing(romacs_test_fonts::jetbrains_mono_nerd_font_regular_3_4_0()), Some(100));
}

/// A listing of every face reads none of them, and a face from it still
/// tells its spacing.
#[test]
fn a_face_listed_unread_tells_its_spacing() {
    assert!(register_font_file(&romacs_test_fonts::bundled_iosevka()[0]));
    let face = list_faces(Some("Iosevka"), None).into_iter().find(|face| face.weight == 400).unwrap();
    assert_eq!(face.spacing, Some(90));
    assert!(!ListedFace { spacing: None, ..face }.is_monospace(), "asked of the catalog");
    let consolas = list_faces(Some("Consolas"), None).remove(0);
    assert!(ListedFace { spacing: None, ..consolas }.is_monospace());
}

/// A name that is not ASCII and opens is the editor's to show: its manifest,
/// not this program's, makes narrow names UTF-8.
/// The vendor in a font's `OS/2` table, as Fontconfig has it; a spec that
/// names one lists its faces alone.
#[test]
fn a_foundry_is_the_font_s_vendor() {
    let faces = |foundry: Option<&str>| {
        let spec = ListSpec { family: Some("Consolas".into()), foundry: foundry.map(Into::into), chars: vec![], langs: vec![] };
        list_constrained(&spec).unwrap().faces
    };
    let all = faces(None);
    assert!(!all.is_empty() && all.iter().all(|(_, face)| face.foundry.as_deref() == Some("MS  ")));
    assert_eq!(faces(Some("ms  ")).len(), all.len());
    assert!(faces(Some("TWR")).is_empty());
}

#[test]
fn only_names_freetype_can_open_are_listed() {
    let ascii = std::path::Path::new(r"C:\Windows\Fonts\arial.ttf");
    assert_eq!(openable(ascii).as_deref(), Some(r"C:\Windows\Fonts\arial.ttf"));
    assert_eq!(openable(std::path::Path::new(r"C:\Users\王小明\AppData\Local\Microsoft\Windows\Fonts\x.ttf")), None);
}

/// The generation stands still too: a frame laid out under another is laid
/// out again whole.
#[test]
fn a_file_registered_again_lists_nothing_new() {
    let file = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/fonts/Iosevka-Regular.ttf");
    assert!(register_font_file(&file));
    let (faces, before) = { let state = serialize(); (state.faces.len(), state.generation) };
    assert!(register_font_file(&file));
    let state = serialize();
    assert_eq!((state.faces.len(), state.generation), (faces, before));
}

/// A fallback order depends on the character's script: a Han character and
/// a kana one that the same faces cover must not share a cached order.
/// Where other faces cover them, the coverage alone keeps the two apart, and
/// the test would pass without the script in the key: it says so and stops.
#[test]
fn fallback_orders_are_cached_per_script() {
    let mut state = serialize();
    if state.covering(0x3002) != state.covering(0x30FC) {
        eprintln!("skipped: the faces covering U+3002 and U+30FC differ here, so coverage alone separates them");
        return;
    }
    let first = |faces: &[ListedFace], name: &str| faces.iter().position(|face| face.family.eq_ignore_ascii_case(name));
    let han = state.sorted("monospace", '\u{3002}');
    let kana = state.sorted("monospace", '\u{30FC}');
    let (Some(han_yahei), Some(han_yu), Some(kana_yahei), Some(kana_yu)) =
        (first(&han, "Microsoft YaHei"), first(&han, "Yu Gothic"), first(&kana, "Microsoft YaHei"), first(&kana, "Yu Gothic"))
    else {
        eprintln!("skipped: Microsoft YaHei and Yu Gothic do not both cover U+3002 and U+30FC here");
        return;
    };
    assert!(han_yahei < han_yu, "Han prefers Microsoft YaHei: {han_yahei} {han_yu}");
    assert!(kana_yu < kana_yahei, "kana prefers Yu Gothic: {kana_yu} {kana_yahei}");
}

#[test]
fn generics_and_scripts_name_windows_families() {
    assert_eq!(generic_preferences("Monospace").map(|list| list[0]), Some("Cascadia Mono"));
    assert_eq!(generic_preferences("unknown family"), None);
    assert_eq!(script_preferences('中')[0], "Microsoft YaHei");
    assert_eq!(script_preferences('あ')[0], "Yu Gothic");
    assert_eq!(script_preferences('한')[0], "Malgun Gothic");
    assert!(script_preferences('a').is_empty());
    assert_eq!(lang_samples("zh-TW"), &[0x4E2D, 0x6587]);
    assert!(lang_samples("en").is_empty());
}

/// The same, over a catalog of Microsoft YaHei and Yu Gothic alone, where
/// both faces cover both characters: only the script in the cache key keeps
/// a kana order from being the Han order cached before it.
#[test]
fn fallback_orders_differ_by_script_over_the_same_faces() {
    let files = [r"C:\Windows\Fonts\msyh.ttc", r"C:\Windows\Fonts\YuGothR.ttc"];
    if let Some(missing) = files.iter().find(|file| !std::path::Path::new(file).is_file()) {
        eprintln!("skipped: {missing} is not installed here");
        return;
    }
    let found: Vec<_> = files.iter().flat_map(|file| faces::file_faces(std::path::Path::new(file))).collect();
    let mut state = State { found, faces: Vec::new(), registered: Vec::new(), generation: 1, sorts: BTreeMap::new() };
    state.index();
    assert_eq!(state.covering(0x3002), state.covering(0x30FC), "both characters have the same covering faces");
    let families = |faces: &[ListedFace]| faces.iter().map(|face| face.family.clone()).collect::<Vec<_>>();
    let han = families(&state.sorted("monospace", '\u{3002}'));
    let kana = families(&state.sorted("monospace", '\u{30FC}'));
    assert_eq!(han.first().map(String::as_str), Some("Microsoft YaHei"), "Han: {han:?}");
    assert_eq!(kana.first().map(String::as_str), Some("Yu Gothic"), "kana: {kana:?}");
}
