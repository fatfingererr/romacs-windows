# Graphical Host

The graphical host connects native Windows events and surfaces to the shared VM and display pipeline. Its pages separate windowing, text input, pointer input, saving, and verification.

```mermaid
flowchart LR
    Window[winit window] --> Host[Windows host]
    IME[Microsoft IME] --> Host
    Clipboard[Clipboard and mouse] --> Host
    Host --> VM[Shared VM commands]
    VM --> Snapshot[Immutable frame]
    Snapshot --> GPU[wgpu and Vulkan]
    GPU --> Window
    VM --> Save[Native save capabilities]
```

**Reading path.**

1. [Host Integration Contract](/porting/gui/integration-contract)
2. [Window and GPU Host](/porting/gui/window-gpu)
3. [Fonts and IME](/porting/gui/fonts-ime)
4. [Clipboard and Pointer Input](/porting/gui/clipboard-pointer)
5. [Save Integration](/porting/gui/save-integration)
6. [GUI Design Constraints](/porting/gui/design-constraints)
7. [GUI Verification Contract](/porting/gui/verification-contract)
8. [Distribution Boundary](/porting/gui/distribution-boundary)

---

**Immutable source references:** [Windows design baseline at 7335923d](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/README.md); [Shared architecture at 7335923d](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/ARCHITECTURE.md).
