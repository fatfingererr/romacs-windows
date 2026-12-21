//! The registry's named pipes that go both ways, each test against a registry
//! of its own: bytes and their end, a client that left before it was looked
//! at, a full queue, a listener closed or failing, keys that outlive the
//! handle values Windows hands out again, and a peer that never reads.
use super::*;
use crate::host::proc_windows::registry::listen::tests::{drained, exchange, place, put, take};
use romacs_record::pipe;
use std::collections::HashSet;
use std::path::{Path, PathBuf};

/// A file of its own for test NAME's pipe.
fn file(name: &str) -> PathBuf { place(&format!("pipe-{name}")).with_file_name("host.pipe") }

fn listening(registry: &Registry, file: &Path) -> SourceKey {
    let (server, first) = Server::new().unwrap();
    server.publish(file).unwrap();
    registry.add_pipe_listener(server, first).unwrap()
}

fn reach(registry: &Registry, file: &Path) -> SourceKey {
    registry.add_pipe(pipe::connect(file, Duration::from_secs(5)).unwrap()).unwrap()
}

/// A listener, a client connected to it and the server's side accepted.
fn connected(registry: &Registry, name: &str) -> (SourceKey, SourceKey, SourceKey) {
    let file = file(name);
    let listener = listening(registry, &file);
    let client = reach(registry, &file);
    (listener, client, next(registry, listener))
}

fn next(registry: &Registry, listener: SourceKey) -> SourceKey {
    assert_eq!(registry.poll(&[(listener, READABLE)], 5_000), [READABLE], "a connection makes its listener readable");
    registry.accept(listener).unwrap()
}

/// How many connections wait for `accept` at LISTENER.
fn queued(registry: &Registry, listener: SourceKey) -> usize {
    match source(&mut lock(&registry.shared), listener) {
        Some(Source::Listener { at: Listening::Pipe(instances), .. }) => instances.ready.len(),
        _ => panic!("no pipe's listener"),
    }
}

#[test]
fn a_pipe_carries_bytes_both_ways_then_its_end() {
    let registry = Registry::new().unwrap();
    let (_, client, server) = connected(&registry, "both");
    let (to_server, to_client) = (registry.socket_writer(client).unwrap(), registry.socket_writer(server).unwrap());
    assert_eq!(registry.poll(&[(client, WRITABLE)], 0), [WRITABLE], "a wait for its connect ends at once");
    put(&registry, to_server, "ping 值\n".as_bytes());
    assert_eq!(take(&registry, server, 9), "ping 值\n".as_bytes());
    let big: Vec<u8> = (0..3_000_000u32).map(|i| (i % 251) as u8).collect();
    assert_eq!(exchange(&registry, to_client, client, &big), big, "every byte, in order, across reads");
    assert!(!registry.half_closes(to_server), "its data has no end but its closing");
    assert_eq!(registry.socket_name(server, false).unwrap(), "");
    for key in [client, to_server] { registry.end(key, false); }
    assert_eq!(registry.poll(&[(server, READABLE)], 5_000), [BROKEN], "both of its sources closed, the peer sees the end");
    assert_eq!(registry.read(server, &mut [0; 8]).unwrap(), 0);
}

#[test]
fn a_write_in_flight_at_the_close_still_arrives_whole() {
    let registry = Registry::new().unwrap();
    let (_, client, server) = connected(&registry, "close");
    let to_server = registry.socket_writer(client).unwrap();
    let chunk = vec![7u8; 64 * 1024];
    let (started, mut sent) = (Instant::now(), 0);
    // Past what the pipe holds: the last write is in flight.
    while started.elapsed() < Duration::from_secs(5) && registry.poll(&[(to_server, WRITABLE)], 200) == [WRITABLE] { sent += registry.write(to_server, &chunk).unwrap(); }
    assert!((64 * 1024..2 << 20).contains(&sent), "{sent} bytes taken with nobody reading");
    for key in [to_server, client] { registry.end(key, false); }
    assert_eq!(take(&registry, server, usize::MAX).len(), sent);
    drained(&registry);
}

#[test]
fn a_line_of_a_client_that_has_gone_is_read() {
    let registry = Registry::new().unwrap();
    let file = file("gone");
    let listener = listening(&registry, &file);
    for n in 0..5u8 {
        let mut brief = std::fs::File::from(pipe::connect(&file, Duration::from_secs(5)).unwrap());
        std::io::Write::write_all(&mut brief, &[n, b'\n']).unwrap();
    }
    for n in 0..5u8 { assert_eq!(take(&registry, next(&registry, listener), usize::MAX), [n, b'\n'], "in the order they came"); }
}

