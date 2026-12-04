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
//! A CDM directory holds `manifest.json` and either Chromium's layout,
//! `_platform_specific/linux_x64/libwidevinecdm.so`, or the library beside
//! the manifest (an unpacked zip). Chromium loads only the first, so a flat
//! one is linked into that layout inside the profile.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// The directory, under the user data directory, of the CDM and its hint.
pub const BASE: &str = "WidevineCdm";
/// The hint file's name in [`BASE`].
pub const HINT: &str = "latest-component-updated-widevine-cdm";
/// Where Chromium's layout keeps the library, below the CDM directory.
pub const PLATFORM: &str = "_platform_specific/linux_x64";
const LIBRARY: &str = "libwidevinecdm.so";
const MANIFEST: &str = "manifest.json";
/// The directory in [`BASE`] that gives a flat CDM Chromium's layout.
const LINKED: &str = "romacs-linked";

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
    /// The manifest's `version`, as numbers; empty when it has none.
    pub version: Vec<u32>,
}

impl Cdm {
    /// The CDM at DIR, if DIR holds a manifest and a library.
    pub fn at(dir: &Path) -> Option<Self> {
        let manifest = fs::read_to_string(dir.join(MANIFEST)).ok()?;
        let layout = if dir.join(PLATFORM).join(LIBRARY).is_file() {
            Layout::Component
        } else if dir.join(LIBRARY).is_file() {
            Layout::Flat
        } else {
            return None;
        };
        Some(Cdm { dir: dir.to_path_buf(), layout, version: manifest_version(&manifest) })
    }

    fn library(&self) -> PathBuf {
        match self.layout {
            Layout::Component => self.dir.join(PLATFORM).join(LIBRARY),
            Layout::Flat => self.dir.join(LIBRARY),
        }
    }
}

/// The version numbers a manifest's text names; empty when it names none.
pub fn manifest_version(text: &str) -> Vec<u32> {
    let value: serde_json::Value = serde_json::from_str(text).unwrap_or_default();
    let version = value.get("version").and_then(serde_json::Value::as_str).unwrap_or_default();
    version.split('.').map_while(|part| part.parse().ok()).collect()
}

