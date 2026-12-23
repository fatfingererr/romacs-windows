//! What a terminal's helper asks of Windows: the program a shell's name
//! stands for, and the shell's end. The pseudoconsole itself is Alacritty's
//! (`alacritty_terminal::tty::windows`).
use super::{Terminal, Wake, serve};
use crate::terminal::{pipes_windows::Stream, proto::kind};
use alacritty_terminal::event_loop::Msg;
use romacs_record::record::Record;
use std::io::Read;
use std::path::{Path, PathBuf, absolute};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, LazyLock, OnceLock};
use std::time::Duration;

/// How a file begins that holds a command to run, where Unix has a script
/// for /bin/sh (`romacs-term--command-script`): the program and its arguments
/// follow, a NUL between each two, so no shell reads them.
const COMMAND: &[u8] = b"#!romacs-term-command\n";

/// The most of its input the terminal may have still to write to the console
/// before the pacer hands it more (`Pacer`): with the records on their way,
/// HELD and two records at most, for any time waited. The console host takes
/// what it is given whether the program reads or not; one that takes nothing
/// keeps the input where it is, and the reader, and the editor's queue
/// behind it, wait.
const HELD_INPUT: usize = 2 << 20;

/// The most input waiting in the pacer, or on its way to the terminal, before
/// the conversation's reader waits too, and the rest behind it in the
/// editor's bounded queue (`commands.rs`): more than one send the editor
/// takes, so one send never makes the reader wait.
const PACED_INPUT: usize = 8 << 20;

/// The longest a pacer's wait sleeps between looks at a lagging console or
/// a full pacer: a stall that lasts hours costs twenty looks a second for
/// each thread that waits (the pacer, the reader).
const MOST_NAP: Duration = Duration::from_millis(50);

/// The terminal's input given its event loop and not yet written to the
/// console (`EventLoop::set_unwritten`): a helper has one terminal.
static UNWRITTEN: LazyLock<Arc<AtomicUsize>> = LazyLock::new(Arc::default);

/// The conversation's pacer, started with its first input: a helper has one
/// conversation (`run`).
static PACER: OnceLock<Pacer> = OnceLock::new();

/// Input waiting for the console, which a thread of its own hands on in order.
/// When the helper's loop ends, so does its process (`run`), and with it a
/// reader that waits here.
struct Pacer {
    input: crossbeam_channel::Sender<Record>,
    /// Bytes given the pacer and not yet taken by the helper's loop
    /// (`taken`): waiting, or on their way to it.
    waiting: Arc<AtomicUsize>,
    /// The leave to hand the next input on, given back when the last is
    /// taken: one on its way at a time. The loop counts a record taken just
    /// before it gives the terminal it, so the event loop has at most its
    /// HELD and two records unwritten.
    credit: crossbeam_channel::Sender<()>,
    /// The most that may wait or be on its way.
    paced: usize,
}

/// Whether RECORD is input for the terminal, which the pacer paces.
fn is_input(record: &Record) -> bool {
    record.kind == kind::INPUT || record.kind == kind::INPUT_GEN
}

/// What the event loop counts its unwritten input in.
pub(super) fn unwritten() -> Arc<AtomicUsize> {
    Arc::clone(&UNWRITTEN)
}

/// RECORD when it goes on now: anything but input, which so overtakes the
/// input that waits, as a resize or a hang-up overtakes a terminal's unread
/// input. Input goes by the pacer, in order, while the console has no more
/// than [`HELD_INPUT`] of it to take; while more than [`PACED_INPUT`] of it
/// waits there, the conversation's reader (the caller, ID's on WAKE) waits.
/// Then what is behind it in the conversation, acknowledgments, resizes and
/// `CLOSE` with the rest, waits too, as long as the console takes nothing:
/// the screen is not published meanwhile, and the editor's close ends the
/// helper two seconds on (one ordered stream: no record passes another
/// still unread).
pub(super) fn pace(id: u64, wake: &crossbeam_channel::Sender<Wake>, record: Record) -> Option<Record> {
    if !is_input(&record) {
        return Some(record);
    }
    PACER.get_or_init(|| Pacer::start(id, wake.clone(), unwritten(), HELD_INPUT, PACED_INPUT)).admit(record);
    None
}

