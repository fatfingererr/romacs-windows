//! The faces of the font files the Windows catalog lists, read table by
//! table: a file's table directory, then the `name`, `OS/2` and `post` tables
//! a face's listing needs, its `cmap` only when its coverage is asked. No
//! file is read whole, so a folder of large CJK collections costs their
//! directories and names. What a face says is what `fontdb` 0.23, which the
//! catalog read through before, takes of it: its families, PostScript name,
//! style, weight, width and pitch.
use romacs_display_protocol::font::FontSlantKind;
use std::collections::HashSet;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

/// The most bytes one read here takes: a well-formed font's `name` or
/// `cmap` is far smaller, and a damaged directory asks no more of memory.
const READ_MAX: u64 = 16 << 20;

/// One face of a font file.
pub(super) struct Face {
    pub(super) path: PathBuf,
    /// Its place in its file: 0, or a collection's face.
    pub(super) index: u32,
    /// Its family names: the typographic ones (name 16) when it has them,
    /// else its family (1), every language's, English (US) first.
    pub(super) families: Vec<String>,
    pub(super) post_script_name: String,
    pub(super) foundry: String,
    pub(super) slant: FontSlantKind,
    /// `OS/2`'s weight class (CSS weight), 400 without the table.
    pub(super) weight: u16,
    /// `OS/2`'s width class, 1 to 9, 5 without the table.
    pub(super) width: u16,
    /// Where its `cmap`, `hhea` and `hmtx` are in its file: offset and length.
    cmap: Option<(u64, u64)>,
    hhea: Option<(u64, u64)>,
    hmtx: Option<(u64, u64)>,
}

/// The font folders GDI and DirectWrite read: `%SYSTEMROOT%\Fonts`, then
/// the user's own `Microsoft\Windows\Fonts` folders.
pub(super) fn system_folders() -> Vec<PathBuf> {
    // HOST(std::env::var_os, pure): the system root, where its font folder is
    let root = std::env::var_os("SYSTEMROOT").map_or_else(|| PathBuf::from("C:\\Windows"), PathBuf::from);
    let mut folders = vec![root.join("Fonts")];
    // HOST(std::env::var_os, pure): the user's profile, where their font folders are
    if let Some(home) = std::env::var_os("USERPROFILE").map(PathBuf::from) {
        folders.push(home.join("AppData\\Local\\Microsoft\\Windows\\Fonts"));
        folders.push(home.join("AppData\\Roaming\\Microsoft\\Windows\\Fonts"));
    }
    folders
}

/// The faces of the font files in the system folders and their subfolders,
/// each file and folder once, however reached.
pub(super) fn system_faces() -> Vec<Face> {
    let (mut seen, mut faces) = (HashSet::new(), Vec::new());
    for folder in system_folders() {
        scan(&folder, &mut seen, &mut faces);
    }
    faces
}

/// The faces of the `.ttf`, `.ttc`, `.otf` and `.otc` files in FOLDER and
/// its subfolders not SEEN yet, added to FACES.
fn scan(folder: &Path, seen: &mut HashSet<PathBuf>, faces: &mut Vec<Face>) {
    // HOST(std::fs::read_dir, pure): lists a font folder
    let Ok(entries) = std::fs::read_dir(folder) else { return };
    for path in entries.flatten().map(|entry| entry.path()) {
        // HOST(std::fs::canonicalize, pure): a file or folder reached twice is read once
        let Ok(canonical) = std::fs::canonicalize(&path) else { continue };
        if !seen.insert(canonical) {
            continue;
        }
        // HOST(std::fs::metadata, pure): whether it is a folder or a file
        let Ok(meta) = std::fs::metadata(&path) else { continue };
        if meta.is_dir() {
            scan(&path, seen, faces);
        } else if meta.is_file() && font_file_name(&path) {
            faces.extend(file_faces(&path));
        }
    }
}

fn font_file_name(path: &Path) -> bool {
    path.extension().and_then(|e| e.to_str())
        .is_some_and(|e| ["ttf", "ttc", "otf", "otc"].iter().any(|k| e.eq_ignore_ascii_case(k)))
}

/// The faces of the font file PATH that read: none of a file that is no
/// font or cannot be read.
pub(super) fn file_faces(path: &Path) -> Vec<Face> {
    // HOST(std::fs::File::open, pure): reads a font file's directory and tables
    let Ok(mut file) = File::open(path) else { return Vec::new() };
    let offsets = face_offsets(&mut file).unwrap_or_default();
    offsets.into_iter().zip(0u32..).filter_map(|(offset, index)| face(&mut file, path, index, offset)).collect()
}

