//! Widevine for the helper's Chromium, which Romacs never ships: point
//! CEF at a CDM the user already has.
//!
//! On Linux Chromium loads the CDM into its zygote at startup, from the
//! directory named by the hint file `WidevineCdm/latest-component-updated-widevine-cdm`
//! under its user data directory, which CEF makes `root_cache_path` (the
//! helper's profile). A build with `enable_widevine` and the component
//! updater fetches the CDM there itself and writes the hint, used from the
//! next start. [`setup`] writes the hint before CEF starts when none points
//! at a usable CDM and one is found on the machine ([`default_dirs`]); it
//! leaves a usable hint alone. A build without Widevine ignores the file.
//!
//! A CDM directory holds `manifest.json`, an object naming the `version`
//! and the `x-cdm-*-versions` Chromium checks, and either Chromium's
//! layout, `_platform_specific/linux_x64/libwidevinecdm.so`, or the library
//! beside the manifest (an unpacked zip). Chromium loads only the first, so
//! a flat one is linked into that layout inside the profile.
//!
//! Two helpers may start on one profile before CEF locks it: every file
//! and directory is made under a name of its own and renamed into place.

use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

/// The directory, under the user data directory, of the CDM and its hint.
pub const BASE: &str = "WidevineCdm";
/// The hint file's name in [`BASE`].
pub const HINT: &str = "latest-component-updated-widevine-cdm";
/// Where Chromium's layout keeps the library, below the CDM directory.
pub const PLATFORM: &str = "_platform_specific/linux_x64";
const LIBRARY: &str = "libwidevinecdm.so";
const MANIFEST: &str = "manifest.json";
/// The fields, besides `version`, a manifest must name as strings.
const REQUIRED: [&str; 3] = ["x-cdm-module-versions", "x-cdm-interface-versions", "x-cdm-host-versions"];
/// The start of the name of a directory in [`BASE`] that gives a flat CDM
/// Chromium's layout; its version ends it.
const LINKED: &str = "romacs-linked-";

/// Where a CDM's library sits relative to its manifest.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Layout {
    /// `_platform_specific/linux_x64/libwidevinecdm.so`: Chromium loads it.
    Component,
    /// `libwidevinecdm.so` beside `manifest.json`.
    Flat,
}

/// A CDM directory found on disk.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cdm {
    pub dir: PathBuf,
    pub layout: Layout,
    /// The manifest's `version`, as numbers, as far as they are numbers.
    pub version: Vec<u32>,
}

impl Cdm {
    /// The CDM at DIR, if DIR holds a valid manifest and a library.
    #[must_use]
    pub fn at(dir: &Path) -> Option<Self> {
        let version = manifest_version(&fs::read_to_string(dir.join(MANIFEST)).ok()?)?;
        let layout = if dir.join(PLATFORM).join(LIBRARY).is_file() {
            Layout::Component
        } else if dir.join(LIBRARY).is_file() {
            Layout::Flat
        } else {
            return None;
        };
        Some(Cdm { dir: dir.to_path_buf(), layout, version })
    }

    fn library(&self) -> PathBuf {
        match self.layout {
            Layout::Component => self.dir.join(PLATFORM).join(LIBRARY),
            Layout::Flat => self.dir.join(LIBRARY),
        }
    }

    fn loadable(dir: &Path) -> bool { Cdm::at(dir).is_some_and(|cdm| cdm.layout == Layout::Component) }
}

/// The version numbers of the manifest TEXT, if it is a JSON object with
/// a non-empty string `version` and the string fields Chromium checks.
#[must_use]
pub fn manifest_version(text: &str) -> Option<Vec<u32>> {
    let value: serde_json::Value = serde_json::from_str(text).ok()?;
    let object = value.as_object()?;
    let version = object.get("version")?.as_str().filter(|version| !version.is_empty())?;
    if !REQUIRED.iter().all(|field| object.get(*field).is_some_and(serde_json::Value::is_string)) {
        return None;
    }
    let parts: Vec<u32> = version.split('.').map(|part| part.parse().ok()).collect::<Option<_>>()?;
    Some(parts)
}

/// Where a CDM may be, best first: the one `tools/cef/fetch-widevine.sh`
/// fetches into `romacs/widevine` under `DATA_HOME` (`$XDG_DATA_HOME`, else
/// HOME's `.local/share`), then the ones browsers install. A relative
/// directory is ignored, as the XDG specification asks.
#[must_use]
pub fn default_dirs(data_home: Option<PathBuf>, home: Option<PathBuf>) -> Vec<PathBuf> {
    let home = home.filter(|dir| dir.is_absolute());
    let data = data_home.filter(|dir| dir.is_absolute()).or_else(|| home.map(|home| home.join(".local/share")));
    let fetched = data.map(|data| data.join("romacs/widevine"));
    let system = [
        "/opt/google/chrome/WidevineCdm",
        "/opt/google/chrome-beta/WidevineCdm",
        "/opt/google/chrome-unstable/WidevineCdm",
        "/usr/lib/chromium/WidevineCdm",
        "/usr/lib64/chromium/WidevineCdm",
        "/usr/lib/chromium-browser/WidevineCdm",
        "/opt/brave.com/brave/WidevineCdm",
        "/opt/vivaldi/WidevineCdm",
        "/usr/lib/widevine",
    ];
    fetched.into_iter().chain(system.iter().map(PathBuf::from)).collect()
}

