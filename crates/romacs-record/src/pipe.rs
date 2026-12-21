//! A local endpoint on Windows: a named pipe, found through a small file.
//!
//! A Unix socket's file is both where one looks and the address, and the
//! address holds 107 bytes. Here the two are apart. Where one looks is FILE,
//! a file in a private directory, its path as long as any file's; its one
//! line is the address, a name the server drew at random, of one length
//! whatever the path. What both programs must agree on is here: the name,
//! the file, who may connect, and what a client asks of a server before it
//! says a word.
//!
//! - A server owns its pipe before it writes FILE ([`Server::publish`]), and
//!   makes each next instance before it gives the last one away
//!   ([`Server::instance`]), so its name is never free while it lives.
//! - The pipe is the user's alone, for programs of the server's integrity
//!   level or above, on this machine. No child inherits an end.
//! - A client ([`connect`]) goes on only with a pipe the same user owns and
//!   that says its own level or above: a program of lower integrity can take
//!   an ended server's name, and Windows labels its pipe so.
//!
//! How bytes are carried is the caller's: each has its own way to wait.
//! Errors a socket has too carry Winsock's numbers for them, so they read
//! the same to whoever took a socket's before.
use std::fs::{File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::path::{Component, Path, Prefix};
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::{
    ERROR_ACCESS_DENIED, ERROR_FILE_NOT_FOUND, ERROR_INSUFFICIENT_BUFFER, ERROR_IO_PENDING, ERROR_NO_DATA, ERROR_PIPE_BUSY, ERROR_PIPE_CONNECTED, HANDLE,
    INVALID_HANDLE_VALUE,
};
use windows_sys::Win32::Security::{
    GetKernelObjectSecurity, GetTokenInformation, LABEL_SECURITY_INFORMATION, OWNER_SECURITY_INFORMATION, SECURITY_ATTRIBUTES, TOKEN_INFORMATION_CLASS,
    TokenIntegrityLevel, TokenUser,
};
use windows_sys::Win32::Storage::FileSystem::{
    FILE_ALL_ACCESS, FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_FIRST_PIPE_INSTANCE, FILE_FLAG_OPEN_REPARSE_POINT, FILE_FLAG_OVERLAPPED, PIPE_ACCESS_DUPLEX,
    SECURITY_ANONYMOUS,
};
use windows_sys::Win32::System::IO::OVERLAPPED;
use windows_sys::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, PIPE_READMODE_BYTE, PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_UNLIMITED_INSTANCES, PIPE_WAIT, WaitNamedPipeW,
};

/// Winsock's numbers for what a pipe says too: nobody is there; somebody is,
/// and has no room now; something is there already.
pub const REFUSED: i32 = 10061;
pub const BUSY: i32 = 10035;
pub const IN_USE: i32 = 10048;

/// The bytes a pipe holds unread, each way: about what a Unix socket does.
const BUFFER: u32 = 256 * 1024;
/// How many names are drawn before a server gives up.
const DRAWS: usize = 8;

/// What every name begins with, and how many hexadecimal digits follow.
const PREFIX: &str = "romacs-agent-";
const DIGITS: usize = 32;

/// A pipe's name, without `\\.\pipe\`: of one length, and no path.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Name(String);

impl Name {
    /// 128 bits of std's randomly keyed hasher. No secret: any program can
    /// list the pipes there are.
    fn draw() -> Self {
        use std::hash::{BuildHasher, Hasher};
        let half = || std::collections::hash_map::RandomState::new().build_hasher().finish();
        Self(format!("{PREFIX}{:016x}{:016x}", half(), half()))
    }

    /// The name LINE, a file's whole text, says; None for anything else.
    fn of_line(line: &str) -> Option<Self> {
        let name = line.strip_suffix('\n')?;
        let digits = name.strip_prefix(PREFIX)?;
        let hexadecimal = digits.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
        (digits.len() == DIGITS && hexadecimal).then(|| Self(name.to_owned()))
    }

    /// Where the pipe is: on this machine, always.
    fn place(&self) -> String {
        format!(r"\\.\pipe\{}", self.0)
    }

