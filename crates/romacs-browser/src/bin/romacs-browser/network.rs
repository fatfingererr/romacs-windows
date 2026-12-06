//! A page's own requests in flight, its scripts' `fetch` and XHR, for a
//! program that waits until a page that routed itself stops fetching:
//! counted on CEF's IO thread as they start and complete
//! (`adblock_cef.rs`'s request handler), read on the UI thread as
//! `Romacs.page.network`.

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex, PoisonError};
use std::time::{Duration, Instant};

#[derive(Default)]
struct Requests {
    /// Each request in flight by its CEF identifier, and when it started.
    pending: HashMap<u64, Instant>,
    /// When one last started or completed.
    last: Option<Instant>,
}

static PAGES: LazyLock<Mutex<HashMap<u64, Requests>>> = LazyLock::new(Mutex::default);

fn with<T>(f: impl FnOnce(&mut HashMap<u64, Requests>) -> T) -> T {
    f(&mut PAGES.lock().unwrap_or_else(PoisonError::into_inner))
}

/// PAGE's REQUEST started.
pub fn started(page: u64, request: u64) {
    with(|pages| {
        let requests = pages.entry(page).or_default();
        let now = Instant::now();
        requests.pending.insert(request, now);
        requests.last = Some(now);
    });
}

/// PAGE's REQUEST completed, failed or was cancelled.
pub fn ended(page: u64, request: u64) {
    with(|pages| {
        if let Some(requests) = pages.get_mut(&page)
            && requests.pending.remove(&request).is_some()
        {
            requests.last = Some(Instant::now());
        }
    });
}

/// Forget PAGE, closed.
pub fn forget(page: u64) {
    with(|pages| pages.remove(&page));
}

fn millis(duration: Duration) -> u64 { u64::try_from(duration.as_millis()).unwrap_or(u64::MAX) }

/// PAGE's requests as `Romacs.page.network` answers them: `pending`, how
/// many milliseconds ago each request in flight started, and `quiet`, how
/// many since one last started or completed (null when none ever did).
pub fn report(page: u64) -> String {
    with(|pages| {
        let now = Instant::now();
        let requests = pages.get(&page);
        let mut pending: Vec<u64> = requests
            .map(|r| r.pending.values().map(|start| millis(now.duration_since(*start))).collect())
            .unwrap_or_default();
        pending.sort_unstable();
        let quiet = requests.and_then(|r| r.last).map(|last| millis(now.duration_since(last)));
        serde_json::json!({ "pending": pending, "quiet": quiet }).to_string()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_request_is_pending_until_it_ends() {
        let page = u64::MAX - 1;
        assert_eq!(report(page), r#"{"pending":[],"quiet":null}"#);
        started(page, 7);
        let value: serde_json::Value = serde_json::from_str(&report(page)).expect("json");
        assert_eq!(value["pending"].as_array().map(Vec::len), Some(1));
        ended(page, 7);
        ended(page, 7);
        let value: serde_json::Value = serde_json::from_str(&report(page)).expect("json");
        assert_eq!(value["pending"].as_array().map(Vec::len), Some(0));
        assert!(value["quiet"].is_u64());
        forget(page);
        assert_eq!(report(page), r#"{"pending":[],"quiet":null}"#);
    }
}
