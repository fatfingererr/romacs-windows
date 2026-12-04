//! A page's prompts and downloads as Lisp reads them: the helper's typed
//! records (`romacs_browser_proto::prompt`) turned into an event's fields,
//! which the VM passes on as a plist without reading their kinds.

use romacs_browser_proto::{Ask, Dialog, Download, DownloadStatus, FileMode};
use romacs_vm::BrowserField::{self, Flag, Int, Symbol, Text, Texts};

type Fields = Vec<(&'static str, BrowserField)>;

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
        Ask::Download { download, url, name, mime, total } => vec![
            (":download", Int(i64::from(*download))), (":url", text(url)), (":name", text(name)), (":mime", text(mime)), (":total", Int(*total)),
        ],
    }
}

/// A `prompt` event's fields: PROMPT, ASK's type and its detail.
pub(crate) fn ask_fields(prompt: u64, ask: &Ask) -> Fields {
    let id = Int(i64::try_from(prompt).unwrap_or(i64::MAX));
    [(":prompt", id), (":type", Symbol(kind(ask)))].into_iter().chain(ask_detail(ask)).collect()
}

/// The fields of a `prompt` or `prompt-gone` event that names PROMPT alone.
pub(crate) fn gone_fields(prompt: u64) -> Fields { vec![(":prompt", Int(i64::try_from(prompt).unwrap_or(i64::MAX)))] }

fn status(status: DownloadStatus) -> &'static str {
    match status {
        DownloadStatus::Progress => "progress",
        DownloadStatus::Paused => "paused",
        DownloadStatus::Complete => "complete",
        DownloadStatus::Canceled => "canceled",
        DownloadStatus::Interrupted => "interrupted",
    }
}

/// A `download` event's fields.
pub(crate) fn download_fields(download: &Download) -> Fields {
    vec![
        (":download", Int(i64::from(download.id))), (":status", Symbol(status(download.status))), (":url", Text(download.url.clone())),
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
        assert!(download_fields(&download).contains(&(":status", Symbol("complete"))));
    }
}
