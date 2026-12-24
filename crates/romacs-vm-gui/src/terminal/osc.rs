//! Sideband OSC sequences in a PTY byte stream, read without the terminal.
//!
//! [`Scanner`] finds each complete `ESC ] CODE ; ... (BEL | ESC \)` whose CODE
//! Romacs reads, across chunk boundaries, and [`Decoder`] turns its payload
//! into an [`Osc`]. DCS, SOS, PM and APC strings (`ESC P`, `ESC X`, `ESC ^`,
//! `ESC _`) are skipped to their `ESC \`, an escaped ESC (`ESC ESC`) inside
//! them included, so an OSC that tmux passes through for the outer terminal
//! is never read as this one's:
//!
//! - `7;file://HOST/PATH` (also `kitty-shell-cwd://`): the working directory,
//!   PATH percent-decoded; an empty or relative PATH is refused.
//!   On Windows also `9;9;PATH`, as Microsoft has its shells report it, and
//!   there a PATH that names a share or a device is refused.
//! - `133;A`, `133;B`, `133;C`, `133;D[;EXIT]`: a prompt starts, its input
//!   starts, its output starts, the command finished.
//! - `9;4;STATE[;PERCENT]`: a progress bar (0 clear, 1 normal, 2 error,
//!   3 indeterminate, 4 paused); `9;TEXT` a notification, `TITLE: BODY` split.
//! - `99;METADATA;TEXT`: a Kitty notification, `METADATA` being `:`-separated
//!   `i=ID`, `d=0` (more chunks follow), `p=title|body` (other parts are
//!   ignored) and `e=1` (TEXT is base64). At most [`MAX_DRAFTS`] unfinished
//!   notifications of [`MAX_DRAFT_BYTES`] in all are kept, the oldest dropped.
//! - `7501;KEY=VALUE;...`: a program's status, keys `state` (`idle`,
//!   `working`, `blocked`, `done`, `error` or `clear`), `msg`, `progress`
//!   (0 to 100), `app` and `id`.
//! - `7577;KEY=VALUE;...`: how to resume the program, keys `token` (the PTY's
//!   `OSC7577_TOKEN`), `cmd` (a command line), `argv` (one argument, repeated)
//!   and `cwd`; with neither `cmd` nor `argv` it clears the resume command.
//!   One whose fields decode to a control character is dropped whole: the
//!   command is typed at a prompt, where a line break would run it.
//!
//! In 7501 and 7577 fields split at `;` and each VALUE is percent-decoded, so
//! `%3B` writes a semicolon. Text meant for display loses its control
//! characters; tabs and line breaks become spaces.

use base64::Engine;
use romacs_vm::{
    TerminalNotification, TerminalProgramState, TerminalProgramStatus, TerminalProgress, TerminalProgressState,
    TerminalResume,
};

/// The longest payload kept; a longer one is skipped to its terminator.
pub const MAX_PAYLOAD: usize = 16 << 10;

const CODES: [&[u8]; 6] = [b"7", b"9", b"99", b"133", b"7501", b"7577"];
/// `ConEmu`'s `OSC 9;N;...` commands that are not notifications (4 is progress).
const CONEMU: [&str; 9] = ["1", "2", "3", "5", "6", "9", "10", "11", "12"];

/// The most unfinished Kitty notifications kept.
pub const MAX_DRAFTS: usize = 16;
/// The most text unfinished Kitty notifications keep in all.
pub const MAX_DRAFT_BYTES: usize = 32 << 10;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum State {
    #[default]
    Ground,
    Escape,
    Osc,
    OscEscape,
    /// Inside a DCS, SOS, PM or APC string.
    Ignore,
    IgnoreEscape,
}

/// Finds the sideband OSC sequences of a byte stream fed in chunks.
#[derive(Debug, Default)]
pub struct Scanner {
    state: State,
    payload: Vec<u8>,
    /// Whether the open OSC is one to read: undecided (None) before its code.
    keep: Option<bool>,
}

