//! The stdio transport's queue (`host_windows.rs`): what reaches stdout, in
//! what order, and what waits on what. Its sink here is memory, or one held.
//! The editor's pipes kept from the processes the host starts. And the local
//! socket its servers attach over.
use super::{Listener, Outgoing, QUEUED, Stream, accept, close_endpoint, inherit_flag, is_socket, keep_editor_pipes, listen, listen_local, winsock};
use std::io::{self, Read, Write};
use std::net::{Shutdown, TcpStream};
use std::os::windows::io::{AsRawHandle, AsRawSocket, RawHandle};
use std::path::PathBuf;
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

/// What a sink was given, and whether it is held.
type Held = Mutex<(Vec<u8>, bool)>;

/// A sink that keeps what it is given, and blocks while it is held.
#[derive(Clone, Default)]
struct Sink(Arc<(Held, Condvar)>);

impl Sink {
    fn hold(&self, held: bool) {
        self.0.0.lock().unwrap().1 = held;
        self.0.1.notify_all();
    }
    fn bytes(&self) -> Vec<u8> {
        self.0.0.lock().unwrap().0.clone()
    }
}

impl Write for Sink {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let mut state = self.0.0.lock().unwrap();
        while state.1 { state = self.0.1.wait(state).unwrap(); }
        state.0.extend_from_slice(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn started(sink: &Sink) -> (Arc<Outgoing>, Stream, std::thread::JoinHandle<()>) {
    let outgoing = Arc::new(Outgoing::default());
    let (writing, sink) = (outgoing.clone(), sink.clone());
    let writer = std::thread::spawn(move || writing.write_out(sink));
    (outgoing.clone(), Stream::Stdio(outgoing), writer)
}

#[test]
fn lines_reach_the_sink_whole_and_in_order() {
    let sink = Sink::default();
    let (outgoing, mut stream, writer) = started(&sink);
    for n in 0..1000 { writeln!(stream, "{{\"seq\":{n}}}").unwrap(); }
    outgoing.drain(Duration::from_secs(5));
    stream.shutdown(std::net::Shutdown::Both).unwrap();
    writer.join().unwrap();
    let text = String::from_utf8(sink.bytes()).unwrap();
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines.len(), 1000);
    assert!(lines.iter().enumerate().all(|(n, line)| *line == format!("{{\"seq\":{n}}}")));
}

#[test]
fn a_write_never_waits_on_a_stalled_editor() {
    let sink = Sink::default();
    sink.hold(true);
    let (_, mut stream, _writer) = started(&sink);
    let at = Instant::now();
    let block = vec![b'x'; 65536];
    for _ in 0..100 { stream.write_all(&block).unwrap(); }
    assert!(at.elapsed() < Duration::from_secs(10), "6 MiB queued in {:?}", at.elapsed());
    sink.hold(false);
}

#[test]
fn the_harness_waits_while_too_much_is_queued_until_it_ends() {
    let sink = Sink::default();
    sink.hold(true);
    let (outgoing, mut stream, _writer) = started(&sink);
    stream.write_all(&vec![b'x'; QUEUED + 1]).unwrap();
    let waiting = outgoing.clone();
    let throttled = std::thread::spawn(move || waiting.throttle());
    std::thread::sleep(Duration::from_millis(200));
    assert!(!throttled.is_finished(), "the harness's output goes on while the editor reads nothing");
    outgoing.end_harness();
    throttled.join().unwrap();
    sink.hold(false);
}

#[test]
fn a_shut_attachment_drops_what_waits_and_takes_nothing() {
    let sink = Sink::default();
    sink.hold(true);
    let (outgoing, mut stream, writer) = started(&sink);
    stream.write_all(b"one\n").unwrap();
    // The first chunk is in flight, held at the sink; the next waits behind it.
    while !outgoing.lock().writing { std::thread::yield_now(); }
    stream.write_all(&[b'x'; 1000]).unwrap();
    stream.shutdown(std::net::Shutdown::Both).unwrap();
    assert_eq!(stream.write(b"after\n").unwrap_err().kind(), io::ErrorKind::BrokenPipe);
    outgoing.throttle();
    sink.hold(false);
    writer.join().unwrap();
    assert_eq!(sink.bytes(), b"one\n", "only the chunk already in flight");
}

#[test]
fn the_end_waits_for_the_editor_a_bounded_time() {
    let sink = Sink::default();
    sink.hold(true);
    let (outgoing, mut stream, _writer) = started(&sink);
    stream.write_all(b"{\"exit\":0}\n").unwrap();
    let at = Instant::now();
    outgoing.drain(Duration::from_millis(300));
    let waited = at.elapsed();
    assert!(waited >= Duration::from_millis(250) && waited < Duration::from_secs(10), "waited {waited:?}");
    sink.hold(false);
    outgoing.drain(Duration::from_secs(5));
    assert_eq!(sink.bytes(), b"{\"exit\":0}\n");
}

#[test]
fn kept_pipes_are_inheritable_no_more_and_still_open() {
    // This process's standard handles, as the host's: after keeping, none
    // is inherited, and each still writes.
    keep_editor_pipes().unwrap();
    for handle in [io::stdin().as_raw_handle(), io::stdout().as_raw_handle(), io::stderr().as_raw_handle()] {
        if handle.is_null() { continue; }
        assert!(!inherit_flag(handle, false).unwrap(), "{handle:?} is still inherited");
    }
    io::stderr().write_all(b"kept\n").unwrap();
    io::stdout().flush().unwrap();
}

#[test]
fn clearing_the_flag_neither_closes_nor_makes_a_handle() {
    // A pipe std made: never inherited; clearing again is no error, and
    // the handle still carries its bytes.
    let (mut reader, mut writer) = io::pipe().unwrap();
    assert!(!inherit_flag(writer.as_raw_handle(), false).unwrap());
    assert!(!inherit_flag(writer.as_raw_handle(), true).unwrap());
    writer.write_all(b"still open").unwrap();
    drop(writer);
    let mut got = String::new();
    reader.read_to_string(&mut got).unwrap();
    assert_eq!(got, "still open");
}

/// A socket's name in a directory of this test's own, gone with it.
struct Place(PathBuf);

impl Place {
    fn new(name: &str) -> Self {
        let directory = std::env::temp_dir().join(format!("rh-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&directory).unwrap();
        Self(directory)
    }
    fn socket(&self) -> PathBuf { self.0.join("host.sock") }
}

impl Drop for Place {
    fn drop(&mut self) { let _ = std::fs::remove_dir_all(&self.0); }
}

#[test]
fn servers_attach_over_the_socket_one_after_another() {
    let place = Place::new("turns");
    let listener = Arc::new(listen(Some(&place.socket())).unwrap());
    let serving = listener.clone();
    std::thread::spawn(move || {
        for stream in serving.incoming().map_while(Result::ok) {
            // Each is told back what it says, through a clone of its attachment.
            let (mut reading, mut writing) = (stream.try_clone().unwrap(), stream);
            let mut said = [0; 5];
            // One let go of before it said anything: the next is served.
            if reading.read_exact(&mut said).is_err() { continue; }
            writing.write_all(&said).unwrap();
            writing.shutdown(Shutdown::Both).unwrap();
        }
    });
    for said in [b"first", b"secnd", b"third"] {
        let mut server = TcpStream::from(winsock::connect(&place.socket()).unwrap());
        server.write_all(said).unwrap();
        let mut heard = Vec::new();
        server.read_to_end(&mut heard).unwrap();
        assert_eq!(heard, said);
    }
    // One gone before it was taken stops nothing.
    drop(winsock::connect(&place.socket()).unwrap());
    let mut server = TcpStream::from(winsock::connect(&place.socket()).unwrap());
    server.write_all(b"after").unwrap();
    server.read_exact(&mut [0; 5]).unwrap();
}

#[test]
fn only_an_ended_hosts_socket_is_replaced() {
    let place = Place::new("left");
    let live = listen_local(&place.socket()).unwrap();
    assert_eq!(listen_local(&place.socket()).unwrap_err().to_string(), "is live");
    drop(live);
    assert!(std::fs::symlink_metadata(place.socket()).is_ok(), "an ended host leaves its socket's file");
    drop(listen_local(&place.socket()).unwrap());
    std::fs::remove_file(place.socket()).unwrap();
    std::fs::write(place.socket(), "someone's").unwrap();
    assert_eq!(listen_local(&place.socket()).unwrap_err().kind(), io::ErrorKind::AlreadyExists);
    assert_eq!(std::fs::read_to_string(place.socket()).unwrap(), "someone's");
}

#[test]
fn a_name_too_long_for_a_socket_is_refused_whole() {
    let place = Place::new("long");
    let base = place.0.to_str().unwrap().len() + 1;
    assert!(listen_local(&place.0.join("s".repeat(107 - base))).is_ok(), "107 bytes");
    let refused = listen_local(&place.0.join("s".repeat(108 - base))).unwrap_err();
    assert_eq!(refused.kind(), io::ErrorKind::InvalidInput, "{refused}");
    // Bytes, not characters: three a piece here.
    let refused = listen_local(&place.0.join("\u{5C08}".repeat((110 - base) / 3 + 1))).unwrap_err();
    assert_eq!(refused.kind(), io::ErrorKind::InvalidInput, "{refused}");
}

#[test]
fn a_server_that_reads_nothing_is_waited_for_a_bounded_time() {
    let place = Place::new("stall");
    let listener = listen_local(&place.socket()).unwrap();
    let _server = winsock::connect(&place.socket()).unwrap();
    let mut stream = Stream::Socket(TcpStream::from(accept(&listener).unwrap()));
    stream.set_write_timeout(Some(Duration::from_secs(2))).unwrap();
    let at = Instant::now();
    let block = vec![b'x'; 65536];
    let refused = (0..1000).find_map(|_| stream.write_all(&block).err()).expect("64 MiB went to a server that reads nothing");
    assert!(at.elapsed() >= Duration::from_secs(1) && at.elapsed() < Duration::from_secs(20), "{refused} after {:?}", at.elapsed());
}

#[test]
fn a_connection_taken_is_inherited_by_no_child() {
    let place = Place::new("kept");
    let listener = listen_local(&place.socket()).unwrap();
    let _server = winsock::connect(&place.socket()).unwrap();
    let taken = accept(&listener).unwrap();
    for socket in [listener.as_raw_socket(), taken.as_raw_socket()] {
        assert!(!inherit_flag(socket as RawHandle, false).unwrap());
    }
}

#[test]
fn a_host_about_to_end_takes_its_socket_away() {
    let place = Place::new("end");
    let Listener::Socket(_listening) = listen(Some(&place.socket())).unwrap() else { panic!("no socket") };
    close_endpoint(Some(&place.socket()));
    assert!(std::fs::symlink_metadata(place.socket()).is_err());
    assert!(winsock::connect(&place.socket()).is_err());
}

/// `{"stop":true}` over a real socket, against what a harness here does: one
/// ends with its stdin, one reads nothing and is ended once its grace is
/// over, though a line it never reads holds the attached server's connection.
#[test]
fn a_harness_asked_to_stop_ends() {
    let place = Place::new("stop");
    for (program, arguments, line, ends_by_itself) in [("findstr", &["x"][..], 0, true), ("ping", &["-n", "60", "127.0.0.1"][..], 1 << 20, false)] {
        let mut child = std::process::Command::new(program).args(arguments)
            .stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::null()).spawn().unwrap();
        let stdin = Arc::new(Mutex::new(child.stdin.take()));
        let stop = Arc::new(crate::Stop::new(stdin.clone()));
        let shared = crate::Shared { seq: 0, store: crate::Store::open(&place.0).unwrap(), attached: None, next_attachment: 0, stdin: stdin.clone(), closed: false };
        crate::serve_all(listen(Some(&place.socket())).unwrap(), Arc::new(Mutex::new(shared)), Some(stop.clone()));
        let connect = || TcpStream::from(winsock::connect(&place.socket()).unwrap());
        let mut attached = connect();
        writeln!(attached, r#"{{"attach":{{"from":1,"steal":false}}}}"#).unwrap();
        if line > 0 {
            writeln!(attached, r#"{{"write":"{}"}}"#, "x".repeat(line)).unwrap();
            while stdin.try_lock().is_ok() { std::thread::sleep(Duration::from_millis(10)); }
        }
        let started = Instant::now();
        writeln!(connect(), r#"{{"stop":true}}"#).unwrap();
        crate::wait_while_kept(&mut child, &place.0, &stop).unwrap();
        assert_eq!(started.elapsed() >= crate::host_stop::STOP_GRACE, !ends_by_itself, "{program} took {:?}", started.elapsed());
        close_endpoint(Some(&place.socket()));
    }
}

/// What stands where the socket goes and is no socket is left, whatever kind
/// of thing it is, and refuses the start.
#[test]
fn only_a_socket_is_ever_taken_away() {
    let place = Place::new("kinds");
    std::fs::write(place.socket(), "mine").unwrap();
    assert!(!is_socket(&place.socket()));
    assert!(listen_local(&place.socket()).is_err());
    assert_eq!(std::fs::read(place.socket()).unwrap(), b"mine");
    std::fs::remove_file(place.socket()).unwrap();
    std::fs::create_dir(place.socket()).unwrap();
    assert!(!is_socket(&place.socket()) && listen_local(&place.socket()).is_err() && place.socket().is_dir());
    std::fs::remove_dir(place.socket()).unwrap();
    drop(listen_local(&place.socket()).unwrap());
    assert!(is_socket(&place.socket()), "an ended host's");
    // Windows's own stand-ins for its store's programs are reparse points too, neither link nor directory, where there
    // are any.
    let programs = std::env::var_os("LOCALAPPDATA").map(|local| PathBuf::from(local).join("Microsoft/WindowsApps"));
    for entry in programs.and_then(|programs| std::fs::read_dir(programs).ok()).into_iter().flatten().flatten() {
        assert!(!is_socket(&entry.path()), "{}", entry.path().display());
    }
}
