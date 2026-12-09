//! The sideband half of a Protocol v4 [`super::proto::State`]: what a program
//! reported beside its grid, and its shell command marks by row identity.

use romacs_record::{Error, Reader, Writer};
use romacs_vm::{
    TerminalNotification, TerminalProgramState, TerminalProgramStatus, TerminalProgress, TerminalProgressState,
    TerminalResume,
};

/// The most commands whose marks a helper keeps.
pub const MAX_COMMANDS: usize = 64;
/// The most notifications one publication carries.
pub const MAX_NOTIFICATIONS: usize = 16;

/// A mark's place: a primary-grid row's identity and a column in it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MarkAt {
    pub row: u64,
    pub column: u16,
}

/// One shell command's marks (OSC 133) on the primary grid.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CommandMarks {
    pub prompt: Option<MarkAt>,
    pub input: Option<MarkAt>,
    pub output: Option<MarkAt>,
    pub done: Option<MarkAt>,
    pub exit: Option<i32>,
}

/// What a helper reports beside its grid in one publication.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SideState {
    /// The OSC 7 host of the working directory, when not this machine.
    pub cwd_host: Option<String>,
    pub status: Option<TerminalProgramStatus>,
    pub progress: Option<TerminalProgress>,
    pub resume: Option<TerminalResume>,
    /// The exits of the commands finished since the last publication, in
    /// order, at most [`MAX_COMMANDS`].
    pub completions: Vec<Option<i32>>,
    /// Notifications since the last publication.
    pub notifications: Vec<TerminalNotification>,
    /// Every command's marks, oldest first; None when unchanged since the
    /// conversation's last publication.
    pub marks: Option<Vec<CommandMarks>>,
}

fn opt_str(writer: Writer, value: Option<&str>) -> Writer {
    match value {
        Some(text) => writer.u8(1).bytes(text.as_bytes()),
        None => writer.u8(0),
    }
}

fn read_opt_str(reader: &mut Reader<'_>) -> Result<Option<String>, Error> {
    match reader.u8()? {
        0 => Ok(None),
        1 => String::from_utf8(reader.bytes()?.to_vec()).map(Some).map_err(|_| Error::Truncated),
        _ => Err(Error::Truncated),
    }
}

fn opt_i32(writer: Writer, value: Option<i32>) -> Writer {
    match value {
        Some(n) => writer.u8(1).u32(n.cast_unsigned()),
        None => writer.u8(0),
    }
}

fn read_opt_i32(reader: &mut Reader<'_>) -> Result<Option<i32>, Error> {
    match reader.u8()? {
        0 => Ok(None),
        1 => Ok(Some(reader.u32()?.cast_signed())),
        _ => Err(Error::Truncated),
    }
}

/// A percent byte: 0 to 100, or 255 for none.
fn percent(value: Option<u8>) -> u8 {
    value.map_or(u8::MAX, |n| n.min(100))
}

fn read_percent(reader: &mut Reader<'_>) -> Result<Option<u8>, Error> {
    match reader.u8()? {
        u8::MAX => Ok(None),
        n if n <= 100 => Ok(Some(n)),
        _ => Err(Error::Truncated),
    }
}

fn len16(len: usize) -> u16 {
    u16::try_from(len).unwrap_or(u16::MAX)
}

fn write_mark(writer: Writer, mark: Option<MarkAt>) -> Writer {
    match mark {
        Some(at) => writer.u8(1).u64(at.row).u16(at.column),
        None => writer.u8(0),
    }
}

fn read_mark(reader: &mut Reader<'_>) -> Result<Option<MarkAt>, Error> {
    match reader.u8()? {
        0 => Ok(None),
        1 => Ok(Some(MarkAt { row: reader.u64()?, column: reader.u16()? })),
        _ => Err(Error::Truncated),
    }
}

impl SideState {
    /// Upper bound of the encoded size, for a header's limit.
    #[must_use]
    pub fn bytes(&self) -> usize {
        let text = |value: &Option<String>| value.as_ref().map_or(0, String::len);
        let status = self.status.as_ref().map_or(0, |s| text(&s.message) + text(&s.app) + text(&s.id));
        let resume = self.resume.as_ref().map_or(0, |r| {
            text(&r.command) + text(&r.directory) + r.argv.iter().map(|arg| arg.len() + 4).sum::<usize>()
        });
        let notes: usize = self.notifications.iter().map(|n| n.title.len() + text(&n.body) + 10).sum();
        let marks = self.marks.as_ref().map_or(0, |marks| marks.len() * 50);
        64 + text(&self.cwd_host) + status + resume + notes + marks + self.completions.len() * 5
    }

    #[must_use]
    pub fn write(&self, mut w: Writer) -> Writer {
        w = opt_str(w, self.cwd_host.as_deref());
        w = match &self.status {
            Some(status) => {
                w = w.u8(1).u8(status.state.code()).u8(percent(status.progress));
                w = opt_str(w, status.message.as_deref());
                w = opt_str(w, status.app.as_deref());
                opt_str(w, status.id.as_deref())
            }
            None => w.u8(0),
        };
        w = match self.progress {
            Some(progress) => w.u8(progress.state.code()).u8(percent(progress.percent)),
            None => w.u8(0),
        };
        w = self.write_resume(w).u16(len16(self.completions.len().min(MAX_COMMANDS)));
        for &exit in self.completions.iter().take(MAX_COMMANDS) {
            w = opt_i32(w, exit);
        }
        w = w.u16(len16(self.notifications.len()));
        for note in self.notifications.iter().take(usize::from(u16::MAX)) {
            w = opt_str(w.bytes(note.title.as_bytes()), note.body.as_deref());
        }
        self.write_marks(w)
    }

