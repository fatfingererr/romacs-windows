//! `terminal_service.rs`'s promises on Windows: a real helper, and a real
//! shell on a pseudoconsole. The programs are Windows's own. What a command
//! line echoes is told from what it prints by a caret: `DO^NE` prints `DONE`.
//! A folder cannot be removed while a process is in it, nor a file while one
//! writes it: so the tests know, with no process named, what has ended.
#![cfg(windows)]
use romacs_vm::{TerminalAttachStatus, TerminalBatch, TerminalHost, TerminalInputState, TerminalNotification, TerminalPublication};
use romacs_vm_gui::{host_wait, terminal::{proto, service::Service}};
use std::path::Path;
use std::time::{Duration, Instant};

/// A start here can be slow; no promise is about it.
const LONG: Duration = Duration::from_secs(40);

#[derive(Default)]
struct View {
    text: String,
    state: TerminalInputState,
    last: Option<TerminalBatch>,
    titles: Vec<String>,
    clips: Vec<String>,
    bell: u64,
    completions: Vec<Option<i32>>,
    notifications: Vec<TerminalNotification>,
    links: Vec<String>,
}

impl View {
    fn pump(&mut self, service: &mut Service, id: u64) {
        service.changed_sessions();
        while let TerminalPublication::Delta(batch) = service.publication(id).unwrap() {
            service.published(id, batch.revision, true).unwrap();
            self.titles.extend(batch.title.clone());
            self.clips.extend(batch.clipboard.clone());
            self.bell = self.bell.max(batch.bell);
            self.completions.extend(batch.sideband.completions.iter().copied());
            self.notifications.extend(batch.sideband.notifications.iter().cloned());
            self.links.extend(batch.grids.iter().flat_map(|grid| &grid.links).map(|run| run.uri.to_string()));
            self.last = Some(*batch);
        }
        self.state = service.input_state(id).unwrap();
        self.text = service.projected_text(id).unwrap();
    }

    fn wait(&mut self, service: &mut Service, id: u64, what: &str, ready: impl Fn(&Self) -> bool) {
        let deadline = Instant::now() + LONG;
        loop {
            self.pump(service, id);
            if ready(self) { return; }
            assert!(Instant::now() < deadline, "{what}: {:?} {:?}", self.state, self.text);
            let _ = service.ready().recv_timeout(Duration::from_millis(15));
        }
    }

    /// Wait for a line of its own that says LINE.
    fn line(&mut self, service: &mut Service, id: u64, line: &str) {
        self.wait(service, id, line, |view| view.text.lines().any(|had| had.trim_end() == line));
    }
}

fn shell_in(service: &mut Service, shell: &str, folder: &Path, columns: u16, rows: u16) -> (u64, View) {
    let id = service.create(shell, folder.to_str().unwrap(), columns, rows).unwrap();
    let mut view = View::default();
    view.wait(service, id, "a prompt", |view| view.text.trim_end().ends_with('>') && view.state.shell_foreground);
    (id, view)
}

