//! Filter list fetcher (`file://` and `curl` conditional GETs) and coalesced
//! background refresh worker for [`super::BlockerState`].

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use arc_swap::ArcSwap;

use super::cache::{atomic_write, list_filename, load_cached, load_list, load_resources_text, save_cached, save_list, unix_now};
use super::{BlockerConfig, BlockerState, ConfigureParams, EngineMeta, ListMeta, ListSpec, build_engine, count_list_rules, normalize_sites};

static FETCH_SEQ: AtomicU64 = AtomicU64::new(0);

/// Callback invoked when a refresh finishes (or fails).
pub type Waiter = Box<dyn FnOnce(Result<(), String>) + Send>;

struct WorkerState {
    config: BlockerConfig,
    refresh_needed: bool,
    stop: bool,
    waiters: Vec<Waiter>,
}

/// Shared ad-blocker handle owning the lock-free state and background worker.
pub struct Blocker {
    state: Arc<ArcSwap<BlockerState>>,
    updating: Arc<AtomicBool>,
    stop_flag: Arc<AtomicBool>,
    worker: Arc<(Mutex<WorkerState>, Condvar)>,
    thread: Option<JoinHandle<()>>,
}

impl Default for Blocker {
    fn default() -> Self {
        Self::new()
    }
}

impl Blocker {
    /// Start a new blocker, loading any cached `engine.dat` synchronously from
    /// the default cache directory without blocking on the network.
    #[must_use]
    pub fn new() -> Self {
        let config = BlockerConfig::default();
        let initial = match load_cached(&config.cache_dir, config.resources_path.as_deref()) {
            Ok(Some((engine, meta))) => BlockerState {
                engine: Arc::new(engine),
                enabled: config.enabled,
                disabled_sites: config.disabled_sites.clone(),
                generation: 1,
                meta,
            },
            _ => BlockerState::default(),
        };
        let state = Arc::new(ArcSwap::from_pointee(initial));
        let updating = Arc::new(AtomicBool::new(false));
        let stop_flag = Arc::new(AtomicBool::new(false));
        let worker = Arc::new((
            Mutex::new(WorkerState { config, refresh_needed: false, stop: false, waiters: Vec::new() }),
            Condvar::new(),
        ));
        let state_bg = Arc::clone(&state);
        let updating_bg = Arc::clone(&updating);
        let stop_bg = Arc::clone(&stop_flag);
        let worker_bg = Arc::clone(&worker);
        let thread = thread::Builder::new()
            .name("romacs-adblock".into())
            .spawn(move || worker_loop(&state_bg, &updating_bg, &stop_bg, &worker_bg))
            .ok();
        Self { state, updating, stop_flag, worker, thread }
    }

    /// Lock-free handle to the current [`BlockerState`].
    #[must_use]
    pub fn state(&self) -> Arc<ArcSwap<BlockerState>> {
        Arc::clone(&self.state)
    }

    /// Whether a background refresh is currently in progress.
    #[must_use]
    pub fn is_updating(&self) -> bool {
        self.updating.load(Ordering::Acquire)
    }

    /// Apply a partial configuration update from `Romacs.adblock.configure`.
    ///
    /// Swaps `enabled`/`disabled_sites` immediately, compiles inline rules
    /// synchronously when supplied, loads cached `engine.dat` synchronously when
    /// available, and triggers a background refresh if lists are stale or changed.
    ///
    /// # Errors
    /// Returns an error if inline rule compilation or resource loading fails.
    pub fn configure(&self, params: &ConfigureParams) -> Result<(), String> {
        let (config, lists_changed, cache_changed) = self.update_config(params);
        if params.rules_text.is_some() || params.trusted_rules_text.is_some() {
            return self.apply_inline_rules(&config, params.rules_text.as_deref(), params.trusted_rules_text.as_deref());
        }
        let current = self.state.load();
        let mut loaded_cache = false;
        if (cache_changed || !current.meta.ready)
            && let Ok(Some((engine, meta))) = load_cached(&config.cache_dir, config.resources_path.as_deref())
        {
            let next_gen = current.generation.saturating_add(1);
            self.state.store(Arc::new(BlockerState {
                engine: Arc::new(engine),
                enabled: config.enabled,
                disabled_sites: config.disabled_sites.clone(),
                generation: next_gen,
                meta,
            }));
            loaded_cache = true;
        }
        if !loaded_cache
            && (current.enabled != config.enabled || current.disabled_sites != config.disabled_sites)
        {
            self.state.store(Arc::new(current.with_policy(config.enabled, config.disabled_sites.clone())));
        }
        let latest = self.state.load();
        if !config.lists.is_empty() && should_refresh(&config, &latest.meta, lists_changed) {
            self.trigger_refresh(None);
        }
        Ok(())
    }

