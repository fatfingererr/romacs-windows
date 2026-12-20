//! `copy-file` and the destination expansion and overwrite rules shared
//! with renames, hard links and symbolic links.
use super::{Fault, Leaf, Next, Step, Value};
use super::file_error::errno;
use super::fileio::{expanding, handler, open_for_reading};
use super::filename::utf8_file_names;
#[cfg(unix)]
use super::filesave::umask;
use crate::host;
use std::fs::{File, Metadata};
#[cfg(unix)]
use std::fs::Permissions;
#[cfg(unix)]
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};

/// What says whether the target is the source itself: the source's status;
/// on Windows the open source, asked its volume and file number.
#[cfg(unix)]
type SourceFile = Metadata;
#[cfg(windows)]
type SourceFile = host::Input;

/// fileio.c `expand_cp_target` (FILE, NEWNAME) for a primitive whose N
/// arguments lead SAVED, FILE first and NEWNAME second, VALUE being the
/// last step's result: FILE expanded, the name whose last component is
/// taken (FILE's directory file name under `DIRECTORY_FILE`, as
/// `rename-file` takes it, else FILE), that component when NEWNAME is a
/// directory name, else nil, and the target expanded. ME continues each
/// step that calls Lisp; the expanded FILE and target, once both are known.
pub(super) fn expand_target(cx: &mut Leaf<'_>, value: Value, saved: &[Value], n: usize, directory_file: bool, me: crate::prim::Then)
    -> std::result::Result<std::result::Result<(Value, Value), Next>, Fault> {
    let mut s = saved.to_vec();
    s.push(value);
    let newname = s[1];
    let lisp = |step: Step, s: Vec<Value>| match step {
        Step::Done(value) => Ok(Some(value)),
        Step::Call { f, args, .. } => Err(Ok(Step::Call { f, args, then: me, saved: s })),
        _ => unreachable!("a file name primitive returns or calls its handler"),
    };
    loop {
        match s.len() - n {
            1 => {
                let step = if directory_file { super::savejourney::directory_file_name(cx, s[n])? } else { Step::Done(s[n]) };
                match lisp(step, s.clone()) { Ok(v) => s.extend(v), Err(next) => return Ok(Err(next)) }
            }
            2 => {
                if cx.string_bytes(newname)?.last() != Some(&b'/') {
                    s.push(Value::NIL);
                    return Ok(Err(expanding(cx, newname, me, s)));
                }
                let step = super::savejourney::file_name_nondirectory(cx, s[n + 1])?;
                match lisp(step, s.clone()) { Ok(v) => s.extend(v), Err(next) => return Ok(Err(next)) }
            }
            3 => return Ok(Err(super::expand_file_name::expanding(cx, s[n + 2], newname, me, s))),
            _ => return Ok(Ok((s[n], s[n + 3]))),
        }
    }
}

/// `barf_or_query_if_file_exists` for a NAME known to exist: nil signals,
/// an integer asks, which a leaf cannot do; any other value replaces.
pub(super) fn may_replace(cx: &mut Leaf<'_>, ok: Value, name: Value, operation: &str) -> std::result::Result<(), Fault> {
    if ok == Value::NIL {
        return Err(already_exists(cx, name));
    }
    if ok.integer_value().is_some() {
        return Err(Fault::unsupported(format_args!("{operation} interactive overwrite confirmation")));
    }
    Ok(())
}

/// fileio.c `barf_or_query_if_file_exists` refusing an existing NAME.
pub(super) fn already_exists(cx: &mut Leaf<'_>, name: Value) -> Fault {
    let message = cx.string("File already exists");
    let data = cx.list(&[message, name]);
    Fault::Signal(cx.intern("file-already-exists"), data)
}

pub(super) fn copy_staged(cx: &mut Leaf<'_>, value: Value, saved: &[Value]) -> Next {
    let (file, newname) = match expand_target(cx, value, saved, 6, false, copy_staged)? {
        Ok(names) => names,
        Err(next) => return next,
    };
    let [_, _, ok_if_already_exists, keep_time, preserve_uid_gid, preserve_permissions] = saved[..6] else { unreachable!() };
    let (source, target) = (cx.file_name_path(file)?, cx.file_name_path(newname)?);
    let args = vec![file, newname, ok_if_already_exists, keep_time, preserve_uid_gid, preserve_permissions];
    if let Some(call) = handler(cx, file, "copy-file", args.clone())? { return call; }
    if let Some(call) = handler(cx, newname, "copy-file", args)? { return call; }
    utf8_file_names(cx, "filesave")?;
    let mut input = open_for_reading(&source)
        .map_err(|e| errno(cx, "Opening input file", &[file], &e))?;
    let status = input.stat().map_err(|e| errno(cx, "Input file status", &[file], &e))?;
    if !status.file_type().is_file() {
        let code = if status.file_type().is_dir() { libc::EISDIR } else { libc::EINVAL };
        return Err(errno(cx, "Non-regular file", &[file], &host::c_error(code)));
    }
    let preserve_owner = preserve_uid_gid != Value::NIL;
    let preserve_mode = preserve_permissions != Value::NIL;
    // On Windows a file's rules are text that is copied whole (`copy_rules`).
    if cfg!(unix) && preserve_mode && input.has_acl() {
        return Err(Fault::unsupported("copy-file ACL preservation"));
    }
    #[cfg(unix)]
    let (source_mode, source_file) = (status.mode(), &status);
    #[cfg(windows)]
    let (source_mode, source_file) = (copied_mode(cx, &input, [&source, &target], (file, newname))?, &input);
    let new_mask = source_mode & if preserve_owner { 0o700 } else { 0o777 };
    let (mut output, existed) = open_target(cx, &target, (file, newname), ok_if_already_exists, source_file, new_mask)?;
    copy_contents(cx, &mut output, &mut input, file, newname)?;

    #[cfg(unix)]
    {
        let realmask = umask()?;
        let mut mode = status.mode() & if preserve_mode { 0o7777 } else { 0o777 & !realmask };
        if preserve_owner {
            mode = copy_owner(&output, &status, mode);
        }
        if preserve_mode || (!existed && new_mask & !realmask != mode) {
            // HOST(escape): `copy-file`'s mode on its output, visible to others with no inverse
            output.set_permissions(Permissions::from_mode(mode))
                .map_err(|e| errno(cx, "Copying permissions to", &[newname], &e))?;
        }
    }
    #[cfg(windows)]
    copy_rules(&output, &status, &input, [&source, &target], existed, preserve_mode)
        .map_err(|(operation, e)| errno(cx, operation, &[newname], &e))?;
    if keep_time != Value::NIL {
        copy_times(cx, &output, &status, newname)?;
    }
    Leaf::fileio_close_output(output).map_err(|e| errno(cx, "Write error", &[newname], &e))?;
    Ok(Step::Done(Value::NIL))
}

/// Open a new target exclusively. Only an existing regular file needs truncating.
fn open_target(
    cx: &mut Leaf<'_>,
    target: &std::path::Path,
    (file, newname): (Value, Value),
    ok: Value,
    source: &SourceFile,
    mode: u32,
) -> std::result::Result<(File, bool), Fault> {
    let mut options = host::OpenOptions::new();
    options.write(true).create_new(true).mode(mode);
    match host::open_output(target, &options) {
        Ok(output) => return Ok((output, false)),
        Err(e) if host::c_number(&e) == Some(libc::EEXIST) => may_replace(cx, ok, newname, "copy-file")?,
        Err(e) => return Err(errno(cx, "Opening output file", &[newname], &e)),
    }
    // A link may make NEWNAME refer to FILE. Unlike GNU's O_TRUNC
    // (fileio.c:2393), check before truncating (VM2-COPY-FILE-SAME-FILE).
    let output = host::open_output(target, host::OpenOptions::new().write(true))
        .map_err(|e| errno(cx, "Opening output file", &[newname], &e))?;
    let existing = host::file_metadata(&output).map_err(|e| errno(cx, "Output file status", &[newname], &e))?;
    #[cfg(unix)]
    let is_source = (existing.dev(), existing.ino()) == (source.dev(), source.ino());
    #[cfg(windows)]
    let is_source = source.same_as(&output).map_err(|e| errno(cx, "Output file status", &[newname], &e))?;
    if is_source {
        let same = std::io::Error::from_raw_os_error(0);
        return Err(errno(cx, "Input and output files are the same", &[file, newname], &same));
    }
    if existing.file_type().is_file() {
        host::truncate(&output).map_err(|e| errno(cx, "Opening output file", &[newname], &e))?;
    }
    Ok((output, true))
}

/// Return the mode that can still be granted with the ownership obtained.
#[cfg(unix)]
fn copy_owner(output: &File, source: &Metadata, mode: u32) -> u32 {
    if host::fchown(output, Some(source.uid()), Some(source.gid())).is_ok() {
        mode
    } else if host::fchown(output, None, Some(source.gid())).is_ok() {
        mode & !0o4000
    } else {
        // The group is wrong: drop set-id bits, give group the other bits.
        (mode & !0o6070) | ((mode & 7) << 3)
    }
}

/// The mode a copy is made with on Windows, refused before anything is
/// written where TARGET's volume cannot keep SOURCE's named streams. Rules of
/// its own give the copy its mode; rules from its folder, the new folder's
/// (0666).
#[cfg(windows)]
fn copied_mode(cx: &mut Leaf<'_>, input: &host::Input, [source, target]: [&std::path::Path; 2], (file, newname): (Value, Value))
    -> std::result::Result<u32, Fault> {
    host::streams_fit(input, source, target).map_err(|e| errno(cx, "Copying named streams to", &[newname], &e))?;
    if !input.has_acl() { return Ok(0o666); }
    input.mode(source).map_err(|e| errno(cx, "Input file status", &[file], &e))
}

/// `copy-file`'s streams and permissions on Windows; an error is its
/// operation and cause. The named streams come over (`host::copy_streams`; a
/// volume that cannot keep them was refused before, `host::streams_fit`);
/// hidden and system marks do not, as Unix has none. `PRESERVE_MODE` puts
/// SOURCE's access rules on TARGET, just these, asked after
/// (`host::set_access_rules`). A new copy of a read-only file is read-only,
/// as Unix carries its owner's write bit over. Owner and group are this
/// user's, who made the copy: Windows gives nobody's file to another, and
/// where PRESERVE-UID-GID asked the copy was made private, as Unix makes it.
#[cfg(windows)]
fn copy_rules(
    output: &File,
    status: &Metadata,
    input: &host::Input,
    [source, target]: [&std::path::Path; 2],
    existed: bool,
    preserve_mode: bool,
) -> std::result::Result<(), (&'static str, std::io::Error)> {
    // The named streams, as Windows's own copy carries them: the mark of a download stays with the copy.
    host::copy_streams(input, source, output, target).map_err(|e| ("Copying named streams to", e))?;
    if preserve_mode {
        let rules = host::access_rules(source).map_err(|e| ("Copying permissions from", e))?;
        host::set_access_rules(target, &rules).map_err(|e| ("Copying permissions to", e))?;
    }
    if status.permissions().readonly() && (preserve_mode || !existed) {
        let mut marked = host::file_metadata(output).map_err(|e| ("Copying permissions to", e))?.permissions();
        marked.set_readonly(true);
        // HOST(escape): the copy's read-only mark, as Unix's mode on the file it wrote: metadata others see
        output.set_permissions(marked).map_err(|e| ("Copying permissions to", e))?;
    }
    Ok(())
}

fn copy_times(cx: &mut Leaf<'_>, output: &File, source: &Metadata, newname: Value)
    -> std::result::Result<(), Fault> {
    let times = source.accessed().and_then(|atime| Ok(std::fs::FileTimes::new()
        // HOST(pure): builds the times as a value; set_times below applies them
        .set_accessed(atime).set_modified(source.modified()?)));
    // HOST(escape): `copy-file`'s preserved times on the copy: metadata others see
    if times.and_then(|times| output.set_times(times)).is_err() {
        let message = cx.string("Cannot set file date");
        let data = cx.list(&[message, newname]);
        return Err(Fault::Signal(cx.intern("file-date-error"), data));
    }
    Ok(())
}

/// INPUT's contents into OUTPUT, FILE's and NEWNAME's: a clone where the
/// file system has one, else the rest read and written, whatever
/// `copy_file_range` did, as GNU does.
fn copy_contents(cx: &mut Leaf<'_>, output: &mut File, input: &mut host::Input, file: Value, newname: Value) -> std::result::Result<(), Fault> {
    if host::clone_file(output, input) { return Ok(()) }
    let mut buffer = vec![0; 1 << 16];
    loop {
        let count = match input.read(&mut buffer) {
            Ok(0) => return Ok(()),
            Ok(count) => count,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(errno(cx, "Read error", &[file], &e)),
        };
        write_contents(output, &buffer[..count]).map_err(|e| errno(cx, "Write error", &[newname], &e))?;
    }
}

/// `write_all` of BYTES to OUTPUT, its errors `write_all`'s own.
fn write_contents(output: &mut File, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    // HOST(escape, via copy_contents): writes `copy-file`'s bytes
    output.write_all(bytes)
}

#[cfg(unix)]
#[cfg(test)]
mod copy_write_tests {
    /// A copy's write errs as `write_all` does: on a device that takes no
    /// byte, and on a pipe that took a prefix and then filled.
    #[test]
    fn a_copys_write_errs_as_write_all_does() {
        // macOS has no /dev/full.
        #[cfg(target_os = "linux")]
        {
            let mut full = std::fs::OpenOptions::new().write(true).open("/dev/full").unwrap();
            assert_eq!(super::write_contents(&mut full, b"bytes").unwrap_err().raw_os_error(), Some(libc::ENOSPC));
        }
        let (reader, writer) = rustix::pipe::pipe().unwrap();
        rustix::fs::fcntl_setfl(&writer, rustix::fs::OFlags::NONBLOCK).unwrap();
        let mut pipe = std::fs::File::from(writer);
        let failed = super::write_contents(&mut pipe, &vec![b'x'; 1 << 20]);
        assert_eq!(failed.map_err(|e| e.kind()), Err(std::io::ErrorKind::WouldBlock));
        let mut prefix = [0; 1];
        assert_eq!(rustix::io::read(&reader, &mut prefix), Ok(1), "the prefix written before the error");
    }

    /// Bytes that fit are written whole.
    #[test]
    fn a_copys_write_writes_its_bytes() {
        let (reader, writer) = rustix::pipe::pipe().unwrap();
        super::write_contents(&mut std::fs::File::from(writer), b"bytes").unwrap();
        let mut read = [0; 8];
        assert_eq!(rustix::io::read(&reader, &mut read), Ok(5));
        assert_eq!(&read[..5], b"bytes");
    }
}

#[cfg(windows)]
#[cfg(test)]
mod copy_write_windows_tests {
    use std::io::Read;

    fn pipe() -> (std::io::PipeReader, std::fs::File) {
        let (reader, writer) = std::io::pipe().unwrap();
        (reader, std::os::windows::io::OwnedHandle::from(writer).into())
    }

    /// A copy's write errs as `write_all` does: a pipe whose reader took a
    /// prefix and went.
    #[test]
    fn a_copys_write_errs_as_write_all_does() {
        let (mut reader, mut writer) = pipe();
        let prefix = std::thread::spawn(move || {
            let mut prefix = [0; 1];
            reader.read_exact(&mut prefix).map(|()| prefix)
        });
        let failed = super::write_contents(&mut writer, &vec![b'x'; 1 << 20]);
        assert_eq!(failed.map_err(|e| e.kind()), Err(std::io::ErrorKind::BrokenPipe));
        assert_eq!(prefix.join().unwrap().unwrap(), *b"x", "the prefix written before the error");
    }

    /// Bytes that fit are written whole.
    #[test]
    fn a_copys_write_writes_its_bytes() {
        let (mut reader, mut writer) = pipe();
        super::write_contents(&mut writer, b"bytes").unwrap();
        drop(writer);
        let mut read = Vec::new();
        reader.read_to_end(&mut read).unwrap();
        assert_eq!(read, b"bytes");
    }
}