/// The newest of CDMS by version; the earliest of equal ones.
#[must_use]
pub fn newest(cdms: Vec<Cdm>) -> Option<Cdm> {
    cdms.into_iter().reduce(|best, next| if next.version > best.version { next } else { best })
}

/// The CDM directory a hint file's TEXT names, if it names one.
#[must_use]
pub fn hinted(text: &str) -> Option<PathBuf> {
    let value: serde_json::Value = serde_json::from_str(text).ok()?;
    value.get("Path").and_then(serde_json::Value::as_str).filter(|path| !path.is_empty()).map(PathBuf::from)
}

/// A hint file's text naming DIR.
#[must_use]
pub fn hint(dir: &Path) -> String { serde_json::json!({ "Path": dir.to_string_lossy() }).to_string() }

/// What [`setup`] did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Setup {
    /// The profile's hint already names a usable CDM.
    Kept(PathBuf),
    /// The hint now names this directory.
    Hinted(PathBuf),
    /// No usable hint and no CDM in the directories searched.
    Absent,
}

/// Make the hint under PROFILE name a usable CDM: keep one that does,
/// else name the newest CDM in DIRS, linking a flat one into Chromium's
/// layout first.
///
/// # Errors
///
/// Fails when the profile's `WidevineCdm` directory, a link directory or
/// the hint cannot be written; the hint is then as it was.
pub fn setup(profile: &Path, dirs: &[PathBuf]) -> io::Result<Setup> {
    let base = profile.join(BASE);
    let current = fs::read_to_string(base.join(HINT)).ok().and_then(|text| hinted(&text));
    if let Some(dir) = current.filter(|dir| Cdm::loadable(dir)) {
        return Ok(Setup::Kept(dir));
    }
    let Some(cdm) = newest(dirs.iter().filter_map(|dir| Cdm::at(dir)).collect()) else {
        return Ok(Setup::Absent);
    };
    fs::create_dir_all(&base)?;
    let dir = match cdm.layout {
        Layout::Component => cdm.dir.clone(),
        Layout::Flat => link(&cdm, &base)?,
    };
    replace(&base.join(HINT), hint(&dir).as_bytes())?;
    Ok(Setup::Hinted(dir))
}

/// The directory in BASE that gives the flat CDM Chromium's layout by
/// links: one already there if it loads, else one built whole under a
/// name of its own and renamed into place.
fn link(cdm: &Cdm, base: &Path) -> io::Result<PathBuf> {
    let version: Vec<String> = cdm.version.iter().map(ToString::to_string).collect();
    let dir = base.join(format!("{LINKED}{}", version.join(".")));
    if Cdm::loadable(&dir) {
        return Ok(dir);
    }
    let staging = unique(base, LINKED);
    let built = build_links(cdm, &staging).and_then(|()| {
        if fs::rename(&staging, &dir).is_ok() {
            return Ok(());
        }
        if Cdm::loadable(&dir) {
            return Ok(());
        }
        remove(&dir)?;
        fs::rename(&staging, &dir)
    });
    let _ = remove(&staging);
    match built {
        // Another helper put a loadable one there first.
        Err(_) if Cdm::loadable(&dir) => Ok(dir),
        Err(error) => Err(error),
        Ok(()) => Ok(dir),
    }
}

/// Make DIR, new, hold links giving the flat CDM Chromium's layout.
fn build_links(cdm: &Cdm, dir: &Path) -> io::Result<()> {
    fs::create_dir(dir)?;
    fs::create_dir_all(dir.join(PLATFORM))?;
    std::os::unix::fs::symlink(cdm.dir.join(MANIFEST), dir.join(MANIFEST))?;
    std::os::unix::fs::symlink(cdm.library(), dir.join(PLATFORM).join(LIBRARY))
}

/// A name in DIR, starting STEM, that no other process or call makes.
fn unique(dir: &Path, stem: &str) -> PathBuf {
    static COUNT: AtomicU32 = AtomicU32::new(0);
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |time| time.subsec_nanos());
    dir.join(format!(".{stem}{}-{nanos}-{}.new", std::process::id(), COUNT.fetch_add(1, Ordering::Relaxed)))
}

