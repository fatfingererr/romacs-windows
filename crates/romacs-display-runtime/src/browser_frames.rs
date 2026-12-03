//! The browser's frames on the display side.
//!
//! The browser helper sends each accelerated paint of a page over the frame
//! socket: a [`Paint`] record of class [`FRAME_CLASS`] with the DMA-BUF's
//! plane descriptors beside it, then waits for its ack. Each side sends its
//! hello first; a helper's that does not agree on the frame class ends the
//! thread, and records of another class or kind are passed over.
//!
//! One import thread reads the socket. For each paint of a page bound to a
//! surface it copies the buffer into the page's texture, waits for the copy,
//! closes the descriptors and acks; the producer may then reuse the buffer.
//! A page's texture is written in place, and replaced only when its size or
//! format changes: the new one goes to the render thread through the
//! mailbox, which installs it as the surface. Every copy wakes the render
//! thread, which never waits on the GPU for a frame. The VM never sees one.

mod reader;
mod shared;

pub(crate) use shared::{Binding, Gpu, Install, Shared};
use shared::PageTexture;
#[cfg(test)]
use shared::lock;

use std::os::fd::{AsFd, OwnedFd};
use std::os::unix::net::UnixStream;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use romacs_browser_proto::FRAME_CLASS;
use romacs_browser_proto::frame::{self, Paint};

/// Longest the import thread waits for one copy before giving the frame up.
const COPY_WAIT: Duration = Duration::from_secs(1);

/// The paints every import thread copied into a page's texture, and those
/// it dropped, since the process started.
static IMPORTED: AtomicU64 = AtomicU64::new(0);
static DROPPED: AtomicU64 = AtomicU64::new(0);

/// The paints imported and dropped so far, (IMPORTED DROPPED), from any
/// thread: sampled twice they give the paints per second.
pub fn paint_counts() -> (u64, u64) { (IMPORTED.load(Ordering::Relaxed), DROPPED.load(Ordering::Relaxed)) }

/// The import thread's own state.
struct Importer<W> {
    shared: Arc<Shared>,
    wake: W,
}

/// Read paints from STREAM, copy them as SHARED binds their pages, and ack
/// each, until the stream ends, breaks or carries what is not a paint.
/// WAKE is called after each copy, for the render thread.
pub(crate) fn run(stream: &UnixStream, shared: Arc<Shared>, wake: impl Fn()) {
    let mut hello = Vec::new();
    romacs_record::Hello { epoch: 0, pid: std::process::id(), classes: vec![romacs_browser_proto::frame_class()] }.record().encode_into(&mut hello);
    if romacs_record::channel::send_all(stream, &hello, &[]).is_err() {
        return;
    }
    let mut reader = reader::Reader::new(stream);
    let mut importer = Importer { shared, wake };
    let mut seq = 0;
    while let Some((paint, fds)) = reader.next_paint() {
        match importer.paint(&paint, &fds) {
            Ok(true) => {}
            Ok(false) => { DROPPED.fetch_add(1, Ordering::Relaxed); }
            Err(error) => {
                DROPPED.fetch_add(1, Ordering::Relaxed);
                tracing::warn!(page = paint.page, seq = paint.seq, %error, "browser paint dropped");
            }
        }
        drop(fds);
        seq += 1;
        let mut bytes = Vec::new();
        romacs_record::record::encode(seq, FRAME_CLASS, frame::ACK, &frame::ack(paint.page, paint.seq), &mut bytes);
        if romacs_record::channel::send_all(stream, &bytes, &[]).is_err() {
            break;
        }
    }
}

impl<W: Fn()> Importer<W> {
    /// Copy PAINT, its planes in FDS, into its page's texture and deliver it
    /// to the page's current surface binding. Returns `Ok(true)` when copied
    /// and delivered (counted in `IMPORTED`), `Ok(false)` when skipped because
    /// the page has no surface binding, there is no GPU device, or the binding
    /// changed before delivery (counted in `DROPPED`), and `Err` when the
    /// import failed (also counted in `DROPPED`).
    fn paint(&mut self, paint: &Paint, fds: &[OwnedFd]) -> Result<bool, String> {
        let (Some(binding), Some(gpu)) = (self.shared.binding(paint.page), self.shared.gpu()) else {
            return Ok(false);
        };
        let format = romacs_dmabuf::texture_format(paint.format).ok_or_else(|| format!("DRM format {:#010x}", paint.format))?;
        let edge = gpu.device.limits().max_texture_dimension_2d;
        if paint.width == 0 || paint.height == 0 || paint.width > edge || paint.height > edge {
            return Err(format!("a {}x{} paint", paint.width, paint.height));
        }
        let kept = self.shared.texture(paint.page, binding, gpu.generation, (paint.width, paint.height, format));
        let (texture, fresh) = match kept {
            Some(texture) => (texture, false),
            None => (romacs_renderer_wgpu::renderer::external_surfaces::texture(&gpu.device, (paint.width, paint.height), format), true),
        };
        #[cfg(test)]
        let start = std::time::Instant::now();
        copy(&gpu, paint, fds, &texture)?;
        #[cfg(test)]
        lock(&self.shared.copies).push(start.elapsed());
        if self.shared.deliver(paint.page, PageTexture { binding, texture, generation: gpu.generation }, fresh) {
            IMPORTED.fetch_add(1, Ordering::Relaxed);
            (self.wake)();
            Ok(true)
        } else {
            Ok(false)
        }
    }
}

/// Copy PAINT into TEXTURE on GPU and wait until it is done.
fn copy(gpu: &Gpu, paint: &Paint, fds: &[OwnedFd], texture: &wgpu::Texture) -> Result<(), String> {
    let planes: Vec<_> = paint.planes.iter().zip(fds).map(|(plane, fd)| romacs_dmabuf::Plane { fd: fd.as_fd(), offset: plane.offset, stride: plane.stride }).collect();
    let buffer = romacs_dmabuf::Dmabuf { width: paint.width, height: paint.height, fourcc: paint.format, modifier: paint.modifier, planes: &planes };
    let scope = gpu.device.push_error_scope(wgpu::ErrorFilter::Validation);
    let copied = romacs_dmabuf::copy_into(&gpu.device, &gpu.queue, &buffer, texture);
    if let Some(error) = pollster::block_on(scope.pop()) {
        return Err(format!("the copy was refused: {error}"));
    }
    let submission = copied?;
    let wait = wgpu::PollType::Wait { submission_index: Some(submission), timeout: Some(COPY_WAIT) };
    gpu.device.poll(wait).map(drop).map_err(|error| format!("waiting for the copy: {error}"))
}

#[cfg(test)]
mod tests;
#[cfg(test)]
pub(crate) mod helper_tests;
#[cfg(any(test, feature = "browser-testing"))]
pub mod testing;
