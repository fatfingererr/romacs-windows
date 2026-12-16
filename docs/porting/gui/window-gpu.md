# Window and GPU Host

`winit` supplies the native window and event stream, while `wgpu` on Vulkan presents immutable scenes through the display runtime.

```mermaid
sequenceDiagram
    participant W as winit event stream
    participant H as Host
    participant V as Main VM
    participant D as Display runtime
    participant G as Vulkan surface
    W->>H: Native input event
    H->>V: Shared command or editor operation
    V->>D: Immutable frame snapshot
    D->>G: Draw on render thread
    G-->>W: Present to native window
```

**Thread boundary.** The render thread does not access live Lisp objects or mutate buffers. Window-system and GPU errors belong to the host and display runtime.

**Surface recovery.** Presentation is reconstructed from a valid snapshot after surface or device recovery; editor state remains authoritative.

---

**Immutable source references:** [Windows design baseline at 7335923d](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/README.md).
