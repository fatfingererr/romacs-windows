# Window and GPU Host

`winit` supplies the native window and event stream, while `wgpu` on Vulkan presents immutable scenes through the display runtime.

<ArchifyDiagram name="porting-gui-window-gpu" />

**Thread boundary.** The render thread does not access live Lisp objects or mutate buffers. Window-system and GPU errors belong to the host and display runtime.

**Surface recovery.** Presentation is reconstructed from a valid snapshot after surface or device recovery; editor state remains authoritative.

---

<small>See more: [Windows design baseline](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/README.md) `7335923d`</small>