#[test]
fn a_busy_evaluator_leaves_a_bounded_queue_and_turns_the_rest_away() {
    let registry = Registry::new().unwrap();
    let file = file("queue");
    let listener = listening(&registry, &file);
    let mut waiting = Vec::new();
    // Nothing accepts: the queue fills, then the pipe is busy, and says so in the time given.
    let refused = loop {
        match pipe::connect(&file, Duration::from_millis(100)) {
            Ok(end) => waiting.push(end),
            Err(error) => break error,
        }
        assert!(waiting.len() < 40, "no bound");
    };
    assert_eq!(crate::host::c_number(&refused), Some(libc::EAGAIN), "there, and full: {refused}");
    assert_eq!((queued(&registry, listener), waiting.len()), (QUEUE, QUEUE + 1), "one more is at the instance nobody waits on");
    // One taken makes room for one.
    let first = next(&registry, listener);
    waiting.push(pipe::connect(&file, Duration::from_secs(5)).unwrap());
    let mut first_client = std::fs::File::from(waiting.remove(0));
    std::io::Write::write_all(&mut first_client, b"first").unwrap();
    drop(first_client);
    assert_eq!(take(&registry, first, usize::MAX), b"first");
    for _ in 0..QUEUE + 1 { let _ = next(&registry, listener); }
    assert_eq!(queued(&registry, listener), 0);
}

#[test]
fn a_closed_listener_turns_away_those_it_never_took() {
    let registry = Registry::new().unwrap();
    let file = file("ended");
    let listener = listening(&registry, &file);
    assert!(matches!(source(&mut lock(&registry.shared), listener), Some(Source::Listener { pending: Some(_), .. })));
    let client = reach(&registry, &file);
    assert_eq!(registry.poll(&[(listener, READABLE)], 5_000), [READABLE]);
    registry.end(listener, false);
    assert_eq!(registry.poll(&[(client, READABLE)], 5_000), [BROKEN], "its client sees the end");
    assert_eq!(registry.poll(&[(listener, READABLE)], 0), [INVALID]);
    drained(&registry);
    let refused = pipe::connect(&file, Duration::ZERO).unwrap_err();
    assert_eq!((crate::host::c_number(&refused), crate::host::words(&refused).as_str()), (Some(libc::ECONNREFUSED), "Connection refused"), "C's words, as Lisp reads them");
    assert!(file.exists(), "the file stays after its listener, as a socket's");
    assert_eq!(crate::host::c_number(&Server::new().unwrap().0.publish(&file).unwrap_err()), Some(libc::EADDRINUSE), "a stale one is never written over");
    assert_eq!(crate::host::c_number(&pipe::connect(&file.with_file_name("none.pipe"), Duration::ZERO).unwrap_err()), Some(libc::ENOENT));
}

#[test]
fn a_failure_is_told_once_and_the_client_that_came_is_kept() {
    let registry = Registry::new().unwrap();
    let file = file("failed");
    let listener = listening(&registry, &file);
    let client = reach(&registry, &file);
    assert_eq!(registry.poll(&[(listener, READABLE)], 5_000), [READABLE]);
    if let Some(Source::Listener { failed, .. }) = source(&mut lock(&registry.shared), listener) { *failed = Some(8); }
    assert_eq!(registry.poll(&[(listener, READABLE)], 0), [BROKEN]);
    assert_eq!(registry.accept(listener).unwrap_err().raw_os_error(), Some(8), "told once");
    let server = next(&registry, listener);
    let to_client = registry.socket_writer(server).unwrap();
    put(&registry, to_client, b"kept");
    assert_eq!(take(&registry, client, 4), b"kept");
}

#[test]
fn handle_values_come_back_but_keys_never_do() {
    let registry = Registry::new().unwrap();
    let file = file("reuse");
    let listener = listening(&registry, &file);
    let (mut values, mut reused, mut keys) = (HashSet::new(), 0, HashSet::new());
    for round in 0..200u32 {
        let made = pipe::connect(&file, Duration::from_secs(5)).unwrap();
        if !values.insert(made.as_raw_handle() as usize) { reused += 1; }
        let client = registry.add_pipe(made).unwrap();
        let server = next(&registry, listener);
        let to_server = registry.socket_writer(client).unwrap();
        put(&registry, to_server, &round.to_le_bytes());
        assert_eq!(take(&registry, server, 4), round.to_le_bytes(), "round {round}'s bytes reach round {round}'s peer");
        for key in [client, server, to_server] {
            assert!(keys.insert((key.slot(), key.generation())), "a key is never handed out twice");
            registry.end(key, false);
            assert_eq!(registry.poll(&[(key, READABLE)], 0), [INVALID]);
        }
    }
    println!("handle values reused: {reused} of 200");
    assert!(reused > 0, "Windows reused no handle value: the generations were not put to the test");
    drained(&registry);
}

#[test]
fn a_peer_that_never_reads_holds_up_no_other_source() {
    let registry = Registry::new().unwrap();
    let (_, _stalled, server) = connected(&registry, "stalled");
    let to_stalled = registry.socket_writer(server).unwrap();
    let chunk = vec![1u8; 64 * 1024];
    let mut taken = 0;
    while registry.poll(&[(to_stalled, WRITABLE)], 200) == [WRITABLE] { taken += registry.write(to_stalled, &chunk).unwrap(); }
    println!("bytes a peer that never reads was handed: {taken}");
    assert!(taken < 2 << 20, "{taken}");
    let (_, client, live) = connected(&registry, "live");
    let to_live = registry.socket_writer(client).unwrap();
    let started = Instant::now();
    put(&registry, to_live, b"hello");
    assert_eq!(take(&registry, live, 5), b"hello");
    assert!(started.elapsed() < Duration::from_secs(2), "another connection waited on the stalled one");
    // A kill ends the write in flight, and frees it.
    registry.end(to_stalled, true);
    drained(&registry);
}