/// Retry WORK until it is done, SECONDS at most.
fn soon(what: &str, seconds: u64, mut work: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(seconds);
    while !work() {
        assert!(Instant::now() < deadline, "{what}, after {seconds} s");
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn a_shell_has_its_size_is_resized_interrupted_and_heard_to_the_end() {
    let home = tempfile::tempdir().unwrap();
    let mut service = Service::new();
    let (id, mut view) = shell_in(&mut service, "cmd", home.path(), 60, 12);
    let numbers = |view: &View| view.text.split_whitespace().filter_map(|word| word.parse::<u32>().ok()).collect::<Vec<_>>();
    service.send(id, b"mode con & echo SIZED-^1\r").unwrap();
    view.line(&mut service, id, "SIZED-1");
    assert!([12, 60].iter().all(|side| numbers(&view).contains(side)), "{}", view.text);
    service.resize(id, 72, 15).unwrap();
    service.send(id, b"mode con & echo SIZED-^2\r").unwrap();
    view.line(&mut service, id, "SIZED-2");
    assert!([15, 72].iter().all(|side| numbers(&view).contains(side)), "{}", view.text);

    // Ctrl-C ends what the shell runs, and not the shell.
    service.send(id, b"ping -t 127.0.0.1\r").unwrap();
    view.wait(&mut service, id, "replies", |view| view.text.matches("TTL").count() > 1 && !view.state.shell_foreground);
    service.send(id, &[3]).unwrap();
    view.wait(&mut service, id, "the prompt again", |view| view.state.shell_foreground && view.text.trim_end().ends_with('>'));
    service.send(id, b"echo INTER^RUPTED & echo LAST^-WORDS & exit 3\r").unwrap();
    view.wait(&mut service, id, "its end", |view| !view.state.running);
    for said in ["INTERRUPTED", "LAST-WORDS"] {
        assert!(view.text.lines().any(|line| line.trim_end() == said), "{said}: {}", view.text);
    }
    assert!(service.send(id, b"x").is_err());
    // A size that comes too late changes nothing.
    let text = view.text.clone();
    service.resize(id, 40, 9).unwrap();
    assert_eq!(service.projected_text(id).unwrap(), text);
    service.close(id).unwrap();
    assert!(service.close(id).is_err() && service.publication(id).is_err());
}

/// The lines numbered FROM up to the end of TEXT, in order, none missing.
fn whole(text: &str, last: usize) -> usize {
    let numbers: Vec<usize> = text.lines().filter_map(|line| line.strip_prefix("line-")?.split(' ').next()?.parse().ok()).collect();
    assert_eq!(numbers.last(), Some(&last), "the last line is not there");
    assert!(numbers.windows(2).all(|pair| pair[1] == pair[0] + 1), "lines are missing");
    numbers.len()
}

#[test]
fn a_burst_arrives_whole_with_nothing_typed_after_it() {
    const LINES: usize = 40_000;
    let home = tempfile::tempdir().unwrap();
    let long: String = (1..=LINES).map(|n| format!("line-{n} {}\r\n", "x".repeat(50))).collect();
    std::fs::write(home.path().join("long.txt"), long).unwrap();
    let mut service = Service::new();
    let (id, mut view) = shell_in(&mut service, "cmd", home.path(), 80, 24);
    // Sizes change under it: each is the last the program sees.
    service.send(id, b"type long.txt\r").unwrap();
    for n in 0..40 {
        service.resize(id, 80, 20 + n % 5).unwrap();
        view.pump(&mut service, id);
    }
    view.wait(&mut service, id, "all of it", |view| view.text.contains(&format!("line-{LINES} ")) && view.state.shell_foreground);
    service.close(id).unwrap();

    // And when the shell ends as it has said it, with no more to wake anyone.
    let (id, mut view) = shell_in(&mut service, "cmd", home.path(), 80, 24);
    service.send(id, b"type long.txt & exit\r").unwrap();
    view.wait(&mut service, id, "its end", |view| !view.state.running);
    assert!(whole(&view.text, LINES) > 9_000, "the history is short");
    service.close(id).unwrap();
}

#[test]
fn closing_ends_the_shell_and_what_runs_beside_it() {
    let home = tempfile::tempdir().unwrap();
    let held = home.path().join("held.txt");
    let mut service = Service::new();
    let (id, mut view) = shell_in(&mut service, "cmd", home.path(), 80, 12);
    service.send(id, b"start /b ping -n 100 127.0.0.1 > held.txt\r").unwrap();
    soon("the background program writes", 20, || held.metadata().is_ok_and(|file| file.len() > 0));
    service.send(id, b"echo BE^SIDE\r").unwrap();
    view.line(&mut service, id, "BESIDE");
    assert!(std::fs::remove_file(&held).is_err(), "the program does not hold its file: the test proves nothing");
    let asked = Instant::now();
    service.close(id).unwrap();
    assert!(asked.elapsed() < Duration::from_millis(500), "a close waits: {:?}", asked.elapsed());
    soon("the shell and the program beside it end", 8, || std::fs::remove_dir_all(home.path()).is_ok());
}

/// One that writes without end is closed as soon.
#[test]
fn closing_under_endless_output_ends_it() {
    let home = tempfile::tempdir().unwrap();
    std::fs::write(home.path().join("loop.cmd"), "@echo off\r\n:more\r\necho more and more and more and more\r\ngoto more\r\n").unwrap();
    let mut service = Service::new();
    let (id, mut view) = shell_in(&mut service, "cmd", home.path(), 80, 12);
    service.send(id, b".\\loop.cmd\r").unwrap();
    view.wait(&mut service, id, "output", |view| view.text.matches("more and more").count() > 100);
    // Nobody reads any more: what is published waits for an answer that never comes.
    std::thread::sleep(Duration::from_millis(300));
    service.close(id).unwrap();
    soon("the shell ends", 8, || std::fs::remove_dir_all(home.path()).is_ok());
}

/// Dropping the service, as an editor that ends does, is a close too.
#[test]
fn a_session_dropped_ends_its_shell() {
    let home = tempfile::tempdir().unwrap();
    let mut service = Service::new();
    let _ = shell_in(&mut service, "cmd", home.path(), 80, 12);
    drop(service);
    soon("the shell ends", 8, || std::fs::remove_dir_all(home.path()).is_ok());
}

#[test]
fn only_the_shell_is_in_its_folder() {
    let home = tempfile::tempdir().unwrap();
    let folder = home.path().join("空 folder with spaces");
    std::fs::create_dir(&folder).unwrap();
    let mut service = Service::new();
    let (id, mut view) = shell_in(&mut service, "cmd", &folder, 100, 12);
    assert!(view.text.trim_end().ends_with("空 folder with spaces>"), "{}", view.text);
    assert!(std::fs::remove_dir(&folder).is_err());
    service.send(id, b"cd ..\r").unwrap();
    soon("the folder is let go", 10, || { view.pump(&mut service, id); std::fs::remove_dir(&folder).is_ok() });
    service.close(id).unwrap();
}

#[test]
fn an_empty_name_is_the_users_command_prompt_and_powershell_is_found_by_name() {
    let home = tempfile::tempdir().unwrap();
    let mut service = Service::new();
    let (id, mut view) = shell_in(&mut service, "", home.path(), 120, 8);
    let comspec = std::env::var("ComSpec").unwrap().to_lowercase();
    service.send(id, b"echo =%CMDCMDLINE%= %TERM_PROGRAM%\r").unwrap();
    view.wait(&mut service, id, &comspec, |view| view.text.to_lowercase().contains(&format!("=\"{comspec}\" = romacs")) || view.text.to_lowercase().contains(&format!("=\"{comspec}\"= romacs")));
    service.close(id).unwrap();

    let (id, mut view) = shell_in(&mut service, "powershell", home.path(), 100, 12);
    service.send(id, b"Write-Output \"two $(1+1) \xe6\xbc\xa2 $([char]0x5b57)\"\r").unwrap();
    view.line(&mut service, id, "two 2 漢 字");
    service.send(id, b"Start-Sleep 100\r").unwrap();
    std::thread::sleep(Duration::from_secs(1));
    let asked = Instant::now();
    service.send(id, &[3]).unwrap();
    view.wait(&mut service, id, "the prompt again", |view| view.text.contains("Start-Sleep 100") && view.text.trim_end().ends_with('>'));
    assert!(asked.elapsed() < Duration::from_secs(10));
    service.close(id).unwrap();

    // No such program: the terminal ends, and the next is none the worse.
    let id = service.create("no-such-program-here", home.path().to_str().unwrap(), 80, 8).unwrap();
    view.wait(&mut service, id, "its end", |view| !view.state.running);
    service.close(id).unwrap();
    assert!(service.create("cmd", home.path().join("not there").to_str().unwrap(), 80, 8).is_err());
}

#[test]
fn what_a_program_reports_reaches_the_session() {
    let home = tempfile::tempdir().unwrap();
    let said = concat!(
        "\x1b]133;A\x07P> \x1b]133;B\x07cmd\r\n\x1b]133;C\x07OUT1\r\nOUT2\r\n\x1b]133;D;3\x07\x1b]133;A\x07\x1b]133;C\x07X\r\n\x1b]133;D;5\x07",
        "\x1b]8;;https://example.org/\x07LINK\x1b]8;;\x07\r\n\x1b]7501;state=working;msg=hi;progress=40\x1b\\\x1b]9;4;1;50\x07\x1b]9;agent: done\x07",
        "\x1b]7577;token=wrong;cmd=rm\x07\x1b[6 q\x1b]52;c;aGVsbG8=\x07\x07\x1b[31mRED\x1b[0m SAID\r\n");
    std::fs::write(home.path().join("said.txt"), said).unwrap();
    std::fs::write(home.path().join("title.txt"), "\x1b]2;romacs-v3\x07").unwrap();
    std::fs::write(home.path().join("here.txt"), "\x1b]9;9;\"C:\\Windows\\System32\"\x1b\\HERE\r\n").unwrap();
    std::fs::write(home.path().join("there.txt"), "\x1b]7;file://otherhost/srv/x%20y\x07THERE\r\n").unwrap();
    std::fs::write(home.path().join("again.txt"), "\x1b]7;file:///C:/Windows\x07AGAIN\r\n").unwrap();
    let mut service = Service::new();
    let (id, mut view) = shell_in(&mut service, "cmd", home.path(), 80, 24);
    service.send(id, b"cls & type said.txt\r").unwrap();
    view.line(&mut service, id, "RED SAID");
    view.wait(&mut service, id, "the rest", |view| view.completions.len() > 1 && !view.clips.is_empty() && view.bell > 0);
    let side = view.last.clone().unwrap().sideband;
    assert_eq!(view.completions, [Some(3), Some(5)], "both commands of one write, in order");
    let command = side.commands.iter().find(|command| command.exit == Some(3)).copied().unwrap();
    assert_eq!(&view.text[command.prompt.unwrap()..command.input.unwrap()], "P> ");
    assert_eq!(&view.text[command.output.unwrap()..command.done.unwrap()], "OUT1\nOUT2\n");
    let status = side.status.clone().unwrap();
    assert_eq!((status.state.name(), status.message.as_deref(), status.progress), ("working", Some("hi"), Some(40)));
    assert_eq!(side.progress.map(|progress| (progress.state.name(), progress.percent)), Some(("normal", Some(50))));
    assert!(side.resume.is_none(), "a token that is not this terminal's");
    assert_eq!(view.notifications, [TerminalNotification { title: "agent".into(), body: Some("done".into()) }]);
    assert!(view.links.iter().any(|link| link == "https://example.org/"), "{:?}", view.links);
    assert_eq!(view.clips, ["hello"]);
    assert!(view.bell >= 1);
    assert_eq!(view.state.cursor_shape, romacs_vm::TerminalCursorShape::Beam);
    // The keys a program asks for are known, so they are sent so.
    std::fs::write(home.path().join("keys.txt"), "\x1b[>1uKEYS\r\n").unwrap();
    std::fs::write(home.path().join("plain.txt"), "\x1b[<1uPLAIN\r\n").unwrap();
    for (file, flags) in [("keys", romacs_vm::KITTY_DISAMBIGUATE), ("plain", 0)] {
        service.send(id, format!("type {file}.txt\r").as_bytes()).unwrap();
        view.wait(&mut service, id, file, |view| view.state.kitty_flags == flags);
    }
    // cmd gives the window a title of its own for each command typed, but not for a batch file's.
    std::fs::write(home.path().join("title.cmd"), "@type title.txt\r\n@pause >nul\r\n").unwrap();
    service.send(id, b".\\title.cmd\r").unwrap();
    view.wait(&mut service, id, "its title", |view| view.titles.iter().any(|title| title == "romacs-v3"));
    // A pause that only now begins forgets the keys typed before it.
    soon("the prompt again", 20, || {
        service.send(id, b" ").unwrap();
        view.pump(&mut service, id);
        view.text.trim_end().ends_with('>')
    });
    for (file, word, path, host) in [("here", "HERE", "C:/Windows/System32", None), ("there", "THERE", "/srv/x y", Some("otherhost")), ("again", "AGAIN", "C:/Windows", None)] {
        service.send(id, format!("type {file}.txt\r").as_bytes()).unwrap();
        view.line(&mut service, id, word);
        view.wait(&mut service, id, path, |view| view.last.as_ref().is_some_and(|batch| batch.cwd.as_deref() == Some(path)));
        assert_eq!(view.last.as_ref().unwrap().sideband.cwd_host.as_deref(), host);
    }
    service.close(id).unwrap();
}

#[test]
fn the_other_screen_comes_and_goes_and_input_for_the_old_one_is_dropped() {
    let home = tempfile::tempdir().unwrap();
    std::fs::write(home.path().join("on.txt"), "\x1b[?1049hOTHER SCREEN").unwrap();
    std::fs::write(home.path().join("off.txt"), "\x1b[?1049l").unwrap();
    let mut service = Service::new();
    let (id, mut view) = shell_in(&mut service, "cmd", home.path(), 80, 12);
    let first = view.state.screen_gen;
    service.send(id, b"echo KE^PT & type on.txt\r").unwrap();
    view.wait(&mut service, id, "the other screen", |view| view.state.alternate_screen && view.text.contains("OTHER SCREEN"));
    assert!(view.state.screen_gen > first && !view.text.contains("KEPT"));
    assert!(!service.send_on_screen(id, false, first, b"echo STA^LE\r").unwrap());
    service.send(id, b"type off.txt & echo BA^CK\r").unwrap();
    view.wait(&mut service, id, "the first screen", |view| !view.state.alternate_screen && view.text.contains("BACK"));
    assert!(view.text.contains("KEPT") && !view.text.contains("STALE") && !view.text.contains("OTHER SCREEN"), "{}", view.text);
    service.close(id).unwrap();
}

#[test]
fn closing_the_last_real_terminal_returns_editor_waits_to_idle() {
    let service = Service::new();
    let ready = service.ready();
    let mut vm = romacs_vm::Vm::new();
    vm.set_frame_geometry(800, 600, 20, 10).unwrap();
    vm.set_terminal_host(Some(Box::new(service))).unwrap();
    vm.eval_source("(set-buffer (get-buffer-create \"closing-terminal\")) (setq closing-id (romacs--term-create \"cmd\" \"c:/\" 80 8))").unwrap();
    vm.poll_terminal_output().unwrap();
    vm.eval_source("(romacs--term-close closing-id)").unwrap();
    let (_keys, input) = crossbeam_channel::bounded(1);
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        assert!(Instant::now() < deadline, "LAST_TERMINAL_CLOSE_MUST_RETURN_TO_IDLE");
        assert!(!vm.poll_terminal_output().unwrap());
        match host_wait::wait(&input, &ready, Some(Duration::from_millis(50)), &[]) {
            host_wait::Wake::Native => {}
            host_wait::Wake::Timeout => break,
            _ => panic!("no keyboard or close event was sent"),
        }
    }
    assert!(!vm.has_terminals());
    assert!(ready.is_empty());
}

#[test]
fn rejects_invalid_dimensions_and_unknown_sessions() {
    let mut service = Service::new();
    assert!(service.create("cmd", "c:/", 0, 0).is_err());
    assert!(service.create("cmd", "c:/", 1, 4).is_err());
    assert!(service.publication(0).is_err());
    assert!(service.send(0, b"").is_err());
    assert!(service.resize(0, 20, 4).is_err());
    assert!(service.close(0).is_err());
}

#[test]
fn native_readiness_delivers_final_output_without_timer_polling() {
    let home = tempfile::tempdir().unwrap();
    std::fs::write(home.path().join("run.cmd"), "@echo EVENT_READY\r\n@set /p answer=\r\n@echo EVENT_FINAL\r\n@exit\r\n").unwrap();
    let mut service = Service::new();
    let ready = service.ready();
    let (id, mut view) = shell_in(&mut service, "cmd", home.path(), 80, 8);
    service.send(id, b".\\run.cmd\r").unwrap();
    let deadline = Instant::now() + LONG;
    let mut resumed = false;
    while view.state.running {
        ready.recv_timeout(deadline.saturating_duration_since(Instant::now())).expect("NATIVE_OUTPUT_MUST_WAKE_WAITER");
        view.pump(&mut service, id);
        if !resumed && view.text.contains("EVENT_READY") {
            service.send(id, b"go\r").unwrap();
            resumed = true;
        }
    }
    assert!(resumed && view.text.contains("EVENT_FINAL"), "EXIT_WAKE_MUST_INCLUDE_DRAINED_OUTPUT");
    service.close(id).unwrap();
}

/// `terminal_service.rs` reads the same source: no new wait on a helper.
#[test]
fn the_session_never_asks_its_helper_and_waits() {
    let source = include_str!("../src/terminal/service.rs");
    assert_eq!(source.matches("channel::receive(").count(), 2, "a new read of a helper's pipe");
    assert_eq!(source.matches("set_read_timeout(").count(), 2, "a new bounded wait on a helper");
}

/// A program of any name, in a folder of any name.
#[test]
fn a_shell_s_own_name_is_whole() {
    let home = tempfile::tempdir().unwrap();
    let shell = home.path().join("殼 & 100% (x86)").join("my ^shell.exe");
    std::fs::create_dir(shell.parent().unwrap()).unwrap();
    std::fs::copy(std::env::var("ComSpec").unwrap(), &shell).unwrap();
    let mut service = Service::new();
    let (id, mut view) = shell_in(&mut service, shell.to_str().unwrap(), home.path(), 160, 8);
    service.send(id, b"echo THE^RE\r").unwrap();
    view.line(&mut service, id, "THERE");
    assert!(std::fs::remove_file(&shell).is_err(), "another program runs");
    service.close(id).unwrap();
}

/// Keys sent in a tight loop, as an agent sends them, all arrive, in order.
#[test]
fn many_keys_in_a_row_are_all_typed() {
    let home = tempfile::tempdir().unwrap();
    let mut service = Service::new();
    let (id, mut view) = shell_in(&mut service, "cmd", home.path(), 1000, 8);
    let word: String = ('a'..='z').cycle().take(500).collect();
    for key in format!("echo {word}\r").bytes() {
        service.send(id, &[key]).unwrap();
    }
    view.line(&mut service, id, &word);
    service.close(id).unwrap();
}

/// Lines of 1,024 bytes, each 1,020 letters, a three-byte character and a
/// return, after LEAD letters: so a record's end falls inside a character.
fn lines_of(lead: usize, lines: usize) -> Vec<u8> {
    let line = format!("{}\u{5b57}\r", "a".repeat(1020));
    ["b".repeat(lead), line.repeat(lines)].concat().into_bytes()
}

/// What the console has not taken waits, and no more than about 21 MiB of it
/// (the editor's 8 MiB; in the helper the pacer's 8, the event loop's 2 and
/// two records, and the record its reader holds): a send past that is
/// refused whole; room comes back only as the console takes input, the
/// program reading none of it; and closing still ends the shell and what it
/// runs (`commands.rs`, `helper_windows.rs`).
#[test]
fn input_for_a_program_that_reads_none_waits_bounded_and_is_refused_whole() {
    let home = tempfile::tempdir().unwrap();
    let mut service = Service::new();
    let (id, mut view) = shell_in(&mut service, "cmd", home.path(), 100, 30);
    service.send(id, b"ping -n 600 127.0.0.1\r").unwrap();
    view.wait(&mut service, id, "ping in the foreground", |view| !view.state.shell_foreground);
    let mebibyte = lines_of(0, 1024);
    let (mut taken, mut refused) = (0, None);
    for _ in 0..64 {
        match service.send(id, &mebibyte) {
            Ok(()) => taken += 1,
            Err(error) => { refused = Some(error); break; }
        }
    }
    let refused = refused.unwrap_or_else(|| panic!("64 MiB taken by a program that reads nothing"));
    assert!(refused.starts_with("Terminal input is full"), "{refused}");
    assert!((8..=28).contains(&taken), "{taken} MiB taken before the refusal");
    // Ping's lines still come: what is not input passes the input that waits.
    let shown = view.text.matches("127.0.0.1").count();
    soon("ping's output still shown", 30, || { view.pump(&mut service, id); view.text.matches("127.0.0.1").count() > shown });
    // Once the helper is full, the editor's queue empties no faster than
    // the console takes input: a fraction of a MiB a second.
    let mut refill = || {
        let later = Instant::now() + Duration::from_secs(3);
        while Instant::now() < later { view.pump(&mut service, id); std::thread::sleep(Duration::from_millis(50)); }
        (0..32).take_while(|_| service.send(id, &mebibyte).is_ok()).count()
    };
    let filled = refill();
    let again = refill();
    assert!(again <= 4, "{again} MiB taken in 3 s, after {filled} more: the helper held none of it");
    soon("room for another MiB", 90, || { view.pump(&mut service, id); service.send(id, &mebibyte).is_ok() });
    // Closed with input still held: the helper's reader may not reach the
    // CLOSE behind it, and the editor ends the helper two seconds on.
    let closing = Instant::now();
    service.close(id).unwrap();
    soon("the shell and ping end", 30, || std::fs::remove_dir(home.path()).is_ok());
    println!("closed under input pressure: the shell's folder free after {:?}", closing.elapsed());
    assert!(closing.elapsed() < Duration::from_secs(15), "closing took {:?}", closing.elapsed());
}

/// A fixture for `harness/terminal_end_windows.py`, which ends this process
/// by its handle once it has said READY (an editor's death): a terminal
/// running `ping` in ROMACS_FIXTURE_DIR, pressed with input until a send is
/// refused, then left waiting; the script sees the helper and shell end.
#[test]
#[ignore = "a fixture, run by its script, which ends it"]
fn fixture_a_pressed_terminal_waits_to_be_ended() {
    let Some(folder) = std::env::var_os("ROMACS_FIXTURE_DIR") else { return };
    let mut service = Service::new();
    let (id, mut view) = shell_in(&mut service, "cmd", Path::new(&folder), 100, 30);
    service.send(id, b"ping -n 600 127.0.0.1\r").unwrap();
    view.wait(&mut service, id, "ping in the foreground", |view| !view.state.shell_foreground);
    let mebibyte = lines_of(0, 1024);
    let taken = (0..64).take_while(|_| service.send(id, &mebibyte).is_ok()).count();
    println!("READY {taken} MiB taken");
    std::thread::sleep(Duration::from_secs(600));
}

/// Two terminals pressed at once each keep their own bound, and both close.
#[test]
fn two_terminals_under_input_pressure_keep_apart() {
    let homes = [tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap()];
    let mut service = Service::new();
    let mut ids = Vec::new();
    for home in &homes {
        let (id, mut view) = shell_in(&mut service, "cmd", home.path(), 100, 30);
        service.send(id, b"ping -n 600 127.0.0.1\r").unwrap();
        view.wait(&mut service, id, "ping in the foreground", |view| !view.state.shell_foreground);
        ids.push(id);
    }
    let mebibyte = lines_of(0, 1024);
    for &id in &ids {
        let taken = (0..64).take_while(|_| service.send(id, &mebibyte).is_ok()).count();
        assert!((8..=28).contains(&taken), "{taken} MiB taken by terminal {id}");
    }
    for &id in &ids {
        service.close(id).unwrap();
    }
    for home in &homes {
        soon("each shell and its ping end", 30, || std::fs::remove_dir(home.path()).is_ok());
    }
}

/// Input held back for a console that lags arrives whole and in order, a
/// character split between two records among it.
#[test]
fn input_held_back_arrives_whole_and_in_order() {
    let home = tempfile::tempdir().unwrap();
    let mut service = Service::new();
    let (id, mut view) = shell_in(&mut service, "cmd", home.path(), 200, 30);
    let count = "[Console]::InputEncoding=[Text.Encoding]::UTF8; $n=0; $k=0; \
                 while (($l=[Console]::In.ReadLine()) -ne 'END') { $n+=$l.Length; $k+=$l.Split([char]0x5B57).Count-1 }; 'GOT '+$n+' '+$k";
    service.send(id, format!("powershell -NoProfile -Command \"{count}\"\r").as_bytes()).unwrap();
    view.wait(&mut service, id, "powershell in the foreground", |view| !view.state.shell_foreground);
    std::thread::sleep(Duration::from_secs(2));
    // Four sends of 1.5 MiB: more than the helper holds, each split in two records.
    let send = lines_of(2, 1536);
    for _ in 0..4 {
        soon("room for the next send", 120, || { view.pump(&mut service, id); service.send(id, &send).is_ok() });
    }
    service.send(id, b"END\r").unwrap();
    let text = String::from_utf8(send).unwrap();
    let chars: usize = text.split('\r').map(|line| line.chars().count()).sum();
    let expected = format!("GOT {} {}", 4 * chars, 4 * 1536);
    let deadline = Instant::now() + Duration::from_secs(240);
    while !view.text.lines().any(|line| line.trim_end() == expected) {
        assert!(Instant::now() < deadline, "{expected}: {:?}", &view.text[view.text.floor_char_boundary(view.text.len().saturating_sub(300))..]);
        view.pump(&mut service, id);
        let _ = service.ready().recv_timeout(Duration::from_millis(50));
    }
    service.close(id).unwrap();
}

/// One whose editor speaks no version it knows ends, though nobody lets go of it.
#[test]
fn a_helper_that_agrees_with_no_one_ends() {
    let program = Path::new(env!("CARGO_BIN_EXE_romacs-vm-gui"));
    let (helper, mut input, _output) = romacs_vm::host::start_helper(program, &["--terminal-helper", "cmd"], "c:/").unwrap();
    assert!(!helper.ended(Duration::from_millis(500)), "it ended by itself");
    let mut record = Vec::new();
    romacs_record::record::encode(0, 0, 0xfff, b"no greeting", &mut record);
    std::io::Write::write_all(&mut input, &record).unwrap();
    assert!(helper.ended(Duration::from_secs(10)), "it stayed, and said nothing");
}

/// A helper spoken to on its wire, with no session between.
struct Direct {
    _helper: romacs_vm::host::Helper,
    input: std::fs::File,
    records: std::sync::mpsc::Receiver<romacs_record::record::Record>,
}

impl Direct {
    fn open(folder: &Path) -> Self {
        let program = Path::new(env!("CARGO_BIN_EXE_romacs-vm-gui"));
        let (helper, input, mut output) = romacs_vm::host::start_helper(program, &["--terminal-helper", "cmd"], folder.to_str().unwrap()).unwrap();
        let (tell, records) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let (mut decoder, mut piece) = (romacs_record::Decoder::default(), [0; 8192]);
            while let Ok(count @ 1..) = std::io::Read::read(&mut output, &mut piece) {
                decoder.push(&piece[..count]);
                while let Some(record) = decoder.pop().unwrap() {
                    if tell.send(record).is_err() { return; }
                }
            }
        });
        let mut direct = Self { _helper: helper, input, records };
        let mut hello = Vec::new();
        romacs_record::Hello { epoch: 0, pid: std::process::id(), classes: vec![proto::session_class()] }.record().encode_into(&mut hello);
        std::io::Write::write_all(&mut direct.input, &hello).unwrap();
        assert!(romacs_record::Hello::read(&direct.records.recv_timeout(LONG).unwrap()).is_ok());
        direct.send(proto::kind::OPEN, &[80_u16.to_le_bytes(), 24_u16.to_le_bytes()].concat());
        direct
    }

    fn send(&mut self, kind: u16, payload: &[u8]) {
        let mut record = Vec::new();
        romacs_record::record::encode(0, proto::CLASS, kind, payload, &mut record);
        std::io::Write::write_all(&mut self.input, &record).unwrap();
    }

    fn input(&mut self, screen: u64, bytes: &[u8]) {
        self.send(proto::kind::INPUT_GEN, &[&screen.to_le_bytes(), bytes].concat());
    }

    fn damage(&mut self) -> proto::Damage {
        let (mut head, mut rows) = (Vec::new(), None::<proto::Incoming>);
        loop {
            let record = self.records.recv_timeout(LONG).expect("the helper says something");
            match record.kind {
                proto::kind::PART => head.extend(record.payload),
                proto::kind::DAMAGE => {
                    head.extend(record.payload);
                    rows = Some(proto::Incoming::start(&head).unwrap());
                }
                proto::kind::ROWS => rows.as_mut().unwrap().push(&record.payload).unwrap(),
                proto::kind::COMMIT => {
                    let damage = rows.take().unwrap().finish().unwrap();
                    self.send(proto::kind::ACK, &damage.state.revision.to_le_bytes());
                    return damage;
                }
                _ => {}
            }
        }
    }
}