impl Scanner {
    /// Scan BYTES up to the end of the next sideband OSC: the offset just past
    /// its terminator and its payload, or None once BYTES are all read.
    pub fn scan(&mut self, bytes: &[u8]) -> Option<(usize, Vec<u8>)> {
        let mut at = 0;
        while at < bytes.len() {
            let byte = bytes[at];
            at += 1;
            match (self.state, byte) {
                (State::Ground | State::Escape, 0x1b) => self.state = State::Escape,
                (State::Escape, b']') => self.open(),
                (State::Escape, b'P' | b'X' | b'^' | b'_') => self.state = State::Ignore,
                (State::Ignore, 0x1b) => self.state = State::IgnoreEscape,
                (State::Ground | State::Escape, _)
                | (State::Ignore | State::IgnoreEscape, 0x18 | 0x1a)
                | (State::IgnoreEscape, b'\\') => self.state = State::Ground,
                (State::Ignore, _) => {}
                // ESC ESC is an escaped ESC: the string goes on.
                (State::IgnoreEscape, _) => self.state = State::Ignore,
                (State::Osc, 0x07) | (State::OscEscape, b'\\') => {
                    if let Some(payload) = self.close() {
                        return Some((at, payload));
                    }
                }
                (State::Osc, 0x1b) => self.state = State::OscEscape,
                (State::Osc, 0x18 | 0x1a) => self.abandon(),
                (State::Osc, _) => self.push(byte),
                (State::OscEscape, _) => {
                    // An ESC that is not ST ends the string; the byte starts
                    // a new escape sequence.
                    at -= 1;
                    let ended = self.close();
                    self.state = State::Escape;
                    if let Some(payload) = ended {
                        return Some((at, payload));
                    }
                }
            }
        }
        None
    }

    fn open(&mut self) {
        self.state = State::Osc;
        self.payload.clear();
        self.keep = None;
    }

    fn push(&mut self, byte: u8) {
        if self.keep == Some(false) {
            return;
        }
        if self.keep.is_none() && byte == b';' {
            self.keep = Some(CODES.contains(&self.payload.as_slice()));
        } else if self.keep.is_none() && !byte.is_ascii_digit() {
            self.keep = Some(false);
        }
        if self.payload.len() >= MAX_PAYLOAD {
            self.keep = Some(false);
        }
        if self.keep == Some(false) {
            self.payload.clear();
        } else {
            self.payload.push(byte);
        }
    }

    fn close(&mut self) -> Option<Vec<u8>> {
        self.state = State::Ground;
        let keep = self.keep.take().unwrap_or(false);
        let payload = std::mem::take(&mut self.payload);
        keep.then_some(payload)
    }

    fn abandon(&mut self) {
        self.state = State::Ground;
        self.keep = None;
        self.payload.clear();
    }
}

/// A shell's command mark (OSC 133).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mark {
    Prompt,
    Input,
    Output,
    Done(Option<i32>),
}

/// What a sideband OSC says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Osc {
    /// The working directory and its host; None for this machine.
    Cwd { path: String, host: Option<String> },
    Mark(Mark),
    /// A program's status; None clears it.
    Status(Option<TerminalProgramStatus>),
    /// A progress bar; None clears it.
    Progress(Option<TerminalProgress>),
    Notify(TerminalNotification),
    /// A resume command (None clears it), valid only with the PTY's TOKEN.
    Resume { token: String, resume: Option<TerminalResume> },
}

/// A Kitty notification (OSC 99) still taking chunks.
#[derive(Debug, Default)]
struct KittyDraft {
    id: String,
    title: Vec<u8>,
    body: Vec<u8>,
}

impl KittyDraft {
    fn bytes(&self) -> usize {
        self.id.len() + self.title.len() + self.body.len()
    }
}

/// Decodes payloads, holding the Kitty notification chunks between them.
#[derive(Debug, Default)]
pub struct Decoder {
    drafts: std::collections::VecDeque<KittyDraft>,
}

