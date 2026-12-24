//! The helper's sideband: what a program reports beside its grid, read by a
//! tap that parses the PTY output itself, so a shell mark lands on the row
//! the cursor was at when the shell wrote it.

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex, PoisonError};

use alacritty_terminal::event::EventListener;
use alacritty_terminal::event_loop::PtyTap;
use alacritty_terminal::grid::ReflowedRow;
use alacritty_terminal::term::{Term, TermMode};
use alacritty_terminal::vte::ansi::Processor;
use romacs_vm::{TerminalNotification, TerminalProgramStatus, TerminalProgress, TerminalResume};

use super::osc::{Decoder, Mark, Osc, Scanner};
use super::wire_sideband::{CommandMarks, MAX_COMMANDS, MAX_NOTIFICATIONS, MarkAt, SideState};

/// What the program reported, shared by the tap and the helper.
#[derive(Debug, Default)]
pub(crate) struct Sideband {
    /// The last OSC 7 report (path, host) the helper has not taken.
    pub(crate) reported_cwd: Option<(String, Option<String>)>,
    pub(crate) status: Option<TerminalProgramStatus>,
    pub(crate) progress: Option<TerminalProgress>,
    pub(crate) resume: Option<TerminalResume>,
    pub(crate) commands: VecDeque<CommandMarks>,
    /// The exits of the commands finished since the last publication,
    /// in order; the oldest past [`MAX_COMMANDS`] are dropped.
    pub(crate) completions: Vec<Option<i32>>,
    pub(crate) notifications: Vec<TerminalNotification>,
}

pub(crate) type Shared = Arc<Mutex<Sideband>>;

pub(crate) fn lock(shared: &Shared) -> std::sync::MutexGuard<'_, Sideband> {
    shared.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Sideband {
    /// Record shell MARK at AT.
    pub(crate) fn mark(&mut self, mark: Mark, at: MarkAt) {
        let last = self.commands.back_mut();
        match (mark, last) {
            (Mark::Prompt, Some(last)) if last.output.is_none() => *last = CommandMarks { prompt: Some(at), ..CommandMarks::default() },
            (Mark::Prompt, _) => self.push(CommandMarks { prompt: Some(at), ..CommandMarks::default() }),
            (Mark::Input, Some(last)) if last.output.is_none() => last.input = Some(at),
            (Mark::Input, _) => self.push(CommandMarks { input: Some(at), ..CommandMarks::default() }),
            (Mark::Output, Some(last)) if last.output.is_none() => last.output = Some(at),
            (Mark::Output, _) => self.push(CommandMarks { output: Some(at), ..CommandMarks::default() }),
            (Mark::Done(exit), Some(last)) if last.output.is_some() && last.done.is_none() => {
                (last.done, last.exit) = (Some(at), exit);
                if self.completions.len() == MAX_COMMANDS {
                    self.completions.remove(0);
                }
                self.completions.push(exit);
            }
            // A command that never started output (an empty line) finished nothing.
            (Mark::Done(_), _) => {}
        }
    }

    fn push(&mut self, command: CommandMarks) {
        if self.commands.len() == MAX_COMMANDS {
            self.commands.pop_front();
        }
        self.commands.push_back(command);
    }

    /// Follow a width change: each mark moves to the row and column its cell
    /// went to (ROWS, the primary grid's reflow lineage).
    pub(crate) fn reflowed(&mut self, rows: &[ReflowedRow]) {
        if rows.is_empty() || self.commands.is_empty() {
            return;
        }
        let mut moved: HashMap<u64, Vec<(u64, usize, usize, usize)>> = HashMap::new();
        let mut breaks = HashMap::new();
        for row in rows {
            for span in &row.sources {
                moved.entry(span.old_row).or_default().push((row.id, span.old_column, span.new_column, span.columns));
            }
            if let Some(old) = row.hard_break {
                breaks.entry(old).or_insert(row.id);
            }
        }
        let remap = |at: MarkAt| remap(at, &moved, &breaks);
        for command in &mut self.commands {
            for mark in [&mut command.prompt, &mut command.input, &mut command.output, &mut command.done] {
                *mark = mark.map(remap);
            }
        }
    }

    /// The state a publication reports: its notifications and completions
    /// are taken.
    pub(crate) fn publish(&mut self, cwd_host: Option<String>) -> SideState {
        SideState {
            cwd_host,
            status: self.status.clone(),
            progress: self.progress,
            resume: self.resume.clone(),
            completions: std::mem::take(&mut self.completions),
            notifications: std::mem::take(&mut self.notifications),
            marks: Some(self.commands.iter().copied().collect()),
        }
    }

    fn apply(&mut self, osc: Osc, token: Option<&str>, cursor: Option<MarkAt>) {
        match osc {
            Osc::Cwd { path, host } => self.reported_cwd = Some((path, host)),
            Osc::Mark(mark) => {
                if let Some(at) = cursor {
                    self.mark(mark, at);
                }
            }
            Osc::Status(status) => self.status = status,
            Osc::Progress(progress) => self.progress = progress,
            Osc::Notify(note) => {
                if self.notifications.len() < MAX_NOTIFICATIONS {
                    self.notifications.push(note);
                }
            }
            Osc::Resume { token: given, resume } => {
                if token.is_some_and(|token| token == given) {
                    self.resume = resume;
                }
            }
        }
    }
}

