//! The registry's sockets, each test against a registry of its own and a
//! directory of its own (under `TPROC_WORK` when it is set): bytes both
//! ways and their end, refusals by name, a listener closed with its accept
//! in flight, keys that outlive the socket numbers Windows hands out again,
//! and a peer that never reads.
use super::*;
use std::collections::HashSet;
use std::path::PathBuf;

/// A fresh directory for test NAME, and the socket path in it.
pub(in super::super) fn place(name: &str) -> PathBuf {
    let base = std::env::var_os("TPROC_WORK").map_or_else(std::env::temp_dir, PathBuf::from);
    let dir = base.join(format!("sock-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir.join("s.sock")
}

/// A listener at a fresh path, a client connected to it and the server's
/// side accepted: (listener, client, server), each a source of REGISTRY.
fn connected(registry: &Registry, name: &str) -> (SourceKey, SourceKey, SourceKey) {
    let path = place(name);
    let listener = registry.add_listener(socket::listen(&path).unwrap()).unwrap();
    let client = registry.add_socket(socket::connect(&path).unwrap()).unwrap();
    assert_eq!(registry.poll(&[(listener, READABLE)], 5_000), [READABLE], "a connection makes its listener readable");
    let server = registry.accept(listener).unwrap();
    (listener, client, server)
}

/// What KEY reads, up to WANT bytes or its end, within 10 s.
pub(in super::super) fn take(registry: &Registry, key: SourceKey, want: usize) -> Vec<u8> {
    let (mut got, mut buf) = (Vec::new(), [0u8; 8192]);
    let deadline = Instant::now() + Duration::from_secs(10);
    while got.len() < want && Instant::now() < deadline {
        registry.poll(&[(key, READABLE)], 1_000);
        match registry.read(key, &mut buf) {
            Ok(0) => break,
            Ok(n) => got.extend_from_slice(&buf[..n]),
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => {}
            Err(error) => panic!("read: {error}"),
        }
    }
    got
}

/// Hand all of DATA to writer KEY, as a process's sends do: each write once
/// the last is done.
pub(in super::super) fn put(registry: &Registry, key: SourceKey, mut data: &[u8]) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !data.is_empty() {
        assert!(Instant::now() < deadline, "the writer took nothing for 10 s");
        registry.poll(&[(key, WRITABLE)], 1_000);
        data = &data[registry.write(key, data).unwrap()..];
    }
}

/// DATA through WRITER to READER, written and read in turns, as two
/// processes would: a peer that does not read holds the writer up.
pub(in super::super) fn exchange(registry: &Registry, writer: SourceKey, reader: SourceKey, mut data: &[u8]) -> Vec<u8> {
    let (want, mut got, mut buf) = (data.len(), Vec::new(), [0u8; 8192]);
    let deadline = Instant::now() + Duration::from_secs(10);
    while got.len() < want && Instant::now() < deadline {
        if !data.is_empty() && registry.poll(&[(writer, WRITABLE)], 0) == [WRITABLE] { data = &data[registry.write(writer, data).unwrap()..]; }
        registry.poll(&[(reader, READABLE)], 20);
        match registry.read(reader, &mut buf) {
            Ok(n) => got.extend_from_slice(&buf[..n]),
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => {}
            Err(error) => panic!("read: {error}"),
        }
    }
    got
}

/// Wait until every cancelled or taken operation has had its completion.
pub(in super::super) fn drained(registry: &Registry) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while !lock(&registry.shared).draining.is_empty() {
        assert!(Instant::now() < deadline, "a cancelled operation's completion never came");
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn a_local_socket_carries_bytes_both_ways_then_its_end() {
    let registry = Registry::new().unwrap();
    let (_, client, server) = connected(&registry, "both");
    let (to_server, to_client) = (registry.socket_writer(client).unwrap(), registry.socket_writer(server).unwrap());
    assert_eq!(registry.poll(&[(client, WRITABLE)], 0), [WRITABLE], "a connected socket's wait for its connect ends at once");
    put(&registry, to_server, "ping 值\n".as_bytes());
    assert_eq!(take(&registry, server, 9), "ping 值\n".as_bytes());
    let big: Vec<u8> = (0..3_000_000u32).map(|i| (i % 251) as u8).collect();
    assert_eq!(exchange(&registry, to_client, client, &big), big, "every byte, in order, across reads");
    registry.shut_write(to_server);
    assert_eq!(registry.poll(&[(server, READABLE)], 5_000), [BROKEN], "the end of the client's data");
    assert_eq!(registry.read(server, &mut [0; 8]).unwrap(), 0);
    put(&registry, to_client, b"after");
    assert_eq!(take(&registry, client, 5), b"after", "the other way stays open after one side's end");
}

#[test]
fn a_socket_names_its_listener_and_an_unnamed_peer_as_empty() {
    let registry = Registry::new().unwrap();
    let path = place("names");
    let listener = registry.add_listener(socket::listen(&path).unwrap()).unwrap();
    let client = registry.add_socket(socket::connect(&path).unwrap()).unwrap();
    assert_eq!(registry.poll(&[(listener, READABLE)], 5_000), [READABLE]);
    let server = registry.accept(listener).unwrap();
    let bound = path.to_str().unwrap().replace('/', "\\");
    assert_eq!(registry.socket_name(listener, true).unwrap(), bound);
    assert_eq!(registry.socket_name(client, false).unwrap(), bound, "the client's peer is the listener's name");
    assert_eq!(registry.socket_name(server, true).unwrap(), bound, "an accepted connection is at the listener's name");
    assert_eq!((registry.socket_name(client, true).unwrap(), registry.socket_name(server, false).unwrap()), (String::new(), String::new()),
               "a client that bound no name has none, as on Linux");
}

#[test]
fn a_closed_writer_finishes_its_write_and_then_its_peer_sees_the_end() {
    let registry = Registry::new().unwrap();
    let (_, client, server) = connected(&registry, "close");
    let to_server = registry.socket_writer(client).unwrap();
    let data = vec![7u8; 64 * 1024];
    assert_eq!(registry.write(to_server, &data).unwrap(), data.len());
    registry.shut_write(to_server);
    registry.end(to_server, false);
    registry.end(client, false);
    assert_eq!(take(&registry, server, usize::MAX), data, "the write in flight, whole, then the end");
}

#[test]
fn nothing_there_is_missing_and_a_closed_listener_refuses() {
    let path = place("refused");
    assert_eq!(crate::host::c_number(&socket::connect(&path).unwrap_err()), Some(libc::ENOENT));
    let registry = Registry::new().unwrap();
    let listener = registry.add_listener(socket::listen(&path).unwrap()).unwrap();
    registry.end(listener, false);
    let refused = socket::connect(&path).unwrap_err();
    assert_eq!(crate::host::c_number(&refused), Some(libc::ECONNREFUSED));
    assert_eq!(crate::host::words(&refused), "Connection refused", "C's words, as Lisp reads them");
    assert!(path.exists(), "the endpoint stays after its listener, as on Linux");
    assert_eq!(crate::host::c_number(&socket::listen(&path).unwrap_err()), Some(libc::EADDRINUSE), "a stale endpoint is never bound over");
    let missing_dir = path.with_file_name("no-such-dir").join("s.sock");
    assert_eq!(crate::host::c_number(&socket::listen(&missing_dir).unwrap_err()), Some(libc::ENOENT));
}

#[test]
fn a_file_there_is_never_bound_over_nor_removed() {
    let path = place("file");
    std::fs::write(&path, b"mine").unwrap();
    assert_eq!(crate::host::c_number(&socket::listen(&path).unwrap_err()), Some(libc::EADDRINUSE));
    assert_eq!(std::fs::read(&path).unwrap(), b"mine");
}

#[test]
fn a_name_is_bound_whole_or_refused_whole() {
    let dir = place("length").with_file_name("");
    let at = |len: usize| {
        let mut name = dir.to_str().unwrap().to_owned();
        name.push_str(&"n".repeat(len - name.len()));
        PathBuf::from(name)
    };
    assert!(socket::listen(&at(107)).is_ok(), "107 bytes, the most sun_path holds with its NUL");
    assert_eq!(crate::host::c_number(&socket::listen(&at(108)).unwrap_err()), Some(libc::ENAMETOOLONG));
    assert_eq!(crate::host::c_number(&socket::listen(&dir.join("a\0b")).unwrap_err()), Some(libc::EINVAL));
    let wide = dir.join("值值值.sock");
    assert!(socket::listen(&wide).is_ok() && wide.exists(), "a name is UTF-8, as Windows reads sun_path");
}

#[test]
fn an_exact_name_binds_plain_where_that_is_the_same_file() {
    assert_eq!(socket::plain(r"\\?\C:\a\b.sock"), r"C:\a\b.sock");
    assert_eq!(socket::plain(r"\\?\UNC\srv\share\b.sock"), r"\\srv\share\b.sock");
    assert_eq!(socket::plain(r"\\?\C:\a.\b.sock"), r"\\?\C:\a.\b.sock", "a closing dot Windows would drop keeps the exact form");
    assert_eq!(socket::plain(r"\\?\C:\CON\b.sock"), r"\\?\C:\CON\b.sock", "a device's name keeps the exact form");
    assert_eq!(socket::plain(r"C:\a\b.sock"), r"C:\a\b.sock");
    assert_eq!(socket::plain(r"\\?\Volume{0a1b}\a\b.sock"), r"\\?\Volume{0a1b}\a\b.sock", "a volume's name has no plain form");
}

#[test]
fn a_listener_s_failure_is_told_once_and_it_accepts_again() {
    let registry = Registry::new().unwrap();
    let path = place("failed");
    let listener = registry.add_listener(socket::listen(&path).unwrap()).unwrap();
    if let Some(Source::Listener { failed, .. }) = source(&mut lock(&registry.shared), listener) { *failed = Some(10055); }
    assert_eq!(registry.poll(&[(listener, READABLE)], 0), [BROKEN]);
    assert_eq!(registry.accept(listener).unwrap_err().raw_os_error(), Some(10055), "told once");
    assert_ne!(registry.poll(&[(listener, READABLE)], 0), [BROKEN], "and no more: no wait spins on it");
    let _client = registry.add_socket(socket::connect(&path).unwrap()).unwrap();
    assert_eq!(registry.poll(&[(listener, READABLE)], 5_000), [READABLE]);
    assert!(registry.accept(listener).is_ok(), "the next connection is accepted");
}

#[test]
fn a_failure_that_stays_is_told_once_a_second() {
    let registry = Registry::new().unwrap();
    let listener = registry.add_listener(socket::listen(&place("stays")).unwrap()).unwrap();
    let fail = || if let Some(Source::Listener { failed, .. }) = source(&mut lock(&registry.shared), listener) { *failed = Some(10055); };
    fail();
    assert_eq!(registry.poll(&[(listener, READABLE)], 0), [BROKEN]);
    assert!(registry.accept(listener).is_err());
    fail();
    assert_eq!(registry.poll(&[(listener, READABLE)], 0), [0], "the next is held back");
    let started = Instant::now();
    assert_eq!(registry.poll(&[(listener, READABLE)], 200), [0], "a wait shorter than the pause ends in its time");
    assert!(started.elapsed() < Duration::from_millis(900));
    assert_eq!(registry.poll(&[(listener, READABLE)], -1), [BROKEN], "and a wait with no end wakes to tell it");
    assert!(started.elapsed() >= Duration::from_millis(900), "{:?}", started.elapsed());
}

#[test]
fn a_connect_past_the_backlog_never_waits_long() {
    let registry = Registry::new().unwrap();
    let path = place("backlog");
    let _listener = registry.add_listener(socket::listen(&path).unwrap()).unwrap();
    let (mut made, mut refused, mut slowest) = (Vec::new(), 0, Duration::ZERO);
    for _ in 0..300 {
        let started = Instant::now();
        match socket::connect(&path) { Ok(socket) => made.push(socket), Err(_) => refused += 1 }
        slowest = slowest.max(started.elapsed());
    }
    println!("300 connects, none accepted but one: {} made, {refused} refused, the slowest {slowest:?}", made.len());
    assert!(slowest < Duration::from_secs(1), "a connect past the backlog waited {slowest:?}");
}

#[test]
fn a_listener_closed_with_its_accept_in_flight_frees_it() {
    let registry = Registry::new().unwrap();
    let listener = registry.add_listener(socket::listen(&place("abort")).unwrap()).unwrap();
    assert!(matches!(source(&mut lock(&registry.shared), listener), Some(Source::Listener { pending: Some(_), .. })));
    registry.end(listener, false);
    drained(&registry);
    assert_eq!(registry.poll(&[(listener, READABLE)], 0), [INVALID]);
}

#[test]
fn socket_numbers_come_back_but_keys_never_do() {
    let registry = Registry::new().unwrap();
    let path = place("reuse");
    let listener = registry.add_listener(socket::listen(&path).unwrap()).unwrap();
    let (mut numbers, mut reused, mut keys) = (HashSet::new(), 0, HashSet::new());
    for round in 0..200u32 {
        let made = socket::connect(&path).unwrap();
        if !numbers.insert(std::os::windows::io::AsRawSocket::as_raw_socket(&made)) { reused += 1; }
        let client = registry.add_socket(made).unwrap();
        assert_eq!(registry.poll(&[(listener, READABLE)], 5_000), [READABLE]);
        let server = registry.accept(listener).unwrap();
        let to_server = registry.socket_writer(client).unwrap();
        put(&registry, to_server, &round.to_le_bytes());
        assert_eq!(take(&registry, server, 4), round.to_le_bytes(), "round {round}'s bytes reach round {round}'s peer");
        for key in [client, server, to_server] {
            assert!(keys.insert((key.slot(), key.generation())), "a key is never handed out twice");
            registry.end(key, false);
            assert_eq!(registry.poll(&[(key, READABLE)], 0), [INVALID]);
        }
    }
    println!("socket numbers reused: {reused} of 200");
    assert!(reused > 0, "Windows reused no socket number: the generations were not put to the test");
    drained(&registry);
}

#[test]
fn a_peer_that_never_reads_holds_up_no_other_source() {
    let registry = Registry::new().unwrap();
    let (_, _stalled, server) = connected(&registry, "stalled");
    let to_stalled = registry.socket_writer(server).unwrap();
    let chunk = vec![1u8; 64 * 1024];
    let (started, mut taken) = (Instant::now(), 0usize);
    while taken < 8 * 1024 * 1024 && started.elapsed() < Duration::from_secs(5) {
        if registry.poll(&[(to_stalled, WRITABLE)], 200) == [WRITABLE] { taken += registry.write(to_stalled, &chunk).unwrap(); }
    }
    println!("bytes a peer that never reads was handed in {:?}: {taken}", started.elapsed());
    let (_, client, live) = connected(&registry, "live");
    let to_live = registry.socket_writer(client).unwrap();
    let started = Instant::now();
    put(&registry, to_live, b"hello");
    assert_eq!(take(&registry, live, 5), b"hello");
    assert!(started.elapsed() < Duration::from_secs(2), "another connection waited on the stalled one");
}
