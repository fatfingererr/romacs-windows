//! What a page asks the session and waits on: a script's dialog, a file
//! chooser, a permission, HTTP credentials, or where to save a download.
//! The helper holds the browser's callback under a prompt id, pushes a
//! [`crate::Push::Prompt`], and resolves the callback with the session's
//! [`crate::Request::PromptReply`]; a prompt the page no longer waits on
//! (it closed, moved on, crashed) is a [`crate::Push::PromptGone`].
//!
//! A reply is one shape for every kind: OK and VALUES. A script's prompt
//! takes its text as the first value, a file chooser the paths chosen, a
//! permission only OK, credentials the user and the password, a download
//! the path to save it at. Not OK cancels, denies or refuses.
//!
//! A download's progress is a [`Download`], pushed as it changes.

use romacs_record::{Error, Reader, Writer};

/// The longest text a prompt carries, in bytes: a page's message is cut
/// there, so a prompt always fits its record.
pub const MAX_TEXT: usize = 64 << 10;

/// A script's dialog.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dialog {
    Alert,
    Confirm,
    Prompt,
}

/// What a file chooser picks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileMode {
    /// One existing file.
    Open,
    /// Existing files, one or more.
    OpenMultiple,
    /// An existing directory.
    Folder,
    /// A file to write, which may not exist.
    Save,
}

/// What a page asks, waiting for the answer.
#[derive(Clone, Debug, PartialEq)]
pub enum Ask {
    /// A script's `alert`, `confirm` or `prompt` from ORIGIN saying
    /// MESSAGE; DEFAULT is a prompt's initial text.
    Script { dialog: Dialog, origin: String, message: String, default: String },
    /// Leave the page (or reload it, RELOAD) and lose what it holds?
    Unload { message: String, reload: bool },
    /// Choose files as MODE says, under TITLE, starting at DEFAULT; ACCEPT
    /// are the page's filters (`.png`, `image/*`), empty for any file.
    File { mode: FileMode, title: String, default: String, accept: Vec<String> },
    /// ORIGIN asks for PERMISSIONS, by name (`camera`, `microphone`,
    /// `geolocation`, ...), all at once.
    Permission { origin: String, permissions: Vec<String> },
    /// HTTP credentials for REALM at HOST:PORT, by SCHEME (`basic`,
    /// `digest`); PROXY when the host is a proxy.
    Auth { origin: String, host: String, port: u16, realm: String, scheme: String, proxy: bool },
    /// Where to save download DOWNLOAD of URL: its suggested NAME, its
    /// MIME type and its size TOTAL in bytes (-1 when unknown).
    Download { download: u32, url: String, name: String, mime: String, total: i64 },
}

/// TEXT cut to [`MAX_TEXT`] bytes, at a character boundary.
#[must_use]
pub fn bounded(text: &str) -> String {
    let mut end = text.len().min(MAX_TEXT);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text[..end].to_owned()
}

fn write_list(w: Writer, items: &[String]) -> Writer {
    let count = u16::try_from(items.len()).unwrap_or(u16::MAX);
    items.iter().take(usize::from(count)).fold(w.u16(count), |w, item| w.str(item))
}

fn read_list(r: &mut Reader<'_>) -> Result<Vec<String>, Error> {
    let count = r.u16()?;
    (0..count).map(|_| Ok(r.str()?.to_owned())).collect()
}

impl Dialog {
    fn code(self) -> u8 { self as u8 }
    fn of(code: u8) -> Result<Self, Error> {
        [Dialog::Alert, Dialog::Confirm, Dialog::Prompt].into_iter().find(|d| d.code() == code).ok_or(Error::Truncated)
    }
}

impl FileMode {
    fn code(self) -> u8 { self as u8 }
    fn of(code: u8) -> Result<Self, Error> {
        [FileMode::Open, FileMode::OpenMultiple, FileMode::Folder, FileMode::Save].into_iter().find(|m| m.code() == code).ok_or(Error::Truncated)
    }
}