/// Where AT's cell went: the reflowed row and column holding it; past the
/// cells (an end, after a row's last character), the end of the last span
/// before it; else the row that took its line break, else where it was.
fn remap(at: MarkAt, moved: &HashMap<u64, Vec<(u64, usize, usize, usize)>>, breaks: &HashMap<u64, u64>) -> MarkAt {
    let column = usize::from(at.column);
    if let Some(spans) = moved.get(&at.row) {
        let holding = spans.iter().find(|(_, old, _, count)| (*old..old + count).contains(&column));
        let before = || spans.iter().filter(|(_, old, _, count)| old + count <= column).max_by_key(|(_, old, _, count)| old + count);
        let (row, old, new, count) = holding.or_else(before).copied().unwrap_or(spans[0]);
        let shifted = new + column.saturating_sub(old).min(count);
        return MarkAt { row, column: u16::try_from(shifted).unwrap_or(u16::MAX) };
    }
    breaks.get(&at.row).map_or(at, |&row| MarkAt { row, column: 0 })
}

/// Parses PTY output into the terminal, reading sideband OSCs on the way.
pub(crate) struct Tap {
    scanner: Scanner,
    decoder: Decoder,
    token: Option<String>,
    shared: Shared,
}

impl Tap {
    pub(crate) fn new(token: Option<String>, shared: Shared) -> Self {
        Self { scanner: Scanner::default(), decoder: Decoder::default(), token, shared }
    }
}

/// The primary grid's cursor, or None on the alternate screen. A cursor
/// waiting to wrap is past its row's last cell, where the next text goes.
fn cursor<U: EventListener>(term: &Term<U>) -> Option<MarkAt> {
    if term.mode().contains(TermMode::ALT_SCREEN) {
        return None;
    }
    let grid = term.grid();
    let point = grid.cursor.point;
    let column = point.column.0 + usize::from(grid.cursor.input_needs_wrap);
    let column = u16::try_from(column).unwrap_or(u16::MAX);
    Some(MarkAt { row: grid[point.line].row_stamp().0, column })
}

impl<U: EventListener> PtyTap<U> for Tap {
    fn parse(&mut self, parser: &mut Processor, term: &mut Term<U>, mut bytes: &[u8]) {
        while let Some((end, payload)) = self.scanner.scan(bytes) {
            parser.advance(term, &bytes[..end]);
            bytes = &bytes[end..];
            if let Some(osc) = self.decoder.decode(&payload) {
                let mark = matches!(osc, Osc::Mark(_));
                if mark && parser.sync_bytes_count() > 0 {
                    // A synchronized update (mode 2026) holds the text before
                    // the mark: end it, so the cursor is where the mark is.
                    parser.stop_sync(term);
                }
                let at = mark.then(|| cursor(term)).flatten();
                lock(&self.shared).apply(osc, self.token.as_deref(), at);
            }
        }
        parser.advance(term, bytes);
    }
}

/// The working directory and who owns it: the foreground process's
/// (`/proc/PID/cwd`), or an OSC 7 report until that process changes.
#[derive(Debug, Default)]
pub(crate) struct Directory {
    pub(crate) path: Option<String>,
    /// The host of PATH, when not this machine.
    pub(crate) host: Option<String>,
    owner: Owner,
}

/// Who owns a terminal's directory.
#[derive(Debug, Default)]
enum Owner {
    /// The foreground process: `/proc/PID/cwd` is the directory.
    #[default]
    Process,
    /// An OSC 7 report, until the foreground (PID, CWD) differs from PROBE,
    /// the one seen when the report arrived.
    Report { probe: Option<(i32, String)> },
}

impl Directory {
    pub(crate) fn new(path: Option<String>) -> Self {
        Self { path, ..Self::default() }
    }

    /// Take PROBE and SIDEBAND's OSC 7 report, if any, as `update` does.
    pub(crate) fn adopt(&mut self, probe: Option<(i32, String)>, sideband: &Shared, local: &str) -> bool {
        let report = lock(sideband).reported_cwd.take();
        self.update(probe, report, local)
    }

