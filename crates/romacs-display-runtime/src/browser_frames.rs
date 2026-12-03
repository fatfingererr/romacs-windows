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

use std::collections::HashMap;
use std::os::fd::{AsFd, OwnedFd};
use std::os::unix::net::UnixStream;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use romacs_browser_proto::FRAME_CLASS;
use romacs_browser_proto::frame::{self, Paint};

/// Longest the import thread waits for one copy before giving the frame up.
const COPY_WAIT: Duration = Duration::from_secs(1);

/// The device and queue the renderer draws with, and which of the render
/// thread's devices it is: a texture of an older one is never installed.
#[derive(Clone)]
pub(crate) struct Gpu {
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
    pub generation: u64,
}

/// A page's new texture, for the render thread to show as SURFACE.
pub(crate) struct Install {
    pub surface: u32,
    pub texture: wgpu::Texture,
    pub generation: u64,
}

/// What the import thread leaves the render thread.
#[derive(Default)]
pub(crate) struct Mail {
    pub installs: Vec<Install>,
    /// A texture already shown was written.
    pub painted: bool,
}

/// What the render thread and the import thread share.
#[derive(Default)]
pub(crate) struct Shared {
    gpu: Mutex<Option<Gpu>>,
    bindings: Mutex<HashMap<u64, u32>>,
    mail: Mutex<Mail>,
    /// How long each copy took, for the tests' measurements.
    #[cfg(test)]
    copies: Mutex<Vec<Duration>>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> { mutex.lock().unwrap_or_else(std::sync::PoisonError::into_inner) }

impl Shared {
    /// The renderer's device from now on; `None` while it is lost.
    pub fn set_gpu(&self, gpu: Option<Gpu>) { *lock(&self.gpu) = gpu; }
    fn gpu(&self) -> Option<Gpu> { lock(&self.gpu).clone() }

    /// Paints of PAGE show as SURFACE; the surface it showed as before.
    pub fn bind(&self, page: u64, surface: u32) -> Option<u32> { lock(&self.bindings).insert(page, surface) }
    /// PAGE's paints are dropped; the surface it showed as.
    pub fn unbind(&self, page: u64) -> Option<u32> { lock(&self.bindings).remove(&page) }
    fn surface(&self, page: u64) -> Option<u32> { lock(&self.bindings).get(&page).copied() }

    /// What the import thread left since the last take.
    pub fn take_mail(&self) -> Mail { std::mem::take(&mut *lock(&self.mail)) }
}

/// A page's texture, of device GENERATION, shown as SURFACE.
struct PageTexture {
    surface: u32,
    texture: wgpu::Texture,
    generation: u64,
}

/// The import thread's own state.
struct Importer<W> {
    shared: Arc<Shared>,
    pages: HashMap<u64, PageTexture>,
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
    let mut importer = Importer { shared, pages: HashMap::new(), wake };
    let mut seq = 0;
    while let Some((paint, fds)) = reader.next_paint() {
        if let Err(error) = importer.paint(&paint, &fds) {
            tracing::warn!(page = paint.page, seq = paint.seq, %error, "browser paint dropped");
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
    /// Copy PAINT, its planes in FDS, into its page's texture; nothing for
    /// a page bound to no surface, or while there is no device.
    fn paint(&mut self, paint: &Paint, fds: &[OwnedFd]) -> Result<(), String> {
        let (Some(surface), Some(gpu)) = (self.shared.surface(paint.page), self.shared.gpu()) else {
            self.pages.remove(&paint.page);
            return Ok(());
        };
        let format = romacs_dmabuf::texture_format(paint.format).ok_or_else(|| format!("DRM format {:#010x}", paint.format))?;
        let edge = gpu.device.limits().max_texture_dimension_2d;
        if paint.width == 0 || paint.height == 0 || paint.width > edge || paint.height > edge {
            return Err(format!("a {}x{} paint", paint.width, paint.height));
        }
        let kept = self.pages.get(&paint.page).filter(|page| {
            let texture = &page.texture;
            page.generation == gpu.generation && page.surface == surface && (texture.width(), texture.height(), texture.format()) == (paint.width, paint.height, format)
        });
        let (texture, fresh) = match kept {
            Some(page) => (page.texture.clone(), false),
            None => (romacs_renderer_wgpu::renderer::external_surfaces::texture(&gpu.device, (paint.width, paint.height), format), true),
        };
        #[cfg(test)]
        let start = std::time::Instant::now();
        copy(&gpu, paint, fds, &texture)?;
        #[cfg(test)]
        lock(&self.shared.copies).push(start.elapsed());
        let mut mail = lock(&self.shared.mail);
        if fresh {
            mail.installs.push(Install { surface, texture: texture.clone(), generation: gpu.generation });
            self.pages.insert(paint.page, PageTexture { surface, texture, generation: gpu.generation });
        } else {
            mail.painted = true;
        }
        drop(mail);
        (self.wake)();
        Ok(())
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
mod helper_tests;
