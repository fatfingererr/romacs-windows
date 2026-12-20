//! A terminal's conversation on Windows: two pipes, the helper's standard
//! input and output, where Unix has a socket that a control socket hands
//! over. There is one, for the helper's life, so it is the control too; no
//! descriptor goes over it. The names are those of Unix's `UnixStream` and
//! `romacs_record::channel`, so what reads and writes a conversation is the
//! same on both.
use romacs_vm::host::Helper;
use std::fs::File;
use std::io::{self, Read, Write};
use std::net::Shutdown;
use std::os::windows::io::{AsHandle, OwnedHandle};
use std::sync::{Arc, Mutex, PoisonError, mpsc};
use std::time::Duration;

/// One end of a conversation, shared by its clones.
#[derive(Clone)]
pub struct Stream(Arc<Ends>);

struct Ends {
    /// What is read, and what is written, until it is shut. A read or a
    /// write under way keeps its own hold, and no lock.
    input: Mutex<Option<Arc<File>>>,
    output: Mutex<Option<Arc<File>>>,
    /// The helper at the other end, where that is the session's.
    helper: Option<Arc<Helper>>,
    /// How long a read waits before the helper is ended for saying nothing.
    patience: Mutex<Option<Duration>>,
}

fn held<T: Clone>(slot: &Mutex<T>) -> T {
    slot.lock().unwrap_or_else(PoisonError::into_inner).clone()
}

impl Stream {
    /// One that reads INPUT and writes OUTPUT; HELPER is the process there,
    /// if it is ours.
    pub fn new(input: File, output: File, helper: Option<Arc<Helper>>) -> Self {
        let (input, output) = (Mutex::new(Some(Arc::new(input))), Mutex::new(Some(Arc::new(output))));
        Self(Arc::new(Ends { input, output, helper, patience: Mutex::new(None) }))
    }

    /// This process's standard input and output: a helper's end.
    ///
    /// # Errors
    /// Windows's, when there are none.
    pub fn standard() -> io::Result<Self> {
        let input = io::stdin().as_handle().try_clone_to_owned()?;
        let output = io::stdout().as_handle().try_clone_to_owned()?;
        Ok(Self::new(input.into(), output.into(), None))
    }

    /// Two ends of one conversation, in this process.
    ///
    /// # Errors
    /// Windows's.
    #[cfg(test)]
    pub fn pair() -> io::Result<(Self, Self)> {
        let (one_in, two_out) = io::pipe()?;
        let (two_in, one_out) = io::pipe()?;
        let file = |end: OwnedHandle| File::from(end);
        Ok((Self::new(file(one_in.into()), file(one_out.into()), None), Self::new(file(two_in.into()), file(two_out.into()), None)))
    }

    #[expect(clippy::unnecessary_wraps, reason = "UnixStream's signature")]
    pub fn try_clone(&self) -> io::Result<Self> {
        Ok(self.clone())
    }

    /// Let go of both pipes: the other end then reads an end of file, and its
    /// writes fail.
    #[expect(clippy::unnecessary_wraps, reason = "UnixStream's signature")]
    pub fn shutdown(&self, _: Shutdown) -> io::Result<()> {
        for slot in [&self.0.input, &self.0.output] {
            drop(slot.lock().unwrap_or_else(PoisonError::into_inner).take());
        }
        Ok(())
    }

    /// Give each read LIMIT, or none.
    #[expect(clippy::unnecessary_wraps, reason = "UnixStream's signature")]
    pub fn set_read_timeout(&self, limit: Option<Duration>) -> io::Result<()> {
        *self.0.patience.lock().unwrap_or_else(PoisonError::into_inner) = limit;
        Ok(())
    }
}

impl Read for &Stream {
    /// A read of a pipe cannot be given a time: with one set, a helper that
    /// says nothing for so long is ended, and the read with it.
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let Some(input) = held(&self.0.input) else { return Ok(0) };
        let (Some(limit), Some(helper)) = (held(&self.0.patience), self.0.helper.clone()) else { return (&*input).read(buffer) };
        let (answered, waiting) = mpsc::channel::<()>();
        let watch = std::thread::spawn(move || {
            let silent = waiting.recv_timeout(limit) == Err(mpsc::RecvTimeoutError::Timeout);
            if silent {
                helper.kill();
            }
            silent
        });
        let read = (&*input).read(buffer);
        drop(answered);
        if watch.join().unwrap_or(false) { Err(io::ErrorKind::TimedOut.into()) } else { read }
    }
}

impl Read for Stream {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        (&*self).read(buffer)
    }
}

impl Write for &Stream {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let output = held(&self.0.output).ok_or(io::ErrorKind::BrokenPipe)?;
        (&*output).write(bytes)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Write for Stream {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        (&*self).write(bytes)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// Read what STREAM has into BUFFER, 0 at its end. Nothing is ever added to
/// the descriptors that came with it.
///
/// # Errors
/// The read's.
pub fn receive(mut stream: &Stream, buffer: &mut [u8], _: &mut Vec<OwnedHandle>) -> io::Result<usize> {
    stream.read(buffer)
}
