//! Endpoints on Windows (`pipe.rs`): names and files, who is let in, what a
//! client says of a server that is there, full, gone or not its user's, and
//! paths of any length. Each test has a directory of its own, gone with it.
use super::*;
use std::path::PathBuf;

const NOW: Duration = Duration::ZERO;

struct Place(PathBuf);

impl Place {
    fn new(name: &str) -> Self {
        let place = std::env::temp_dir().join(format!("romacs-pipe-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&place).unwrap();
        Self(place)
    }
    fn file(&self) -> PathBuf { self.0.join("host.pipe") }
}

impl Drop for Place {
    fn drop(&mut self) { let _ = std::fs::remove_dir_all(&self.0); }
}

/// A server published at FILE, and its one instance.
fn serving(file: &Path) -> (Server, OwnedHandle) {
    let (server, first) = Server::new().unwrap();
    server.publish(file).unwrap();
    (server, first)
}

/// A server whose rules name USER and LEVEL, not this program's own, and is
/// published at FILE: another program's, as far as a client can tell.
fn posing(file: &Path, user: &[u8], level: Option<u32>) -> OwnedHandle {
    let server = Server { name: Name::draw(), rules: Rules::of(user, level) };
    let first = server.make(FILE_FLAG_FIRST_PIPE_INSTANCE).unwrap();
    server.publish(file).unwrap();
    first
}

fn number(result: io::Result<OwnedHandle>) -> Option<i32> {
    result.unwrap_err().raw_os_error()
}

#[test]
fn a_name_has_one_length_and_one_shape() {
    let (one, two) = (Name::draw(), Name::draw());
    assert_ne!(one, two);
    for name in [&one, &two] {
        assert_eq!(name.place().len(), 54);
        assert_eq!(Name::of_line(&format!("{}\n", name.0)).as_ref(), Some(name));
    }
    let digits = "0123456789abcdef".repeat(2);
    for line in [
        String::new(), "\n".into(), digits.clone(), format!("romacs-agent-{digits}"), format!("romacs-agent-{digits}\n\n"), format!("romacs-agent-{digits}0\n"),
        format!("romacs-agent-{}\n", digits.to_uppercase()), format!("romacs-agent-{}\n", &digits[1..]), format!("romacs-agent-{digits}\r\n"),
        format!(" romacs-agent-{digits}\n"), format!("\\\\.\\pipe\\romacs-agent-{digits}\n"), format!("\\\\SERVER\\pipe\\romacs-agent-{digits}\n"),
        format!("..\\romacs-agent-{digits}\n"), format!("romacs-agent-{}\\\n", &digits[1..]), "srvsvc\n".into(),
    ] {
        assert_eq!(Name::of_line(&line), None, "{line:?}");
    }
}

#[test]
fn a_client_reaches_the_server_its_file_names() {
    let place = Place::new("reach");
    let (server, first) = serving(&place.file());
    let mut there = File::from(connect(&place.file(), NOW).unwrap());
    // The instance is this client's now; the next is made while it is held.
    let second = server.instance().unwrap();
    let _other = connect(&place.file(), NOW).unwrap();
    drop(second);
    // Written and left before the server looked: still there to read.
    let mut place_of_it = OVERLAPPED::default();
    there.write_all(b"stop\n").unwrap();
    drop(there);
    // UNSAFE(std has no named pipe)
    // SAFETY: a client is here already, so no operation is left in flight.
    assert!(unsafe { await_client(&first, &raw mut place_of_it) }.unwrap());
    let mut said = [0; 5];
    File::from(first).read_exact(&mut said).unwrap();
    assert_eq!(&said, b"stop\n");
}

#[test]
fn what_is_missing_gone_full_or_taken_is_told_as_a_socket_tells_it() {
    let place = Place::new("told");
    assert_eq!(connect(&place.file(), NOW).unwrap_err().kind(), io::ErrorKind::NotFound);
    // Made and not yet written, or never to be.
    std::fs::write(place.file(), "").unwrap();
    assert_eq!(number(connect(&place.file(), NOW)), Some(REFUSED));
    assert!(is_endpoint(&place.file()), "an ended server's, to be cleared away");
    std::fs::remove_file(place.file()).unwrap();
    let (server, first) = serving(&place.file());
    assert_eq!(server.publish(&place.file()).unwrap_err().raw_os_error(), Some(IN_USE));
    let there = connect(&place.file(), NOW).unwrap();
    let at = Instant::now();
    assert_eq!(number(connect(&place.file(), Duration::from_millis(60))), Some(BUSY));
    assert!(at.elapsed() >= Duration::from_millis(50) && at.elapsed() < Duration::from_secs(2), "{:?}", at.elapsed());
    // An instance made meanwhile is found.
    let late = std::thread::spawn(move || { std::thread::sleep(Duration::from_millis(40)); (server.instance().unwrap(), server) });
    let other = connect(&place.file(), Duration::from_secs(5)).unwrap();
    drop((late.join().unwrap(), first, there, other));
    assert_eq!(number(connect(&place.file(), NOW)), Some(REFUSED), "its file outlives a server that was ended");
}

#[test]
fn only_an_endpoint_s_own_file_is_read() {
    let place = Place::new("file");
    for text in ["srvsvc\n", "\\\\.\\pipe\\srvsvc\n", "someone's", "\u{FF}\u{FE}"] {
        std::fs::write(place.file(), text).unwrap();
        assert_eq!(connect(&place.file(), NOW).unwrap_err().kind(), io::ErrorKind::InvalidData, "{text:?}");
        assert!(!is_endpoint(&place.file()), "{text:?}");
    }
    std::fs::write(place.file(), [0xFF, 0xFE, b'\n']).unwrap();
    assert!(!is_endpoint(&place.file()));
    std::fs::remove_file(place.file()).unwrap();
    std::fs::create_dir(place.file()).unwrap();
    assert!(connect(&place.file(), NOW).is_err() && !is_endpoint(&place.file()));
    std::fs::remove_dir(place.file()).unwrap();
    // A pipe, a device or another machine given as the file is never opened.
    let (server, _first) = serving(&place.file());
    for name in [server.name.place(), server.name.place().replace(r"\\.\", r"\\localhost\"), server.name.place().replace(r"\\.\", r"\\?\"),
                 r"\\server\share\host.pipe".into(), r"\\.\NUL".into(), "host.pipe".into(), r"C:host.pipe".into()] {
        assert_eq!(connect(Path::new(&name), NOW).unwrap_err().kind(), io::ErrorKind::InvalidData, "{name}");
        assert_eq!(server.publish(Path::new(&name)).unwrap_err().kind(), io::ErrorKind::InvalidInput, "{name}");
    }
    connect(&place.file(), NOW).unwrap();
}

#[test]
fn a_link_to_an_endpoint_s_file_is_not_followed() {
    let (place, link) = (Place::new("link"), Place::new("linked"));
    let _serving = serving(&place.file());
    // Only where this user may make links.
    if std::os::windows::fs::symlink_file(place.file(), link.file()).is_ok() {
        assert_eq!(connect(&link.file(), NOW).unwrap_err().kind(), io::ErrorKind::InvalidData);
        assert!(!is_endpoint(&link.file()));
    }
}

#[test]
fn a_client_goes_on_only_with_its_own_user_s_server_of_its_own_level() {
    let me = Me::now().unwrap();
    for (name, level, let_in) in [("own", Some(me.level), true), ("low", Some(0x1000), false), ("none", None, false), ("untrusted", Some(0), false)] {
        let place = Place::new(name);
        let _first = posing(&place.file(), &me.user, level);
        match connect(&place.file(), NOW) {
            Ok(_) => assert!(let_in, "{name}"),
            Err(error) => assert!(!let_in && error.kind() == io::ErrorKind::PermissionDenied, "{name}: {error}"),
        }
    }
    // A pipe of another user's that is there on every Windows, opened to ask its owner alone.
    let system = OpenOptions::new().access_mode(0x0002_0000).custom_flags(FILE_FLAG_OVERLAPPED).security_qos_flags(SECURITY_ANONYMOUS).open(r"\\.\pipe\lsass").unwrap();
    assert!(trusted(&system, &me).unwrap_err().to_string().contains("another user's"));
    // A client of a higher level than the server's says no, whoever owns it.
    let place = Place::new("above");
    let (_server, _first) = serving(&place.file());
    let end = open(&named(&place.file()).unwrap().unwrap(), NOW).unwrap();
    trusted(&end, &me).unwrap();
    assert!(trusted(&end, &Me { user: me.user.clone(), level: me.level + 1 }).is_err());
}

#[test]
fn the_rules_are_the_user_s_alone_and_read_back_as_written() {
    let me = Me::now().unwrap();
    let rules = Rules::of(&me.user, Some(me.level));
    let bytes: Vec<u8> = rules.0.iter().flat_map(|word| word.to_ne_bytes()).collect();
    assert_eq!(Rules::said(&bytes), Some((me.user.clone(), Some(me.level))));
    let (_server, first) = Server::new().unwrap();
    assert_eq!(Rules::read(&first).unwrap(), (me.user.clone(), Some(me.level)));
    // Cut anywhere, they say less, and nothing is read past their end.
    for end in 0..bytes.len() { let _ = Rules::said(&bytes[..end]); }
    // A label that is its children's alone (inherit-only) says nothing of the pipe.
    let mut inherited = bytes.clone();
    let label = 20 + me.user.len() + 8;
    assert_eq!(inherited[label], LABEL);
    inherited[label + 1] = 0x08;
    assert_eq!(Rules::said(&inherited), Some((me.user.clone(), None)));
    assert_eq!(Rules::said(&[]), None);
    assert_eq!(Rules::said(&[0xFF; 64]), None);
}

#[test]
fn another_machine_is_not_let_in() {
    let place = Place::new("remote");
    let (server, _first) = serving(&place.file());
    // This one, asked by its network name.
    let name = server.name.place().replace(r"\\.\", r"\\localhost\");
    assert!(OpenOptions::new().read(true).write(true).open(name).is_err());
    connect(&place.file(), NOW).unwrap();
}

#[test]
fn no_length_of_path_changes_the_name_s() {
    let place = Place::new("long");
    for (part, total) in [("a", 128), ("a", 256), ("a", 512), ("a", 1024), ("\u{5C08}", 300), ("\u{5C08} \u{684C}", 1024)] {
        let mut dir = place.0.clone();
        while dir.as_os_str().encode_wide_len() < total { dir.push(part.repeat(60 / part.chars().count())); }
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("host.pipe");
        let (server, _first) = serving(&file);
        assert_eq!(server.name.place().len(), 54);
        connect(&file, NOW).unwrap_or_else(|error| panic!("{total}: {error}"));
        assert!(is_endpoint(&file));
        std::fs::remove_file(&file).unwrap();
    }
}

/// The length Windows counts a path in.
trait WideLength {
    fn encode_wide_len(&self) -> usize;
}

impl WideLength for std::ffi::OsStr {
    fn encode_wide_len(&self) -> usize { std::os::windows::ffi::OsStrExt::encode_wide(self).count() }
}
