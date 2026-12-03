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

    /// Surface ID's texture was copied into again: what composited it is
    /// stale ([`Self::surface_revision`]).
    pub fn external_surface_written(&mut self, id: u32) {
        if self.caches.surface.get(id).is_some() {
            self.caches.surface.note_written(id);
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::gpu_policy::test_gpu;

    /// An install, a write and a free each give the surface a new revision
    /// and name it written; a write to a surface the renderer lacks does
    /// neither.
    #[test]
    fn each_install_write_and_free_of_a_surface_is_a_new_revision() {
        let Ok(mut renderer) = test_gpu::renderer(64, 64) else {
            println!("skipped: no GPU");
            return;
        };
        let texture = super::texture(&renderer.device, (8, 8), wgpu::TextureFormat::Bgra8UnormSrgb);
        renderer.install_external_surface(7, texture).expect("installed");
        let installed = renderer.surface_revision(7).expect("a revision");
        assert_eq!(renderer.take_written_surfaces(), [7].into());
        renderer.external_surface_written(7);
        let painted = renderer.surface_revision(7).expect("a revision");
        assert!(painted > installed);
        assert_eq!(renderer.take_written_surfaces(), [7].into());
        renderer.external_surface_written(8);
        assert!(renderer.surface_revision(8).is_none() && renderer.take_written_surfaces().is_empty());
        renderer.free_surface(7);
        assert!(renderer.surface_revision(7).is_none());
        assert_eq!(renderer.take_written_surfaces(), [7].into());
    }
}
