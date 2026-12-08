//! Push-invalidated client-side metadata, directory, truename, and content-hash cache.
//!
//! When the remote agent watches a directory via `inotify`, cached entries under
//! that directory stay valid until a pushed `CacheInvalidate` or a local mutating
//! RPC invalidates them. Unwatched entries expire after `soft_ttl`.
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use romacs_remote_proto::msg::{DirEntry, FileAttr, OpenProbeResult};

#[derive(Clone)]
struct Cached<T> {
    value: T,
    inserted: Instant,
    watched: bool,
}

#[derive(Clone)]
pub struct CachedDir {
    pub entries: Vec<DirEntry>,
    pub uid_names: Vec<(u32, String)>,
    pub gid_names: Vec<(u32, String)>,
    pub watched: bool,
}

pub struct RemoteCache {
    soft_ttl: Duration,
    stats: HashMap<(String, bool), Cached<Option<FileAttr>>>,
    dirs: HashMap<String, Cached<CachedDir>>,
    truenames: HashMap<String, Cached<String>>,
    probes: HashMap<String, Cached<OpenProbeResult>>,
    hashes: HashMap<String, Vec<u8>>,
    watched_dirs: HashSet<String>,
    hits: AtomicU64,
    misses: AtomicU64,
}

impl RemoteCache {
    pub fn new(soft_ttl: Duration) -> Self {
        Self {
            soft_ttl,
            stats: HashMap::new(),
            dirs: HashMap::new(),
            truenames: HashMap::new(),
            probes: HashMap::new(),
            hashes: HashMap::new(),
            watched_dirs: HashSet::new(),
            hits: AtomicU64::new(0),
            misses: AtomicU64::new(0),
        }
    }

    fn is_fresh<T>(&self, entry: &Cached<T>) -> bool {
        entry.watched || entry.inserted.elapsed() < self.soft_ttl
    }

    fn is_path_watched(&self, path: &str) -> bool {
        if self.watched_dirs.contains(path) {
            return true;
        }
        Path::new(path)
            .parent()
            .and_then(|p| p.to_str())
            .is_some_and(|parent| self.watched_dirs.contains(parent))
    }

    pub fn get_stat(&self, path: &str, follow: bool) -> Option<Option<FileAttr>> {
        if let Some(entry) = self.stats.get(&(path.to_owned(), follow))
            && self.is_fresh(entry)
        {
            self.hits.fetch_add(1, Ordering::Relaxed);
            return Some(entry.value.clone());
        }
        self.misses.fetch_add(1, Ordering::Relaxed);
        None
    }

    pub fn put_stat(&mut self, path: &str, follow: bool, attr: Option<FileAttr>) {
        let watched = self.is_path_watched(path);
        self.stats.insert(
            (path.to_owned(), follow),
            Cached { value: attr, inserted: Instant::now(), watched },
        );
    }

    pub fn get_dir(&self, path: &str) -> Option<CachedDir> {
        if let Some(entry) = self.dirs.get(path)
            && self.is_fresh(entry)
        {
            self.hits.fetch_add(1, Ordering::Relaxed);
            return Some(entry.value.clone());
        }
        self.misses.fetch_add(1, Ordering::Relaxed);
        None
    }

    pub fn put_dir(&mut self, path: &str, listing: CachedDir) {
        let now = Instant::now();
        let watched = listing.watched;
        if watched {
            self.watched_dirs.insert(path.to_owned());
        }
        let base = path.trim_end_matches('/');
        for entry in &listing.entries {
            if entry.name == "." || entry.name == ".." {
                continue;
            }
            if let Some(ref attr) = entry.attr {
                let child = if base.is_empty() {
                    format!("/{}", entry.name)
                } else {
                    format!("{base}/{}", entry.name)
                };
                self.stats.insert(
                    (child, false),
                    Cached { value: Some(attr.clone()), inserted: now, watched },
                );
            }
        }
        self.dirs.insert(path.to_owned(), Cached { value: listing, inserted: now, watched });
    }

    pub fn get_truename(&self, path: &str) -> Option<String> {
        if let Some(entry) = self.truenames.get(path)
            && self.is_fresh(entry)
        {
            self.hits.fetch_add(1, Ordering::Relaxed);
            return Some(entry.value.clone());
        }
        self.misses.fetch_add(1, Ordering::Relaxed);
        None
    }

    pub fn put_truename(&mut self, path: &str, truename: String) {
        let watched = self.is_path_watched(path);
        self.truenames.insert(
            path.to_owned(),
            Cached { value: truename, inserted: Instant::now(), watched },
        );
    }

    pub fn get_probe(&self, path: &str) -> Option<OpenProbeResult> {
        if let Some(entry) = self.probes.get(path)
            && self.is_fresh(entry)
        {
            self.hits.fetch_add(1, Ordering::Relaxed);
            return Some(entry.value.clone());
        }
        self.misses.fetch_add(1, Ordering::Relaxed);
        None
    }

    pub fn put_probe(&mut self, path: &str, probe: OpenProbeResult) {
        let watched = self.is_path_watched(path);
        let now = Instant::now();
        self.stats.insert(
            (path.to_owned(), false),
            Cached { value: probe.attr.clone(), inserted: now, watched },
        );
        self.truenames.insert(
            path.to_owned(),
            Cached { value: probe.truename.clone(), inserted: now, watched },
        );
        self.probes.insert(path.to_owned(), Cached { value: probe, inserted: now, watched });
    }

    pub fn get_hash(&self, path: &str) -> Option<&[u8]> {
        self.hashes.get(path).map(Vec::as_slice)
    }

    pub fn put_hash(&mut self, path: &str, sha256: Vec<u8>) {
        self.hashes.insert(path.to_owned(), sha256);
    }

    pub fn invalidate_path(&mut self, path: &str) {
        let norm = path.trim_end_matches('/');
        self.stats.remove(&(path.to_owned(), false));
        self.stats.remove(&(path.to_owned(), true));
        self.stats.remove(&(norm.to_owned(), false));
        self.stats.remove(&(norm.to_owned(), true));
        self.dirs.remove(path);
        self.dirs.remove(norm);
        self.truenames.remove(path);
        self.truenames.remove(norm);
        self.probes.remove(path);
        self.probes.remove(norm);
        self.hashes.remove(path);
        self.hashes.remove(norm);
        if let Some(parent) = Path::new(norm).parent().and_then(|p| p.to_str()) {
            self.dirs.remove(parent);
            let with_slash = if parent == "/" { "/".to_owned() } else { format!("{parent}/") };
            self.dirs.remove(&with_slash);
        }
    }

    pub fn clear(&mut self) {
        self.stats.clear();
        self.dirs.clear();
        self.truenames.clear();
        self.probes.clear();
        self.hashes.clear();
        self.watched_dirs.clear();
    }

    pub fn counters(&self) -> (u64, u64) {
        (self.hits.load(Ordering::Relaxed), self.misses.load(Ordering::Relaxed))
    }
}