    /// Queue a background refresh; optional `waiter` runs when that refresh ends.
    pub fn trigger_refresh(&self, waiter: Option<Waiter>) {
        let (lock, cv) = &*self.worker;
        let mut guard = lock.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.refresh_needed = true;
        if let Some(w) = waiter {
            guard.waiters.push(w);
        }
        cv.notify_one();
    }

    fn update_config(&self, params: &ConfigureParams) -> (BlockerConfig, bool, bool) {
        let (lock, cv) = &*self.worker;
        let mut guard = lock.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut lists_changed = false;
        let mut cache_changed = false;
        if let Some(enabled) = params.enabled {
            guard.config.enabled = enabled;
        }
        if let Some(entries) = &params.lists {
            let specs: Vec<ListSpec> = entries.iter().cloned().map(super::ListEntry::into_spec).collect();
            lists_changed = specs != guard.config.lists;
            guard.config.lists = specs;
        }
        if let Some(sites) = &params.disabled_sites {
            guard.config.disabled_sites = normalize_sites(sites);
        }
        if let Some(dir) = &params.cache_dir {
            cache_changed = dir != &guard.config.cache_dir;
            guard.config.cache_dir.clone_from(dir);
        }
        if let Some(res) = &params.resources_path {
            guard.config.resources_path = Some(res.clone());
        }
        if let Some(secs) = params.refresh_seconds {
            guard.config.refresh_seconds = secs;
        }
        let config = guard.config.clone();
        cv.notify_one();
        (config, lists_changed, cache_changed)
    }

    fn apply_inline_rules(
        &self,
        config: &BlockerConfig,
        untrusted: Option<&str>,
        trusted: Option<&str>,
    ) -> Result<(), String> {
        let resources = load_resources_text(&config.cache_dir, config.resources_path.as_deref())?;
        let mut inputs: Vec<(&str, bool)> = Vec::new();
        if let Some(text) = untrusted {
            inputs.push((text, false));
        }
        if let Some(text) = trusted {
            inputs.push((text, true));
        }
        let (engine, network_rules, cosmetic_rules, resource_count) =
            build_engine(&inputs, resources.as_deref())?;
        let next_gen = self.state.load().generation.saturating_add(1);
        let meta = EngineMeta {
            lists: Vec::new(),
            network_rules,
            cosmetic_rules,
            resources: resource_count,
            last_updated: unix_now(),
            error: None,
            ready: true,
        };
        self.state.store(Arc::new(BlockerState {
            engine: Arc::new(engine),
            enabled: config.enabled,
            disabled_sites: config.disabled_sites.clone(),
            generation: next_gen,
            meta,
        }));
        Ok(())
    }
}

impl Drop for Blocker {
    fn drop(&mut self) {
        self.stop_flag.store(true, Ordering::Release);
        let (lock, cv) = &*self.worker;
        {
            let mut guard = lock.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            guard.stop = true;
            cv.notify_all();
        }
        if let Some(handle) = self.thread.take() {
            let _ = handle.join();
        }
    }
}

fn should_refresh(config: &BlockerConfig, meta: &EngineMeta, lists_changed: bool) -> bool {
    if !meta.ready || lists_changed {
        return true;
    }
    let cached_urls: Vec<&str> = meta.lists.iter().map(|m| m.url.as_str()).collect();
    let wanted_urls: Vec<&str> = config.lists.iter().map(|s| s.url.as_str()).collect();
    if cached_urls != wanted_urls {
        return true;
    }
    config.refresh_seconds > 0 && unix_now().saturating_sub(meta.last_updated) >= config.refresh_seconds
}