    fn wide(&self) -> Vec<u16> {
        self.place().encode_utf16().chain([0]).collect()
    }
}

/// Whether ERROR is Windows's CODE.
fn is(error: &io::Error, code: u32) -> bool {
    error.raw_os_error() == Some(code.cast_signed())
}

fn denied(why: &str) -> io::Error {
    io::Error::new(io::ErrorKind::PermissionDenied, why)
}

// Who.

/// A security identifier's bytes: its revision, how many parts it has, its
/// authority, and the parts.
fn sid(bytes: &[u8]) -> Option<&[u8]> {
    let parts = usize::from(*bytes.get(1)?);
    bytes.get(..8 + 4 * parts).filter(|sid| sid[0] == 1)
}

/// The level an integrity label's identifier (`S-1-16-LEVEL`) says.
fn level(sid: &[u8]) -> Option<u32> {
    (sid.len() == 12 && sid[2..8] == [0, 0, 0, 0, 0, 16]).then(|| u32::from_le_bytes([sid[8], sid[9], sid[10], sid[11]]))
}

/// Who this program acts as: the user's identifier, and its integrity level.
struct Me {
    user: Vec<u8>,
    level: u32,
}

impl Me {
    fn now() -> io::Result<Self> {
        let damaged = || io::Error::other("Windows said no user for this program");
        let user = token_sid(TokenUser)?.ok_or_else(damaged)?;
        let label = token_sid(TokenIntegrityLevel)?.ok_or_else(damaged)?;
        Ok(Self { user, level: level(&label).ok_or_else(damaged)? })
    }
}

/// The identifier of CLASS, the user's or the label's, in this thread's
/// token: each answer begins with the address of its one identifier.
fn token_sid(class: TOKEN_INFORMATION_CLASS) -> io::Result<Option<Vec<u8>>> {
    // `GetCurrentThreadEffectiveToken`, an inline function of Windows's headers: a name for the token, never closed.
    let token: HANDLE = std::ptr::without_provenance_mut((-6_isize).cast_unsigned());
    let mut room = [0_u64; 16];
    let mut length = 0;
    // UNSAFE(std has no tokens: GetTokenInformation is a system call)
    // SAFETY: the pseudo handle above; ROOM is a live local, aligned as a pointer and of the size given, which the call fills.
    if unsafe { GetTokenInformation(token, class, room.as_mut_ptr().cast(), 128, &raw mut length) } == 0 { return Err(io::Error::last_os_error()); }
    let place = usize::try_from(room[0]).ok().and_then(|at| at.checked_sub(room.as_ptr().addr()));
    let bytes: Vec<u8> = room.iter().flat_map(|word| word.to_ne_bytes()).collect();
    Ok(place.and_then(|place| sid(bytes.get(place..)?)).map(<[u8]>::to_vec))
}

// Who may.

/// `SE_DACL_PRESENT`, `SE_DACL_PROTECTED`, `SE_SELF_RELATIVE`; and, with a label, `SE_SACL_PRESENT`.
const CONTROL: u16 = 0x0004 | 0x1000 | 0x8000;
const LABELLED: u16 = 0x0010;
/// An entry that lets its identifier in, and one that labels.
const ALLOWED: u8 = 0x00;
const LABEL: u8 = 0x11;
/// What a label keeps from lower levels: writing (`NO_WRITE_UP`) and reading (`NO_READ_UP`).
const NO_WRITE_NO_READ: u32 = 0x1 | 0x2;

/// An access list of one entry: KIND, MASK, SID.
fn list(kind: u8, mask: u32, sid: &[u8]) -> Vec<u8> {
    let entry = 8 + sid.len();
    let mut list = vec![2, 0];
    for half in [8 + entry, 1, 0] { list.extend(u16::try_from(half).unwrap_or(0).to_le_bytes()); }
    list.extend([kind, 0]);
    list.extend(u16::try_from(entry).unwrap_or(0).to_le_bytes());
    list.extend(mask.to_le_bytes());
    list.extend(sid);
    list
}

/// Security rules as Windows keeps them in one piece (a self-relative
/// descriptor), in words as it asks their place to be aligned.
struct Rules(Vec<u32>);