impl Decoder {
    /// What PAYLOAD, a complete OSC's text, says, if Romacs reads it.
    pub fn decode(&mut self, payload: &[u8]) -> Option<Osc> {
        let text = std::str::from_utf8(payload).ok()?;
        let (code, rest) = text.split_once(';')?;
        match code {
            "7" => parse_cwd(rest),
            "133" => parse_mark(rest).map(Osc::Mark),
            "9" => parse_nine(rest),
            "99" => self.kitty(rest),
            "7501" => parse_status(rest),
            "7577" => parse_resume(rest),
            _ => None,
        }
    }

    fn kitty(&mut self, rest: &str) -> Option<Osc> {
        let (metadata, text) = rest.split_once(';').unwrap_or((rest, ""));
        let (mut id, mut done, mut part, mut encoded) = (String::new(), true, "title", false);
        for (key, value) in metadata.split(':').filter_map(|field| field.split_once('=')) {
            match key {
                "i" => value.clone_into(&mut id),
                "d" => done = value != "0",
                "p" => part = value,
                "e" => encoded = value == "1",
                _ => {}
            }
        }
        let text = if encoded { BASE64.decode(text).ok()? } else { text.as_bytes().to_vec() };
        let at = self.drafts.iter().position(|draft| draft.id == id);
        let mut draft = at.and_then(|at| self.drafts.remove(at)).unwrap_or_else(|| KittyDraft { id, ..KittyDraft::default() });
        match part {
            "title" => draft.title.extend_from_slice(&text),
            "body" => draft.body.extend_from_slice(&text),
            _ => {}
        }
        if !done {
            self.keep(draft);
            return None;
        }
        let text = |bytes: &[u8]| sanitize(&String::from_utf8_lossy(bytes));
        notification(text(&draft.title), text(&draft.body))
    }

    /// Keep DRAFT for its next chunk, dropping the oldest drafts over the
    /// limits; a draft over them alone is dropped.
    fn keep(&mut self, draft: KittyDraft) {
        if draft.bytes() > MAX_DRAFT_BYTES {
            return;
        }
        self.drafts.push_back(draft);
        while self.drafts.len() > MAX_DRAFTS || self.drafts.iter().map(KittyDraft::bytes).sum::<usize>() > MAX_DRAFT_BYTES {
            self.drafts.pop_front();
        }
    }
}

/// Base64 as Kitty writes it, padded or not.
const BASE64: base64::engine::GeneralPurpose = base64::engine::GeneralPurpose::new(
    &base64::alphabet::STANDARD,
    base64::engine::GeneralPurposeConfig::new().with_decode_padding_mode(base64::engine::DecodePaddingMode::Indifferent),
);

fn notification(title: String, body: String) -> Option<Osc> {
    let body = (!body.is_empty()).then_some(body);
    match (title.is_empty(), body) {
        (true, None) => None,
        (true, Some(body)) => Some(Osc::Notify(TerminalNotification { title: body, body: None })),
        (false, body) => Some(Osc::Notify(TerminalNotification { title, body })),
    }
}

/// TEXT without control characters, its tabs and line breaks spaces.
#[must_use]
pub fn sanitize(text: &str) -> String {
    text.chars()
        .filter_map(|ch| match ch {
            '\n' | '\r' | '\t' => Some(' '),
            ch if ch.is_control() => None,
            ch => Some(ch),
        })
        .collect()
}

/// TEXT with each `%XX` decoded, or None when the result is not UTF-8.
#[must_use]
pub fn percent_decode(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        let hex = bytes.get(at + 1..at + 3).and_then(|pair| std::str::from_utf8(pair).ok());
        match (bytes[at], hex.and_then(|pair| u8::from_str_radix(pair, 16).ok())) {
            (b'%', Some(byte)) => {
                out.push(byte);
                at += 3;
            }
            (byte, _) => {
                out.push(byte);
                at += 1;
            }
        }
    }
    String::from_utf8(out).ok()
}

