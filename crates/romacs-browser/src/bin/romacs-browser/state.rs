//! What the helper holds on CEF's UI thread: its end of the control socket
//! and of the frame socket, the pages and the CDP calls in flight.
//!
//! Everything here runs on the UI thread (the main thread, where CEF was
//! initialised), so the state is one thread-local. [`with`] borrows it
//! briefly: no CEF call is made while it is borrowed, because CEF may call
//! a handler back from inside one, and the handler borrows it too.

use std::cell::RefCell;
use std::collections::HashMap;

use cef::{Browser, Registration};
use romacs_browser::control::Sender;
use romacs_browser::frames::Frames;
use romacs_browser_proto::{PageEvent, PageState, Push, Viewport};

/// One page the session opened.
pub struct Page {
    /// `None` until CEF made it.
    pub browser: Option<Browser>,
    pub viewport: Viewport,
    pub state: PageState,
    /// The state changed since it was last pushed.
    pub dirty: bool,
    /// Keeps the page's `DevTools` observer registered.
    pub observer: Option<Registration>,
    /// The loads the session asked for whose main frame has not started
    /// yet, oldest first: each serial, and its URL when the request named
    /// one (a move in history names none).
    pub requested: Vec<(u32, Option<String>)>,
    /// The serial of the session's latest request, and of the load the
    /// main frame started last: the one its end event echoes.
    pub latest: u32,
    pub started: u32,
}

pub struct Helper {
    control: Sender,
    /// The frame socket, in a framed helper; a headless one paints nowhere.
    pub frames: Option<Frames>,
    pub pages: HashMap<u64, Page>,
    /// CDP message id → (page, the session's request id).
    pub calls: HashMap<i32, (u64, u64)>,
    next_call: i32,
    /// A flush of dirty pages is posted and not yet run.
    pub flush_posted: bool,
    /// The session asked the helper to end; it does once no page is left.
    pub ending: bool,
}

thread_local! {
    static HELPER: RefCell<Option<Helper>> = const { RefCell::new(None) };
}

/// Install the UI thread's state.
pub fn install(control: Sender, frames: Option<Frames>) {
    let helper = Helper { control, frames, pages: HashMap::new(), calls: HashMap::new(), next_call: 0, flush_posted: false, ending: false };
    HELPER.with(|cell| *cell.borrow_mut() = Some(helper));
}

/// Take the state back, ending it.
pub fn remove() -> Option<Helper> { HELPER.with(|cell| cell.borrow_mut().take()) }

/// Run F on the state, `None` before it is installed or after it is removed.
/// F must not call into CEF.
pub fn with<R>(f: impl FnOnce(&mut Helper) -> R) -> Option<R> {
    HELPER.with(|cell| cell.borrow_mut().as_mut().map(f))
}

impl Helper {
    /// Push to the session. A session that is gone is noticed by the reader
    /// thread, which ends the helper; a push it misses is no loss.
    pub fn push(&mut self, push: &Push) { let _ = self.control.send(push); }

    /// A fresh CDP message id.
    pub fn call_id(&mut self) -> i32 {
        self.next_call = self.next_call.checked_add(1).unwrap_or(1);
        self.next_call
    }

    /// Push PAGE's state if it changed.
    pub fn flush_page(&mut self, page: u64) {
        let Some(entry) = self.pages.get_mut(&page).filter(|entry| entry.dirty) else { return };
        entry.dirty = false;
        let push = Push::State { page, state: entry.state.clone() };
        self.push(&push);
    }

    /// Push every changed page's state.
    pub fn flush(&mut self) {
        self.flush_posted = false;
        let mut dirty: Vec<u64> = self.pages.iter().filter(|(_, entry)| entry.dirty).map(|(page, _)| *page).collect();
        dirty.sort_unstable();
        for page in dirty {
            self.flush_page(page);
        }
    }

    /// Push EVENT of PAGE, after the page's state so the session reads the
    /// state the event ends, with the serial of the load it ends.
    pub fn event(&mut self, page: u64, event: PageEvent, status: i64) {
        let Some(load) = self.pages.get(&page).map(|entry| entry.started) else { return };
        self.flush_page(page);
        self.push(&Push::Event { page, event, status, load });
    }

    /// PAGE's main frame started a load at URL. CEF reports a start after
    /// the fact: the load of an earlier request (the page's first, say) may
    /// start after a later one was asked for. So the load is the latest
    /// waiting request for URL (the same URL asked twice loads the same
    /// page), else (a redirect, a URL CEF rewrote) the latest; a start the
    /// session asked nothing for keeps the serial.
    pub fn load_started(&mut self, page: u64, url: &str) {
        let Some(entry) = self.pages.get_mut(&page) else { return };
        let Some(last) = entry.requested.len().checked_sub(1) else { return };
        let at = entry.requested.iter().rposition(|(_, asked)| asked.as_deref() == Some(url)).unwrap_or(last);
        entry.started = entry.requested[at].0;
        entry.requested.drain(..=at);
    }

    /// PAGE's main frame finished its load with STATUS. When no newer load
    /// was asked for, the page is done loading, and the state pushed before
    /// the event says so: CEF's own word comes after it.
    pub fn load_finished(&mut self, page: u64, status: i64) {
        if let Some(entry) = self.pages.get_mut(&page).filter(|entry| entry.requested.is_empty()) {
            let before = entry.state.clone();
            (entry.state.loading, entry.state.progress) = (false, 1.0);
            entry.dirty |= entry.state != before;
        }
        self.event(page, PageEvent::LoadFinished, status);
    }

    /// The session asked PAGE for a load with serial LOAD, of URL when it
    /// named one. A request that keeps the serial (a stop) starts none.
    pub fn load_requested(&mut self, page: u64, load: u32, url: Option<&str>) {
        let Some(entry) = self.pages.get_mut(&page).filter(|entry| entry.latest != load) else { return };
        entry.latest = load;
        entry.requested.push((load, url.map(str::to_owned)));
    }

    /// Forget PAGE, now gone: fail its calls, and say it closed. The page
    /// is returned so that the caller drops it, and its CEF references,
    /// outside the borrow.
    pub fn closed(&mut self, page: u64) -> Option<Page> {
        let entry = self.pages.remove(&page);
        let failed: Vec<i32> = self.calls.iter().filter(|(_, (of, _))| *of == page).map(|(id, _)| *id).collect();
        for id in failed {
            if let Some((_, request)) = self.calls.remove(&id) {
                self.push(&Push::Reply { request, ok: false, result: format!("page {page} closed") });
            }
        }
        if entry.is_some() {
            self.push(&Push::Closed { page });
        }
        entry
    }
}