impl Rules {
    /// `O:USER D:P(A;;FA;;;USER) S:(ML;;NWNR;;;LEVEL)`: owned by the user by
    /// name (an elevated program's default owner would be a group), the
    /// user's alone, and a lower level may neither write nor read. With no
    /// LEVEL, no label.
    fn of(user: &[u8], level: Option<u32>) -> Self {
        let mut label = vec![1, 1, 0, 0, 0, 0, 0, 16];
        label.extend(level.unwrap_or(0).to_le_bytes());
        let sacl = if level.is_some() { list(LABEL, NO_WRITE_NO_READ, &label) } else { Vec::new() };
        let dacl = list(ALLOWED, FILE_ALL_ACCESS, user);
        let place = |before: usize| u32::try_from(20 + before).unwrap_or(0);
        let (owner, labels, access) = (place(0), if sacl.is_empty() { 0 } else { place(user.len()) }, place(user.len() + sacl.len()));
        let mut bytes = vec![1, 0];
        bytes.extend((CONTROL | if level.is_some() { LABELLED } else { 0 }).to_le_bytes());
        for place in [owner, 0, labels, access] { bytes.extend(place.to_le_bytes()); }
        for part in [user, &sacl, &dacl] { bytes.extend(part); }
        Self(bytes.chunks_exact(4).map(|word| u32::from_ne_bytes([word[0], word[1], word[2], word[3]])).collect())
    }

    /// The owner and the integrity level an open pipe's end says it has:
    /// None for a level it does not say.
    fn read(end: &impl AsRawHandle) -> io::Result<(Vec<u8>, Option<u32>)> {
        let what = OWNER_SECURITY_INFORMATION | LABEL_SECURITY_INFORMATION;
        let (mut words, mut needed) = (vec![0_u32; 64], 0);
        loop {
            let size = u32::try_from(4 * words.len()).unwrap_or(u32::MAX);
            // UNSAFE(std has no owner or label: GetKernelObjectSecurity is a system call)
            // SAFETY: END keeps its handle open; WORDS is a live buffer, aligned for a descriptor and of the size given.
            if unsafe { GetKernelObjectSecurity(end.as_raw_handle(), what, words.as_mut_ptr().cast(), size, &raw mut needed) } != 0 { break; }
            let error = io::Error::last_os_error();
            if !is(&error, ERROR_INSUFFICIENT_BUFFER) || needed <= size { return Err(error); }
            words.resize(needed.div_ceil(4) as usize, 0);
        }
        let bytes: Vec<u8> = words.iter().flat_map(|word| word.to_ne_bytes()).collect();
        Self::said(&bytes).ok_or_else(|| denied("the pipe does not say who owns it"))
    }

    /// The owner and the level in a self-relative descriptor's BYTES.
    fn said(bytes: &[u8]) -> Option<(Vec<u8>, Option<u32>)> {
        let word = |at: usize| Some(u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?) as usize);
        let owner = sid(bytes.get(word(4)?..)?)?.to_vec();
        let label = || {
            let at = word(12).filter(|&at| at != 0)?;
            let list = bytes.get(at..)?;
            let entry = list.get(8..)?;
            // One entry, a label of this object itself: no flags (an inherit-only one would be its children's).
            let one = u16::from_le_bytes([*list.get(4)?, *list.get(5)?]) == 1 && *entry.first()? == LABEL && *entry.get(1)? == 0;
            one.then(|| level(sid(entry.get(8..)?)?)).flatten()
        };
        Some((owner, label()))
    }
}

/// END, a client's, is a pipe ME made, at ME's level or above; else refused,
/// in words.
fn trusted(end: &impl AsRawHandle, me: &Me) -> io::Result<()> {
    let (owner, level) = Rules::read(end)?;
    if owner != me.user { return Err(denied("the pipe is another user's")); }
    match level {
        Some(level) if level >= me.level => Ok(()),
        Some(_) => Err(denied("the pipe's program has fewer rights than this one")),
        None => Err(denied("the pipe does not say its program's rights")),
    }
}

// The file.