fn worker_loop(
    state: &ArcSwap<BlockerState>,
    updating: &AtomicBool,
    stop: &AtomicBool,
    worker: &(Mutex<WorkerState>, Condvar),
) {
    let (lock, cv) = worker;
    loop {
        let (config, waiters) = {
            let mut guard = lock.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            while !guard.stop && !guard.refresh_needed {
                let wait = next_periodic_wait(&guard.config, state.load().meta.last_updated);
                match wait {
                    Some(dur) => {
                        let (next, res) = cv.wait_timeout(guard, dur).unwrap_or_else(std::sync::PoisonError::into_inner);
                        guard = next;
                        if res.timed_out() && !guard.config.lists.is_empty() {
                            guard.refresh_needed = true;
                        }
                    }
                    None => {
                        guard = cv.wait(guard).unwrap_or_else(std::sync::PoisonError::into_inner);
                    }
                }
            }
            if guard.stop {
                let pending = std::mem::take(&mut guard.waiters);
                drop(guard);
                for waiter in pending {
                    waiter(Err("blocker shutting down".into()));
                }
                return;
            }
            guard.refresh_needed = false;
            (guard.config.clone(), std::mem::take(&mut guard.waiters))
        };
        updating.store(true, Ordering::Release);
        let result = run_refresh(state, &config, stop, lock);
        updating.store(false, Ordering::Release);
        for waiter in waiters {
            waiter(result.clone());
        }
    }
}

fn next_periodic_wait(config: &BlockerConfig, last_updated: u64) -> Option<Duration> {
    if config.lists.is_empty() || config.refresh_seconds == 0 {
        return None;
    }
    let elapsed = unix_now().saturating_sub(last_updated);
    let remaining = config.refresh_seconds.saturating_sub(elapsed).max(1);
    Some(Duration::from_secs(remaining))
}

fn run_refresh(
    state: &ArcSwap<BlockerState>,
    config: &BlockerConfig,
    stop: &AtomicBool,
    lock: &Mutex<WorkerState>,
) -> Result<(), String> {
    let prev = state.load();
    let prev_lists: HashMap<&str, &ListMeta> =
        prev.meta.lists.iter().map(|m| (m.url.as_str(), m)).collect();
    let fetched = fetch_all_lists(&config.lists, &config.cache_dir, &prev_lists, stop);
    let (texts, metas) = match fetched {
        Ok(pair) => pair,
        Err(err) => {
            record_error(state, lock, err.clone());
            return Err(err);
        }
    };
    let resources = load_resources_text(&config.cache_dir, config.resources_path.as_deref())
        .inspect_err(|err| record_error(state, lock, err.clone()))?;
    let inputs: Vec<(&str, bool)> = texts.iter().map(|(t, tr)| (t.as_str(), *tr)).collect();
    let (engine, network_rules, cosmetic_rules, resource_count) =
        build_engine(&inputs, resources.as_deref())
            .inspect_err(|err| record_error(state, lock, err.clone()))?;
    let meta = EngineMeta {
        lists: metas,
        network_rules,
        cosmetic_rules,
        resources: resource_count,
        last_updated: unix_now(),
        error: None,
        ready: true,
    };
    let _ = save_cached(&config.cache_dir, &engine, &meta);
    let (enabled, disabled_sites) = {
        let guard = lock.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        (guard.config.enabled, guard.config.disabled_sites.clone())
    };
    let next_gen = state.load().generation.saturating_add(1);
    state.store(Arc::new(BlockerState {
        engine: Arc::new(engine),
        enabled,
        disabled_sites,
        generation: next_gen,
        meta,
    }));
    Ok(())
}

fn record_error(state: &ArcSwap<BlockerState>, lock: &Mutex<WorkerState>, err: String) {
    let (enabled, disabled_sites) = {
        let guard = lock.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        (guard.config.enabled, guard.config.disabled_sites.clone())
    };
    let current = state.load();
    let mut meta = current.meta.clone();
    meta.error = Some(err);
    state.store(Arc::new(BlockerState {
        engine: Arc::clone(&current.engine),
        enabled,
        disabled_sites,
        generation: current.generation,
        meta,
    }));
}