/// Where each face's table directory is in FILE: at 0, or each of a
/// collection's (`ttcf`).
fn face_offsets(file: &mut File) -> Option<Vec<u64>> {
    let head = read_at(file, 0, 12)?;
    if &head[0..4] != b"ttcf" {
        return Some(vec![0]);
    }
    let count = u64::from(be32(&head[8..12])).min(4096);
    let offsets = read_at(file, 12, count * 4)?;
    Some(offsets.chunks_exact(4).map(|b| u64::from(be32(b))).collect())
}

/// The face whose table directory is at OFFSET in FILE (PATH), INDEX in it.
fn face(file: &mut File, path: &Path, index: u32, offset: u64) -> Option<Face> {
    let head = read_at(file, offset, 12)?;
    let records = read_at(file, offset + 12, u64::from(be16(&head[4..6])) * 16)?;
    let table = |tag: &[u8; 4]| records.chunks_exact(16).find(|r| &r[0..4] == tag)
        .map(|r| (u64::from(be32(&r[8..12])), u64::from(be32(&r[12..16]))));
    let (families, post_script_name) = names(&read_table(file, table(b"name"))?)?;
    let style = read_table(file, table(b"OS/2"));
    let foundry = foundry(style.as_deref().unwrap_or_default());
    let (mut slant, weight, width) = style.as_deref().map_or((FontSlantKind::Normal, 400, 5), os2);
    let post = read_table(file, table(b"post"));
    // As fontdb: `post`'s italic angle (4) not zero.
    if slant == FontSlantKind::Normal && post.is_some_and(|p| p.get(4..8) != Some(&[0, 0, 0, 0][..])) {
        slant = FontSlantKind::Italic;
    }
    Some(Face { path: path.to_owned(), index, families, post_script_name, foundry, slant, weight, width, cmap: table(b"cmap"), hhea: table(b"hhea"), hmtx: table(b"hmtx") })
}

/// FACE's `cmap` table's bytes, and its glyphs' advances.
pub(super) fn cmap(face: &Face) -> Option<(Vec<u8>, Advances)> {
    // HOST(std::fs::File::open, pure): reads a font file's cmap, its coverage asked
    let mut file = File::open(&face.path).ok()?;
    let cmap = read_table(&mut file, face.cmap)?;
    let count = read_table(&mut file, face.hhea).and_then(|hhea| hhea.get(34..36).map(be16)).unwrap_or(0);
    let mut advances = read_table(&mut file, face.hmtx).unwrap_or_default();
    advances.truncate(usize::from(count) * 4);
    Some((cmap, Advances(advances)))
}

/// `hmtx`'s long metrics: an advance and a side bearing a glyph. The glyphs
/// past them have the last one's advance.
pub(super) struct Advances(Vec<u8>);

impl Advances {
    /// GLYPH's advance in font units; 0 when none is known.
    pub(super) fn of(&self, glyph: u16) -> u16 {
        let metrics = self.0.chunks_exact(4);
        let last = metrics.len().saturating_sub(1);
        self.0.chunks_exact(4).nth(usize::from(glyph).min(last)).map_or(0, be16)
    }
}

/// `OS/2`'s style, weight class and width class.
fn os2(data: &[u8]) -> (FontSlantKind, u16, u16) {
    let Some(table) = ttf_parser::os2::Table::parse(data) else { return (FontSlantKind::Normal, 400, 5) };
    let slant = match table.style() {
        ttf_parser::Style::Italic => FontSlantKind::Italic,
        ttf_parser::Style::Oblique => FontSlantKind::Oblique,
        ttf_parser::Style::Normal => FontSlantKind::Normal,
    };
    (slant, table.weight().to_number(), table.width().to_number())
}

/// The foundry Fontconfig gives a face: the vendor `OS/2` names, its four
/// bytes up to a NUL, spaces and all ("MS  "); "unknown" with none, or in the
/// table's first version. (Of 520 faces of Windows's and the tests' fonts its
/// answer is this one; it also reads a notice where there is no table.)
fn foundry(os2: &[u8]) -> String {
    let vendor = os2.get(58..62).filter(|_| be16(&os2[0..2]) != 0).unwrap_or_default();
    let vendor = vendor.split(|&b| b == 0).next().filter(|vendor| !vendor.is_empty()).unwrap_or(b"unknown");
    String::from_utf8_lossy(vendor).into_owned()
}

/// The face's families and PostScript name, None without either: a face
/// fontdb would not have listed.
fn names(data: &[u8]) -> Option<(Vec<String>, String)> {
    let table = ttf_parser::name::Table::parse(data)?;
    let mut families = family_names(ttf_parser::name_id::TYPOGRAPHIC_FAMILY, table.names);
    if families.is_empty() {
        families = family_names(ttf_parser::name_id::FAMILY, table.names);
    }
    if let Some(at) = families.iter().position(|(_, lang)| *lang == ttf_parser::Language::English_UnitedStates) {
        families.swap(0, at);
    }
    let post_script_name = table.names.into_iter()
        .find(|name| name.name_id == ttf_parser::name_id::POST_SCRIPT_NAME && (name.is_unicode() || mac_roman(name)))
        .and_then(|name| text(&name))?;
    (!families.is_empty()).then(|| (families.into_iter().map(|(family, _)| family).collect(), post_script_name))
}