/// Whether FILE is a name on a drive: a device's (`\\.\pipe\...`) opens what
/// it names, and a share's may name another machine's pipe.
fn on_a_drive(file: &Path) -> bool {
    matches!(file.components().next(), Some(Component::Prefix(prefix)) if matches!(prefix.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_))) && file.is_absolute()
}

/// The name FILE says, or None while it says nothing yet: a server that has
/// made it and not written it, or one that ended between the two. FILE is a
/// plain file, read as itself, no link followed.
fn named(file: &Path) -> io::Result<Option<Name>> {
    let refused = |why: &str| io::Error::new(io::ErrorKind::InvalidData, format!("{}: {why}", file.display()));
    if !on_a_drive(file) { return Err(refused("an endpoint's file is on a drive")); }
    let opened = OpenOptions::new().read(true).custom_flags(FILE_FLAG_OPEN_REPARSE_POINT).open(file)?;
    let meta = opened.metadata()?;
    if !meta.is_file() || meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 { return Err(refused("an endpoint's file is a plain file")); }
    let mut text = String::new();
    opened.take(64).read_to_string(&mut text).map_err(|_| refused("is no endpoint's file"))?;
    if text.is_empty() { return Ok(None); }
    Name::of_line(&text).map(Some).ok_or_else(|| refused("is no endpoint's file"))
}

/// Whether FILE, not followed, is an endpoint's, its server there or gone:
/// what may be removed once that server is known to have ended.
#[must_use]
pub fn is_endpoint(file: &Path) -> bool {
    named(file).is_ok()
}

// The server.

/// A pipe's server: its name, and the rules each instance is made with. It
/// holds no instance: the caller does, one at least for as long as it serves.
pub struct Server {
    name: Name,
    rules: Rules,
}

impl Server {
    /// A server of a fresh name, and its first instance, which waits for a
    /// client from now on. A name that is taken is never joined: another is
    /// drawn.
    ///
    /// # Errors
    /// Windows's; every name drawn was taken.
    pub fn new() -> io::Result<(Self, OwnedHandle)> {
        let me = Me::now()?;
        for _ in 0..DRAWS {
            let server = Self { name: Name::draw(), rules: Rules::of(&me.user, Some(me.level)) };
            match server.make(FILE_FLAG_FIRST_PIPE_INSTANCE) {
                Err(error) if is(&error, ERROR_ACCESS_DENIED) => {}
                made => return made.map(|first| (server, first)),
            }
        }
        Err(io::Error::other("every name drawn for a pipe was taken"))
    }

    /// Another instance, which waits for the next client. Made while the
    /// caller still holds one: the name is then its own.
    ///
    /// # Errors
    /// Windows's: no memory, mostly.
    pub fn instance(&self) -> io::Result<OwnedHandle> {
        self.make(0)
    }

    fn make(&self, first: u32) -> io::Result<OwnedHandle> {
        let attributes = SECURITY_ATTRIBUTES { nLength: SECURITY_ATTRIBUTES_SIZE, lpSecurityDescriptor: self.rules.0.as_ptr().cast_mut().cast(), bInheritHandle: 0 };
        let name = self.name.wide();
        // UNSAFE(std has no named pipe)
        // SAFETY: a NUL-terminated name; ATTRIBUTES and the whole descriptor it points to, aligned and read only, outlive the call.
        let made = unsafe {
            CreateNamedPipeW(name.as_ptr(), PIPE_ACCESS_DUPLEX | FILE_FLAG_OVERLAPPED | first,
                             PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
                             PIPE_UNLIMITED_INSTANCES, BUFFER, BUFFER, 0, &raw const attributes)
        };
        if made == INVALID_HANDLE_VALUE { return Err(io::Error::last_os_error()); }
        // UNSAFE(std owns a handle only from a raw one)
        // SAFETY: the handle CreateNamedPipeW returned, owned from here.
        Ok(unsafe { OwnedHandle::from_raw_handle(made) })
    }

