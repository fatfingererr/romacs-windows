//! GNU get-file-buffer is expanded-name equality, NOT inode equality.
//! The GUI's stronger visit lookup is deliberately separately named.
use super::{Fault, Leaf, Next, Step, Value};
use super::fileio::find_file_name_handler;
use crate::prim::leaf::Kind;
use std::path::PathBuf;

defsubr! { name = "get-file-buffer", gnu = "buffer.c:493", effect = Global,
fn get_file_buffer(cx, filename: Value) -> Next {
    super::fileio::expanding(cx, filename, file_buffer_expanded, vec![])
}}

fn file_buffer_expanded(cx: &mut Leaf<'_>, expanded: Value, _: &[Value]) -> Next {
    let operation = cx.intern("get-file-buffer");
    let f = find_file_name_handler(cx, expanded, operation)?;
    if f != Value::NIL {
        // GNU ignores any handler result other than a buffer.
        return Ok(Step::Call {
            f, args: vec![operation, expanded], saved: vec![],
            then: |cx, value, _| Ok(Step::Done(match cx.kind(value) {
                Kind::Buffer | Kind::ByteBuffer => value,
                _ => Value::NIL,
            })),
        });
    }
    let path = cx.file_name_bytes(expanded)?;
    Ok(Step::Done(cx.file_visits().into_iter().find(|(_, name, _, _)| *name == path)
        .map_or(Value::NIL, |(buffer, _, _, _)| buffer)))
}

/// A visit's name as the host path.
fn as_path(bytes: &[u8]) -> Option<PathBuf> {
    crate::host::file_path(bytes.to_vec()).ok()
}

/// A visit's true name, as Lisp's bytes.
fn true_of(bytes: &[u8]) -> Vec<u8> {
    as_path(bytes).and_then(|path| crate::host::canonicalize(path).ok())
        .map_or_else(|| bytes.to_vec(), |path| crate::host::lisp_name(path.as_os_str()))
}

/// Whether a visit may be found by its file's number: `files.el`'s
/// `buffer-file-numbers-unique`, as GNU's Lisp asks before it looks. Void
/// (`files.el` not loaded), its default there: t, but nil on Windows.
fn numbers_unique(cx: &mut Leaf<'_>) -> std::result::Result<bool, Fault> {
    let symbol = cx.intern("buffer-file-numbers-unique");
    Ok(cx.variable_value(symbol)?.map_or(cfg!(unix), |value| value != Value::NIL))
}

/// Whether GNU would call a handler of NAME for OPERATION.
fn selected(cx: &mut Leaf<'_>, name: Value, operation: &str) -> std::result::Result<bool, Fault> {
    let operation = cx.intern(operation);
    Ok(find_file_name_handler(cx, name, operation)? != Value::NIL)
}

// (romacs-file-private-p FILE): t when FILE, links followed, is this user's
// alone, asked of the one open file: owned by the user `romacs-user-id'
// names and open to nobody else (on Unix no group or other bits and no
// access list beyond them; on Windows rules that let in nobody but the
// user, SYSTEM and Administrators). nil when it is not. When it cannot be
// told (missing, its rules unreadable) it signals `file-error', so an
// unknown is never taken for private. Who owns it alone is not asked here.
defsubr! { name = "romacs-file-private-p", gnu = "romacs:identity", effect = Global,
fn romacs_file_private_p(cx, filename: Value) -> Next {
    super::fileio::expanding(cx, filename, private_expanded, vec![])
}}

fn private_expanded(cx: &mut Leaf<'_>, expanded: Value, _: &[Value]) -> Next {
    let path = cx.file_name_path(expanded)?;
    match crate::host::private_file(&path) {
        Ok(private) => Ok(Step::Done(Value::from_bool(private))),
        Err(error) => Err(super::file_error::file_errno(cx, "Asking whether a file is private", expanded, &error)),
    }
}

// files.el `find-buffer-visiting' natively where no file name handler
// applies to the operations it would ask; GNU's own Lisp where one does.
defsubr! { name = "romacs-find-buffer-visiting", gnu = "files.el:2354", effect = Global,
fn find_buffer_visiting(cx, filename: Value) -> Next {
    let lisp = |cx: &mut Leaf<'_>| Ok(Step::Call { f: cx.intern("find-buffer-visiting"), args: vec![filename],
                                                  then: super::RETURNED, saved: vec![] });
    let Some(expanded) = super::expand_file_name::expand(cx, filename, Value::NIL)? else { return lisp(cx) };
    // Visits are compared as host bytes (ENCODE_FILE): a raw-named visit
    // is found by its raw name.
    let bytes = cx.file_name_bytes(expanded)?;
    let path = cx.file_name_path(expanded)?;
    if selected(cx, expanded, "get-file-buffer")? { return lisp(cx); }
    let visits = cx.file_visits();
    if let Some((buffer, _, _, _)) = visits.iter().find(|(_, name, _, _)| *name == bytes) {
        return Ok(Step::Done(*buffer));
    }
    if selected(cx, expanded, "file-truename")? { return lisp(cx); }
    // GNU files.el checks the saved truename before the inode fallback.
    let truename = crate::host::lisp_name(crate::host::canonicalize(&path).unwrap_or_else(|_| path.clone()).as_os_str());
    let true_value = cx.file_name_value(&truename);
    for operation in ["file-truename", "abbreviate-file-name", "file-attributes"] {
        if selected(cx, true_value, operation)? { return lisp(cx); }
    }
    if let Some((buffer, _, _, _)) = visits.iter().find(|(_, name, _, saved)| {
        saved.as_deref() == Some(&truename[..]) && true_of(name) == truename
    }) {
        return Ok(Step::Done(*buffer));
    }
    if !numbers_unique(cx)? { return Ok(Step::Done(Value::NIL)); }
    let identity = crate::forwarded::file_identity(&path);
    for (buffer, name, visited, saved) in visits {
        if identity.is_some() && visited == identity {
            let candidate = cx.file_name_value(&name);
            let saved = cx.file_name_value(saved.as_deref().unwrap_or(&name));
            if selected(cx, candidate, "file-exists-p")? || selected(cx, saved, "file-attributes")? { return lisp(cx); }
            if as_path(&name).and_then(crate::forwarded::file_identity) == identity { return Ok(Step::Done(buffer)); }
        }
    }
    Ok(Step::Done(Value::NIL))
}}
