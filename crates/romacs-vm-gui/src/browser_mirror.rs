//! What the session knows of its pages: their state as the helper last
//! pushed it, whether each one's load has ended, the events Lisp has not
//! taken yet, and the requests and watches waiting on them. The browser
//! service's reader thread applies the helper's pushes here and the VM's
//! thread reads; one lock holds it (`browser_service.rs`).
//!
//! A page's changes of state reach Lisp as one `state` event per drain,
//! the latest, however many pushes came; its edges (a load's end, a crash,
//! the helper's death, the close, a prompt or one gone) each as one event,
//! in order; a download's changes as one `download` event per drain.
//!
//! Some questions stall their page until Lisp answers, and Lisp answers
//! between commands: while a script's dialog is up, a call on its page
//! fails (its renderer waits on the dialog), and while a dialog or HTTP
//! credentials are asked, a wait for the page's load ends, so the session
//! never waits on itself. A file chooser, a permission or a download stalls
//! nothing.

use std::collections::HashMap;
use std::os::fd::OwnedFd;

use romacs_browser_proto::{Ask, Download, PageEvent, PageState, Push};
use romacs_vm::{BrowserEvent, BrowserEventKind, BrowserPageState};

use crate::browser_prompts;

/// A page's first load serial: its open's.
pub(crate) const FIRST_LOAD: u32 = 1;

/// What a prompt stalls until Lisp answers it.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Stall {
    Nothing,
    /// The page's load: HTTP credentials.
    Load,
    /// The page's renderer, and so its load: a script's dialog.
    Renderer,
}

impl Stall {
    fn of(ask: &Ask) -> Self {
        match ask {
            Ask::Script { .. } | Ask::Unload { .. } => Stall::Renderer,
            Ask::Auth { .. } => Stall::Load,
            Ask::File { .. } | Ask::Permission { .. } | Ask::Download { .. } => Stall::Nothing,
        }
    }
}

/// One page.
struct Page {
    state: BrowserPageState,
    /// The serial of its latest load (its open, a navigation, a move in its
    /// history), and the highest serial whose end the helper reported: the
    /// latest load has settled once that reaches it.
    load: u32,
    ended: u32,
    /// No helper hosts it any more (it died, or none started): closing it
    /// is the mirror's alone.
    orphan: bool,
    /// Its state changed since Lisp last took events.
    changed: bool,
}

/// A request's slot: the page it calls, the descriptor its waiter blocks
/// on, and the answer once in.
struct Reply {
    page: u64,
    ready: OwnedFd,
    answer: Option<Result<String, String>>,
}

#[derive(Default)]
pub(crate) struct Mirror {
    pages: HashMap<u64, Page>,
    /// The pages whose state changed, in the order they first did.
    changed: Vec<u64>,
    edges: Vec<BrowserEvent>,
    replies: HashMap<u64, Reply>,
    /// Watches: the page each is on, and its descriptor.
    watchers: HashMap<u64, (u64, OwnedFd)>,
    /// The prompts pages wait on Lisp to answer: the page of each, and
    /// what it stalls.
    prompts: HashMap<u64, (u64, Stall)>,
    /// Each download's page and latest change, in the order they first
    /// changed since Lisp last took events.
    downloads: Vec<(u64, Download)>,
    /// Why no helper serves the pages (it exited, or none could start):
    /// every page is dead, and every request fails with this.
    pub(crate) gone: Option<String>,
    /// Which helper the mirror follows: a reader thread of an earlier one
    /// changes nothing.
    pub(crate) generation: u64,
}

/// Make FD readable: its waiter's wait ends. An eventfd's counter only
/// saturates, so a write never blocks the reader for long.
pub(crate) fn signal(fd: &OwnedFd) { let _ = rustix::io::write(fd, &1_u64.to_ne_bytes()); }

fn page_state(state: &PageState) -> BrowserPageState {
    BrowserPageState { url: state.url.clone(), title: state.title.clone(), loading: state.loading, progress: state.progress,
                       can_go_back: state.can_go_back, can_go_forward: state.can_go_forward, editable_focus: state.editable_focus, dead: false }
}

impl Mirror {
    /// A page opened at URL, loading, its load serial [`FIRST_LOAD`].
    pub(crate) fn open(&mut self, page: u64, url: &str) {
        let state = BrowserPageState { url: url.to_owned(), loading: true, ..BrowserPageState::default() };
        self.pages.insert(page, Page { state, load: FIRST_LOAD, ended: 0, orphan: false, changed: false });
    }

