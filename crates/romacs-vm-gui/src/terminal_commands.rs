//! One ordered wire for terminal input and publication acknowledgments.

use std::io::Write;
use std::os::unix::net::UnixStream;
use std::sync::{Arc, Mutex};

use crossbeam_channel::{Receiver, Select, Sender, TryRecvError, TrySendError, bounded};
use romacs_record::record;
use rustix::net::{SendFlags, send};

use crate::terminal_proto::{CLASS, kind};

const EXITED: &str = "Terminal session has exited";
const INLINE_KEY_BYTES: usize = 64;

fn packet(kind: u16, payload: &[u8]) -> Vec<u8> {
    let mut wire = Vec::new();
    record::encode(0, CLASS, kind, payload, &mut wire);
    wire
}

enum Command {
    Record(u16, Vec<u8>),
    LegacyRefresh(Vec<u8>),
    Flush,
}

struct Wire {
    stream: UnixStream,
    tail: Vec<u8>,
}

impl Wire {
    fn write(&mut self, command: Command) -> std::io::Result<bool> {
        if !self.tail.is_empty() {
            self.stream.write_all(&self.tail)?;
            self.tail.clear();
        }
        match command {
            Command::Record(kind, bytes) => {
                self.stream.write_all(&packet(kind, &bytes))?;
                Ok(kind != kind::CLOSE)
            }
            Command::LegacyRefresh(size) => {
                self.stream.write_all(&packet(kind::OPEN, &size))?;
                self.stream.write_all(&packet(kind::ACK, &[]))?;
                Ok(true)
            }
            Command::Flush => Ok(true),
        }
    }
}

#[derive(Clone)]
pub(crate) struct Commands {
    input: Sender<Command>,
    control: Sender<Command>,
    wire: Arc<Mutex<Wire>>,
}

impl Commands {
    fn channels(stream: UnixStream) -> (Self, Receiver<Command>, Receiver<Command>) {
        let (input, keys) = bounded(64);
        // An acknowledgment and a close fit independently of input and resize traffic.
        let (control, updates) = bounded(2);
        let wire = Arc::new(Mutex::new(Wire { stream, tail: Vec::new() }));
        (Self { input, control, wire }, keys, updates)
    }

    pub(crate) fn start(stream: UnixStream, id: u64) -> std::io::Result<Self> {
        let (commands, keys, updates) = Self::channels(stream);
        let wire = Arc::clone(&commands.wire);
        std::thread::Builder::new().name(format!("term-send-{id}")).spawn(move || {
            drain(&wire, &keys, &updates);
            let wire = wire.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            let _ = wire.stream.shutdown(std::net::Shutdown::Both);
        })?;
        Ok(commands)
    }

    pub(crate) fn send(&self, kind: u16, bytes: Vec<u8>) -> Result<(), String> {
        if kind == kind::INPUT && bytes.len() <= INLINE_KEY_BYTES && self.try_key(&bytes)? {
            return Ok(());
        }
        let tx = match kind {
            kind::ACK | kind::REFRESH | kind::CLOSE => &self.control,
            _ => &self.input,
        };
        queue(tx, Command::Record(kind, bytes))
    }

    pub(crate) fn legacy_refresh(&self, size: Vec<u8>) -> Result<(), String> {
        queue(&self.control, Command::LegacyRefresh(size))
    }

    /// The editor thread may write a short key when the wire is idle. The
    /// worker takes queued commands under the same lock, so an earlier key
    /// or resize cannot be overtaken.
    fn try_key(&self, bytes: &[u8]) -> Result<bool, String> {
        let Ok(mut wire) = self.wire.try_lock() else { return Ok(false); };
        if !self.input.is_empty() || !self.control.is_empty() || !wire.tail.is_empty() {
            return Ok(false);
        }
        let mut bytes = packet(kind::INPUT, bytes);
        match send(&wire.stream, &bytes, SendFlags::DONTWAIT | SendFlags::NOSIGNAL) {
            Ok(0) | Err(rustix::io::Errno::AGAIN | rustix::io::Errno::INTR) => Ok(false),
            Ok(n) => {
                if n < bytes.len() {
                    bytes.drain(..n);
                    wire.tail = bytes;
                    queue(&self.input, Command::Flush)?;
                }
                Ok(true)
            }
            Err(_) => Err(EXITED.into()),
        }
    }
}

fn drain(wire: &Mutex<Wire>, keys: &Receiver<Command>, updates: &Receiver<Command>) {
    let mut ready = Select::new_biased();
    ready.recv(updates);
    ready.recv(keys);
    loop {
        ready.ready();
        let mut wire = wire.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut command = updates.try_recv();
        if matches!(command, Err(TryRecvError::Empty)) { command = keys.try_recv(); }
        match command {
            Ok(command) => if !matches!(wire.write(command), Ok(true)) { break; },
            Err(TryRecvError::Empty) => {},
            _ => break,
        }
    }
}

