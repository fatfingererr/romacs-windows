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
use romacs_browser_proto::{PageEvent, PageState, Push, Request, Viewport};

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
    /// The page painted since its document was committed: Chromium drops
    /// input to a document it has not painted yet.
    pub painted: bool,
    /// Keys and text held until then, in order.
    pub held: Vec<Request>,
    /// Counts the holds begun, so a hold's deadline releases only its own.
    pub holds: u64,
    /// The session hid the page: it paints nothing until shown.
    pub hidden: bool,
    /// The mouse buttons down on the page, as CEF's event flags.
    pub buttons: u32,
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

/// What the helper does with a page's input ([`Helper::input`]).
pub enum Input {
    Now(Request),
    /// Held, and a hold with this number began.
    Hold(u64),
    Held,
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
    /// state the event ends.
    pub fn event(&mut self, page: u64, event: PageEvent, status: i64) {
        self.flush_page(page);
        self.push(&Push::Event { page, event, status });
    }

    /// What to do with REQUEST, input to PAGE: carry it out now, or hold
    /// it until the page paints its document, starting a hold (whose
    /// number is given, for its deadline) when none was held.
    pub fn input(&mut self, page: u64, request: Request) -> Input {
        match self.pages.get_mut(&page) {
            Some(entry) if !entry.painted => {
                entry.held.push(request);
                if entry.held.len() > 1 {
                    return Input::Held;
                }
                entry.holds += 1;
                Input::Hold(entry.holds)
            }
            _ => Input::Now(request),
        }
    }

    /// PAGE painted, or hold HOLD's deadline passed (`None` for a paint):
    /// the input held for it, to carry out in order. A deadline of an
    /// earlier hold, or of a hidden page's, releases nothing.
    pub fn release(&mut self, page: u64, hold: Option<u64>) -> Vec<Request> {
        let Some(entry) = self.pages.get_mut(&page) else { return Vec::new() };
        if hold.is_some_and(|hold| hold != entry.holds || entry.hidden) {
            return Vec::new();
        }
        entry.painted = true;
        std::mem::take(&mut entry.held)
    }

    /// The buttons down on PAGE before ACTION, now updated to after it.
    pub fn buttons(&mut self, page: u64, action: romacs_browser_proto::Mouse) -> u32 {
        self.pages.get_mut(&page).map_or(0, |entry| {
            let held = entry.buttons;
            entry.buttons = crate::pointer::held_after(held, action);
            held
        })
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
