//! The stdio transport's queue (`host_windows.rs`): what reaches stdout, in
//! what order, and what waits on what. Its sink here is memory, or one held.
//! The editor's pipes kept from the processes the host starts. And the pipe
//! its servers attach over.
use super::{Ends, Outgoing, PipeStream, QUEUED, STOP_GRACE, Stream, close_endpoint, inherit_flag, keep_editor_pipes, listen_at, listen_local, pipe, wait_while_kept};
use std::io::{self, Read, Write};
use std::net::Shutdown;
use std::os::windows::io::AsRawHandle;
use std::path::{Path, PathBuf};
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

/// An endpoint's file in a directory of this test's own, gone with it.
struct Place(PathBuf);

impl Place {
    fn new(name: &str) -> Self {
        let directory = std::env::temp_dir().join(format!("rh-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&directory).unwrap();
        Self(directory)
    }
    fn file(&self) -> PathBuf { self.0.join("host.pipe") }
}

impl Drop for Place {
    fn drop(&mut self) { let _ = std::fs::remove_dir_all(&self.0); }
}

/// A server's connection to the host whose endpoint's file is FILE.
fn reach(file: &Path) -> PipeStream {
    PipeStream::new(pipe::connect(file, Duration::from_secs(5)).unwrap()).unwrap()
}

/// Both ends of one connection: the server's, and the host's.
fn both(place: &Place) -> (PipeStream, PipeStream) {
    let listening = listen_local(&place.file()).unwrap();
    let server = reach(&place.file());
    (server, listening.accept().unwrap())
}

#[test]
fn servers_attach_over_the_pipe_one_after_another() {
    let place = Place::new("turns");
    let listener = Arc::new(listen_at(Some(&place.file())).unwrap());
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
        let mut server = reach(&place.file());
        server.write_all(said).unwrap();
        let mut heard = Vec::new();
        server.read_to_end(&mut heard).unwrap();
        assert_eq!(heard, said);
    }
    // One gone before it was taken stops nothing.
    drop(reach(&place.file()));
    let mut server = reach(&place.file());
    server.write_all(b"after").unwrap();
    server.read_exact(&mut [0; 5]).unwrap();
}

/// A stop is one line of a connection its editor closed at once: it is read
/// whether the host was waiting for it or not.
#[test]
fn a_line_is_read_though_its_server_has_gone() {
    let place = Place::new("brief");
    let listening = listen_local(&place.file()).unwrap();
    for waits in [false, true] {
        let file = place.file();
        let brief = move || { if waits { std::thread::sleep(Duration::from_millis(100)); } writeln!(reach(&file), r#"{{"stop":true}}"#).unwrap() };
        let sending = std::thread::spawn(brief);
        if !waits { while !sending.is_finished() { std::thread::yield_now(); } }
        let mut said = String::new();
        listening.accept().unwrap().read_to_string(&mut said).unwrap();
        assert_eq!(said, "{\"stop\":true}\n", "waiting: {waits}");
        sending.join().unwrap();
    }
}

#[test]
fn only_an_ended_hosts_file_is_replaced() {
    let place = Place::new("left");
    let live = listen_local(&place.file()).unwrap();
    assert_eq!(listen_local(&place.file()).err().unwrap().to_string(), "is live");
    // Live too with no room: nothing here takes the client that first look was, so the one instance is its still.
    assert_eq!(pipe::connect(&place.file(), Duration::ZERO).unwrap_err().raw_os_error(), Some(pipe::BUSY));
    assert_eq!(listen_local(&place.file()).err().unwrap().to_string(), "is live");
    drop(live);
    assert!(std::fs::symlink_metadata(place.file()).is_ok(), "an ended host leaves its endpoint's file");
    drop(listen_local(&place.file()).unwrap());
    // One that ended before it wrote its file.
    std::fs::write(place.file(), "").unwrap();
    drop(listen_local(&place.file()).unwrap());
    std::fs::write(place.file(), "someone's").unwrap();
    assert_eq!(listen_local(&place.file()).err().unwrap().kind(), io::ErrorKind::AlreadyExists);
    assert_eq!(std::fs::read_to_string(place.file()).unwrap(), "someone's");
    std::fs::remove_file(place.file()).unwrap();
    std::fs::create_dir(place.file()).unwrap();
    assert!(listen_local(&place.file()).is_err() && place.file().is_dir());
}

#[test]
fn a_session_s_path_may_be_long() {
    let place = Place::new("long");
    let mut dir = place.0.clone();
    while dir.as_os_str().len() < 900 { dir.push("\u{5C08}\u{684C} long".repeat(8)); }
    let file = dir.join("host.pipe");
    let listening = listen_local(&file).unwrap();
    reach(&file).write_all(b"hello").unwrap();
    let mut said = Vec::new();
    listening.accept().unwrap().read_to_end(&mut said).unwrap();
    assert_eq!(said, b"hello");
    close_endpoint(Some(&file));
}

#[test]
fn a_server_that_reads_nothing_is_waited_for_a_bounded_time() {
    let place = Place::new("stall");
    let (_server, host) = both(&place);
    let mut stream = Stream::Pipe(host);
    stream.set_write_timeout(Some(Duration::from_secs(2))).unwrap();
    let at = Instant::now();
    let block = vec![b'x'; 65536];
    let sent = (0..1000).position(|_| stream.write_all(&block).is_err()).expect("64 MiB went to a server that reads nothing");
    assert!((1..=16).contains(&sent), "{sent} blocks of 64 KiB were taken");
    assert!(at.elapsed() >= Duration::from_millis(1900) && at.elapsed() < Duration::from_secs(20), "{:?}", at.elapsed());
}

/// The supervisor keeps a clone for reading while it waits for its harness:
/// its server must see a shut connection end all the same.
#[test]
fn a_shut_connection_ends_for_its_peer_whatever_clones_there_are() {
    let place = Place::new("shut");
    let (mut server, host) = both(&place);
    let unused = host.try_clone().unwrap();
    let mut reading = host.try_clone().unwrap();
    let reader = std::thread::spawn(move || reading.read(&mut [0; 8]).unwrap());
    std::thread::sleep(Duration::from_millis(50));
    let mut last = host.try_clone().unwrap();
    last.write_all(b"last").unwrap();
    assert_eq!(host.shutdown(Shutdown::Write).unwrap_err().kind(), io::ErrorKind::Unsupported);
    host.shutdown(Shutdown::Both).unwrap();
    assert_eq!(reader.join().unwrap(), 0, "a read under way ends");
    let mut heard = Vec::new();
    server.read_to_end(&mut heard).unwrap();
    assert_eq!(heard, b"last", "what was written before is read, then the end comes");
    assert_eq!(last.write(b"more").unwrap_err().kind(), io::ErrorKind::BrokenPipe);
    assert_eq!(last.read(&mut [0; 8]).unwrap(), 0);
    drop(unused);
}

#[test]
fn both_ways_at_once_and_whole() {
    let place = Place::new("ways");
    let (server, host) = both(&place);
    let sides = [(server, 1_u8), (host, 2_u8)].map(|(mut end, mark)| {
        let mut reading = end.try_clone().unwrap();
        // Each writes 3 MiB, more than both buffers, while it reads the other's.
        let writer = std::thread::spawn(move || { end.write_all(&vec![mark; 3 << 20]).unwrap(); end });
        (mark, writer, std::thread::spawn(move || { let mut all = vec![0; 3 << 20]; reading.read_exact(&mut all).unwrap(); all }))
    });
    for (mark, writer, reader) in sides {
        assert!(reader.join().unwrap().iter().all(|&byte| byte == 3 - mark));
        drop(writer.join().unwrap());
    }
}

#[test]
fn a_host_about_to_end_takes_its_file_away() {
    let place = Place::new("end");
    let Ends::Pipe(_listening) = listen_at(Some(&place.file())).unwrap().ends else { panic!("no pipe") };
    close_endpoint(Some(&place.file()));
    assert!(std::fs::symlink_metadata(place.file()).is_err());
    assert!(pipe::connect(&place.file(), Duration::ZERO).is_err());
}

#[test]
#[expect(unsafe_code, reason = "std does not count handles")]
fn hundreds_of_connections_leave_no_handle() {
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, GetProcessHandleCount};
    let place = Place::new("count");
    let listening = listen_local(&place.file()).unwrap();
    let count = || {
        let mut count = 0;
        // UNSAFE(std does not count handles)
        // SAFETY: this process's own pseudo-handle, and COUNT, a live local.
        assert_ne!(unsafe { GetProcessHandleCount(GetCurrentProcess(), &raw mut count) }, 0);
        count
    };
    let mut counts = Vec::new();
    for n in 0..300 {
        let mut server = reach(&place.file());
        let host = listening.accept().unwrap();
        server.write_all(b"x").unwrap();
        if n % 2 == 0 { host.shutdown(Shutdown::Both).unwrap(); }
        drop((server, host));
        if n % 100 == 50 { counts.push(count()); }
    }
    // Other tests of this process open and close theirs meanwhile.
    assert!(counts[2] < counts[0] + 100, "{counts:?}");
}

/// `{"stop":true}` over a real pipe, against what a harness here does: one
/// ends with its stdin, one reads nothing and is ended once its grace is
/// over, though a line it never reads holds the attached server's connection.
#[test]
fn a_harness_asked_to_stop_ends() {
    let place = Place::new("stop");
    for (program, arguments, line, ends_by_itself) in [("findstr", &["x"][..], 0, true), ("ping", &["-n", "60", "127.0.0.1"][..], 1 << 20, false)] {
        let mut child = std::process::Command::new(program).args(arguments)
            .stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::null()).spawn().unwrap();
        let stdin = Arc::new(Mutex::new(child.stdin.take()));
        let listening = listen_at(Some(&place.file())).unwrap();
        let stop = listening.stop.clone();
        let shared = crate::Shared { seq: 0, store: crate::Store::open(&place.0).unwrap(), attached: None, next_attachment: 0, stdin: stdin.clone(), closed: false };
        crate::accept_clients(listening, Arc::new(Mutex::new(shared)), true);
        let mut attached = reach(&place.file());
        writeln!(attached, r#"{{"attach":{{"from":1,"steal":false}}}}"#).unwrap();
        if line > 0 {
            writeln!(attached, r#"{{"write":"{}"}}"#, "x".repeat(line)).unwrap();
            while stdin.try_lock().is_ok() { std::thread::sleep(Duration::from_millis(10)); }
        }
        let started = Instant::now();
        writeln!(reach(&place.file()), r#"{{"stop":true}}"#).unwrap();
        wait_while_kept(&mut child, &place.0, &stop, &stdin).unwrap();
        assert_eq!(started.elapsed() >= STOP_GRACE, !ends_by_itself, "{program} took {:?}", started.elapsed());
        close_endpoint(Some(&place.file()));
    }
}
