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
//!
//! A page's popup widget comes as paints of its own, at its place in the
//! view, acked the same way, and a hide when it closes: [`popup`] draws it
//! over the page's texture and keeps the view under it, so a hide shows
//! the page again at once.

mod popup;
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
use romacs_browser_proto::frame::{self, Paint, PopupPaint};
use romacs_renderer_wgpu::renderer::external_surfaces;

use popup::{Popup, ViewIn};
use reader::Event;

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
    while let Some(event) = reader.next() {
        // Each paint's descriptors close before its ack.
        let (page, painted, result) = match event {
            Event::Paint(paint, fds) => (paint.page, paint.seq, importer.paint(&paint, &fds)),
            Event::Popup(popup, fds) => (popup.paint.page, popup.paint.seq, importer.popup(&popup, &fds)),
            Event::Hide(page) => {
                if let Err(error) = importer.hide(page) {
                    tracing::warn!(page, %error, "browser popup not hidden");
                }
                continue;
            }
        };
        count(page, painted, result);
        seq += 1;
        let mut bytes = Vec::new();
        romacs_record::record::encode(seq, FRAME_CLASS, frame::ACK, &frame::ack(page, painted), &mut bytes);
        if romacs_record::channel::send_all(stream, &bytes, &[]).is_err() {
            break;
        }
    }
}

/// Count PAGE's paint SEQ as RESULT says: imported when delivered, else
/// dropped.
fn count(page: u64, seq: u64, result: Result<bool, String>) {
    match result {
        Ok(true) => { IMPORTED.fetch_add(1, Ordering::Relaxed); }
        Ok(false) => { DROPPED.fetch_add(1, Ordering::Relaxed); }
        Err(error) => {
            DROPPED.fetch_add(1, Ordering::Relaxed);
            tracing::warn!(page, seq, %error, "browser paint dropped");
        }
    }
}

/// Whether TEXTURE is SIZE (width, height) in FORMAT.
fn fits(texture: &wgpu::Texture, (width, height): (u32, u32), format: wgpu::TextureFormat) -> bool {
    (texture.width(), texture.height(), texture.format()) == (width, height, format)
}

impl<W: Fn()> Importer<W> {
    /// Where PAINT goes: its page's binding, the device and the paint's
    /// texture format; `None` for a page with no surface binding, or no
    /// device.
    ///
    /// # Errors
    /// The paint's format or size cannot be a texture.
    fn target(&self, paint: &Paint) -> Result<Option<(Binding, Gpu, wgpu::TextureFormat)>, String> {
        let (Some(binding), Some(gpu)) = (self.shared.binding(paint.page), self.shared.gpu()) else {
            return Ok(None);
        };
        let format = romacs_dmabuf::texture_format(paint.format).ok_or_else(|| format!("DRM format {:#010x}", paint.format))?;
        let edge = gpu.device.limits().max_texture_dimension_2d;
        if paint.width == 0 || paint.height == 0 || paint.width > edge || paint.height > edge {
            return Err(format!("a {}x{} paint", paint.width, paint.height));
        }
        Ok(Some((binding, gpu, format)))
    }

    /// Copy PAINT, its planes in FDS, into its page's texture, or into the
    /// base under the page's popup and draw the popup over it again; and
    /// deliver it to the page's current surface binding. `Ok(true)` when
    /// delivered, `Ok(false)` when the page has no surface binding, there
    /// is no device, or the binding changed before delivery; `Err` when
    /// the import failed.
    fn paint(&mut self, paint: &Paint, fds: &[OwnedFd]) -> Result<bool, String> {
        let Some((binding, gpu, format)) = self.target(paint)? else { return Ok(false) };
        let size = (paint.width, paint.height);
        let (texture, fresh, mut popup) = match self.shared.kept(paint.page, binding, gpu.generation) {
            Some(kept) if fits(&kept.texture, size, format) => (kept.texture, false, kept.popup),
            // A new size keeps the popup over it, on a base of that size.
            kept => (external_surfaces::texture(&gpu.device, size, format), true, kept.and_then(|kept| kept.popup)),
        };
        #[cfg(test)]
        let start = std::time::Instant::now();
        match popup.as_mut() {
            None => copy(&gpu, paint, fds, &texture)?,
            Some(popup) => {
                if !fits(&popup.base, size, format) {
                    popup.base = popup::base_for(&gpu, &texture);
                }
                copy(&gpu, paint, fds, &popup.base)?;
                popup::compose(&gpu, &texture, popup, ViewIn::Base)?;
            }
        }
        #[cfg(test)]
        lock(&self.shared.copies).push(start.elapsed());
        Ok(self.deliver(paint.page, PageTexture { binding, texture, generation: gpu.generation, popup }, fresh))
    }

    /// Copy POPUP, a paint of its page's popup widget with its planes in
    /// FDS, and draw it over the page's view; as [`Importer::paint`] says.
    /// A page whose view was never copied draws no popup.
    fn popup(&mut self, popup: &PopupPaint, fds: &[OwnedFd]) -> Result<bool, String> {
        let paint = &popup.paint;
        let Some((binding, gpu, format)) = self.target(paint)? else { return Ok(false) };
        let Some(mut kept) = self.shared.kept(paint.page, binding, gpu.generation) else { return Ok(false) };
        let size = (paint.width, paint.height);
        let shown = kept.popup.take();
        let texture = match shown.as_ref().map(|shown| &shown.texture) {
            Some(texture) if fits(texture, size, format) => texture.clone(),
            _ => external_surfaces::texture(&gpu.device, size, format),
        };
        copy(&gpu, paint, fds, &texture)?;
        let origin = (popup.x, popup.y);
        let (layer, view) = match shown {
            Some(shown) => (Popup { texture, origin, base: shown.base }, ViewIn::Base),
            None => (Popup { texture, origin, base: popup::base_for(&gpu, &kept.texture) }, ViewIn::Page),
        };
        popup::compose(&gpu, &kept.texture, &layer, view)?;
        kept.popup = Some(layer);
        Ok(self.deliver(paint.page, kept, false))
    }

    /// PAGE's popup closed: copy the view under it back. Whether a page
    /// with a popup shown was delivered.
    fn hide(&mut self, page: u64) -> Result<bool, String> {
        let (Some(binding), Some(gpu)) = (self.shared.binding(page), self.shared.gpu()) else { return Ok(false) };
        let Some(mut kept) = self.shared.kept(page, binding, gpu.generation) else { return Ok(false) };
        let Some(shown) = kept.popup.take() else { return Ok(false) };
        popup::restore(&gpu, &kept.texture, &shown.base)?;
        Ok(self.deliver(page, kept, false))
    }

    /// Deliver KEPT as PAGE's texture and wake the render thread, when the
    /// page is still bound as it was copied for.
    fn deliver(&self, page: u64, kept: PageTexture, fresh: bool) -> bool {
        let delivered = self.shared.deliver(page, kept, fresh);
        if delivered {
            (self.wake)();
        }
        delivered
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
