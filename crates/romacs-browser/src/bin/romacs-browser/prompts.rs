//! What a page asks the user, held until the session answers: the one seam
//! every interactive handler (`dialogs.rs`, `downloads.rs`) goes through.
//!
//! A handler hands CEF's callback to [`ask`], which keeps it on its page
//! under a fresh prompt id and pushes the question. The session's reply
//! ([`reply`]) takes it back and resolves it; a page that closes, crashes,
//! moves on or resets its dialogs drops what it still holds ([`cancel`]), each
//! with a `PromptGone`. Callbacks leave the state before CEF hears of
//! them: resolving one may run page script that asks again at once.

use cef::{
    AuthCallback, BeforeDownloadCallback, CefString, CefStringList, FileDialogCallback, ImplAuthCallback, ImplBeforeDownloadCallback,
    ImplFileDialogCallback, ImplJsdialogCallback, ImplMediaAccessCallback, ImplPermissionPromptCallback, JsdialogCallback,
    MediaAccessCallback, PermissionPromptCallback, PermissionRequestResult,
};
use romacs_browser_proto::{Ask, DownloadAction, Push};

use crate::state::{self, Helper};

/// CEF's callback for one question, and what resolving it needs.
pub enum Callback {
    /// A script's dialog.
    Script(JsdialogCallback),
    /// PAGE's leave-page question: refused, the page stays.
    Unload { callback: JsdialogCallback, page: u64 },
    File(FileDialogCallback),
    /// A media request for the REQUESTED device bits.
    Media { callback: MediaAccessCallback, requested: u32 },
    /// A permission prompt CEF calls PROMPT.
    Permission { callback: PermissionPromptCallback, prompt: u64 },
    Auth(AuthCallback),
    /// The path for DOWNLOAD.
    Download { callback: BeforeDownloadCallback, download: u32 },
}

/// A question a page waits on.
pub struct Pending {
    pub prompt: u64,
    pub callback: Callback,
}

/// Which of a page's questions to drop.
#[derive(Clone, Copy)]
pub enum Which {
    /// Its scripts' dialogs: the page moved on, or reset them.
    Dialogs,
    /// All but where its downloads go: the session moved it on, or its
    /// renderer died. A download outlives the document that started it.
    Page,
    /// The permission prompt CEF calls this.
    Permission(u64),
}

impl Which {
    fn takes(self, callback: &Callback) -> bool {
        match (self, callback) {
            (Which::Dialogs, Callback::Script(_) | Callback::Unload { .. }) => true,
            (Which::Page, callback) => !matches!(callback, Callback::Download { .. }),
            (Which::Permission(id), Callback::Permission { prompt, .. }) => *prompt == id,
            _ => false,
        }
    }
}

/// PAGE asks ASK, CALLBACK waiting for the answer. A page that is gone or
/// closing, or a question the session cannot be told, is refused at once.
pub fn ask(page: u64, callback: Callback, ask: Ask) {
    let mut slot = Some(callback);
    state::with(|helper| helper.hold(page, &mut slot, ask));
    if let Some(callback) = slot {
        cancel_one(callback);
    }
}

/// The session's answer to PROMPT: OK with VALUES. A prompt no longer held
/// (answered, or dropped) is ignored.
pub fn reply(prompt: u64, ok: bool, values: &[String]) {
    if let Some(callback) = state::with(|helper| helper.take_prompt(prompt)).flatten() {
        resolve(callback, ok, values);
    }
}

/// Drop PAGE's questions that WHICH names, telling the session.
pub fn cancel(page: u64, which: Which) {
    let dropped = state::with(|helper| helper.drop_prompts(page, which)).unwrap_or_default();
    cancel_all(dropped);
}

/// Refuse every callback of PENDING, which left the state.
pub fn cancel_all(pending: Vec<Pending>) {
    for pending in pending {
        cancel_one(pending.callback);
    }
}

/// Resolve CALLBACK with the answer OK and VALUES.
fn resolve(callback: Callback, ok: bool, values: &[String]) {
    let text = |at: usize| values.get(at).map(|value| CefString::from(value.as_str()));
    match callback {
        Callback::Script(callback) => callback.cont(i32::from(ok), text(0).as_ref()),
        Callback::Unload { callback, page } => {
            callback.cont(i32::from(ok), None);
            if !ok {
                state::with(|helper| helper.navigation_refused(page));
            }
        }
        Callback::File(callback) if ok => {
            let mut paths = CefStringList::new();
            for path in values {
                paths.append(path);
            }
            callback.cont(Some(&mut paths));
        }
        Callback::File(callback) => callback.cancel(),
        Callback::Media { callback, requested } if ok => callback.cont(requested),
        Callback::Media { callback, .. } => callback.cancel(),
        Callback::Permission { callback, .. } => callback.cont(if ok { PermissionRequestResult::ACCEPT } else { PermissionRequestResult::DENY }),
        Callback::Auth(callback) => match (ok, text(0), text(1)) {
            (true, Some(user), Some(password)) => callback.cont(Some(&user), Some(&password)),
            _ => callback.cancel(),
        },
        Callback::Download { callback, download } => {
            if let Some(path) = text(0).filter(|_| ok && values.first().is_some_and(|p| !p.is_empty())) {
                callback.cont(Some(&path), 0);
            } else {
                // An unrun callback cancels the download once released.
                drop(callback);
                crate::downloads::act(download, DownloadAction::Cancel);
            }
        }
    }
}

/// Refuse CALLBACK: its page no longer waits on the answer.
fn cancel_one(callback: Callback) {
    match callback {
        Callback::Permission { callback, .. } => callback.cont(PermissionRequestResult::DISMISS),
        callback => resolve(callback, false, &[]),
    }
}

impl Helper {
    /// Keep the callback in SLOT on PAGE as a fresh prompt asking ASK, and
    /// push it after the page's state. Leaves SLOT full when the page is
    /// gone or closing or the push failed: the caller refuses it.
    fn hold(&mut self, page: u64, slot: &mut Option<Callback>, ask: Ask) {
        if self.pages.get(&page).is_none_or(|entry| entry.closing) {
            return;
        }
        self.next_prompt += 1;
        let prompt = self.next_prompt;
        self.flush_page(page);
        if self.send(&Push::Prompt { page, prompt, ask }).is_err() {
            return;
        }
        if let (Some(entry), Some(callback)) = (self.pages.get_mut(&page), slot.take()) {
            entry.prompts.push(Pending { prompt, callback });
        }
    }

    /// PROMPT's callback, no longer held.
    fn take_prompt(&mut self, prompt: u64) -> Option<Callback> {
        self.pages.values_mut().find_map(|entry| {
            let at = entry.prompts.iter().position(|pending| pending.prompt == prompt)?;
            Some(entry.prompts.remove(at).callback)
        })
    }

    /// Take PAGE's questions WHICH names out, each said gone.
    fn drop_prompts(&mut self, page: u64, which: Which) -> Vec<Pending> {
        let Some(entry) = self.pages.get_mut(&page) else { return Vec::new() };
        let (dropped, kept) = std::mem::take(&mut entry.prompts).into_iter().partition(|pending| which.takes(&pending.callback));
        entry.prompts = kept;
        self.prompts_gone(page, &dropped);
        dropped
    }

    /// Tell the session that PAGE no longer waits on PENDING.
    pub fn prompts_gone(&mut self, page: u64, pending: &[Pending]) {
        for pending in pending {
            self.push(&Push::PromptGone { page, prompt: pending.prompt });
        }
    }
}