fn parse_cwd(url: &str) -> Option<Osc> {
    let rest = url.strip_prefix("file://").or_else(|| url.strip_prefix("kitty-shell-cwd://"))?;
    let slash = rest.find('/')?;
    let (host, path) = rest.split_at(slash);
    let path = percent_decode(path)?;
    // `file:///C:/x` names `C:/x`.
    #[cfg(windows)]
    let path = match path.as_bytes() {
        [b'/', drive, b':', ..] if drive.is_ascii_alphabetic() => path[1..].to_owned(),
        _ => path,
    };
    if path.contains('\0') || path.chars().any(char::is_control) {
        return None;
    }
    // Whatever host it names: one naming this machine is followed here (`sideband::Directory`).
    if beyond_this_machine(&path) {
        return None;
    }
    let host = (!host.is_empty() && !host.eq_ignore_ascii_case("localhost")).then(|| host.to_owned());
    Some(Osc::Cwd { path, host })
}

/// Whether PATH, a directory a program reported, begins as Windows names
/// another machine or a device: two separators, either way round
/// (`\\host\share`, `//?/UNC/host/share`, `\\.\pipe\x`, `/\host`). A report
/// is untrusted output: following it would have the editor open the name,
/// and Windows answers a share's challenge with the user's credentials
/// (W32-TERM-CWD-UNC). Elsewhere such a name is this machine's own.
fn beyond_this_machine(path: &str) -> bool {
    cfg!(windows) && matches!(path.as_bytes(), [b'/' | b'\\', b'/' | b'\\', ..])
}

fn parse_mark(rest: &str) -> Option<Mark> {
    let mut fields = rest.split(';');
    match fields.next()? {
        "A" | "P" => Some(Mark::Prompt),
        "B" => Some(Mark::Input),
        "C" => Some(Mark::Output),
        "D" => Some(Mark::Done(fields.next().and_then(|exit| exit.parse().ok()))),
        _ => None,
    }
}

fn parse_nine(rest: &str) -> Option<Osc> {
    if let Some(progress) = rest.strip_prefix("4;") {
        return parse_progress(progress);
    }
    // What Microsoft has a shell on Windows report, with or without quotes:
    // a drive's folder, never a share or a device (`beyond_this_machine`).
    #[cfg(windows)]
    if let Some(path) = rest.strip_prefix("9;") {
        let path = path.trim_matches('"').replace('\\', "/");
        let drive = matches!(path.as_bytes(), [letter, b':', b'/', ..] if letter.is_ascii_alphabetic());
        return (drive && !path.chars().any(char::is_control)).then_some(Osc::Cwd { path, host: None });
    }
    if rest.split_once(';').is_some_and(|(command, _)| CONEMU.contains(&command)) {
        return None;
    }
    let message = sanitize(rest);
    let (title, body) = match message.split_once(": ") {
        Some((title, body)) if !title.is_empty() && !body.is_empty() => (title.to_owned(), body.to_owned()),
        _ => (message, String::new()),
    };
    notification(title, body)
}

fn percent(text: &str) -> Option<u8> {
    text.trim().parse::<u32>().ok().map(|n| u8::try_from(n.min(100)).unwrap_or(100))
}

fn parse_progress(rest: &str) -> Option<Osc> {
    let mut fields = rest.split(';');
    let code = fields.next()?.trim().parse::<u8>().ok()?;
    if code == 0 {
        return Some(Osc::Progress(None));
    }
    let state = TerminalProgressState::from_code(code)?;
    Some(Osc::Progress(Some(TerminalProgress { state, percent: fields.next().and_then(percent) })))
}

/// The decoded `KEY=VALUE` fields of REST, in order; None if one is malformed.
fn fields(rest: &str) -> Option<Vec<(&str, String)>> {
    rest.split(';')
        .filter(|field| !field.is_empty())
        .map(|field| {
            let (key, value) = field.split_once('=')?;
            Some((key, percent_decode(value)?))
        })
        .collect()
}

fn optional(text: &str) -> Option<String> {
    let text = sanitize(text);
    (!text.is_empty()).then_some(text)
}