    /// The serial for PAGE's next request: a new one when it starts a load
    /// (LOADS), else its latest load's, which the request leaves as it is.
    pub(crate) fn load_serial(&mut self, page: u64, loads: bool) -> Result<u32, String> {
        let page = self.pages.get_mut(&page).ok_or_else(|| format!("No browser page {page}"))?;
        if loads { page.load = page.load.wrapping_add(1); }
        Ok(page.load)
    }

    pub(crate) fn state(&self, page: u64) -> Result<BrowserPageState, String> {
        self.pages.get(&page).map(|p| p.state.clone()).ok_or_else(|| format!("No browser page {page}"))
    }

    /// Whether PAGE's last load has ended, or the page waits on a prompt
    /// and so goes no further until Lisp answers.
    pub(crate) fn settled(&self, page: u64) -> Result<bool, String> {
        let asking = self.stall(page) >= Stall::Load;
        self.pages.get(&page).map(|p| p.state.dead || p.ended >= p.load || asking).ok_or_else(|| format!("No browser page {page}"))
    }

    /// The most PAGE's prompts stall.
    fn stall(&self, page: u64) -> Stall {
        self.prompts.values().filter(|(of, _)| *of == page).map(|(_, stall)| *stall).max().unwrap_or(Stall::Nothing)
    }

    fn stalled(page: u64) -> String { format!("Browser page {page} is waiting for an answer to its dialog") }

    /// Whether events wait for Lisp.
    pub(crate) fn pending(&self) -> bool { !self.changed.is_empty() || !self.edges.is_empty() || !self.downloads.is_empty() }

    /// Apply PUSH. Ready is the service's, not the mirror's.
    pub(crate) fn apply(&mut self, push: Push) {
        match push {
            Push::Ready { .. } => {}
            Push::State { page, state } => self.set_state(page, &state),
            Push::Event { page, event, status, load } => self.edge(page, event, status, load),
            Push::Reply { request, ok, result } => self.answer(request, if ok { Ok(result) } else { Err(result) }),
            Push::Closed { page } => self.forget(page),
            Push::Prompt { page, prompt, ask } => self.ask(page, prompt, &ask),
            Push::PromptGone { page, prompt } => {
                if self.prompts.remove(&prompt).is_some() {
                    self.push_fields(page, BrowserEventKind::PromptGone, browser_prompts::gone_fields(prompt));
                }
            }
            Push::Download { page, download } => self.download(page, download),
        }
    }

    /// PAGE asks ASK as PROMPT: Lisp hears it, and what waits on the page
    /// stops waiting.
    fn ask(&mut self, page: u64, prompt: u64, ask: &Ask) {
        if !self.pages.contains_key(&page) { return }
        let stall = Stall::of(ask);
        self.prompts.insert(prompt, (page, stall));
        let stalled = stall == Stall::Renderer;
        for reply in self.replies.values_mut().filter(|reply| stalled && reply.page == page && reply.answer.is_none()) {
            reply.answer = Some(Err(Self::stalled(page)));
            signal(&reply.ready);
        }
        self.push_fields(page, BrowserEventKind::Prompt, browser_prompts::ask_fields(prompt, ask));
    }

    /// Lisp answered PROMPT: whether a page waited on it.
    pub(crate) fn answered(&mut self, prompt: u64) -> Result<(), String> {
        self.prompts.remove(&prompt).map(drop).ok_or_else(|| format!("No browser prompt {prompt} is waiting"))
    }

    /// DOWNLOAD of PAGE changed: the drain reports its latest change.
    fn download(&mut self, page: u64, download: Download) {
        match self.downloads.iter_mut().find(|(_, known)| known.id == download.id) {
            Some(known) => *known = (page, download),
            None => self.downloads.push((page, download)),
        }
    }

