//! DMA-BUF interop for the renderer's wgpu device, on Linux's Vulkan.
//!
//! Another process (the browser helper) hands Romacs a GPU buffer as
//! DMA-BUF planes. This crate is the one home of the Vulkan calls that take
//! it: wgpu has no safe API for them, and ash is the only Vulkan binding in
//! `Cargo.lock`.
//!
//! - [`open_interop_device`] opens the renderer's device with the DMA-BUF
//!   extensions, `VK_EXT_queue_family_foreign` among them; without it the
//!   import refuses every buffer.
//! - [`display`] says which render node the device is and which
//!   (fourcc, modifier) pairs it can import, for the producer to allocate in.
//! - [`copy_into`] imports one buffer and records its copy into a texture
//!   Romacs owns. The caller waits for the submission, then lets the
//!   buffer go: the producer may reuse it once the copy is done.
//!
//! The `testing` feature adds [`testing`], which exports a buffer from a
//! device of its own, as a producer would.
#![cfg(target_os = "linux")]

mod barrier;
mod device;
mod formats;
mod import;
#[cfg(feature = "testing")]
pub mod testing;

pub use device::{INTEROP_EXTENSIONS, adapter_has_interop, device_has_interop, open_interop_device};
pub use formats::{Display, display, texture_format};
pub use import::{Dmabuf, Plane, copy_into};

#[cfg(test)]
mod tests;