/// Where a CDM may be, best first: the one `tools/cef/fetch-widevine.sh`
/// fetches under DATA_HOME (`$XDG_DATA_HOME`, else HOME's `.local/share`),
/// then the ones browsers install. A relative directory is ignored, as
/// the XDG specification asks.
pub fn default_dirs(data_home: Option<PathBuf>, home: Option<PathBuf>) -> Vec<PathBuf> {
    let home = home.filter(|dir| dir.is_absolute());
    let data = data_home.filter(|dir| dir.is_absolute()).or_else(|| home.map(|home| home.join(".local/share")));
    let fetched = data.map(|data| data.join("romacs/cef").join(BASE));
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
pub fn newest(cdms: Vec<Cdm>) -> Option<Cdm> {
    cdms.into_iter().reduce(|best, next| if next.version > best.version { next } else { best })
}

/// The CDM directory a hint file's TEXT names, if it names one.
pub fn hinted(text: &str) -> Option<PathBuf> {
    let value: serde_json::Value = serde_json::from_str(text).ok()?;
    value.get("Path").and_then(serde_json::Value::as_str).filter(|path| !path.is_empty()).map(PathBuf::from)
}

/// A hint file's text naming DIR.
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
pub fn setup(profile: &Path, dirs: &[PathBuf]) -> io::Result<Setup> {
    let base = profile.join(BASE);
    let current = fs::read_to_string(base.join(HINT)).ok().and_then(|text| hinted(&text));
    if let Some(dir) = current.filter(|dir| Cdm::at(dir).is_some_and(|cdm| cdm.layout == Layout::Component)) {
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

/// Give the flat CDM Chromium's layout in BASE by links, and return it.
fn link(cdm: &Cdm, base: &Path) -> io::Result<PathBuf> {
    let (dir, staging) = (base.join(LINKED), base.join(format!("{LINKED}.new")));
    remove(&staging)?;
    fs::create_dir_all(staging.join(PLATFORM))?;
    std::os::unix::fs::symlink(cdm.dir.join(MANIFEST), staging.join(MANIFEST))?;
    std::os::unix::fs::symlink(cdm.library(), staging.join(PLATFORM).join(LIBRARY))?;
    remove(&dir)?;
    fs::rename(&staging, &dir)?;
    Ok(dir)
}

/// Remove DIR, a tree of links and directories, if it is there.
fn remove(dir: &Path) -> io::Result<()> {
    match fs::remove_dir_all(dir) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

/// Write BYTES to PATH by a rename, so a reader sees all or nothing.
fn replace(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let staging = path.with_extension("romacs-new");
    fs::write(&staging, bytes)?;
    fs::rename(&staging, path)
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

    /// A CDM of VERSION in LAYOUT at DIR.
    fn cdm(dir: &Path, layout: Layout, version: &str) -> PathBuf {
        let library = match layout {
            Layout::Component => dir.join(PLATFORM),
            Layout::Flat => dir.to_path_buf(),
        };
        fs::create_dir_all(&library).unwrap();
        fs::write(library.join(LIBRARY), b"\x7fELF").unwrap();
        fs::write(dir.join(MANIFEST), format!(r#"{{"name":"WidevineCdm","version":"{version}"}}"#)).unwrap();
        dir.to_path_buf()
    }

    #[test]
    fn a_directory_without_manifest_or_library_holds_no_cdm() {
        let root = scratch("none");
        assert_eq!(Cdm::at(&root.join("missing")), None);
        fs::write(root.join(MANIFEST), "{}").unwrap();
        assert_eq!(Cdm::at(&root), None);
    }

    #[test]
    fn layouts_and_versions_are_read() {
        let root = scratch("layouts");
        let split = Cdm::at(&cdm(&root.join("split"), Layout::Component, "4.10.3112.0")).unwrap();
        assert_eq!((split.layout, split.version), (Layout::Component, vec![4, 10, 3112, 0]));
        let flat = Cdm::at(&cdm(&root.join("flat"), Layout::Flat, "garbage")).unwrap();
        assert_eq!((flat.layout, flat.version), (Layout::Flat, vec![]));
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
        assert_eq!(dirs[0], PathBuf::from("/home/u/.local/share/romacs/cef/WidevineCdm"));
        assert!(dirs.contains(&PathBuf::from("/opt/google/chrome/WidevineCdm")));
        let xdg = default_dirs(Some(PathBuf::from("/d")), Some(PathBuf::from("/home/u")));
        assert_eq!(xdg[0], PathBuf::from("/d/romacs/cef/WidevineCdm"));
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
    }

    #[test]
    fn setup_without_a_cdm_writes_nothing() {
        let root = scratch("absent");
        assert_eq!(setup(&root.join("profile"), &[root.join("none")]).unwrap(), Setup::Absent);
        assert!(!root.join("profile").exists());
    }

    #[test]
    fn a_flat_cdm_is_linked_into_chromiums_layout() {
        let root = scratch("flat");
        let flat = cdm(&root.join("zip"), Layout::Flat, "4.10.3112.0");
        let profile = root.join("profile");
        let Setup::Hinted(dir) = setup(&profile, std::slice::from_ref(&flat)).unwrap() else { panic!("not hinted") };
        assert_eq!(dir, profile.join(BASE).join(LINKED));
        assert_eq!(fs::read_link(dir.join(PLATFORM).join(LIBRARY)).unwrap(), flat.join(LIBRARY));
        assert_eq!(Cdm::at(&dir).map(|cdm| cdm.layout), Some(Layout::Component));
        assert_eq!(setup(&profile, &[flat]).unwrap(), Setup::Kept(dir));
    }
}
