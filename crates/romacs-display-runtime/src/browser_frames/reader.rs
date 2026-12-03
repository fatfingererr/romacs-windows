//! Paints off the frame socket, each with its plane descriptors.

use std::collections::VecDeque;
use std::os::fd::OwnedFd;
use std::os::unix::net::UnixStream;

use romacs_browser_proto::{FRAME_CLASS, frame_class};
use romacs_browser_proto::frame::{self, Paint};
use romacs_record::{Decoder, Hello};

pub(super) struct Reader<'a> {
    stream: &'a UnixStream,
    decoder: Decoder,
    /// Descriptors received and not yet taken by a paint, in order: each
    /// rides on the first byte of its paint's send.
    fds: VecDeque<OwnedFd>,
}

impl<'a> Reader<'a> {
    pub fn new(stream: &'a UnixStream) -> Self { Self { stream, decoder: Decoder::default(), fds: VecDeque::new() } }

    /// The next paint and its planes' descriptors; `None` once the stream
    /// ends or breaks, or a paint is malformed or short of descriptors,
    /// after which the stream is not read again.
    pub fn next_paint(&mut self) -> Option<(Paint, Vec<OwnedFd>)> {
        loop {
            while let Some(record) = self.decoder.pop().ok()? {
                if let Ok(hello) = Hello::read(&record) {
                    romacs_record::hello::agree(&frame_class(), &hello.classes).version().ok()?;
                    continue;
                }
                if record.class != FRAME_CLASS || record.kind != frame::PAINT {
                    continue;
                }
                let paint = Paint::decode(&record.payload).ok()?;
                if self.fds.len() < paint.planes.len() {
                    return None;
                }
                let fds = self.fds.drain(..paint.planes.len()).collect();
                return Some((paint, fds));
            }
            self.receive()?;
        }
    }

    fn receive(&mut self) -> Option<()> {
        let mut buffer = [0u8; 4096];
        let mut fds = Vec::new();
        let count = romacs_record::channel::receive(self.stream, &mut buffer, &mut fds).ok().filter(|&count| count > 0)?;
        self.decoder.push(&buffer[..count]);
        self.fds.extend(fds);
        Some(())
    }
}
