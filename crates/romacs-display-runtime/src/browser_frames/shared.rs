//! What the render thread and the import thread share: the device, the
//! page→surface bindings (which the session's sender sets as it binds),
//! the textures pages are copied into (with any popup widget over them),
//! and the mail.
//!
//! Each binding carries an epoch, new at every bind and at every attach of
//! a helper. The import thread copies under the epoch it read; what it
//! leaves for a binding that has since changed is never installed, and a
//! texture is kept only while its binding is current. Unbinding a page, a
//! new helper and a new or lost device drop the textures at once.

use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard};

/// The device and queue the renderer draws with, and which of the render
/// thread's devices it is: a texture of an older one is never installed.
#[derive(Clone)]
pub(crate) struct Gpu {
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
    pub generation: u64,
}

/// Page PAGE's new texture, copied for its binding to SURFACE at EPOCH on
/// device GENERATION, for the render thread to show as SURFACE.
pub(crate) struct Install {
    pub page: u64,
    pub surface: u32,
    pub epoch: u64,
    pub texture: wgpu::Texture,
    pub generation: u64,
}

/// What the import thread leaves the render thread.
#[derive(Default)]
pub(crate) struct Mail {
    pub installs: Vec<Install>,
    /// The surfaces whose texture, already shown, was written.
    pub painted: std::collections::HashSet<u32>,
}

/// Where a page's paints go: SURFACE, as bound at EPOCH.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Binding {
    pub surface: u32,
    pub epoch: u64,
}

/// A page's texture, copied for BINDING on device GENERATION, and the
/// popup widget drawn over it while one shows.
#[derive(Clone)]
pub(super) struct PageTexture {
    pub binding: Binding,
    pub texture: wgpu::Texture,
    pub generation: u64,
    pub popup: Option<super::popup::Popup>,
}

#[derive(Default)]
struct Bindings {
    pages: HashMap<u64, Binding>,
    last_epoch: u64,
}

impl Bindings {
    fn next_epoch(&mut self) -> u64 {
        self.last_epoch += 1;
        self.last_epoch
    }
}

#[derive(Default)]
pub(crate) struct Shared {
    gpu: Mutex<Option<Gpu>>,
    /// Taken before `textures` wherever both are.
    bindings: Mutex<Bindings>,
    textures: Mutex<HashMap<u64, PageTexture>>,
    mail: Mutex<Mail>,
    /// How long each copy took, for the tests' measurements.
    #[cfg(test)]
    pub(super) copies: Mutex<Vec<std::time::Duration>>,
}

pub(super) fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> { mutex.lock().unwrap_or_else(std::sync::PoisonError::into_inner) }

impl Shared {
    /// The renderer's device from now on; `None` while it is lost. The
    /// textures of the last one go.
    pub fn set_gpu(&self, gpu: Option<Gpu>) {
        *lock(&self.gpu) = gpu;
        lock(&self.textures).clear();
    }

    pub(super) fn gpu(&self) -> Option<Gpu> { lock(&self.gpu).clone() }

    /// Paints of PAGE show as SURFACE, under a new epoch; the surface it
    /// showed as before. Its texture goes.
    pub fn bind(&self, page: u64, surface: u32) -> Option<u32> {
        let mut bindings = lock(&self.bindings);
        let epoch = bindings.next_epoch();
        let old = bindings.pages.insert(page, Binding { surface, epoch });
        lock(&self.textures).remove(&page);
        old.map(|binding| binding.surface)
    }

    /// PAGE's paints are dropped, and its texture; the surface it showed as.
    pub fn unbind(&self, page: u64) -> Option<u32> {
        let mut bindings = lock(&self.bindings);
        let old = bindings.pages.remove(&page);
        lock(&self.textures).remove(&page);
        old.map(|binding| binding.surface)
    }

    /// A new helper is attached: every binding takes a new epoch, so
    /// nothing the last one's thread leaves is installed, and its textures
    /// go.
    pub fn renew(&self) {
        let mut bindings = lock(&self.bindings);
        let pages: Vec<u64> = bindings.pages.keys().copied().collect();
        for page in pages {
            let epoch = bindings.next_epoch();
            if let Some(binding) = bindings.pages.get_mut(&page) {
                binding.epoch = epoch;
            }
        }
        lock(&self.textures).clear();
    }

    /// Where PAGE's paints go now.
    pub fn binding(&self, page: u64) -> Option<Binding> { lock(&self.bindings).pages.get(&page).copied() }

    /// Whether PAGE is still bound as BINDING.
    pub fn is_current(&self, page: u64, binding: Binding) -> bool { self.binding(page) == Some(binding) }

    /// PAGE's texture and popup when they were copied for BINDING on
    /// device GENERATION.
    pub(super) fn kept(&self, page: u64, binding: Binding, generation: u64) -> Option<PageTexture> {
        lock(&self.textures).get(&page).filter(|kept| kept.binding == binding && kept.generation == generation).cloned()
    }

    /// Keep KEPT as PAGE's texture and tell the render thread, when PAGE
    /// is still bound as KEPT was copied for; whether it was. FRESH says
    /// the texture is new to the render thread.
    pub(super) fn deliver(&self, page: u64, kept: PageTexture, fresh: bool) -> bool {
        let bindings = lock(&self.bindings);
        if bindings.pages.get(&page) != Some(&kept.binding) {
            return false;
        }
        let mut mail = lock(&self.mail);
        if fresh {
            let PageTexture { binding, ref texture, generation, .. } = kept;
            mail.installs.push(Install { page, surface: binding.surface, epoch: binding.epoch, texture: texture.clone(), generation });
        } else {
            mail.painted.insert(kept.binding.surface);
        }
        drop(mail);
        lock(&self.textures).insert(page, kept);
        drop(bindings);
        true
    }

    /// What the import thread left since the last take.
    pub fn take_mail(&self) -> Mail { std::mem::take(&mut *lock(&self.mail)) }

    /// The pages whose texture is kept.
    #[cfg(test)]
    pub fn kept_pages(&self) -> Vec<u64> { lock(&self.textures).keys().copied().collect() }
}
