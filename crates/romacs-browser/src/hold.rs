//! A page's input held until its document paints: Chromium drops input
//! to a document it has not painted.
//!
//! Keys, text and the pointer wait from a main-frame load's start to its
//! first paint, or to a deadline (`requests.rs`'s `HOLD_MS`) armed while
//! the page is shown; a hidden page's wait until it is shown, which arms
//! a fresh deadline. While anything waits, every later input and
//! navigation waits behind it, so the page gets them in the order the
//! session sent them; a drain carries them out in that order, in place.

use std::collections::VecDeque;

use romacs_browser_proto::{Go, Request};

/// One page's hold.
#[derive(Debug, Default)]
pub struct Hold {
    /// The page's document painted, or a deadline passed: input goes in.
    open: bool,
    hidden: bool,
    queue: VecDeque<Request>,
    /// The number of the last deadline armed; an older one does nothing.
    armed: u64,
}

/// What to do with a request offered to a hold.
#[derive(Debug, PartialEq)]
pub enum Offer {
    /// Carry it out now.
    Now(Request),
    /// It waits; arm deadline N when given.
    Held(Option<u64>),
}

/// Whether REQUEST starts a new document: input after it waits for that
/// document's paint.
fn navigates(request: &Request) -> bool {
    matches!(request, Request::Navigate { .. } | Request::Go { go: Go::Back | Go::Forward | Go::Reload, .. })
}

/// Whether REQUEST is input to the page's document.
#[must_use]
pub fn is_input(request: &Request) -> bool { matches!(request, Request::Key { .. } | Request::Text { .. } | Request::Mouse { .. }) }

impl Hold {
    #[must_use]
    pub fn new(hidden: bool) -> Self { Self { hidden, ..Self::default() } }

    fn arm(&mut self) -> Option<u64> {
        (!self.open && !self.hidden && !self.queue.is_empty()).then(|| {
            self.armed += 1;
            self.armed
        })
    }

    /// Input or a navigation the session sent. Input waits while the
    /// document has not painted; anything waits while something is
    /// queued ahead of it, except a navigation on a hidden page: no
    /// deadline is armed while hidden, so stale pre-navigation input
    /// for the unpainted hidden document is dropped and the navigation
    /// runs immediately. A navigation carried out now closes the hold
    /// for the document it starts.
    pub fn offer(&mut self, request: Request) -> Offer {
        if self.hidden && navigates(&request) && !self.queue.is_empty() {
            self.queue.clear();
            self.open = false;
            self.armed += 1;
            return Offer::Now(request);
        }
        let waits = !self.queue.is_empty() || (is_input(&request) && !self.open);
        if !waits {
            if navigates(&request) { self.open = false; }
            return Offer::Now(request);
        }
        self.queue.push_back(request);
        Offer::Held(if self.queue.len() == 1 { self.arm() } else { None })
    }

    /// A main-frame load started: its document has painted nothing.
    pub fn document_started(&mut self) { self.open = false; }

    /// The page painted: whether a drain should run.
    pub fn painted(&mut self) -> bool {
        self.open = true;
        !self.queue.is_empty()
    }

    /// Deadline N passed: whether a drain should run. An older deadline,
    /// or one for a page hidden since, does nothing.
    pub fn deadline(&mut self, n: u64) -> bool {
        if n != self.armed || self.hidden || self.open { return false }
        self.open = true;
        !self.queue.is_empty()
    }

    /// The session hid or showed the page. Showing it arms a fresh
    /// deadline for what waits.
    pub fn set_hidden(&mut self, hidden: bool) -> Option<u64> {
        self.hidden = hidden;
        if hidden { None } else { self.arm() }
    }

    /// The next request a drain carries out, or None once the queue is
    /// empty or the document a carried navigation starts must paint first.
    pub fn pop(&mut self) -> Option<Request> {
        if !self.open { return None }
        let request = self.queue.pop_front()?;
        if navigates(&request) { self.open = false; }
        Some(request)
    }