fn parse_status(rest: &str) -> Option<Osc> {
    let fields = fields(rest)?;
    let value = |name: &str| fields.iter().rev().find(|(key, _)| *key == name).map(|(_, value)| value.as_str());
    let state = value("state")?;
    if state == "clear" {
        return Some(Osc::Status(None));
    }
    Some(Osc::Status(Some(TerminalProgramStatus {
        state: TerminalProgramState::parse(state)?,
        message: value("msg").and_then(optional),
        progress: value("progress").and_then(percent),
        app: value("app").and_then(optional),
        id: value("id").and_then(optional),
    })))
}

fn parse_resume(rest: &str) -> Option<Osc> {
    let fields = fields(rest)?;
    let value = |name: &str| fields.iter().rev().find(|(key, _)| *key == name).map(|(_, value)| value.clone());
    let token = value("token")?;
    // Lisp types the command at a prompt: a newline in it would run it.
    if fields.iter().any(|(key, value)| *key != "token" && value.chars().any(char::is_control)) {
        return None;
    }
    let argv: Vec<String> = fields.iter().filter(|(key, _)| *key == "argv").map(|(_, value)| value.clone()).collect();
    let command = value("cmd").filter(|command| !command.is_empty());
    let resume = (command.is_some() || !argv.is_empty())
        .then(|| TerminalResume { command, argv, directory: value("cwd").filter(|cwd| cwd.starts_with('/')) });
    let resume = resume.map(|resume| TerminalResume { directory: resume.directory.filter(|cwd| !beyond_this_machine(cwd)), ..resume });
    Some(Osc::Resume { token, resume })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all(scanner: &mut Scanner, mut bytes: &[u8]) -> Vec<String> {
        let mut found = Vec::new();
        while let Some((end, payload)) = scanner.scan(bytes) {
            found.push(String::from_utf8(payload).unwrap());
            bytes = &bytes[end..];
        }
        found
    }

    fn decode(text: &str) -> Option<Osc> {
        Decoder::default().decode(text.as_bytes())
    }

    #[test]
    fn scanner_finds_sideband_codes_with_either_terminator_and_skips_others() {
        let stream = b"a\x1b]7;file:///tmp\x07b\x1b]0;title\x07\x1b]133;A\x1b\\c\x1b]8;;http://x\x1b\\d\x1b]52;c;QQ==\x07";
        assert_eq!(all(&mut Scanner::default(), stream), ["7;file:///tmp", "133;A"]);
    }

    #[test]
    fn scanner_reports_where_each_sequence_ends() {
        let stream = b"ab\x1b]133;C\x07rest";
        let (end, payload) = Scanner::default().scan(stream).unwrap();
        assert_eq!((&stream[end..], payload.as_slice()), (b"rest".as_slice(), b"133;C".as_slice()));
    }

    #[test]
    fn scanner_joins_sequences_split_across_chunks() {
        let stream = b"x\x1b]7501;state=working;msg=hi\x1b\\y";
        for split in 0..stream.len() {
            let mut scanner = Scanner::default();
            let mut found = all(&mut scanner, &stream[..split]);
            found.extend(all(&mut scanner, &stream[split..]));
            assert_eq!(found, ["7501;state=working;msg=hi"], "split at {split}");
        }
    }

    #[test]
    fn scanner_skips_device_control_and_application_strings_in_any_split() {
        // tmux passthrough: the inner OSC (ESCs doubled) is for the outer
        // terminal; a 133 after the string is this terminal's.
        let stream = b"\x1bPtmux;\x1b\x1b]7;file:///other\x07\x1b\x1b]133;A\x07\x1b\\\x1b_G;\x1b]7501;state=done\x07\x1b\\\x1b^pm\x1b\\\x1bXsos\x1b\\\x1b]133;A\x07";
        for split in 0..stream.len() {
            let mut scanner = Scanner::default();
            let mut found = all(&mut scanner, &stream[..split]);
            found.extend(all(&mut scanner, &stream[split..]));
            assert_eq!(found, ["133;A"], "split at {split}");
        }
        assert_eq!(all(&mut Scanner::default(), b"\x1bPq\x18\x1b]133;B\x07"), ["133;B"], "CAN ends the string");
    }

    #[test]
    fn scanner_drops_oversized_cancelled_and_escape_ended_strings() {
        let mut long = b"\x1b]7;file:///".to_vec();
        long.extend(std::iter::repeat_n(b'a', MAX_PAYLOAD + 10));
        long.extend(b"\x07\x1b]133;B\x07");
        assert_eq!(all(&mut Scanner::default(), &long), ["133;B"]);
        assert_eq!(all(&mut Scanner::default(), b"\x1b]133;A\x18\x1b]133;C\x07"), ["133;C"]);
        assert_eq!(all(&mut Scanner::default(), b"\x1b]133;D;1\x1b[0m"), ["133;D;1"]);
    }

    #[test]
    fn osc7_decodes_path_and_host_and_refuses_bad_ones() {
        let cwd = |path: &str, host: Option<&str>| Some(Osc::Cwd { path: path.into(), host: host.map(Into::into) });
        assert_eq!(decode("7;file://box/home/me/a%20b"), cwd("/home/me/a b", Some("box")));
        assert_eq!(decode("7;file:///tmp"), cwd("/tmp", None));
        assert_eq!(decode("7;file://localhost/srv"), cwd("/srv", None));
        assert_eq!(decode("7;kitty-shell-cwd://h/x"), cwd("/x", Some("h")));
        for bad in ["7;file://box", "7;file://", "7;http://x/y", "7;/tmp", "7;file:///a%00b", "7;file:///%ff"] {
            assert_eq!(decode(bad), None, "{bad}");
        }
    }

    /// A folder as a shell on Windows reports it.
    #[cfg(windows)]
    #[test]
    fn a_folder_on_a_drive_is_taken() {
        let cwd = |path: &str, host: Option<&str>| Some(Osc::Cwd { path: path.into(), host: host.map(Into::into) });
        assert_eq!(decode("7;file:///C:/a%20b"), cwd("C:/a b", None));
        assert_eq!(decode("7;file:///d:/%E7%94%A8%E6%88%B7"), cwd("d:/用户", None));
        assert_eq!(decode("9;9;C:\\a b\\"), cwd("C:/a b/", None));
        assert_eq!(decode("9;9;\"C:\\a b\""), cwd("C:/a b", None));
        assert_eq!(decode("9;9;D:\\用户\\文件"), cwd("D:/用户/文件", None));
        // As a shell on another machine reports it, followed there only.
        assert_eq!(decode("7;file:///home/me"), cwd("/home/me", None));
        assert_eq!(decode("7;file://box/srv/x"), cwd("/srv/x", Some("box")));
        for bad in ["9;9;", "9;9;a", "9;9;C:", "9;9;C:\\a\tb", "9;9;/tmp", "9;9;1:\\x"] {
            assert_eq!(decode(bad), None, "{bad}");
        }
    }

    /// A share or a device, however a program writes it, is never a folder
    /// to follow: refused before anything opens it (W32-TERM-CWD-UNC).
    #[cfg(windows)]
    #[test]
    fn a_share_or_a_device_is_never_taken() {
        for bad in [
            // 9;9, in each spelling of a share, a device and a long name.
            "9;9;\\\\box\\share", "9;9;//box/share", "9;9;\"\\\\box\\share\"", "9;9;/\\box\\share", "9;9;\\/box/share",
            "9;9;\\\\?\\UNC\\box\\share", "9;9;\\\\?\\C:\\x", "9;9;\\\\.\\pipe\\x", "9;9;\\\\.\\C:\\x", "9;9;\\\\box",
            // OSC 7: the share in the path, percent-encoded or not, with either separator.
            "7;file:////box/share", "7;file://///box/share", "7;file:///\\\\box\\share", "7;file:///%5C%5Cbox%5Cshare",
            "7;file:///%2F%2Fbox/share", "7;file:///%5C/box/share", "7;file:///\\\\?\\UNC\\box\\share", "7;file:///\\\\.\\pipe\\x",
            "7;kitty-shell-cwd:////box/share",
            // Whatever host is named: this machine's name or `localhost' is followed here.
            "7;file://localhost//box/share", "7;file://LOCALHOST/\\\\box\\share", "7;file://here//box/share",
            // Authorities that are no host at all.
            "7;file://\\\\box\\share", "7;file:/\\\\box\\share", "7;file:\\\\box\\share",
        ] {
            assert_eq!(decode(bad), None, "{bad}");
        }
        // Nor the folder a program asks to be resumed in (OSC 7577).
        for cwd in ["//box/share", "/\\box\\share", "%2F%2Fbox/s", "/%5Cbox/s"] {
            let Some(Osc::Resume { resume: Some(resume), .. }) = decode(&format!("7577;token=t;cmd=x;cwd={cwd}")) else { panic!("{cwd}") };
            assert_eq!(resume.directory, None, "{cwd}");
        }
    }

    #[test]
    fn osc133_marks_with_exit_status() {
        assert_eq!(decode("133;A"), Some(Osc::Mark(Mark::Prompt)));
        assert_eq!(decode("133;A;k=i"), Some(Osc::Mark(Mark::Prompt)));
        assert_eq!(decode("133;B"), Some(Osc::Mark(Mark::Input)));
        assert_eq!(decode("133;C;cmdline=ls"), Some(Osc::Mark(Mark::Output)));
        assert_eq!(decode("133;D"), Some(Osc::Mark(Mark::Done(None))));
        assert_eq!(decode("133;D;127;aid=3"), Some(Osc::Mark(Mark::Done(Some(127)))));
        assert_eq!(decode("133;D;x"), Some(Osc::Mark(Mark::Done(None))));
        assert_eq!(decode("133;Z"), None);
    }

    #[test]
    fn osc9_progress_states_and_notifications() {
        let progress = |state, percent| Some(Osc::Progress(Some(TerminalProgress { state, percent })));
        assert_eq!(decode("9;4;1;40"), progress(TerminalProgressState::Normal, Some(40)));
        assert_eq!(decode("9;4;2"), progress(TerminalProgressState::Error, None));
        assert_eq!(decode("9;4;3;0"), progress(TerminalProgressState::Indeterminate, Some(0)));
        assert_eq!(decode("9;4;4;250"), progress(TerminalProgressState::Paused, Some(100)));
        assert_eq!(decode("9;4;0;"), Some(Osc::Progress(None)));
        assert_eq!(decode("9;4;7"), None);
        let note = |title: &str, body: Option<&str>| {
            Some(Osc::Notify(TerminalNotification { title: title.into(), body: body.map(Into::into) }))
        };
        assert_eq!(decode("9;agent done: ws 1"), note("agent done", Some("ws 1")));
        assert_eq!(decode("9;build\tfinished\x1b"), note("build finished", None));
        assert_eq!(decode("9;9;/tmp"), None);
        assert_eq!(decode("9;"), None);
    }

    #[test]
    fn osc99_joins_title_and_body_chunks() {
        let mut decoder = Decoder::default();
        assert_eq!(decoder.decode(b"99;i=1:d=0;pi finished"), None);
        assert_eq!(
            decoder.decode(b"99;i=1:p=body;ws \x07one"),
            Some(Osc::Notify(TerminalNotification { title: "pi finished".into(), body: Some("ws one".into()) }))
        );
        assert_eq!(
            decoder.decode(b"99;;hello"),
            Some(Osc::Notify(TerminalNotification { title: "hello".into(), body: None }))
        );
        let note = |title: &str, body: Option<&str>| {
            Some(Osc::Notify(TerminalNotification { title: title.into(), body: body.map(Into::into) }))
        };
        assert_eq!(decoder.decode(b"99;e=1;aGk="), note("hi", None));
        assert_eq!(decoder.decode(b"99;e=1;!!"), None, "bad base64 is dropped");
        assert_eq!(decoder.decode(b"99;i=2:p=icon:d=0;ignored"), None);
        assert_eq!(decoder.decode(b"99;i=2;t"), note("t", None), "parts but title and body are ignored");
    }

    #[test]
    fn osc99_keeps_concurrent_base64_drafts_apart() {
        // `kitten notify`: base64 chunks, one of them splitting a character.
        let mut decoder = Decoder::default();
        assert_eq!(decoder.decode(b"99;i=a:d=0:e=1;ww"), None); // "\xC3" of "é"
        assert_eq!(decoder.decode(b"99;i=b:d=0;other"), None);
        assert_eq!(decoder.decode(b"99;i=a:d=0:e=1;qQ=="), None); // "\xA9"
        assert_eq!(
            decoder.decode(b"99;i=a:p=body:e=1;Ym9keQ"),
            Some(Osc::Notify(TerminalNotification { title: "\u{e9}".into(), body: Some("body".into()) }))
        );
        assert_eq!(
            decoder.decode(b"99;i=b;"),
            Some(Osc::Notify(TerminalNotification { title: "other".into(), body: None }))
        );
    }

    #[test]
    fn osc99_drafts_are_bounded_in_count_and_bytes() {
        let mut decoder = Decoder::default();
        for id in 0..MAX_DRAFTS + 4 {
            decoder.decode(format!("99;i={id}:d=0;x").as_bytes());
        }
        assert_eq!(decoder.drafts.len(), MAX_DRAFTS);
        assert_eq!(decoder.drafts.front().map(|draft| draft.id.as_str()), Some("4"), "the oldest went first");
        let chunk = format!("99;i=big:d=0;{}", "y".repeat(4096));
        for _ in 0..64 {
            decoder.decode(chunk.as_bytes());
        }
        assert!(decoder.drafts.iter().map(KittyDraft::bytes).sum::<usize>() <= MAX_DRAFT_BYTES);
        assert!(decoder.drafts.len() <= MAX_DRAFTS);
    }

    #[test]
    fn osc7501_status_fields_and_clear() {
        let Some(Osc::Status(Some(status))) = decode("7501;state=working;msg=step%3B two;progress=140;app=claude;id=7")
        else {
            panic!("status")
        };
        assert_eq!(status.state, TerminalProgramState::Working);
        assert_eq!(status.message.as_deref(), Some("step; two"));
        assert_eq!((status.progress, status.app.as_deref(), status.id.as_deref()), (Some(100), Some("claude"), Some("7")));
        assert_eq!(decode("7501;state=clear"), Some(Osc::Status(None)));
        for bad in ["7501;msg=x", "7501;state=sleeping", "7501;state", "7501;state=idle;msg=%ff"] {
            assert_eq!(decode(bad), None, "{bad}");
        }
    }

    #[test]
    fn osc7577_resume_with_token() {
        let Some(Osc::Resume { token, resume: Some(resume) }) =
            decode("7577;token=ab12;argv=claude;argv=--resume;argv=a%3Bb;cwd=/work")
        else {
            panic!("resume")
        };
        assert_eq!(token, "ab12");
        assert_eq!(resume.argv, ["claude", "--resume", "a;b"]);
        assert_eq!((resume.command, resume.directory.as_deref()), (None, Some("/work")));
        let Some(Osc::Resume { resume: Some(resume), .. }) = decode("7577;token=t;cmd=vim%20notes.org") else {
            panic!("command")
        };
        assert_eq!(resume.command.as_deref(), Some("vim notes.org"));
        assert_eq!(decode("7577;token=t"), Some(Osc::Resume { token: "t".into(), resume: None }));
        assert_eq!(decode("7577;cmd=ls"), None);
        for smuggled in ["cmd=a%0Arm", "cmd=a%0D", "argv=vim;argv=x%1B[A", "cmd=ls;cwd=/tmp%0A"] {
            assert_eq!(decode(&format!("7577;token=t;{smuggled}")), None, "{smuggled}");
        }
    }
}