    /// Say in FILE, made now, where this server is. Its directory is there,
    /// and private: FILE takes its rules.
    ///
    /// # Errors
    /// [`IN_USE`] when something is at FILE already, as a socket's bind says;
    /// the file system's.
    pub fn publish(&self, file: &Path) -> io::Result<()> {
        if !on_a_drive(file) { return Err(io::Error::new(io::ErrorKind::InvalidInput, "an endpoint's file is on a drive")); }
        let mut made = OpenOptions::new().write(true).create_new(true).open(file)
            .map_err(|error| if error.kind() == io::ErrorKind::AlreadyExists { io::Error::from_raw_os_error(IN_USE) } else { error })?;
        made.write_all(format!("{}\n", self.name.0).as_bytes()).inspect_err(|_| { let _ = std::fs::remove_file(file); })
    }
}

/// `size_of::<SECURITY_ATTRIBUTES>()`, as its field takes it.
#[expect(clippy::cast_possible_truncation, reason = "24 bytes")]
const SECURITY_ATTRIBUTES_SIZE: u32 = size_of::<SECURITY_ATTRIBUTES>() as u32;

/// Wait at INSTANCE for a client. False: in flight, its completion to come.
/// True: one is here, and no completion comes. One that came, wrote and left
/// before this call is here too: what it wrote is still to be read.
///
/// # Errors
/// Windows's, and no completion comes.
///
/// # Safety
/// OVERLAPPED stays alive and unmoved until the completion came, when one does.
// UNSAFE(std has no named pipe: the caller gives the kernel an operation's place)
// SAFETY: the caller keeps OVERLAPPED alive and unmoved until its completion, as the section above asks.
pub unsafe fn await_client(instance: &OwnedHandle, overlapped: *mut OVERLAPPED) -> io::Result<bool> {
    // UNSAFE(std has no named pipe)
    // SAFETY: an open instance; the caller keeps OVERLAPPED alive until the completion.
    if unsafe { ConnectNamedPipe(instance.as_raw_handle(), overlapped) } != 0 { return Ok(false); }
    let error = io::Error::last_os_error();
    if is(&error, ERROR_IO_PENDING) { Ok(false) } else if is(&error, ERROR_PIPE_CONNECTED) || is(&error, ERROR_NO_DATA) { Ok(true) } else { Err(error) }
}

// The client.

/// A connection to the server FILE names, its end overlapped and inherited by
/// no child. WITHIN is how long it waits while every instance is taken. The
/// server can neither act as this program nor learn who it is, and nothing is
/// sent before it is known to be the user's own.
///
/// # Errors
/// FILE is missing; [`REFUSED`]: its server is gone, or not up yet;
/// [`BUSY`]: it is there and has no room; `PermissionDenied`: it is not for
/// this program, or not this user's; `InvalidData`: FILE is no endpoint's.
pub fn connect(file: &Path, within: Duration) -> io::Result<OwnedHandle> {
    let name = named(file)?.ok_or_else(|| io::Error::from_raw_os_error(REFUSED))?;
    let end = open(&name, within)?;
    trusted(&end, &Me::now()?)?;
    Ok(end.into())
}

fn open(name: &Name, within: Duration) -> io::Result<File> {
    let (place, wide, end) = (name.place(), name.wide(), Instant::now() + within);
    loop {
        let error = match OpenOptions::new().read(true).write(true).share_mode(0)
            .custom_flags(FILE_FLAG_OVERLAPPED).security_qos_flags(SECURITY_ANONYMOUS).open(&place) {
            Ok(opened) => return Ok(opened),
            Err(error) => error,
        };
        if is(&error, ERROR_FILE_NOT_FOUND) { return Err(io::Error::from_raw_os_error(REFUSED)); }
        if !is(&error, ERROR_PIPE_BUSY) { return Err(error); }
        let left = u32::try_from(end.saturating_duration_since(Instant::now()).as_millis()).unwrap_or(u32::MAX - 1);
        if left == 0 { return Err(io::Error::from_raw_os_error(BUSY)); }
        // Whatever it answers, the pipe is asked again: one instance seen free may be taken by then.
        // UNSAFE(std has no named pipe)
        // SAFETY: a NUL-terminated name, read before the call returns.
        unsafe { WaitNamedPipeW(wide.as_ptr(), left) };
    }
}

#[cfg(test)]
#[path = "pipe_tests.rs"]
mod tests;