/// The helper itself drops what was typed for a screen that has gone, and not only the session.
#[test]
fn a_helper_drops_input_for_a_screen_that_is_gone() {
    let home = tempfile::tempdir().unwrap();
    std::fs::write(home.path().join("on.txt"), "\x1b[?1049h").unwrap();
    let mut direct = Direct::open(home.path());
    direct.send(proto::kind::INPUT, b"type on.txt\r");
    let screen = std::iter::repeat_with(|| direct.damage().state.screen_gen).find(|&screen| screen >= 1).unwrap();
    direct.input(0, b"echo STA^LE\r");
    direct.input(screen, b"echo FRE^SH\r");
    let mut seen = String::new();
    while !seen.contains("FRESH") {
        for (_, row) in direct.damage().grids.iter().flat_map(|grid| &grid.rows) {
            seen.extend(row.iter().map(|cell| cell.c));
            seen.push('\n');
        }
    }
    assert!(!seen.contains("STA"), "{seen}");
    direct.send(proto::kind::CLOSE, &[]);
}

fn face_at(view: &romacs_layout_input::WindowSnapshot, byte: usize) -> &romacs_layout_input::Face {
    let run = view.text.face_runs.iter().find(|run| run.bytes.contains(&byte)).unwrap();
    &view.faces[run.face.0 as usize]
}