/// RECORD has reached the helper's loop, which gives it its terminal or,
/// with none, drops it: if input, its bytes leave the pacer's count.
pub(super) fn taken(record: &Record) {
    if let Some(pacer) = PACER.get().filter(|_| is_input(record)) {
        pacer.taken(record.payload.len());
    }
}

impl Pacer {
    /// Hand ID's input on to WAKE, in order, one at a time, each once the
    /// last is taken and UNWRITTEN is no more than HELD. Only a lagging
    /// console is waited for by polling; the next record after a taken one
    /// goes at once.
    fn start(id: u64, wake: crossbeam_channel::Sender<Wake>, unwritten: Arc<AtomicUsize>, held: usize, paced: usize) -> Self {
        let (input, records) = crossbeam_channel::unbounded::<Record>();
        let (credit, leave) = crossbeam_channel::bounded(1);
        let _ = credit.send(());
        std::thread::spawn(move || {
            for record in records {
                if leave.recv().is_err() {
                    break;
                }
                let mut nap = Duration::from_millis(1);
                while unwritten.load(Ordering::Acquire) > held {
                    std::thread::sleep(nap);
                    nap = (nap * 2).min(MOST_NAP);
                }
                if wake.send(Wake::Record(id, record, Vec::new())).is_err() {
                    break;
                }
            }
        });
        Self { input, waiting: Arc::default(), credit, paced }
    }

    /// Queue RECORD, first waiting while it would take what waits past the
    /// most (one alone always goes).
    fn admit(&self, record: Record) {
        let size = record.payload.len();
        let mut nap = Duration::from_millis(1);
        loop {
            let waiting = self.waiting.load(Ordering::Acquire);
            if waiting == 0 || waiting.saturating_add(size) <= self.paced {
                break;
            }
            std::thread::sleep(nap);
            nap = (nap * 2).min(MOST_NAP);
        }
        self.waiting.fetch_add(size, Ordering::AcqRel);
        if self.input.send(record).is_err() {
            self.taken(size);
        }
    }

    /// SIZE bytes reached the helper's loop: their count goes, and the leave
    /// to hand the next on comes back.
    fn taken(&self, size: usize) {
        let _ = self.waiting.fetch_update(Ordering::AcqRel, Ordering::Acquire, |n| Some(n.saturating_sub(size)));
        let _ = self.credit.try_send(());
    }
}

/// Run a helper for SHELL (empty for the user's command prompt) until closed.
///
/// # Errors
/// Returns an error if the conversation is missing or spawning the shell fails.
pub fn run(shell: &str) -> Result<(), String> {
    let talk = Stream::standard().map_err(|_| "a terminal helper needs its conversation at its standard input and output")?;
    let (wake, woken) = crossbeam_channel::unbounded();
    let _ = wake.send(Wake::Conversation(talk));
    serve(shell, None, &wake, &woken)
}

/// The command line of the program SHELL stands for in the terminal's FOLDER.
pub(super) fn shell_line(shell: &str, folder: Option<&Path>) -> Result<String, String> {
    let argv = match command_file(Path::new(shell)) {
        Some(argv) => argv,
        None => vec![program(shell, folder)?.into_os_string().into_encoded_bytes()],
    };
    romacs_vm::host::program_line(&argv[0], &argv[1..]).map_err(|error| error.to_string())
}

/// The program and arguments in FILE, when it is a command's. It is removed,
/// as the script removes itself.
fn command_file(file: &Path) -> Option<Vec<Vec<u8>>> {
    let mut head = [0; COMMAND.len()];
    std::fs::File::open(file).ok()?.read_exact(&mut head).ok()?;
    if head != COMMAND {
        return None;
    }
    let text = std::fs::read(file).ok()?;
    let _ = std::fs::remove_file(file);
    Some(text[COMMAND.len()..].split(|&byte| byte == 0).map(<[u8]>::to_vec).collect())
}

