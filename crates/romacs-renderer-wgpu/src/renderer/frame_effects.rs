//! What one frame's last draw left animating, carried between the renderer
//! and that frame: the renderer is shared by every frame it draws, so the
//! state is swapped in for a frame's draw and out after it.

use super::WgpuRenderer;

/// Frame-local animation state the renderer finds while drawing a frame.
#[derive(Default)]
pub struct RendererFrameEffects {
    /// Whether the frame drew a box border in an animated style.
    pub animated_borders: bool,
}

impl RendererFrameEffects {
    /// Whether the frame has anything animating and therefore needs another
    /// frame.
    #[must_use]
    pub fn needs_redraw(&self) -> bool {
        self.animated_borders
    }
}

impl WgpuRenderer {
    /// Run F with EFFECTS as the frame state it draws into, and leave what
    /// it drew there.
    pub fn with_frame_effects<R>(
        &mut self,
        effects: &mut RendererFrameEffects,
        f: impl FnOnce(&mut Self) -> R,
    ) -> R {
        let primary = std::mem::replace(&mut self.frame_effects, std::mem::take(effects));
        let result = f(self);
        *effects = std::mem::replace(&mut self.frame_effects, primary);
        result
    }
}
