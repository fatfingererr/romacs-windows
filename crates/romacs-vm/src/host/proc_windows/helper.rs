//! A process of Romacs's own that serves this one over its standard input and
//! output, as a terminal's helper does: where Unix gives it a socket, it has
//! two plain pipes, read and written by threads that may wait on them. No
//! child of Lisp's: the wait registry and the children's table know nothing
//! of it.
use super::{job, spawn};
use std::fs::File;
use std::io;
use std::os::windows::io::{AsRawHandle, OwnedHandle};
use std::path::Path;
use std::time::Duration;
use windows_sys::Win32::Foundation::WAIT_OBJECT_0;
use windows_sys::Win32::System::Threading::WaitForSingleObject;

/// The process. It ends when this is dropped, and when this process ends,
/// however that comes; what it started is its own to end.
#[derive(Debug)]
pub struct Helper {
    process: OwnedHandle,
    job: OwnedHandle,
}

impl Helper {
    /// Whether it ended within LIMIT.
    // HOST(block): waits for a process of ours, LIMIT at most
    #[must_use]
    pub fn ended(&self, limit: Duration) -> bool {
        let millis = u32::try_from(limit.as_millis()).unwrap_or(u32::MAX - 1);
        // UNSAFE(std waits only for its own Child, and with no limit)
        // SAFETY: the process's handle, open.
        unsafe { WaitForSingleObject(self.process.as_raw_handle(), millis) == WAIT_OBJECT_0 }
    }

    /// End it now.
    // HOST(escape): ends a process of ours
    pub fn kill(&self) {
        let _ = job::kill(&self.job, 1);
    }
}

/// Start PROGRAM with ARGS in DIRECTORY, a Lisp name, with this process's
/// environment as Lisp's children have it, and no window: it, what it reads,
/// and what it writes. Its error output goes nowhere.
///
/// # Errors
/// Windows's, and a name it cannot be given.
// HOST(acquisition): starts a process and makes its pipes
pub fn start_helper(program: &Path, args: &[&str], directory: &str) -> io::Result<(Helper, File, File)> {
    crate::host::record::gate(|| format!("run {}", program.display()))?;
    let (its_input, input) = io::pipe()?;
    let (output, its_output) = io::pipe()?;
    let nowhere = File::options().write(true).open("NUL")?;
    let env: Vec<Vec<u8>> = crate::host::inherited_env().into_iter()
        .map(|(name, value)| [name.into_encoded_bytes(), b"=".to_vec(), value.into_encoded_bytes()].concat()).collect();
    let args: Vec<Vec<u8>> = args.iter().map(|arg| arg.as_bytes().to_vec()).collect();
    let stdio: [OwnedHandle; 3] = [its_input.into(), its_output.into(), nowhere.into()];
    let job = job::lone()?;
    let (process, _) = spawn::start(&spawn::Spawn {
        program: &crate::host::lisp_name(program.as_os_str()),
        args: &args,
        env: &env,
        dir: directory.as_bytes(),
        stdio: [&stdio[0], &stdio[1], &stdio[2]],
        verbatim: false,
        apart: true,
    }, &job)?;
    Ok((Helper { process, job }, File::from(OwnedHandle::from(input)), File::from(OwnedHandle::from(output))))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::time::Instant;

    fn cmd(args: &[&str], folder: &Path) -> (Helper, File, File) {
        start_helper(Path::new(&std::env::var("ComSpec").unwrap()), args, folder.to_str().unwrap()).unwrap()
    }

    #[test]
    fn a_helper_is_heard_and_ends_with_its_input() {
        let folder = tempfile::tempdir().unwrap();
        let (helper, mut input, mut output) = cmd(&["/d", "/q", "/c", "cd & findstr ^^"], folder.path());
        assert!(!helper.ended(Duration::from_millis(200)), "it reads its input");
        input.write_all(b"said\r\n").unwrap();
        drop(input);
        let mut text = String::new();
        output.read_to_string(&mut text).unwrap();
        let mut lines = text.lines();
        let there = std::fs::canonicalize(lines.next().unwrap()).unwrap();
        assert_eq!(there, std::fs::canonicalize(folder.path()).unwrap());
        assert_eq!(lines.next(), Some("said"));
        assert!(helper.ended(Duration::from_secs(20)));
    }

    /// Dropped, or with this process gone, a helper is ended; what it started
    /// is not in its job, and goes on.
    #[test]
    fn a_helper_dropped_is_ended_and_what_it_started_is_not() {
        let folder = tempfile::tempdir().unwrap();
        let held = folder.path().join("held.txt");
        std::fs::write(folder.path().join("run.cmd"), "@start /b ping -n 4 127.0.0.1 > held.txt\r\n@findstr ^^\r\n").unwrap();
        let (helper, input, mut output) = cmd(&["/d", "/c", ".\\run.cmd"], folder.path());
        let begun = Instant::now();
        while !held.metadata().is_ok_and(|file| file.len() > 0) {
            assert!(begun.elapsed() < Duration::from_secs(20), "nothing was started");
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(!helper.ended(Duration::ZERO));
        drop(helper);
        assert!(std::fs::remove_file(&held).is_err(), "what it started ended with it");
        // They have the helper's output too, so its end is theirs; `findstr' ends with its input.
        drop(input);
        output.read_to_end(&mut Vec::new()).unwrap();
        while std::fs::remove_file(&held).is_err() {
            assert!(begun.elapsed() < Duration::from_secs(40), "it did not end by itself");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn a_helper_killed_has_ended() {
        let folder = tempfile::tempdir().unwrap();
        let (helper, _input, _output) = cmd(&["/d", "/c", "findstr ^^"], folder.path());
        assert!(!helper.ended(Duration::from_millis(100)));
        helper.kill();
        assert!(helper.ended(Duration::from_secs(5)));
        assert!(start_helper(Path::new("c:\\no such\\program.exe"), &[], "c:/").is_err());
        assert!(start_helper(Path::new(&std::env::var("ComSpec").unwrap()), &[], "c:/no such folder").is_err());
    }
}