/// Whether FILE can be run: a file, or the alias of a program from the Store,
/// which starts but does not open.
fn is_program(file: &Path) -> bool {
    file.is_file() || file.symlink_metadata().is_ok_and(|data| data.is_file())
}

/// The program SHELL names, by its path, read in FOLDER, or on PATH, with a
/// suffix a program has here; the user's command prompt (ComSpec) when empty.
/// A bare name is never looked for in FOLDER.
fn program(shell: &str, folder: Option<&Path>) -> Result<PathBuf, String> {
    if shell.is_empty() {
        return std::env::var_os("ComSpec").map(PathBuf::from).ok_or_else(|| "Windows names no command prompt (ComSpec)".into());
    }
    let suffixes = std::env::var("PATHEXT").unwrap_or_else(|_| ".COM;.EXE;.BAT;.CMD".into());
    let suffixes: Vec<&str> = suffixes.split(';').filter(|suffix| !suffix.is_empty()).collect();
    let whole = suffixes.iter().any(|suffix| shell.to_ascii_lowercase().ends_with(&suffix.to_ascii_lowercase()));
    let names: Vec<String> = if whole { vec![shell.into()] } else { suffixes.iter().map(|suffix| format!("{shell}{suffix}")).collect() };
    let folders = if shell.contains(['/', '\\']) {
        vec![folder.map(Path::to_path_buf).unwrap_or_default()]
    } else {
        std::env::var_os("PATH").map(|path| std::env::split_paths(&path).filter(|folder| folder.is_absolute()).collect()).unwrap_or_default()
    };
    folders.iter().flat_map(|folder| names.iter().map(|name| folder.join(name))).find(|file| is_program(file))
        .and_then(|file| absolute(file).ok()).ok_or_else(|| "no such program".into())
}

impl Terminal {
    /// Whether the shell runs nothing. Where another program's folder is, no
    /// call of Windows's says: a terminal's is what its shell reports.
    pub(super) fn probe(&self) -> (bool, Option<(i32, String)>) {
        (self.running && self.child.as_ref().is_some_and(|session| session.is_alone()), None)
    }