type FetchedLists = (Vec<(String, bool)>, Vec<ListMeta>);

fn fetch_all_lists(
    specs: &[ListSpec],
    cache_dir: &Path,
    prev: &HashMap<&str, &ListMeta>,
    stop: &AtomicBool,
) -> Result<FetchedLists, String> {
    let mut texts = Vec::with_capacity(specs.len());
    let mut metas = Vec::with_capacity(specs.len());
    for spec in specs {
        if stop.load(Ordering::Acquire) {
            return Err("blocker shutting down".into());
        }
        let (text, meta) = fetch_one_list(spec, cache_dir, prev.get(spec.url.as_str()).copied(), stop)?;
        texts.push((text, meta.trusted));
        metas.push(meta);
    }
    Ok((texts, metas))
}

fn fetch_one_list(
    spec: &ListSpec,
    cache_dir: &Path,
    prev: Option<&ListMeta>,
    stop: &AtomicBool,
) -> Result<(String, ListMeta), String> {
    let trusted = spec.is_trusted();
    let filename = list_filename(&spec.url);
    let (text, etag, last_modified) = if let Some(path) = file_url_path(&spec.url) {
        let text = fs::read_to_string(&path)
            .map_err(|err| format!("read {}: {err}", path.display()))?;
        let _ = save_list(cache_dir, &filename, &text);
        (text, None, None)
    } else {
        fetch_http(&spec.url, cache_dir, &filename, prev, stop)?
    };
    let (network_rules, cosmetic_rules) = count_list_rules(&text, trusted);
    let meta = ListMeta {
        url: spec.url.clone(),
        filename,
        etag,
        last_modified,
        network_rules,
        cosmetic_rules,
        trusted,
    };
    Ok((text, meta))
}

fn file_url_path(url: &str) -> Option<PathBuf> {
    let rest = url.strip_prefix("file://")?;
    Some(PathBuf::from(rest))
}

fn fetch_http(
    url: &str,
    cache_dir: &Path,
    filename: &str,
    prev: Option<&ListMeta>,
    stop: &AtomicBool,
) -> Result<(String, Option<String>, Option<String>), String> {
    let has_cached = cache_dir.join("lists").join(filename).is_file();
    let seq = FETCH_SEQ.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    let tmp_dir = cache_dir.join("lists");
    fs::create_dir_all(&tmp_dir).map_err(|err| format!("mkdir {}: {err}", tmp_dir.display()))?;
    let hdr_path = tmp_dir.join(format!(".hdr.{pid}.{seq}"));
    let body_path = tmp_dir.join(format!(".body.{pid}.{seq}"));
    let mut cmd = Command::new("curl");
    cmd.args(["--fail", "--location", "--silent", "--show-error", "--max-time", "60", "--write-out", "%{http_code}"])
        .arg("--dump-header")
        .arg(&hdr_path)
        .arg("--output")
        .arg(&body_path)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    if has_cached {
        if let Some(etag) = prev.and_then(|m| m.etag.as_deref()) {
            cmd.args(["-H", &format!("If-None-Match: {etag}")]);
        }
        if let Some(lm) = prev.and_then(|m| m.last_modified.as_deref()) {
            cmd.args(["-H", &format!("If-Modified-Since: {lm}")]);
        }
    }
    cmd.arg(url);
    let output = run_cancellable(&mut cmd, stop);
    let result = finish_http(url, cache_dir, filename, prev, &hdr_path, &body_path, output);
    let _ = fs::remove_file(&hdr_path);
    let _ = fs::remove_file(&body_path);
    result
}

fn run_cancellable(cmd: &mut Command, stop: &AtomicBool) -> std::io::Result<std::process::Output> {
    let mut child = cmd.spawn()?;
    loop {
        if let Some(_status) = child.try_wait()? {
            return child.wait_with_output();
        }
        if stop.load(Ordering::Acquire) {
            let _ = child.kill();
            let _ = child.wait();
            return Err(std::io::Error::new(std::io::ErrorKind::Interrupted, "shutting down"));
        }
        thread::sleep(Duration::from_millis(50));
    }
}

