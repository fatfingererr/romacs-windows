//! A page's prompts and downloads as Lisp reads them: the helper's typed
//! records (`romacs_browser_proto::prompt`) turned into an event's fields,
//! which the VM passes on as a plist without reading their kinds; and
//! [`Asks`], the ones open, under the session's own ids.

use std::collections::HashMap;

use romacs_browser_proto::{Ask, Dialog, Download, DownloadStatus, FileMode};
use romacs_vm::BrowserField::{self, Flag, Int, Symbol, Text, Texts};

pub(crate) type Fields = Vec<(&'static str, BrowserField)>;

/// What a prompt stalls until Lisp answers it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Stall {
    Nothing,
    /// The page's calls in flight, whose answers may wait on the user's:
    /// a file chooser, a permission.
    Calls,
    /// Those, and the page's load: HTTP credentials.
    Load,
    /// Those, and the page's renderer: a script's dialog. No call can
    /// reach the page until it is answered.
    Renderer,
}

impl Stall {
    fn of(ask: &Ask) -> Self {
        match ask {
            Ask::Script { .. } | Ask::Unload { .. } => Stall::Renderer,
            Ask::Auth { .. } => Stall::Load,
            Ask::File { .. } | Ask::Permission { .. } => Stall::Calls,
            Ask::Download { .. } => Stall::Nothing,
        }
    }
}

/// An open prompt: its page, what it stalls, and the helper's id for it.
struct Asked {
    page: u64,
    stall: Stall,
    theirs: u64,
}

/// A download not ended: its page, the helper's id for it, and its last
/// change, none before the first.
struct Running {
    page: u64,
    theirs: u32,
    latest: Option<Download>,
}

/// What a helper left open at its end.
pub(crate) struct Ended {
    /// Each prompt's page and id.
    pub(crate) prompts: Vec<(u64, u64)>,
    /// Each download's page, id and last change, made interrupted.
    pub(crate) downloads: Vec<(u64, u64, Download)>,
}

/// The open prompts and running downloads, under the session's ids. A
/// helper counts its own ids from 1, so they name nothing past its death:
/// Lisp is given the session's, which never repeat, and a helper's end
/// ([`Asks::end`]) forgets all of its, so that no answer reaches another
/// helper's question.
#[derive(Default)]
pub(crate) struct Asks {
    last: u64,
    prompts: HashMap<u64, Asked>,
    their_prompts: HashMap<u64, u64>,
    running: HashMap<u64, Running>,
    their_downloads: HashMap<u32, u64>,
}

impl Asks {
    fn fresh(&mut self) -> u64 {
        self.last += 1;
        self.last
    }

    /// The session's id for the helper's download THEIRS of PAGE, made
    /// the first time.
    fn download_id(&mut self, page: u64, theirs: u32) -> u64 {
        if let Some(&id) = self.their_downloads.get(&theirs) { return id }
        let id = self.fresh();
        self.their_downloads.insert(theirs, id);
        self.running.insert(id, Running { page, theirs, latest: None });
        id
    }

    /// PAGE asks ASK as the helper's prompt THEIRS: what it stalls, and
    /// the `prompt` event's fields under the session's id.
    pub(crate) fn ask(&mut self, page: u64, theirs: u64, ask: &Ask) -> (Stall, Fields) {
        let (id, stall) = (self.fresh(), Stall::of(ask));
        self.prompts.insert(id, Asked { page, stall, theirs });
        self.their_prompts.insert(theirs, id);
        let mut fields = ask_fields(id, ask);
        if let Ask::Download { download, .. } = ask {
            fields.push((":download", int(self.download_id(page, *download))));
        }
        (stall, fields)
    }

    /// The helper dropped its prompt THEIRS: the session's id for it, if
    /// still open.
    pub(crate) fn gone(&mut self, theirs: u64) -> Option<u64> {
        let id = self.their_prompts.remove(&theirs)?;
        self.prompts.remove(&id).map(|_| id)
    }

    /// Lisp answered prompt ID: the helper's id for it.
    pub(crate) fn answered(&mut self, id: u64) -> Result<u64, String> {
        let asked = self.prompts.remove(&id).ok_or_else(|| format!("No browser prompt {id} is waiting"))?;
        self.their_prompts.remove(&asked.theirs);
        Ok(asked.theirs)
    }

    /// The most PAGE's open prompts stall.
    pub(crate) fn stall(&self, page: u64) -> Stall {
        self.prompts.values().filter(|asked| asked.page == page).map(|asked| asked.stall).max().unwrap_or(Stall::Nothing)
    }

    /// DOWNLOAD of PAGE changed: its session id. An ended one is forgotten.
    pub(crate) fn download(&mut self, page: u64, download: &Download) -> u64 {
        let id = self.download_id(page, download.id);
        if download.status.ended() {
            self.running.remove(&id);
            self.their_downloads.remove(&download.id);
        } else if let Some(running) = self.running.get_mut(&id) {
            running.latest = Some(download.clone());
        }
        id
    }

    /// The helper's id for the session's download ID, while it runs.
    pub(crate) fn their_download(&self, id: u64) -> Result<u32, String> {
        self.running.get(&id).map(|running| running.theirs).ok_or_else(|| format!("No browser download {id} is running"))
    }