    /// Hang up, and end a shell that is still there a second later.
    pub(super) fn shutdown(&mut self) {
        let Some(session) = self.child.take() else { return };
        session.hang_up();
        if self.finished.recv_timeout(Duration::from_secs(1)).is_err() {
            session.kill();
            let _ = self.channel.send(Msg::Shutdown);
            let _ = self.finished.recv_timeout(Duration::from_millis(500));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Input waits, in order, while the console has more than HELD_INPUT of
    /// it to take; what is not input goes on at once. The one test of the
    /// process's own pacer (the others make pacers of their own).
    #[test]
    fn input_waits_in_order_for_the_console_and_nothing_else_does() {
        let (wake, woken) = crossbeam_channel::unbounded();
        let record = |kind, byte: u8| Record { seq: 0, class: crate::terminal::proto::CLASS, kind, payload: vec![byte] };
        UNWRITTEN.store(HELD_INPUT + 1, Ordering::Release);
        assert!(pace(7, &wake, record(kind::INPUT, 1)).is_none());
        assert!(pace(7, &wake, record(kind::INPUT_GEN, 2)).is_none());
        assert!(pace(7, &wake, record(kind::ACK, 3)).is_some(), "an acknowledgment waited");
        assert!(woken.recv_timeout(Duration::from_millis(300)).is_err(), "input went while the console lagged");
        UNWRITTEN.store(HELD_INPUT, Ordering::Release);
        for byte in [1, 2] {
            let Ok(Wake::Record(7, came, _)) = woken.recv_timeout(Duration::from_secs(5)) else { panic!("input {byte} did not come") };
            assert_eq!(came.payload, [byte], "input out of order");
            assert!(woken.recv_timeout(Duration::from_millis(100)).is_err(), "a second input went before the first was taken");
            taken(&came);
        }
    }

    fn input(n: u16) -> Record {
        let mut payload = vec![0; 1024];
        payload[..2].copy_from_slice(&n.to_le_bytes());
        Record { seq: 0, class: crate::terminal::proto::CLASS, kind: kind::INPUT, payload }
    }

    /// A console that takes nothing, across more than two of the ten-second
    /// waits after which the pacer once handed input on regardless: input
    /// keeps coming, none goes past the console's held bytes, what waits stays
    /// within its bound, and the reader waits. Then the console takes input:
    /// all of it comes, in order, and the counts are back to nothing.
    #[test]
    fn a_console_that_takes_nothing_holds_all_input_bounded_and_loses_none() {
        let (wake, woken) = crossbeam_channel::unbounded();
        let console = Arc::new(AtomicUsize::new(1025));
        let pacer = Arc::new(Pacer::start(9, wake, Arc::clone(&console), 1024, 4096));
        let (giver, given) = (Arc::clone(&pacer), Arc::new(AtomicUsize::new(0)));
        let count = Arc::clone(&given);
        let reader = std::thread::spawn(move || {
            for n in 0..64 {
                giver.admit(input(n));
                count.fetch_add(1, Ordering::AcqRel);
            }
        });
        let stalled = std::time::Instant::now();
        while stalled.elapsed() < Duration::from_secs(21) {
            assert!(woken.recv_timeout(Duration::from_millis(250)).is_err(), "input went past a console that takes nothing, after {:?}", stalled.elapsed());
            assert!(pacer.waiting.load(Ordering::Acquire) <= 4096, "more than the bound waits");
            assert!(given.load(Ordering::Acquire) <= 4, "the reader did not wait");
        }
        assert_eq!(given.load(Ordering::Acquire), 4, "the reader did not fill the bound");
        console.store(0, Ordering::Release);
        for n in 0..64u16 {
            let Ok(Wake::Record(9, came, _)) = woken.recv_timeout(Duration::from_secs(5)) else { panic!("input {n} lost") };
            assert_eq!(came.payload[..2], n.to_le_bytes(), "input out of order");
            pacer.taken(came.payload.len());
        }
        reader.join().unwrap();
        assert_eq!(pacer.waiting.load(Ordering::Acquire), 0, "the count did not come back to nothing");
    }

    /// A record handed on counts until the helper's loop takes it: with the
    /// console free and nothing taken, one goes, and the reader waits at the
    /// bound with the rest.
    #[test]
    fn input_on_its_way_counts_until_taken() {
        let (wake, woken) = crossbeam_channel::unbounded();
        let pacer = Arc::new(Pacer::start(5, wake, Arc::new(AtomicUsize::new(0)), 1024, 4096));
        let (giver, given) = (Arc::clone(&pacer), Arc::new(AtomicUsize::new(0)));
        let count = Arc::clone(&given);
        let reader = std::thread::spawn(move || {
            for n in 0..8 {
                giver.admit(input(n));
                count.fetch_add(1, Ordering::AcqRel);
            }
        });
        let Ok(Wake::Record(5, first, _)) = woken.recv_timeout(Duration::from_secs(5)) else { panic!("nothing went") };
        assert_eq!(first.payload[..2], 0u16.to_le_bytes());
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while given.load(Ordering::Acquire) < 4 {
            assert!(std::time::Instant::now() < deadline, "the reader did not fill the bound");
            std::thread::sleep(Duration::from_millis(10));
        }
        std::thread::sleep(Duration::from_millis(200));
        // Four admitted, the one on its way among them: had it left the count
        // when handed on, a fifth would have come in.
        assert_eq!(given.load(Ordering::Acquire), 4, "the one on its way left the count");
        assert_eq!(pacer.waiting.load(Ordering::Acquire), 4096);
        assert!(woken.try_recv().is_err(), "a second went before the first was taken");
        pacer.taken(first.payload.len());
        for n in 1..8u16 {
            let Ok(Wake::Record(5, came, _)) = woken.recv_timeout(Duration::from_secs(5)) else { panic!("input {n} lost") };
            assert_eq!(came.payload[..2], n.to_le_bytes());
            pacer.taken(came.payload.len());
        }
        reader.join().unwrap();
    }

    #[test]
    fn a_shell_is_found_by_path_or_on_path_and_never_in_the_folder() {
        let comspec = std::env::var("ComSpec").unwrap();
        let line = format!("\"{comspec}\"").to_lowercase();
        assert_eq!(shell_line("", None).unwrap().to_lowercase(), line);
        for name in ["cmd", "cmd.exe", "CMD.EXE", &comspec, &comspec.replace('\\', "/")] {
            assert_eq!(shell_line(name, None).unwrap().to_lowercase(), line, "{name}");
        }
        assert!(shell_line("no-such-program-here", None).is_err());
        let folder = tempfile::tempdir().unwrap();
        std::fs::write(folder.path().join("tool-here.exe"), "").unwrap();
        assert!(shell_line("tool-here", Some(folder.path())).is_err(), "a bare name was looked for in the folder");
        assert!(shell_line("./tool-here", Some(folder.path())).unwrap().to_lowercase().ends_with("tool-here.exe\""));
    }

    /// PowerShell 7 can be one. Windows makes them, and no test can: those here are asked for.
    #[test]
    fn a_program_from_the_store_is_found_by_its_alias() {
        let aliases = PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap()).join("Microsoft/WindowsApps");
        let names = std::fs::read_dir(aliases).into_iter().flatten().map(|entry| entry.unwrap().path());
        let names: Vec<PathBuf> = names.filter(|file| file.extension().is_some_and(|suffix| suffix == "exe") && file.metadata().is_err()).collect();
        println!("{} aliases", names.len());
        for file in names {
            assert!(program(file.to_str().unwrap(), None).is_ok(), "{}", file.display());
        }
        let folder = tempfile::tempdir().unwrap();
        std::fs::create_dir(folder.path().join("a.exe")).unwrap();
        assert!(program("./a.exe", Some(folder.path())).is_err(), "a folder is no program");
    }

    #[test]
    fn a_command_file_gives_its_arguments_whole_and_goes() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("a command");
        let comspec = std::env::var("ComSpec").unwrap();
        let argv = [comspec.as_str(), "two words", "a\"b", "", "c:\\end\\", "漢 %PATH% & $(x)"];
        std::fs::write(&file, [COMMAND, argv.join("\0").as_bytes()].concat()).unwrap();
        let line = shell_line(file.to_str().unwrap(), None).unwrap();
        assert_eq!(line, format!("\"{comspec}\" \"two words\" a\\\"b \"\" c:\\end\\ \"漢 %PATH% & $(x)\""));
        assert!(!file.exists());
    }

    /// cmd.exe reads a batch file's line: its arguments go by the rule for that.
    #[test]
    fn a_batch_file_runs_by_the_full_path_of_cmd() {
        let folder = tempfile::tempdir().unwrap();
        let (script, file) = (folder.path().join("run me.cmd"), folder.path().join("command"));
        std::fs::write(&script, "").unwrap();
        std::fs::write(&file, [COMMAND, script.to_str().unwrap().as_bytes(), b"\0a&calc"].concat()).unwrap();
        let line = shell_line(file.to_str().unwrap(), None).unwrap();
        assert!(line.to_lowercase().contains("\\system32\\cmd.exe\" /e:on /v:off /d /c "), "{line}");
        assert!(line.starts_with('"') && line.ends_with("run me.cmd\" \"a&calc\"\""), "{line}");
    }
}