#[test]
fn native_shell_colors_and_typography_reach_buffer_faces() {
    let home = tempfile::tempdir().unwrap();
    std::fs::write(home.path().join("colors.txt"), "\x1b[31mRED\x1b[0m \x1b[1;3;4;9mRICH\x1b[0m \x1b[38;2;12;34;56mTRUE\x1b[48;2;65;43;21mBG\x1b[0m RESET\r\nCOLOR_DONE\r\n").unwrap();
    let mut vm = romacs_vm::Vm::new();
    vm.set_frame_geometry(1000, 600, 20, 10).unwrap();
    vm.set_terminal_host(Some(Box::new(Service::new()))).unwrap();
    let folder = home.path().to_str().unwrap().replace('\\', "/");
    vm.eval_source(&format!("(setq color-buffer (get-buffer-create \"terminal-colors\")) (set-buffer color-buffer) (set-window-buffer (selected-window) color-buffer) (setq color-id (romacs--term-create \"cmd\" \"{folder}\" 100 12))")).unwrap();
    vm.terminal_send(1, b"cls & type colors.txt\r").unwrap();
    let deadline = Instant::now() + LONG;
    let view = loop {
        vm.poll_terminal_output().unwrap();
        let view = vm.frame_snapshot(1000, 600).unwrap().windows.into_iter().next().unwrap().snapshot;
        if view.text.utf8.contains("RED RICH TRUEBG RESET\nCOLOR_DONE") { break view; }
        assert!(Instant::now() < deadline, "the colours did not come: {}", view.text.utf8);
        std::thread::sleep(Duration::from_millis(5));
    };
    let red = view.text.utf8.rfind("RED RICH").unwrap();
    assert_eq!(face_at(&view, red).foreground, [172, 66, 66]);
    let rich = face_at(&view, red + 4);
    assert!(rich.weight == 700 && rich.italic && rich.decor.strike.is_some() && rich.decor.underline.is_some(), "{rich:?}");
    assert_eq!(face_at(&view, red + 9).foreground, [12, 34, 56]);
    assert_eq!(face_at(&view, red + 13).background, [65, 43, 21]);
    assert_eq!(face_at(&view, red + 16).foreground, view.faces[0].foreground);
    vm.eval_source("(romacs--term-close color-id)").unwrap();
}

