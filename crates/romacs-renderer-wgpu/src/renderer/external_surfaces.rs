//! Surfaces whose pixels another thread copies in: a browser page's.
//!
//! The writer owns the texture and copies each frame into it in place, on
//! the renderer's device and queue; the renderer composites it wherever a
//! `(surface :id ID)` asks. Queue order keeps a copy from tearing a frame
//! that samples the texture.

use super::WgpuRenderer;
use crate::shader_surface_cache::ShaderSurfaceCache;

/// A texture of DEVICE for an external surface WIDTH × HEIGHT in FORMAT,
/// copied into, sampled, and read back (diagnostics, tests). Sized by the page's viewport, at most the
/// device's largest texture edge.
#[must_use]
pub fn texture(device: &wgpu::Device, (width, height): (u32, u32), format: wgpu::TextureFormat) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some("Romacs external surface"),
        size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::COPY_DST | wgpu::TextureUsages::COPY_SRC | wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
    })
}

impl WgpuRenderer {
    /// Show TEXTURE (from [`texture`], on this renderer's device) as surface
    /// ID, replacing what ID showed. Its colour is premultiplied, as a
    /// browser composites.
    ///
    /// # Errors
    /// The device refused the surface's bind group; ID keeps what it showed.
    pub fn install_external_surface(&mut self, id: u32, texture: wgpu::Texture) -> Result<(), String> {
        let size = (texture.width(), texture.height());
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        let prepared = ShaderSurfaceCache::prepare_rendered(
            &self.device,
            self.caches.image.bind_group_layout(),
            self.caches.image.sampler(),
            texture,
            view,
            size,
            size,
        )?;
        self.caches.surface.install_prepared(id, prepared.premultiplied());
        Ok(())
    }
}
