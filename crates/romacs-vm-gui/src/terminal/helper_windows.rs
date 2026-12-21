//! What a terminal's helper asks of Windows: the program a shell's name
//! stands for, and the shell's end. The pseudoconsole itself is Alacritty's
//! (`alacritty_terminal::tty::windows`).
use super::{Terminal, Wake, serve};
use crate::terminal::pipes_windows::Stream;
use alacritty_terminal::event_loop::Msg;
use std::io::Read;
use std::path::{Path, PathBuf, absolute};
use std::time::Duration;

/// How a file begins that holds a command to run, where Unix has a script
/// for /bin/sh (`romacs-term--command-script`): the program and its arguments
/// follow, a NUL between each two, so no shell reads them.
const COMMAND: &[u8] = b"#!romacs-term-command\n";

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