/// Remove DIR, a tree of links and directories, if it is there.
fn remove(dir: &Path) -> io::Result<()> {
    match fs::remove_dir_all(dir) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

/// Write BYTES to PATH through a file made new for it, then a rename, so
/// a reader sees all or nothing and no writer shares the new file.
fn replace(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let dir = path.parent().unwrap_or(Path::new("."));
    let staging = unique(dir, HINT);
    let written = fs::OpenOptions::new().write(true).create_new(true).open(&staging)
        .and_then(|mut file| file.write_all(bytes))
        .and_then(|()| fs::rename(&staging, path));
    if written.is_err() {
        let _ = fs::remove_file(&staging);
    }
    written
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A fresh directory for one test.
    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("romacs-widevine-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// A manifest naming VERSION and the fields Chromium checks.
    fn manifest(version: &str) -> String {
        serde_json::json!({
            "name": "WidevineCdm", "version": version, "x-cdm-module-versions": "4",
            "x-cdm-interface-versions": "10", "x-cdm-host-versions": "10,11",
        })
        .to_string()
    }

    /// A CDM of VERSION in LAYOUT at DIR.
    fn cdm(dir: &Path, layout: Layout, version: &str) -> PathBuf {
        let library = match layout {
            Layout::Component => dir.join(PLATFORM),
            Layout::Flat => dir.to_path_buf(),
        };
        fs::create_dir_all(&library).unwrap();
        fs::write(library.join(LIBRARY), b"\x7fELF").unwrap();
        fs::write(dir.join(MANIFEST), manifest(version)).unwrap();
        dir.to_path_buf()
    }

    /// The names in DIR that are not the hint or a CDM directory.
    fn leftovers(dir: &Path) -> Vec<String> {
        let names = fs::read_dir(dir).unwrap().map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned());
        names.filter(|name| name != HINT && !name.starts_with(LINKED)).collect()
    }

    #[test]
    fn a_directory_without_manifest_or_library_holds_no_cdm() {
        let root = scratch("none");
        assert_eq!(Cdm::at(&root.join("missing")), None);
        fs::write(root.join(MANIFEST), manifest("4.10.1.0")).unwrap();
        assert_eq!(Cdm::at(&root), None);
    }

    #[test]
    fn layouts_and_versions_are_read() {
        let root = scratch("layouts");
        let split = Cdm::at(&cdm(&root.join("split"), Layout::Component, "4.10.3112.0")).unwrap();
        assert_eq!((split.layout, split.version), (Layout::Component, vec![4, 10, 3112, 0]));
        let flat = Cdm::at(&cdm(&root.join("flat"), Layout::Flat, "4.10.2830.0")).unwrap();
        assert_eq!((flat.layout, flat.version), (Layout::Flat, vec![4, 10, 2830, 0]));
        assert_eq!(Cdm::at(&cdm(&root.join("bad"), Layout::Flat, "garbage")), None);
    }

    #[test]
    fn a_manifest_must_be_an_object_with_a_version_and_the_cdm_fields() {
        assert_eq!(manifest_version(&manifest("4.10.3112.0")), Some(vec![4, 10, 3112, 0]));
        assert_eq!(manifest_version(&manifest("9.9.invalid")), None);
        assert_eq!(manifest_version(&manifest("garbage")), None);
        assert_eq!(manifest_version(r#"[{"version":"4.10.3112.0"}]"#), None);
        assert_eq!(manifest_version(&manifest("")), None);
        assert_eq!(manifest_version(r#"{"version":"4.10.3112.0"}"#), None);
        assert_eq!(manifest_version(r#"{"version":4,"x-cdm-module-versions":"4","x-cdm-interface-versions":"10","x-cdm-host-versions":"10"}"#), None);
        assert_eq!(manifest_version("not json"), None);
    }

    #[test]
    fn the_newest_wins_and_the_first_of_equals() {
        let at = |dir: &str, version: Vec<u32>| Cdm { dir: PathBuf::from(dir), layout: Layout::Component, version };
        let chosen = newest(vec![at("/a", vec![4, 10, 9]), at("/b", vec![4, 10, 3112]), at("/c", vec![4, 10, 3112])]);
        assert_eq!(chosen.map(|cdm| cdm.dir), Some(PathBuf::from("/b")));
        assert_eq!(newest(vec![]), None);
    }

    #[test]
    fn hints_round_trip_and_bad_ones_name_nothing() {
        let dir = Path::new("/p/WidevineCdm/4.10.3112.0");
        assert_eq!(hinted(&hint(dir)).as_deref(), Some(dir));
        assert_eq!(hinted(r#"{"Path":"/x","LastBundledVersion":"1.0"}"#), Some(PathBuf::from("/x")));
        assert_eq!(hinted("not json"), None);
        assert_eq!(hinted(r#"{"Path":""}"#), None);
    }

    #[test]
    fn default_dirs_put_the_fetched_cdm_first() {
        let dirs = default_dirs(None, Some(PathBuf::from("/home/u")));
        assert_eq!(dirs[0], PathBuf::from("/home/u/.local/share/romacs/widevine"));
        assert!(dirs.contains(&PathBuf::from("/opt/google/chrome/WidevineCdm")));
        let xdg = default_dirs(Some(PathBuf::from("/d")), Some(PathBuf::from("/home/u")));
        assert_eq!(xdg[0], PathBuf::from("/d/romacs/widevine"));
        let relative = default_dirs(Some(PathBuf::from("rel")), None);
        assert_eq!(relative[0], PathBuf::from("/opt/google/chrome/WidevineCdm"));
    }

    #[test]
    fn setup_hints_the_newest_found_and_then_keeps_it() {
        let root = scratch("setup");
        let profile = root.join("profile");
        let old = cdm(&root.join("old"), Layout::Component, "4.10.9.0");
        let new = cdm(&root.join("new"), Layout::Component, "4.10.3112.0");
        assert_eq!(setup(&profile, &[old.clone(), root.join("none")]).unwrap(), Setup::Hinted(old.clone()));
        assert_eq!(setup(&profile, std::slice::from_ref(&new)).unwrap(), Setup::Kept(old.clone()));
        fs::remove_dir_all(&old).unwrap();
        assert_eq!(setup(&profile, std::slice::from_ref(&new)).unwrap(), Setup::Hinted(new.clone()));
        let text = fs::read_to_string(profile.join(BASE).join(HINT)).unwrap();
        assert_eq!(hinted(&text), Some(new));
        assert_eq!(leftovers(&profile.join(BASE)), Vec::<String>::new());
    }

    #[test]
    fn an_invalid_manifest_is_passed_over_for_the_next_cdm() {
        let root = scratch("invalid");
        let bad = cdm(&root.join("bad"), Layout::Component, "9.9.9.9");
        fs::write(bad.join(MANIFEST), r#"[{"version":"9.9.9.9"}]"#).unwrap();
        let good = cdm(&root.join("good"), Layout::Component, "4.10.3112.0");
        let profile = root.join("profile");
        assert_eq!(setup(&profile, &[bad.clone(), good.clone()]).unwrap(), Setup::Hinted(good.clone()));
        fs::write(profile.join(BASE).join(HINT), hint(&bad)).unwrap();
        assert_eq!(setup(&profile, std::slice::from_ref(&good)).unwrap(), Setup::Hinted(good));
    }

    #[test]
    fn setup_without_a_cdm_writes_nothing() {
        let root = scratch("absent");
        assert_eq!(setup(&root.join("profile"), &[root.join("none")]).unwrap(), Setup::Absent);
        assert!(!root.join("profile").exists());
    }

    #[test]
    fn a_flat_cdm_is_linked_into_chromiums_layout_once() {
        let root = scratch("flat");
        let flat = cdm(&root.join("zip"), Layout::Flat, "4.10.3112.0");
        let profile = root.join("profile");
        let Setup::Hinted(dir) = setup(&profile, std::slice::from_ref(&flat)).unwrap() else { panic!("not hinted") };
        assert_eq!(dir, profile.join(BASE).join("romacs-linked-4.10.3112.0"));
        assert_eq!(fs::read_link(dir.join(PLATFORM).join(LIBRARY)).unwrap(), flat.join(LIBRARY));
        assert!(Cdm::loadable(&dir));
        fs::remove_file(profile.join(BASE).join(HINT)).unwrap();
        // A second start, as a racing helper would, reuses the links.
        let cdm = Cdm::at(&flat).unwrap();
        assert_eq!(link(&cdm, &profile.join(BASE)).unwrap(), dir);
        assert_eq!(setup(&profile, std::slice::from_ref(&flat)).unwrap(), Setup::Hinted(dir.clone()));
        assert_eq!(setup(&profile, std::slice::from_ref(&flat)).unwrap(), Setup::Kept(dir));
        assert_eq!(leftovers(&profile.join(BASE)), Vec::<String>::new());
    }

    #[test]
    fn broken_links_are_rebuilt_whole() {
        let root = scratch("broken");
        let base = root.join("base");
        let dir = base.join("romacs-linked-4.10.3112.0");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join(MANIFEST), "stale").unwrap();
        let cdm = Cdm::at(&cdm(&root.join("zip"), Layout::Flat, "4.10.3112.0")).unwrap();
        assert_eq!(link(&cdm, &base).unwrap(), dir);
        assert!(Cdm::loadable(&dir));
        assert_eq!(leftovers(&base), Vec::<String>::new());
    }

    #[test]
    fn unique_names_differ_within_a_process() {
        assert_ne!(unique(Path::new("/b"), HINT), unique(Path::new("/b"), HINT));
    }
}
