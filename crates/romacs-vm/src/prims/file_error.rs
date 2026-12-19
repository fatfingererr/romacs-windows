//! Lisp conditions for filesystem errors. Directory and lock operations
//! always name their operation. GNU `report_file_errno` omits it for EEXIST.
use super::{Fault, Leaf, Value};
use crate::prim::leaf::io_text;
use std::io;

/// Read and write primitives report the system message for the saved errno.
/// On Windows ERROR may have no number of the system's (`host::c_error`, a
/// refusal): it is reported as it is, no number made up.
pub(super) fn file_errno(cx: &mut Leaf<'_>, operation: &str, name: Value, error: &io::Error) -> Fault {
    #[cfg(unix)]
    let error = &io::Error::from_raw_os_error(error.raw_os_error().unwrap_or(0));
    errno(cx, operation, &[name], error)
}

/// `file_errno` of an error kept as C's NUMBER (None when it has none: a
/// plain `file-error`) and its WORDS.
pub(super) fn file_signal(cx: &mut Leaf<'_>, operation: &str, name: Value, number: Option<i32>, words: &str) -> Fault {
    let operation = (number != Some(libc::EEXIST)).then_some(operation);
    signal_number(cx, operation, &[name], number, words)
}

pub(super) fn errno(cx: &mut Leaf<'_>, operation: &str, paths: &[Value], error: &io::Error) -> Fault {
    let operation = (crate::host::c_number(error) != Some(libc::EEXIST)).then_some(operation);
    signal(cx, operation, paths, error)
}

pub(super) fn io_fault(cx: &mut Leaf<'_>, operation: &str, file: Value, error: &io::Error) -> Fault {
    signal(cx, Some(operation), &[file], error)
}

fn signal(cx: &mut Leaf<'_>, operation: Option<&str>, paths: &[Value], error: &io::Error) -> Fault {
    signal_number(cx, operation, paths, crate::host::c_number(error), &io_text(error))
}

/// C's NUMBER, None when the error has none, chooses the condition.
fn signal_number(cx: &mut Leaf<'_>, operation: Option<&str>, paths: &[Value], number: Option<i32>, words: &str) -> Fault {
    let condition = match number {
        Some(libc::EEXIST) if operation.is_none() => "file-already-exists",
        Some(libc::ENOENT) => "file-missing",
        Some(libc::EACCES) => "permission-denied",
        _ => "file-error",
    };
    file_condition(cx, condition, operation, paths, words)
}

/// Assemble the common (OPERATION MESSAGE PATH ...) data after the caller
/// chose the condition, including for errors with no system errno.
pub(super) fn file_condition(
    cx: &mut Leaf<'_>, condition: &str, operation: Option<&str>, paths: &[Value], message: &str,
) -> Fault {
    let mut data = cx.list(paths);
    let message = cx.string(message);
    data = cx.cons(message, data);
    if let Some(operation) = operation {
        let name = cx.string(operation);
        data = cx.cons(name, data);
    }
    Fault::Signal(cx.intern(condition), data)
}

/// The directory a missing PATH would be made in, as GNU's
/// `file-writable-p` asks of it: up to PATH's last slash; on Windows its
/// parent.
pub(super) fn containing(path: &std::path::Path) -> std::borrow::Cow<'_, std::path::Path> {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        let bytes = path.as_os_str().as_bytes();
        let slash = bytes.iter().rposition(|&b| b == b'/').unwrap_or(0);
        std::borrow::Cow::Borrowed(std::path::Path::new(std::ffi::OsStr::from_bytes(&bytes[..=slash])))
    }
    #[cfg(windows)]
    { std::borrow::Cow::Borrowed(path.parent().unwrap_or(path)) }
}

/// Whether what MODE asks of PATH holds of its name too: on Windows a file
/// is run only when named as a program is (`host::runs_by_name`), as GNU's
/// `is_exec` there; a directory is passed. On Unix the right alone says it.
pub(super) fn runs(path: &std::path::Path, mode: i32) -> bool {
    #[cfg(windows)]
    { mode != crate::host::X_OK || crate::host::runs_by_name(path) || crate::host::probe(crate::host::Probe::IsDir, path) }
    #[cfg(unix)]
    { let _ = (path, mode); true }
}