fn finish_http(
    url: &str,
    cache_dir: &Path,
    filename: &str,
    prev: Option<&ListMeta>,
    hdr_path: &Path,
    body_path: &Path,
    output: std::io::Result<std::process::Output>,
) -> Result<(String, Option<String>, Option<String>), String> {
    let output = output.map_err(|err| format!("curl {url}: {err}"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
        return Err(format!("fetch {url}: {stderr}"));
    }
    let code = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    let headers = fs::read_to_string(hdr_path).unwrap_or_default();
    let (etag, last_modified) = parse_response_headers(&headers);
    if code == "304" {
        let text = load_list(cache_dir, filename)?;
        return Ok((
            text,
            etag.or_else(|| prev.and_then(|m| m.etag.clone())),
            last_modified.or_else(|| prev.and_then(|m| m.last_modified.clone())),
        ));
    }
    let text = fs::read_to_string(body_path)
        .map_err(|err| format!("read response for {url}: {err}"))?;
    let _ = atomic_write(&cache_dir.join("lists").join(filename), text.as_bytes());
    Ok((text, etag, last_modified))
}

/// Extract `ETag` and `Last-Modified` from the final HTTP header block.
fn parse_response_headers(raw: &str) -> (Option<String>, Option<String>) {
    let mut etag = None;
    let mut last_modified = None;
    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("HTTP/") {
            etag = None;
            last_modified = None;
            continue;
        }
        if let Some((name, value)) = trimmed.split_once(':') {
            if name.eq_ignore_ascii_case("etag") {
                etag = Some(value.trim().to_owned());
            } else if name.eq_ignore_ascii_case("last-modified") {
                last_modified = Some(value.trim().to_owned());
            }
        }
    }
    (etag, last_modified)
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;

    use super::*;
    use crate::adblock::ListEntry;

    #[test]
    fn file_url_refresh_and_hot_swap() {
        let dir = std::env::temp_dir().join(format!("romacs-adblock-fetch-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("dir");
        let list_path = dir.join("list.txt");
        fs::write(&list_path, "||first-ad.example^$script\n").expect("write v1");
        let list_url = format!("file://{}", list_path.display());

        let blocker = Blocker::new();
        blocker
            .configure(&ConfigureParams {
                enabled: Some(true),
                lists: Some(vec![ListEntry::Url(list_url)]),
                cache_dir: Some(dir.join("cache")),
                refresh_seconds: Some(0),
                ..ConfigureParams::default()
            })
            .expect("configure");
        let (tx, rx) = mpsc::channel();
        blocker.trigger_refresh(Some(Box::new(move |res| {
            let _ = tx.send(res);
        })));
        rx.recv_timeout(Duration::from_secs(10)).expect("refresh v1").expect("ok v1");
        assert!(blocker.state().load().check_network("https://first-ad.example/a.js", "https://site.test/", "script", "GET", "site.test"));
        assert!(!blocker.state().load().check_network("https://second-ad.example/b.js", "https://site.test/", "script", "GET", "site.test"));

        fs::write(&list_path, "||first-ad.example^$script\n||second-ad.example^$script\n").expect("write v2");
        let (tx2, rx2) = mpsc::channel();
        blocker.trigger_refresh(Some(Box::new(move |res| {
            let _ = tx2.send(res);
        })));
        rx2.recv_timeout(Duration::from_secs(10)).expect("refresh v2").expect("ok v2");
        assert!(blocker.state().load().check_network("https://second-ad.example/b.js", "https://site.test/", "script", "GET", "site.test"));
        drop(blocker);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn parses_final_redirect_headers() {
        let raw = "HTTP/1.1 301 Moved\r\nETag: \"old\"\r\n\r\nHTTP/1.1 200 OK\r\nETag: \"new\"\r\nLast-Modified: Wed, 01 Jan 2026 00:00:00 GMT\r\n\r\n";
        let (etag, lm) = parse_response_headers(raw);
        assert_eq!(etag.as_deref(), Some("\"new\""));
        assert_eq!(lm.as_deref(), Some("Wed, 01 Jan 2026 00:00:00 GMT"));
    }
}