    fn write_resume(&self, mut w: Writer) -> Writer {
        let Some(resume) = &self.resume else { return w.u8(0) };
        w = opt_str(w.u8(1), resume.command.as_deref()).u16(len16(resume.argv.len()));
        for arg in resume.argv.iter().take(usize::from(u16::MAX)) {
            w = w.bytes(arg.as_bytes());
        }
        opt_str(w, resume.directory.as_deref())
    }

    fn write_marks(&self, mut w: Writer) -> Writer {
        let Some(marks) = &self.marks else { return w.u8(0) };
        w = w.u8(1).u16(len16(marks.len()));
        for command in marks.iter().take(usize::from(u16::MAX)) {
            for mark in [command.prompt, command.input, command.output, command.done] {
                w = write_mark(w, mark);
            }
            w = opt_i32(w, command.exit);
        }
        w
    }

    /// Decode what [`Self::write`] wrote.
    ///
    /// # Errors
    /// Returns an error if the reader ends early or a field is malformed.
    pub fn read(r: &mut Reader<'_>) -> Result<Self, Error> {
        let cwd_host = read_opt_str(r)?;
        let status = match r.u8()? {
            0 => None,
            1 => {
                let state = TerminalProgramState::from_code(r.u8()?).ok_or(Error::Truncated)?;
                let progress = read_percent(r)?;
                let (message, app, id) = (read_opt_str(r)?, read_opt_str(r)?, read_opt_str(r)?);
                Some(TerminalProgramStatus { state, message, progress, app, id })
            }
            _ => return Err(Error::Truncated),
        };
        let progress = match r.u8()? {
            0 => None,
            code => {
                let state = TerminalProgressState::from_code(code).ok_or(Error::Truncated)?;
                Some(TerminalProgress { state, percent: read_percent(r)? })
            }
        };
        let resume = Self::read_resume(r)?;
        let count = usize::from(r.u16()?);
        if count > MAX_COMMANDS {
            return Err(Error::Truncated);
        }
        let completions = (0..count).map(|_| read_opt_i32(r)).collect::<Result<_, _>>()?;
        let notifications = (0..r.u16()?)
            .map(|_| {
                let title = String::from_utf8(r.bytes()?.to_vec()).map_err(|_| Error::Truncated)?;
                Ok(TerminalNotification { title, body: read_opt_str(r)? })
            })
            .collect::<Result<_, Error>>()?;
        let marks = Self::read_marks(r)?;
        Ok(Self { cwd_host, status, progress, resume, completions, notifications, marks })
    }

    fn read_resume(r: &mut Reader<'_>) -> Result<Option<TerminalResume>, Error> {
        match r.u8()? {
            0 => Ok(None),
            1 => {
                let command = read_opt_str(r)?;
                let argv = (0..r.u16()?)
                    .map(|_| String::from_utf8(r.bytes()?.to_vec()).map_err(|_| Error::Truncated))
                    .collect::<Result<_, _>>()?;
                Ok(Some(TerminalResume { command, argv, directory: read_opt_str(r)? }))
            }
            _ => Err(Error::Truncated),
        }
    }

    fn read_marks(r: &mut Reader<'_>) -> Result<Option<Vec<CommandMarks>>, Error> {
        match r.u8()? {
            0 => Ok(None),
            1 => {
                let count = usize::from(r.u16()?);
                if count > MAX_COMMANDS {
                    return Err(Error::Truncated);
                }
                let marks = (0..count)
                    .map(|_| {
                        let (prompt, input, output, done) = (read_mark(r)?, read_mark(r)?, read_mark(r)?, read_mark(r)?);
                        Ok(CommandMarks { prompt, input, output, done, exit: read_opt_i32(r)? })
                    })
                    .collect::<Result<_, Error>>()?;
                Ok(Some(marks))
            }
            _ => Err(Error::Truncated),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sideband_round_trips_every_field() {
        let side = SideState {
            cwd_host: Some("box".into()),
            status: Some(TerminalProgramStatus {
                state: TerminalProgramState::Blocked,
                message: Some("approve?".into()),
                progress: Some(30),
                app: Some("claude".into()),
                id: None,
            }),
            progress: Some(TerminalProgress { state: TerminalProgressState::Error, percent: None }),
            resume: Some(TerminalResume { command: None, argv: vec!["vim".into(), "a b".into()], directory: Some("/w".into()) }),
            completions: vec![Some(2), Some(-1)],
            notifications: vec![TerminalNotification { title: "done".into(), body: Some("ok".into()) }],
            marks: Some(vec![CommandMarks {
                prompt: Some(MarkAt { row: 9, column: 0 }),
                output: Some(MarkAt { row: 10, column: 2 }),
                exit: Some(1),
                ..CommandMarks::default()
            }]),
        };
        let bytes = side.write(Writer::default()).finish();
        assert!(bytes.len() <= side.bytes());
        let mut reader = Reader(&bytes);
        assert_eq!(SideState::read(&mut reader), Ok(side));
        assert!(reader.is_empty());
        let empty = SideState::default();
        let bytes = empty.write(Writer::default()).finish();
        assert_eq!(SideState::read(&mut Reader(&bytes)), Ok(empty));
    }
}