    fn push_fields(&mut self, page: u64, kind: BrowserEventKind, fields: Vec<(&'static str, romacs_vm::BrowserField)>) {
        self.edges.push(BrowserEvent { page, kind, fields, ..BrowserEvent::default() });
        self.wake_watchers(page);
    }

    /// PAGE is gone: it leaves, and Lisp hears `closed`.
    fn forget(&mut self, page: u64) {
        if self.pages.remove(&page).is_none() { return }
        self.changed.retain(|&p| p != page);
        self.push_edge(page, BrowserEventKind::Closed, 0);
    }

    /// Close PAGE here when no helper hosts it: whether it was such a page.
    pub(crate) fn close_orphan(&mut self, page: u64) -> Result<bool, String> {
        let orphan = self.pages.get(&page).ok_or_else(|| format!("No browser page {page}"))?.orphan;
        if orphan { self.forget(page); }
        Ok(orphan)
    }

    /// How many pages, requests and watches the mirror holds.
    pub(crate) fn sizes(&self) -> (usize, usize, usize) { (self.pages.len(), self.replies.len(), self.watchers.len()) }

    fn set_state(&mut self, id: u64, state: &PageState) {
        let Some(page) = self.pages.get_mut(&id) else { return };
        // A dead page stays dead whatever the helper says after.
        page.state = BrowserPageState { dead: page.state.dead, ..page_state(state) };
        self.mark_changed(id);
        self.wake_watchers(id);
    }

    /// PAGE's state changed since Lisp last took events.
    fn mark_changed(&mut self, id: u64) {
        if let Some(page) = self.pages.get_mut(&id) && !std::mem::replace(&mut page.changed, true) { self.changed.push(id); }
    }

    /// An edge of page ID: a load's end settles the loads up to its LOAD
    /// serial; Lisp sees every one, older loads' too.
    fn edge(&mut self, id: u64, event: PageEvent, status: i64, load: u32) {
        let Some(page) = self.pages.get_mut(&id) else { return };
        let ends = |page: &mut Page| page.ended = page.ended.max(load);
        let kind = match event {
            PageEvent::LoadFinished => { ends(page); BrowserEventKind::LoadFinished }
            PageEvent::LoadFailed => { ends(page); BrowserEventKind::LoadFailed }
            PageEvent::Crashed => {
                (page.state.dead, page.state.loading) = (true, false);
                BrowserEventKind::Crashed
            }
        };
        if kind == BrowserEventKind::Crashed { self.mark_changed(id); }
        self.push_edge(id, kind, status);
    }

    fn push_edge(&mut self, page: u64, kind: BrowserEventKind, status: i64) {
        self.edges.push(BrowserEvent { page, kind, status, ..BrowserEvent::default() });
        self.wake_watchers(page);
    }

    fn wake_watchers(&self, page: u64) {
        self.watchers.values().filter(|(on, _)| *on == page).for_each(|(_, fd)| signal(fd));
    }

    fn answer(&mut self, request: u64, answer: Result<String, String>) {
        // A request given up has no slot: its late answer is dropped.
        if let Some(reply) = self.replies.get_mut(&request) {
            reply.answer = Some(answer);
            signal(&reply.ready);
        }
    }

    /// The helper ended: every page dead and settled, each with a `dead`
    /// event, and every waiter woken, its request failed.
    pub(crate) fn die(&mut self) { self.end(BrowserEventKind::Dead, "browser helper exited"); }

    /// No helper could start, for MESSAGE: every page waiting for it ends
    /// with a `start-failed` event saying so.
    pub(crate) fn fail_start(&mut self, message: &str) { self.end(BrowserEventKind::StartFailed, message); }

    /// No helper serves the pages: each live one dies with a KIND event, and
    /// each request fails, for WHY.
    fn end(&mut self, kind: BrowserEventKind, why: &str) {
        self.gone = Some(why.to_owned());
        let mut prompts: Vec<(u64, u64)> = self.prompts.drain().map(|(prompt, (page, _))| (prompt, page)).collect();
        prompts.sort_unstable();
        for (prompt, page) in prompts {
            self.edges.push(BrowserEvent { page, kind: BrowserEventKind::PromptGone, fields: browser_prompts::gone_fields(prompt), ..BrowserEvent::default() });
        }
        let mut ids: Vec<u64> = self.pages.keys().copied().collect();
        ids.sort_unstable();
        for id in ids {
            let Some(page) = self.pages.get_mut(&id) else { continue };
            page.orphan = true;
            if page.state.dead { continue }
            (page.state.dead, page.state.loading) = (true, false);
            self.mark_changed(id);
            let message = (kind == BrowserEventKind::StartFailed).then(|| why.to_owned());
            self.edges.push(BrowserEvent { page: id, kind, message, ..BrowserEvent::default() });
            self.wake_watchers(id);
        }
        for reply in self.replies.values_mut().filter(|reply| reply.answer.is_none()) {
            reply.answer = Some(Err(why.to_owned()));
            signal(&reply.ready);
        }
    }

    /// Await request ID's answer, a call on PAGE, on READY: failed at once
    /// when no helper serves the page or its renderer waits on a dialog.
    pub(crate) fn expect_reply(&mut self, id: u64, page: u64, ready: OwnedFd) {
        let stalled = (self.stall(page) == Stall::Renderer).then(|| Self::stalled(page));
        let answer = self.gone.clone().or(stalled).map(Err);
        if answer.is_some() { signal(&ready); }
        self.replies.insert(id, Reply { page, ready, answer });
    }

    /// Request ID's answer, once in; taken, the request is retired.
    pub(crate) fn take_reply(&mut self, id: u64) -> Option<Result<String, String>> {
        self.replies.get(&id)?.answer.as_ref()?;
        self.replies.remove(&id).and_then(|reply| reply.answer)
    }

    /// Give up request ID.
    pub(crate) fn cancel(&mut self, id: u64) { self.replies.remove(&id); }

    pub(crate) fn watch(&mut self, id: u64, page: u64, ready: OwnedFd) { self.watchers.insert(id, (page, ready)); }

    pub(crate) fn unwatch(&mut self, id: u64) { self.watchers.remove(&id); }

    /// The events since the last drain: one `state` per changed page, the
    /// edges in order, then one `download` per changed download.
    pub(crate) fn take_events(&mut self) -> Vec<BrowserEvent> {
        let changed = std::mem::take(&mut self.changed);
        let states = changed.into_iter().filter_map(|id| {
            let page = self.pages.get_mut(&id)?;
            page.changed = false;
            Some(BrowserEvent { page: id, state: Some(page.state.clone()), ..BrowserEvent::default() })
        });
        let downloads = std::mem::take(&mut self.downloads).into_iter()
            .map(|(page, download)| BrowserEvent { page, kind: BrowserEventKind::Download, fields: browser_prompts::download_fields(&download), ..BrowserEvent::default() });
        states.collect::<Vec<_>>().into_iter().chain(std::mem::take(&mut self.edges)).chain(downloads).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state(title: &str, loading: bool) -> Push {
        Push::State { page: 1, state: PageState { url: "file:///a".into(), title: title.into(), loading, ..PageState::default() } }
    }

    fn eventfd() -> OwnedFd { rustix::event::eventfd(0, rustix::event::EventfdFlags::CLOEXEC | rustix::event::EventfdFlags::NONBLOCK).unwrap() }

    fn readable(fd: &OwnedFd) -> bool {
        let mut buf = [0_u8; 8];
        rustix::io::read(fd, &mut buf).is_ok()
    }

    #[test]
    fn a_pages_changes_are_one_state_event_per_drain() {
        let mut mirror = Mirror::default();
        mirror.open(1, "file:///a");
        assert!(!mirror.pending());
        for title in ["", "A", "B", "C"] { mirror.apply(state(title, true)); }
        mirror.apply(Push::Event { page: 1, event: PageEvent::LoadFinished, status: 200, load: 1 });
        mirror.apply(state("C", false));
        assert!(mirror.pending());
        let events = mirror.take_events();
        let kinds: Vec<_> = events.iter().map(|e| e.kind).collect();
        assert_eq!(kinds, [BrowserEventKind::State, BrowserEventKind::LoadFinished]);
        assert_eq!(events[0].state.as_ref().map(|s| (s.title.as_str(), s.loading)), Some(("C", false)), "the latest state wins");
        assert_eq!(events[1].status, 200);
        assert!(!mirror.pending() && mirror.take_events().is_empty());
        mirror.apply(state("D", false));
        assert_eq!(mirror.take_events().len(), 1, "a drained page reports its next change");
    }

    #[test]
    fn a_crashed_page_says_so_and_stays_dead() {
        let mut mirror = Mirror::default();
        mirror.open(1, "file:///a");
        mirror.apply(Push::Event { page: 1, event: PageEvent::Crashed, status: 9, load: 1 });
        mirror.apply(state("A", false));
        let events = mirror.take_events();
        assert_eq!(events.iter().map(|e| e.kind).collect::<Vec<_>>(), [BrowserEventKind::State, BrowserEventKind::Crashed]);
        assert!(events[0].state.as_ref().is_some_and(|s| s.dead), "the state event carries :dead");
        assert!(mirror.state(1).is_ok_and(|s| s.dead) && mirror.settled(1) == Ok(true));
    }

    #[test]
    fn a_load_settles_on_its_event_not_on_loading_false() {
        let mut mirror = Mirror::default();
        mirror.open(1, "file:///a");
        mirror.apply(state("A", false));
        assert_eq!(mirror.settled(1), Ok(false));
        mirror.apply(Push::Event { page: 1, event: PageEvent::LoadFailed, status: -3, load: 1 });
        assert_eq!(mirror.settled(1), Ok(true));
        assert_eq!(mirror.load_serial(1, true), Ok(2));
        assert_eq!(mirror.settled(1), Ok(false));
        assert_eq!(mirror.load_serial(1, false), Ok(2), "a request that loads nothing keeps the serial");
    }

    #[test]
    fn an_older_loads_end_is_an_event_but_settles_nothing() {
        let mut mirror = Mirror::default();
        mirror.open(1, "about:blank");
        assert_eq!(mirror.load_serial(1, true), Ok(2));
        mirror.apply(Push::Event { page: 1, event: PageEvent::LoadFinished, status: 0, load: 1 });
        assert_eq!(mirror.settled(1), Ok(false), "the blank page's end is not the navigation's");
        mirror.apply(Push::Event { page: 1, event: PageEvent::LoadFinished, status: 200, load: 2 });
        assert_eq!(mirror.settled(1), Ok(true));
        let kinds: Vec<_> = mirror.take_events().iter().map(|e| (e.kind, e.status)).collect();
        assert_eq!(kinds, [(BrowserEventKind::LoadFinished, 0), (BrowserEventKind::LoadFinished, 200)], "Lisp sees both");
    }

    #[test]
    fn replies_wake_their_waiter_and_late_ones_are_dropped() {
        let mut mirror = Mirror::default();
        let (kept, given_up) = (eventfd(), eventfd());
        mirror.expect_reply(7, 1, kept.try_clone().unwrap());
        mirror.expect_reply(8, 1, given_up.try_clone().unwrap());
        mirror.cancel(8);
        assert_eq!(mirror.take_reply(7), None);
        mirror.apply(Push::Reply { request: 8, ok: true, result: "{}".into() });
        mirror.apply(Push::Reply { request: 7, ok: true, result: "{\"x\":2}".into() });
        assert!(readable(&kept) && !readable(&given_up));
        assert_eq!(mirror.take_reply(7), Some(Ok("{\"x\":2}".into())));
        assert_eq!(mirror.take_reply(7), None, "taken once");
    }

    #[test]
    fn the_helpers_death_kills_every_page_and_fails_every_request() {
        let mut mirror = Mirror::default();
        mirror.open(1, "file:///a");
        mirror.open(2, "file:///b");
        let (reply, watch) = (eventfd(), eventfd());
        mirror.expect_reply(3, 1, reply.try_clone().unwrap());
        mirror.watch(4, 2, watch.try_clone().unwrap());
        mirror.die();
        assert!(readable(&reply) && readable(&watch));
        assert_eq!(mirror.take_reply(3), Some(Err("browser helper exited".into())));
        assert!(mirror.state(1).is_ok_and(|s| s.dead) && mirror.settled(2) == Ok(true));
        let kinds: Vec<_> = mirror.take_events().iter().map(|e| (e.page, e.kind)).collect();
        assert_eq!(kinds, [(1, BrowserEventKind::State), (2, BrowserEventKind::State), (1, BrowserEventKind::Dead), (2, BrowserEventKind::Dead)]);
    }

    #[test]
    fn closed_and_orphaned_pages_leave_and_say_so() {
        let mut mirror = Mirror::default();
        for page in 1..=3 { mirror.open(page, "file:///a"); }
        mirror.apply(Push::Event { page: 2, event: PageEvent::Crashed, status: 9, load: 1 });
        assert_eq!(mirror.close_orphan(2), Ok(false), "a crashed page's helper still hosts it");
        mirror.apply(Push::Closed { page: 2 });
        mirror.die();
        assert_eq!(mirror.close_orphan(1), Ok(true));
        assert_eq!(mirror.close_orphan(3), Ok(true));
        assert!(mirror.close_orphan(3).is_err(), "gone");
        let closed: Vec<_> = mirror.take_events().iter().filter(|e| e.kind == BrowserEventKind::Closed).map(|e| e.page).collect();
        assert_eq!(closed, [2, 1, 3]);
        assert_eq!(mirror.sizes(), (0, 0, 0));
        assert!(!mirror.pending());
    }

    #[test]
    fn a_failed_start_ends_its_pages_with_the_message() {
        let mut mirror = Mirror::default();
        mirror.open(1, "file:///a");
        let reply = eventfd();
        mirror.expect_reply(2, 1, reply.try_clone().unwrap());
        mirror.fail_start("The browser could not start.");
        assert!(readable(&reply));
        assert_eq!(mirror.take_reply(2), Some(Err("The browser could not start.".into())));
        let edge = mirror.take_events().into_iter().find(|e| e.kind == BrowserEventKind::StartFailed);
        assert_eq!(edge.and_then(|e| e.message).as_deref(), Some("The browser could not start."));
        assert!(mirror.settled(1) == Ok(true) && mirror.state(1).is_ok_and(|s| s.dead));
    }

    fn confirm(prompt: u64) -> Push {
        let ask = Ask::Script { dialog: romacs_browser_proto::Dialog::Confirm, origin: "file://".into(), message: "Sure?".into(), default: String::new() };
        Push::Prompt { page: 1, prompt, ask }
    }

    #[test]
    fn a_prompt_fails_the_pages_calls_and_ends_its_load_wait() {
        let mut mirror = Mirror::default();
        mirror.open(1, "file:///a");
        mirror.open(2, "file:///b");
        let (mine, other) = (eventfd(), eventfd());
        mirror.expect_reply(5, 1, mine.try_clone().unwrap());
        mirror.expect_reply(6, 2, other.try_clone().unwrap());
        assert_eq!(mirror.settled(1), Ok(false));
        mirror.apply(confirm(9));
        assert!(readable(&mine) && !readable(&other), "only the asking page's call fails");
        assert!(mirror.take_reply(5).is_some_and(|answer| answer.is_err()));
        assert_eq!(mirror.settled(1), Ok(true), "a load wait ends while the page asks");
        let prompt = mirror.take_events().into_iter().find(|e| e.kind == BrowserEventKind::Prompt).expect("a prompt event");
        assert!(prompt.fields.contains(&(":prompt", romacs_vm::BrowserField::Int(9))));
        let late = eventfd();
        mirror.expect_reply(7, 1, late.try_clone().unwrap());
        assert!(readable(&late), "a call made while the dialog is up fails at once");
        assert_eq!(mirror.answered(9), Ok(()));
        assert!(mirror.answered(9).is_err(), "answered once");
        assert_eq!(mirror.settled(1), Ok(false));
    }

    #[test]
    fn a_file_chooser_stalls_nothing() {
        let mut mirror = Mirror::default();
        mirror.open(1, "file:///a");
        let reply = eventfd();
        mirror.expect_reply(5, 1, reply.try_clone().unwrap());
        let ask = Ask::File { mode: romacs_browser_proto::FileMode::Open, title: String::new(), default: String::new(), accept: vec![] };
        mirror.apply(Push::Prompt { page: 1, prompt: 2, ask });
        assert!(!readable(&reply) && mirror.settled(1) == Ok(false));
    }

    #[test]
    fn a_gone_prompt_says_so_once_and_the_helpers_death_drops_the_rest() {
        let mut mirror = Mirror::default();
        mirror.open(1, "file:///a");
        mirror.apply(confirm(3));
        mirror.apply(confirm(4));
        mirror.apply(Push::PromptGone { page: 1, prompt: 3 });
        mirror.apply(Push::PromptGone { page: 1, prompt: 3 });
        mirror.die();
        let gone: Vec<_> = mirror.take_events().into_iter().filter(|e| e.kind == BrowserEventKind::PromptGone).map(|e| e.fields).collect();
        assert_eq!(gone, [browser_prompts::gone_fields(3), browser_prompts::gone_fields(4)]);
        assert!(mirror.answered(4).is_err());
    }

    #[test]
    fn a_downloads_changes_are_one_event_per_drain() {
        let mut mirror = Mirror::default();
        let download = |received, status| Push::Download { page: 1, download: Download {
            id: 2, url: "u".into(), path: "/p".into(), received, total: 10, speed: 0, status } };
        for received in 1..=5 { mirror.apply(download(received, romacs_browser_proto::DownloadStatus::Progress)); }
        assert!(mirror.pending());
        let events = mirror.take_events();
        assert_eq!(events.len(), 1);
        assert!(events[0].fields.contains(&(":received", romacs_vm::BrowserField::Int(5))), "the latest wins");
        assert!(!mirror.pending());
    }
}