/// NAMES' family names of ID: the Unicode ones, and when none is English
/// (US), the first Mac Roman one.
fn family_names(id: u16, names: ttf_parser::name::Names) -> Vec<(String, ttf_parser::Language)> {
    let mut families: Vec<_> = names.into_iter().filter(|name| name.name_id == id && name.is_unicode())
        .filter_map(|name| Some((text(&name)?, name.language()))).collect();
    if !families.iter().any(|(_, lang)| *lang == ttf_parser::Language::English_UnitedStates)
        && let Some(found) = names.into_iter().filter(|name| name.name_id == id && mac_roman(name))
            .find_map(|name| Some((text(&name)?, name.language())))
    {
        families.push(found);
    }
    families
}

fn mac_roman(name: &ttf_parser::name::Name) -> bool {
    name.platform_id == ttf_parser::PlatformId::Macintosh && name.encoding_id == 0
}

/// NAME's text: Unicode's UTF-16, or Mac Roman's when it is ASCII (its other
/// letters are not read here; fontdb mapped them).
fn text(name: &ttf_parser::name::Name) -> Option<String> {
    if name.is_unicode() {
        name.to_string()
    } else {
        (mac_roman(name) && name.name.is_ascii()).then(|| String::from_utf8_lossy(name.name).into_owned())
    }
}

/// The table at AT (offset and length) of FILE, if it is there.
fn read_table(file: &mut File, at: Option<(u64, u64)>) -> Option<Vec<u8>> {
    at.and_then(|(offset, len)| read_at(file, offset, len))
}

/// LEN bytes of FILE from OFFSET, None past its end or over `READ_MAX`.
fn read_at(file: &mut File, offset: u64, len: u64) -> Option<Vec<u8>> {
    if len > READ_MAX {
        return None;
    }
    let mut bytes = vec![0; usize::try_from(len).ok()?];
    // HOST(std::io::Read, pure): reads a font file's bytes
    file.seek(SeekFrom::Start(offset)).ok()?;
    file.read_exact(&mut bytes).ok()?;
    Some(bytes)
}

fn be16(bytes: &[u8]) -> u16 {
    u16::from_be_bytes([bytes[0], bytes[1]])
}

fn be32(bytes: &[u8]) -> u32 {
    u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn asset(name: &str) -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/fonts").join(name)
    }

    /// A face reads as fontdb read it: its family, PostScript name, weight
    /// and slant, and its cmap's coverage; and its glyphs' advances.
    #[test]
    fn a_file_s_face_reads_its_names_and_style() {
        let regular = file_faces(&asset("Iosevka-Regular.ttf"));
        assert_eq!(regular.len(), 1);
        let face = &regular[0];
        assert_eq!((face.families[0].as_str(), face.index, face.weight, face.slant), ("Iosevka", 0, 400, FontSlantKind::Normal));
        assert_eq!(face.post_script_name, "Iosevka");
        let (bytes, advances) = cmap(face).expect("its cmap");
        let table = ttf_parser::cmap::Table::parse(&bytes).expect("parses");
        let glyph = |ch: char| table.subtables.into_iter().filter(|s| s.is_unicode()).find_map(|s| s.glyph_index(u32::from(ch))).unwrap();
        assert_eq!(advances.of(glyph('A').0), advances.of(glyph('i').0));
        assert!(advances.of(glyph('A').0) > 0);
        assert_eq!(Advances(Vec::new()).of(3), 0, "no metrics");
        let bold_italic = &file_faces(&asset("Iosevka-BoldItalic.ttf"))[0];
        assert_eq!((bold_italic.weight, bold_italic.slant), (700, FontSlantKind::Italic));
    }

    /// No face of a file that is no font, or is gone.
    #[test]
    fn no_face_of_what_is_no_font() {
        assert!(file_faces(Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml").as_path()).is_empty());
        assert!(file_faces(&asset("no-such-font.ttf")).is_empty());
    }

    /// The system's collections are read face by face: some face of a
    /// `.ttc` stands past its first (Windows ships several collections).
    #[test]
    fn the_system_s_collections_list_each_face() {
        let faces = system_faces();
        assert!(faces.iter().all(|face| !face.families.is_empty() && !face.post_script_name.is_empty()));
        assert!(faces.iter().any(|face| face.index > 0), "{} faces, none past a collection's first", faces.len());
    }
}
