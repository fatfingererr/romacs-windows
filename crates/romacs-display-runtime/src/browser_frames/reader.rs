//! Records off the frame socket, each paint with its plane descriptors.

use std::collections::VecDeque;
use std::os::fd::OwnedFd;
use std::os::unix::net::UnixStream;

use romacs_browser_proto::{FRAME_CLASS, frame_class};
use romacs_browser_proto::frame::{self, Paint, PopupPaint};
use romacs_record::{Decoder, Hello, Record};

/// What the helper sent.
pub(super) enum Event {
    /// A paint of a page's view, and its planes' descriptors.
    Paint(Paint, Vec<OwnedFd>),
    /// A paint of a page's popup widget, and its planes' descriptors.
    Popup(PopupPaint, Vec<OwnedFd>),
    /// The page's popup widget closed.
    Hide(u64),
}

pub(super) struct Reader<'a> {
    stream: &'a UnixStream,
    decoder: Decoder,
    /// Descriptors received and not yet taken by a paint, in order: each
    /// rides on the first byte of its paint's send.
    fds: VecDeque<OwnedFd>,
}

impl<'a> Reader<'a> {
    pub fn new(stream: &'a UnixStream) -> Self { Self { stream, decoder: Decoder::default(), fds: VecDeque::new() } }

    /// The next event; `None` once the stream ends or breaks, or a record
    /// is malformed or a paint short of descriptors, after which the
    /// stream is not read again.
    pub fn next(&mut self) -> Option<Event> {
        loop {
            while let Some(record) = self.decoder.pop().ok()? {
                if let Ok(hello) = Hello::read(&record) {
                    romacs_record::hello::agree(&frame_class(), &hello.classes).version().ok()?;
                    continue;
                }
                if record.class == FRAME_CLASS && matches!(record.kind, frame::PAINT | frame::POPUP_PAINT | frame::POPUP_HIDE) {
                    return self.event(&record);
                }
            }
            self.receive()?;
        }
    }

    /// RECORD, of a kind [`Event`] has, as its event; `None` for one that
    /// ends the stream.
    fn event(&mut self, record: &Record) -> Option<Event> {
        Some(match record.kind {
            frame::PAINT => {
                let paint = Paint::decode(&record.payload).ok()?;
                let fds = self.take(paint.planes.len())?;
                Event::Paint(paint, fds)
            }
            frame::POPUP_PAINT => {
                let popup = PopupPaint::decode(&record.payload).ok()?;
                let fds = self.take(popup.paint.planes.len())?;
                Event::Popup(popup, fds)
            }
            _ => Event::Hide(frame::read_hide(&record.payload).ok()?),
        })
    }

    fn take(&mut self, count: usize) -> Option<Vec<OwnedFd>> {
        (self.fds.len() >= count).then(|| self.fds.drain(..count).collect())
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