    /// The helper ended: the prompts open and the downloads that had
    /// begun, interrupted, in id order; all forgotten.
    pub(crate) fn end(&mut self) -> Ended {
        self.their_prompts.clear();
        self.their_downloads.clear();
        let mut prompts: Vec<(u64, u64)> = self.prompts.drain().map(|(id, asked)| (asked.page, id)).collect();
        prompts.sort_unstable_by_key(|&(_, id)| id);
        let mut downloads: Vec<(u64, u64, Download)> = self.running.drain().map(|(id, running)| {
            let download = running.latest.unwrap_or(Download {
                id: running.theirs, status: DownloadStatus::Interrupted, url: String::new(), path: String::new(), received: 0, total: -1, speed: 0,
            });
            (running.page, id, Download { status: DownloadStatus::Interrupted, speed: 0, ..download })
        }).collect();
        downloads.sort_unstable_by_key(|&(_, id, _)| id);
        Ended { prompts, downloads }
    }
}

/// N as a field: the session's ids stay far below `i64::MAX`.
fn int(n: u64) -> BrowserField { Int(i64::try_from(n).unwrap_or(i64::MAX)) }

/// The `:type` of ASK.
fn kind(ask: &Ask) -> &'static str {
    match ask {
        Ask::Script { dialog: Dialog::Alert, .. } => "alert",
        Ask::Script { dialog: Dialog::Confirm, .. } => "confirm",
        Ask::Script { dialog: Dialog::Prompt, .. } => "prompt",
        Ask::Unload { .. } => "before-unload",
        Ask::File { .. } => "file",
        Ask::Permission { .. } => "permission",
        Ask::Auth { .. } => "auth",
        Ask::Download { .. } => "download",
    }
}

fn file_mode(mode: FileMode) -> &'static str {
    match mode {
        FileMode::Open => "open",
        FileMode::OpenMultiple => "open-multiple",
        FileMode::Folder => "folder",
        FileMode::Save => "save",
    }
}

/// The fields of ASK beside its prompt id and type.
fn ask_detail(ask: &Ask) -> Fields {
    let text = |value: &String| Text(value.clone());
    match ask {
        Ask::Script { origin, message, default, .. } => vec![(":origin", text(origin)), (":message", text(message)), (":default", text(default))],
        Ask::Unload { message, reload } => vec![(":message", text(message)), (":reload", Flag(*reload))],
        Ask::File { mode, title, default, accept } => {
            vec![(":mode", Symbol(file_mode(*mode))), (":title", text(title)), (":default", text(default)), (":accept", Texts(accept.clone()))]
        }
        Ask::Permission { origin, permissions } => vec![(":origin", text(origin)), (":permissions", Texts(permissions.clone()))],
        Ask::Auth { origin, host, port, realm, scheme, proxy } => vec![
            (":origin", text(origin)), (":host", text(host)), (":port", Int(i64::from(*port))), (":realm", text(realm)),
            (":scheme", text(scheme)), (":proxy", Flag(*proxy)),
        ],
        Ask::Download { url, name, mime, total, .. } => {
            vec![(":url", text(url)), (":name", text(name)), (":mime", text(mime)), (":total", Int(*total))]
        }
    }
}

/// A `prompt` event's fields: PROMPT, ASK's type and its detail; a
/// download's id is the caller's to add.
fn ask_fields(prompt: u64, ask: &Ask) -> Fields {
    [(":prompt", int(prompt)), (":type", Symbol(kind(ask)))].into_iter().chain(ask_detail(ask)).collect()
}

/// The fields of a `prompt-gone` event: PROMPT alone.
pub(crate) fn gone_fields(prompt: u64) -> Fields { vec![(":prompt", int(prompt))] }

fn status(status: DownloadStatus) -> &'static str {
    match status {
        DownloadStatus::Progress => "progress",
        DownloadStatus::Paused => "paused",
        DownloadStatus::Complete => "complete",
        DownloadStatus::Canceled => "canceled",
        DownloadStatus::Interrupted => "interrupted",
    }
}

/// A `download` event's fields, ID the session's id for DOWNLOAD.
pub(crate) fn download_fields(id: u64, download: &Download) -> Fields {
    vec![
        (":download", int(id)), (":status", Symbol(status(download.status))), (":url", Text(download.url.clone())),
        (":path", Text(download.path.clone())), (":received", Int(download.received)), (":total", Int(download.total)),
        (":speed", Int(download.speed)),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_prompt_leads_with_its_id_and_type() {
        let ask = Ask::Script { dialog: Dialog::Confirm, origin: "file://".into(), message: "Sure?".into(), default: String::new() };
        let fields = ask_fields(7, &ask);
        assert_eq!(fields[..2], [(":prompt", Int(7)), (":type", Symbol("confirm"))]);
        assert!(fields.contains(&(":message", Text("Sure?".into()))));
    }

    #[test]
    fn a_download_says_its_status() {
        let download = Download { id: 3, url: "u".into(), path: "/p".into(), received: 1, total: 2, speed: 0, status: DownloadStatus::Complete };
        assert!(download_fields(9, &download).contains(&(":status", Symbol("complete"))));
    }
}