#[test]
fn terminal_tab_cells_and_soft_wrap_project_cleanly() {
    let home = tempfile::tempdir().unwrap();
    std::fs::write(home.path().join("tab.txt"), "\x1b[2J\x1b[Ha\tb\r\nTAB_CELL_DONE\r\n").unwrap();
    let mut service = Service::new();
    let (id, mut view) = shell_in(&mut service, "cmd", home.path(), 20, 12);
    service.send(id, b"type tab.txt\r").unwrap();
    view.wait(&mut service, id, "tabs", |view| view.text.contains("a       b\nTAB_CELL_DONE"));
    assert!(!view.text.chars().any(|c| c.is_control() && c != '\n'));
    // A line longer than the window is one line still.
    let long = "abc界defghijklmnopqrstuvwxyzXYZ";
    service.send(id, format!("echo {long}\r").as_bytes()).unwrap();
    view.line(&mut service, id, long);
    service.close(id).unwrap();
}

/// Six at once, each with what was typed into it.
#[test]
fn six_terminals_keep_apart() {
    let home = tempfile::tempdir().unwrap();
    let mut service = Service::new();
    let mut terminals: Vec<(u64, View)> = (0..6).map(|_| (service.create("cmd", home.path().to_str().unwrap(), 80, 8).unwrap(), View::default())).collect();
    for (n, (id, view)) in terminals.iter_mut().enumerate() {
        view.wait(&mut service, *id, "a prompt", |view| view.text.trim_end().ends_with('>'));
        assert_eq!(view.state.attach_state, TerminalAttachStatus::Connected);
        service.send(*id, format!("for /l %i in (1,1,300) do @echo own-{n}-%i\r").as_bytes()).unwrap();
    }
    for (n, (id, view)) in terminals.iter_mut().enumerate() {
        view.line(&mut service, *id, &format!("own-{n}-300"));
        let mine = view.text.lines().filter(|line| line.starts_with("own-")).collect::<Vec<_>>();
        assert!(mine.len() == 300 && mine.iter().all(|line| line.starts_with(&format!("own-{n}-"))), "{n}: {}", mine.len());
    }
    for (id, _) in terminals {
        service.close(id).unwrap();
    }
    soon("all six shells end", 10, || std::fs::remove_dir_all(home.path()).is_ok());
}
