//! A page's downloads. Where one goes is a prompt (`prompts.rs`): the
//! session answers with the path, policy being its own. Each change of a
//! download is pushed; the session cancels, pauses or resumes one through
//! the callback its last update brought. CEF says nothing of a download
//! once its page closed: the close cancels the page's downloads, each
//! pushed as canceled.

use std::collections::HashMap;

// cef-rs's wrap macros name its traits and types unqualified.
use cef::*;
use romacs_browser_proto::{Ask, Download, DownloadAction, DownloadStatus, Push, prompt::bounded};

use crate::prompts::{self, Callback};
use crate::state;

/// One download under way.
struct Under {
    /// The page it came from.
    page: u64,
    /// What controls it, from its last update; none before the first.
    control: Option<DownloadItemCallback>,
    /// The session refused it, or asked to cancel it before an update
    /// brought a control.
    cancel: bool,
    /// Its last pushed change; none before its first update.
    last: Option<Download>,
}

/// The downloads under way, by CEF's id.
#[derive(Default)]
pub struct Downloads(HashMap<u32, Under>);

/// The download handler of the page the session calls PAGE.
pub fn handler(page: u64) -> DownloadHandler { PageDownloads::new(page) }

/// Do ACTION to download ID: through its control, else (a cancel) at its
/// first update.
pub fn act(id: u32, action: DownloadAction) {
    let control = state::with(|helper| {
        let under = helper.downloads.0.get_mut(&id)?;
        under.cancel |= action == DownloadAction::Cancel && under.control.is_none();
        under.control.clone()
    })
    .flatten();
    if let Some(control) = control {
        match action {
            DownloadAction::Cancel => control.cancel(),
            DownloadAction::Pause => control.pause(),
            DownloadAction::Resume => control.resume(),
        }
    }
}

fn text(value: &CefStringUserfree) -> String { CefString::from(value).to_string() }

fn status(item: &DownloadItem) -> DownloadStatus {
    if item.is_complete() != 0 {
        DownloadStatus::Complete
    } else if item.is_canceled() != 0 {
        DownloadStatus::Canceled
    } else if item.is_interrupted() != 0 {
        DownloadStatus::Interrupted
    } else if item.is_paused() != 0 {
        DownloadStatus::Paused
    } else {
        DownloadStatus::Progress
    }
}

/// ITEM as the session reads it.
fn download(item: &DownloadItem) -> Download {
    Download {
        id: item.id(), url: bounded(&text(&item.url())), path: text(&item.full_path()), received: item.received_bytes(),
        total: item.total_bytes(), speed: item.current_speed(), status: status(item),
    }
}

/// Cancel PAGE's downloads, which left the state with their page:
/// CONTROLS, the controls they held.
pub fn cancel_all(controls: Vec<DownloadItemCallback>) {
    for control in controls {
        control.cancel();
    }
}

impl state::Helper {
    /// Download ID of PAGE is asked about: it is PAGE's from now on.
    fn download_asked(&mut self, page: u64, id: u32) {
        self.downloads.0.entry(id).or_insert(Under { page, control: None, cancel: false, last: None });
    }

    /// PAGE closed: its downloads leave, each said canceled; the controls
    /// they held, for the caller to cancel them outside the borrow.
    pub fn close_downloads(&mut self, page: u64) -> Vec<DownloadItemCallback> {
        let ids: Vec<u32> = self.downloads.0.iter().filter(|(_, under)| under.page == page).map(|(id, _)| *id).collect();
        let mut controls = Vec::new();
        for id in ids {
            let Some(under) = self.downloads.0.remove(&id) else { continue };
            if let Some(download) = under.last {
                self.push(&Push::Download { page, download: Download { status: DownloadStatus::Canceled, speed: 0, ..download } });
            }
            controls.extend(under.control);
        }
        controls
    }

    /// DOWNLOAD of PAGE changed, CONTROL controlling it: push it, and keep
    /// the control while it runs. The control it replaces, for the caller
    /// to release, and whether to cancel the download now.
    fn download_updated(&mut self, page: u64, download: Download, control: Option<DownloadItemCallback>) -> (Option<DownloadItemCallback>, bool) {
        let (id, ended) = (download.id, download.status.ended());
        self.push(&Push::Download { page, download: download.clone() });
        if ended {
            return (self.downloads.0.remove(&id).and_then(|under| under.control).or(control), false);
        }
        let under = self.downloads.0.entry(id).or_insert(Under { page, control: None, cancel: false, last: None });
        under.last = Some(download);
        (std::mem::replace(&mut under.control, control), std::mem::take(&mut under.cancel))
    }
}

wrap_download_handler! {
    struct PageDownloads { page: u64 }
    impl DownloadHandler {
        /// Every download may start: where it goes is asked next.
        fn can_download(&self, _browser: Option<&mut Browser>, _url: Option<&CefString>,
                        _request_method: Option<&CefString>) -> ::std::os::raw::c_int {
            1
        }
        fn on_before_download(&self, _browser: Option<&mut Browser>, download_item: Option<&mut DownloadItem>,
                              suggested_name: Option<&CefString>, callback: Option<&mut BeforeDownloadCallback>) -> ::std::os::raw::c_int {
            let (Some(item), Some(callback)) = (download_item, callback) else { return 0 };
            let name = suggested_name.map(ToString::to_string).unwrap_or_default();
            let ask = Ask::Download { download: item.id(), url: bounded(&text(&item.url())), name: bounded(&name),
                                      mime: text(&item.mime_type()), total: item.total_bytes() };
            state::with(|helper| helper.download_asked(self.page, item.id()));
            prompts::ask(self.page, Callback::Download { callback: callback.clone(), download: item.id() }, ask);
            1
        }
        fn on_download_updated(&self, _browser: Option<&mut Browser>, download_item: Option<&mut DownloadItem>,
                               callback: Option<&mut DownloadItemCallback>) {
            let Some(item) = download_item.filter(|item| item.is_valid() != 0) else { return };
            let (download, control) = (download(item), callback.map(|callback| callback.clone()));
            let kept = control.clone();
            let (released, cancel) = state::with(|helper| helper.download_updated(self.page, download, kept)).unwrap_or((None, false));
            drop(released);
            if let (true, Some(control)) = (cancel, control) {
                control.cancel();
            }
        }
    }
}