fn queue(tx: &Sender<Command>, command: Command) -> Result<(), String> {
    tx.try_send(command).map_err(|error| match error {
        TrySendError::Full(_) => "Terminal command queue is full".into(),
        TrySendError::Disconnected(_) => EXITED.into(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;

    #[test]
    fn an_idle_key_reaches_the_socket_without_waiting_for_the_worker() {
        let (stream, mut peer) = UnixStream::pair().unwrap();
        peer.set_nonblocking(true).unwrap();
        let (commands, keys, _) = Commands::channels(stream);
        commands.send(kind::INPUT, b"x".to_vec()).unwrap();
        assert!(keys.is_empty());
        let expected = packet(kind::INPUT, b"x");
        let mut caught = vec![0; expected.len()];
        peer.read_exact(&mut caught).unwrap();
        assert_eq!(caught, expected);
    }

    #[test]
    fn an_inline_key_does_not_overtake_outstanding_input() {
        let (stream, _) = UnixStream::pair().unwrap();
        let (commands, keys, _) = Commands::channels(stream);
        commands.send(kind::OPEN, vec![7]).unwrap();
        commands.send(kind::INPUT, b"x".to_vec()).unwrap();
        assert!(matches!(keys.try_recv(), Ok(Command::Record(kind::OPEN, _))));
        assert!(matches!(keys.try_recv(), Ok(Command::Record(kind::INPUT, bytes)) if bytes == b"x"));
    }

    #[test]
    fn a_key_is_queued_when_the_worker_owns_the_socket() {
        let (stream, _) = UnixStream::pair().unwrap();
        let (commands, keys, _) = Commands::channels(stream);
        let _writer = commands.wire.lock().unwrap();
        commands.send(kind::INPUT, vec![1]).unwrap();
        assert!(matches!(keys.try_recv(), Ok(Command::Record(kind::INPUT, bytes)) if bytes == [1]));
    }

    #[test]
    fn a_full_socket_defers_a_key_to_the_worker() {
        let (stream, _peer) = UnixStream::pair().unwrap();
        let (commands, keys, _) = Commands::channels(stream);
        {
            let wire = commands.wire.lock().unwrap();
            let bytes = [0; 4096];
            loop {
                match send(&wire.stream, &bytes, SendFlags::DONTWAIT) {
                    Ok(n) => assert_ne!(n, 0),
                    Err(rustix::io::Errno::AGAIN) => break,
                    Err(error) => panic!("filling terminal socket: {error}"),
                }
            }
        }
        commands.send(kind::INPUT, vec![1]).unwrap();
        assert!(matches!(keys.try_recv(), Ok(Command::Record(kind::INPUT, bytes)) if bytes == [1]));
    }

    #[test]
    fn partial_input_is_finished_before_a_control_record() {
        let (stream, mut peer) = UnixStream::pair().unwrap();
        let key = packet(kind::INPUT, b"x");
        (&stream).write_all(&key[..3]).unwrap();
        let mut wire = Wire { stream, tail: key[3..].to_vec() };
        assert!(wire.write(Command::Record(kind::ACK, vec![])).unwrap());
        let expected = [key, packet(kind::ACK, &[])].concat();
        let mut caught = vec![0; expected.len()];
        peer.read_exact(&mut caught).unwrap();
        assert_eq!(caught, expected);
    }

    #[test]
    fn the_worker_drains_a_paste_then_closes_the_wire() {
        let (stream, mut peer) = UnixStream::pair().unwrap();
        peer.set_read_timeout(Some(std::time::Duration::from_secs(1))).unwrap();
        let commands = Commands::start(stream, 1).unwrap();
        let paste = vec![b'x'; INLINE_KEY_BYTES + 1];
        commands.send(kind::INPUT, paste.clone()).unwrap();
        let expected = packet(kind::INPUT, &paste);
        let mut caught = vec![0; expected.len()];
        peer.read_exact(&mut caught).unwrap();
        assert_eq!(caught, expected);
        commands.send(kind::CLOSE, vec![]).unwrap();
        let mut remaining = Vec::new();
        peer.read_to_end(&mut remaining).unwrap();
        assert_eq!(remaining, packet(kind::CLOSE, &[]));
    }

    #[test]
    fn queued_resizes_cannot_consume_the_publication_response_slot() {
        let (stream, _) = UnixStream::pair().unwrap();
        let (commands, keys, updates) = Commands::channels(stream);
        for _ in 0..64 { commands.send(kind::OPEN, vec![1]).unwrap(); }
        commands.send(kind::ACK, vec![3]).unwrap();
        assert!(matches!(updates.try_recv(), Ok(Command::Record(kind::ACK, payload)) if payload == [3]));
        assert_eq!(keys.len(), 64);
    }
}