impl Ask {
    pub(crate) fn write(&self, w: Writer) -> Writer {
        match self {
            Ask::Script { dialog, origin, message, default } => w.u8(0).u8(dialog.code()).str(origin).str(message).str(default),
            Ask::Unload { message, reload } => w.u8(1).str(message).u8(u8::from(*reload)),
            Ask::File { mode, title, default, accept } => write_list(w.u8(2).u8(mode.code()).str(title).str(default), accept),
            Ask::Permission { origin, permissions } => write_list(w.u8(3).str(origin), permissions),
            Ask::Auth { origin, host, port, realm, scheme, proxy } => {
                w.u8(4).str(origin).str(host).u16(*port).str(realm).str(scheme).u8(u8::from(*proxy))
            }
            Ask::Download { download, url, name, mime, total } => w.u8(5).u32(*download).str(url).str(name).str(mime).i64(*total),
        }
    }

    pub(crate) fn read(r: &mut Reader<'_>) -> Result<Self, Error> {
        Ok(match r.u8()? {
            0 => Ask::Script { dialog: Dialog::of(r.u8()?)?, origin: r.str()?.to_owned(), message: r.str()?.to_owned(), default: r.str()?.to_owned() },
            1 => Ask::Unload { message: r.str()?.to_owned(), reload: r.u8()? != 0 },
            2 => Ask::File { mode: FileMode::of(r.u8()?)?, title: r.str()?.to_owned(), default: r.str()?.to_owned(), accept: read_list(r)? },
            3 => Ask::Permission { origin: r.str()?.to_owned(), permissions: read_list(r)? },
            4 => Ask::Auth {
                origin: r.str()?.to_owned(), host: r.str()?.to_owned(), port: r.u16()?,
                realm: r.str()?.to_owned(), scheme: r.str()?.to_owned(), proxy: r.u8()? != 0,
            },
            5 => Ask::Download { download: r.u32()?, url: r.str()?.to_owned(), name: r.str()?.to_owned(), mime: r.str()?.to_owned(), total: r.i64()? },
            _ => return Err(Error::Truncated),
        })
    }
}

/// Where a download stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DownloadStatus {
    Progress,
    Paused,
    Complete,
    Canceled,
    Interrupted,
}

impl DownloadStatus {
    /// Whether the download has ended: nothing more will change.
    #[must_use]
    pub fn ended(self) -> bool { matches!(self, DownloadStatus::Complete | DownloadStatus::Canceled | DownloadStatus::Interrupted) }
    fn code(self) -> u8 { self as u8 }
    fn of(code: u8) -> Result<Self, Error> {
        use DownloadStatus::{Canceled, Complete, Interrupted, Paused, Progress};
        [Progress, Paused, Complete, Canceled, Interrupted].into_iter().find(|s| s.code() == code).ok_or(Error::Truncated)
    }
}

/// A download as it stands: ID, from URL into PATH (empty until chosen),
/// RECEIVED of TOTAL bytes (-1 when unknown) at SPEED bytes a second.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Download {
    pub id: u32,
    pub url: String,
    pub path: String,
    pub received: i64,
    pub total: i64,
    pub speed: i64,
    pub status: DownloadStatus,
}

impl Download {
    pub(crate) fn write(&self, w: Writer) -> Writer {
        w.u32(self.id).str(&self.url).str(&self.path).i64(self.received).i64(self.total).i64(self.speed).u8(self.status.code())
    }

    pub(crate) fn read(r: &mut Reader<'_>) -> Result<Self, Error> {
        Ok(Self {
            id: r.u32()?, url: r.str()?.to_owned(), path: r.str()?.to_owned(), received: r.i64()?, total: r.i64()?,
            speed: r.i64()?, status: DownloadStatus::of(r.u8()?)?,
        })
    }
}

/// What a session does to a running download.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DownloadAction {
    Cancel,
    Pause,
    Resume,
}

impl DownloadAction {
    pub(crate) fn code(self) -> u8 { self as u8 }
    pub(crate) fn of(code: u8) -> Result<Self, Error> {
        [DownloadAction::Cancel, DownloadAction::Pause, DownloadAction::Resume].into_iter().find(|a| a.code() == code).ok_or(Error::Truncated)
    }
}

pub(crate) fn write_values(w: Writer, values: &[String]) -> Writer { write_list(w, values) }

pub(crate) fn read_values(r: &mut Reader<'_>) -> Result<Vec<String>, Error> { read_list(r) }