    /// After a drain stopped at a navigation: the deadline to arm for what
    /// still waits, if any.
    pub fn rearm(&mut self) -> Option<u64> { self.arm() }

    /// The page's renderer is gone: what waited is dropped and any
    /// in-flight deadline is invalidated.
    pub fn clear(&mut self) {
        self.queue.clear();
        self.open = false;
        self.armed += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(n: u16) -> Request { Request::Key { page: 1, key: n, mods: 0, text: String::new(), commands: Vec::new() } }
    fn click() -> Request {
        Request::Mouse { page: 1, action: romacs_browser_proto::Mouse::Down { button: romacs_browser_proto::Button::Left, clicks: 1 }, x: 1, y: 1, mods: 0 }
    }
    fn navigate() -> Request { Request::Navigate { page: 1, url: "about:blank".into(), load: 2 } }

    fn drain(hold: &mut Hold) -> Vec<Request> { std::iter::from_fn(|| hold.pop()).collect() }

    #[test]
    fn held_input_and_a_navigation_go_in_the_order_sent() {
        let mut hold = Hold::new(false);
        assert_eq!(hold.offer(key(1)), Offer::Held(Some(1)));
        assert_eq!(hold.offer(key(2)), Offer::Held(None));
        assert_eq!(hold.offer(click()), Offer::Held(None));
        assert_eq!(hold.offer(navigate()), Offer::Held(None));
        assert!(hold.painted());
        // Input sent after the paint, before the drain ran, waits its turn.
        assert_eq!(hold.offer(key(3)), Offer::Held(None));
        assert_eq!(drain(&mut hold), vec![key(1), key(2), click(), navigate()]);
        // The navigation's document has not painted: the rest waits for it.
        assert_eq!(hold.rearm(), Some(2));
        assert!(hold.painted());
        assert_eq!(drain(&mut hold), vec![key(3)]);
        assert_eq!(hold.offer(key(4)), Offer::Now(key(4)));
    }

    #[test]
    fn a_navigation_with_nothing_held_goes_now_and_holds_what_follows() {
        let mut hold = Hold::new(false);
        hold.painted();
        assert_eq!(hold.offer(navigate()), Offer::Now(navigate()));
        assert_eq!(hold.offer(key(1)), Offer::Held(Some(1)));
        assert!(hold.deadline(1));
        assert_eq!(drain(&mut hold), vec![key(1)]);
    }

    #[test]
    fn a_hidden_page_holds_until_shown_then_a_fresh_deadline_or_paint() {
        let mut hold = Hold::new(true);
        assert_eq!(hold.offer(key(1)), Offer::Held(None));
        assert_eq!(hold.set_hidden(false), Some(1));
        hold.set_hidden(true);
        // A deadline of a page hidden again does nothing; showing it arms another.
        assert!(!hold.deadline(1));
        assert_eq!(hold.set_hidden(false), Some(2));
        assert!(!hold.deadline(1));
        assert!(hold.deadline(2));
        assert_eq!(drain(&mut hold), vec![key(1)]);
    }

    #[test]
    fn a_crash_drops_what_waits_and_invalidates_armed_deadlines() {
        let mut hold = Hold::new(false);
        assert_eq!(hold.offer(key(1)), Offer::Held(Some(1)));
        hold.clear();
        assert!(!hold.deadline(1));
        assert!(!hold.painted());
        assert_eq!(drain(&mut hold), vec![]);
    }

    #[test]
    fn a_navigation_on_a_hidden_page_drops_stale_held_input_and_goes_now() {
        let mut hold = Hold::new(true);
        assert_eq!(hold.offer(key(1)), Offer::Held(None));
        assert_eq!(hold.offer(navigate()), Offer::Now(navigate()));
        // The new document is still unpainted; new input waits until shown.
        assert_eq!(hold.offer(key(2)), Offer::Held(None));
        assert_eq!(hold.set_hidden(false), Some(2));
        assert!(hold.painted());
        assert_eq!(drain(&mut hold), vec![key(2)]);
    }
}