    /// Take PROBE, the foreground process and its directory, and REPORT, an
    /// OSC 7 (path, host) not yet taken, LOCAL naming this machine; return
    /// whether the directory or its host changed. A report owns the
    /// directory until the probe differs from the one at its arrival, so a
    /// remote shell's directory survives the local `ssh` process's own.
    pub(crate) fn update(&mut self, probe: Option<(i32, String)>, report: Option<(String, Option<String>)>, local: &str) -> bool {
        let before = (self.path.clone(), self.host.clone());
        if let Some((path, host)) = report {
            self.host = host.filter(|host| !host.eq_ignore_ascii_case(local));
            self.path = Some(path);
            self.owner = Owner::Report { probe };
        } else if let Some(now) = probe
            && !matches!(&self.owner, Owner::Report { probe: Some(then) } if *then == now)
        {
            (self.path, self.host, self.owner) = (Some(now.1), None, Owner::Process);
        }
        before != (self.path.clone(), self.host.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alacritty_terminal::grid::SourceSpan;

    fn at(row: u64, column: u16) -> MarkAt {
        MarkAt { row, column }
    }

    #[test]
    fn marks_group_into_commands_and_count_finished_ones() {
        let mut side = Sideband::default();
        side.mark(Mark::Done(None), at(1, 0));
        side.mark(Mark::Prompt, at(1, 0));
        side.mark(Mark::Prompt, at(2, 0));
        side.mark(Mark::Input, at(2, 2));
        side.mark(Mark::Output, at(3, 0));
        side.mark(Mark::Done(Some(4)), at(5, 0));
        side.mark(Mark::Done(Some(9)), at(5, 0));
        side.mark(Mark::Prompt, at(5, 0));
        side.mark(Mark::Done(Some(0)), at(5, 2));
        assert_eq!(side.completions, [Some(4)]);
        let first = side.commands[0];
        assert_eq!((first.prompt, first.input, first.output, first.done, first.exit),
                   (Some(at(2, 0)), Some(at(2, 2)), Some(at(3, 0)), Some(at(5, 0)), Some(4)));
        assert_eq!(side.commands.len(), 2);
        for row in 0..100 {
            side.mark(Mark::Output, at(row, 0));
        }
        assert_eq!(side.commands.len(), MAX_COMMANDS);
        let published = side.publish(None);
        assert!(published.marks.is_some_and(|marks| marks.len() == MAX_COMMANDS));
        assert_eq!(published.completions, [Some(4)]);
        assert!(side.publish(None).completions.is_empty(), "completions are taken once");
    }

    #[test]
    fn every_completion_is_reported_in_order_and_bounded() {
        let mut side = Sideband::default();
        for exit in 0..3 {
            side.mark(Mark::Output, at(exit, 0));
            side.mark(Mark::Done(Some(i32::try_from(exit).unwrap())), at(exit, 1));
        }
        assert_eq!(side.publish(None).completions, [Some(0), Some(1), Some(2)]);
        for row in 0..100 {
            side.mark(Mark::Output, at(row, 0));
            side.mark(Mark::Done(Some(i32::try_from(row).unwrap())), at(row, 1));
        }
        let completions = side.publish(None).completions;
        assert_eq!((completions.len(), completions.first(), completions.last()), (MAX_COMMANDS, Some(&Some(36)), Some(&Some(99))));
    }

    #[test]
    fn resume_needs_the_ptys_token_and_notifications_are_taken_once() {
        let mut side = Sideband::default();
        let resume = Some(TerminalResume { command: Some("vim".into()), ..TerminalResume::default() });
        side.apply(Osc::Resume { token: "bad".into(), resume: resume.clone() }, Some("good"), None);
        assert_eq!(side.resume, None);
        side.apply(Osc::Resume { token: "bad".into(), resume: resume.clone() }, None, None);
        assert_eq!(side.resume, None);
        side.apply(Osc::Resume { token: "good".into(), resume: resume.clone() }, Some("good"), None);
        assert_eq!(side.resume, resume);
        side.apply(Osc::Notify(TerminalNotification { title: "t".into(), body: None }), None, None);
        assert_eq!(side.publish(None).notifications.len(), 1);
        assert!(side.publish(None).notifications.is_empty());
    }

    #[test]
    fn marks_follow_their_cells_through_a_reflow() {
        let mut side = Sideband::default();
        side.mark(Mark::Prompt, at(7, 0));
        side.mark(Mark::Input, at(7, 6));
        side.mark(Mark::Output, at(8, 0));
        let span = |old_row, old_column, new_column, columns| SourceSpan { old_row, old_column, new_column, columns };
        side.reflowed(&[
            ReflowedRow { id: 20, sources: vec![span(7, 0, 0, 4)], hard_break: None },
            ReflowedRow { id: 21, sources: vec![span(7, 4, 0, 4)], hard_break: Some(7) },
            ReflowedRow { id: 22, sources: Vec::new(), hard_break: Some(8) },
        ]);
        let command = side.commands[0];
        assert_eq!((command.prompt, command.input, command.output), (Some(at(20, 0)), Some(at(21, 2)), Some(at(22, 0))));
    }

    #[test]
    fn an_end_past_the_last_cell_stays_at_the_end_of_its_row_through_a_reflow() {
        let mut side = Sideband::default();
        side.mark(Mark::Output, at(7, 0));
        // Done after the row's last (8th) cell, with the cursor waiting to wrap.
        side.mark(Mark::Done(Some(0)), at(7, 8));
        let span = |old_row, old_column, new_column, columns| SourceSpan { old_row, old_column, new_column, columns };
        side.reflowed(&[
            ReflowedRow { id: 20, sources: vec![span(7, 0, 0, 5)], hard_break: None },
            ReflowedRow { id: 21, sources: vec![span(7, 5, 0, 3)], hard_break: Some(7) },
        ]);
        assert_eq!(side.commands[0].done, Some(at(21, 3)), "the end of the last span, not the first span");
    }

    fn term(columns: usize) -> Term<alacritty_terminal::event::VoidListener> {
        struct Size(usize);
        impl alacritty_terminal::grid::Dimensions for Size {
            fn total_lines(&self) -> usize { 4 }
            fn screen_lines(&self) -> usize { 4 }
            fn columns(&self) -> usize { self.0 }
        }
        Term::new(alacritty_terminal::term::Config::default(), &Size(columns), alacritty_terminal::event::VoidListener)
    }

    fn tapped(columns: usize, chunks: &[&[u8]]) -> (Sideband, Term<alacritty_terminal::event::VoidListener>) {
        let shared = Shared::default();
        let (mut tap, mut parser, mut term) = (Tap::new(None, shared.clone()), Processor::new(), term(columns));
        for chunk in chunks {
            tap.parse(&mut parser, &mut term, chunk);
        }
        let side = std::mem::take(&mut *lock(&shared));
        (side, term)
    }

    #[test]
    fn a_mark_after_the_last_column_is_past_it() {
        let (side, term) = tapped(4, &[b"\x1b]133;C\x07abcd\x1b]133;D;0\x07"]);
        let row = term.grid()[alacritty_terminal::index::Line(0)].row_stamp().0;
        assert_eq!(side.commands[0].done, Some(at(row, 4)));
    }

    #[test]
    fn a_mark_inside_a_synchronized_update_sees_the_text_before_it() {
        let (side, term) = tapped(8, &[b"\x1b[?2026hone\r\n", b"two\x1b]133;C\x07out\x1b[?2026l"]);
        let row = term.grid()[alacritty_terminal::index::Line(1)].row_stamp().0;
        assert_eq!(side.commands[0].output, Some(at(row, 3)));
    }

    /// A share a program's output names is kept nowhere, so nothing asks the
    /// system about it; a drive's folder is (osc.rs, W32-TERM-CWD-UNC).
    #[cfg(windows)]
    #[test]
    fn a_share_in_the_output_is_kept_nowhere() {
        let (side, _) = tapped(80, &[b"\x1b]9;9;\\\\box\\share\x07", b"\x1b]7;file:////box/share\x1b\\", b"\x1b]7;file://here//box/s\x07"]);
        assert_eq!(side.reported_cwd, None);
        let (side, _) = tapped(80, &[b"\x1b]9;9;\\\\box\\share\x07\x1b]9;9;C:\\Users\x07"]);
        assert_eq!(side.reported_cwd, Some(("C:/Users".into(), None)));
    }

    #[test]
    fn osc7_owns_the_directory_until_the_foreground_changes() {
        let mut dir = Directory::new(Some("/home/me".into()));
        let probe = |pid, path: &str| Some((pid, path.to_owned()));
        assert!(!dir.update(probe(10, "/home/me"), None, "here"));
        assert!(dir.update(probe(11, "/home/me"), Some(("/srv/app".into(), Some("box".into()))), "here"));
        assert_eq!((dir.path.as_deref(), dir.host.as_deref()), (Some("/srv/app"), Some("box")));
        assert!(!dir.update(probe(11, "/home/me"), None, "here"), "ssh's own directory does not win");
        assert!(dir.update(probe(10, "/home/me"), None, "here"), "the shell is back in front");
        assert_eq!((dir.path.as_deref(), dir.host.as_deref()), (Some("/home/me"), None));
        assert!(dir.update(None, Some(("/tmp".into(), Some("HERE".into()))), "here"));
        assert_eq!(dir.host, None, "this machine's own name is local");
    }
}
