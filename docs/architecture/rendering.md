# Display and Rendering

Romacs decouples editor execution from presentation. The VM produces immutable frame data; layout converts that data into positioned content; the display runtime owns the render thread; and `romacs-renderer-wgpu` draws the resulting scene.

## Frame pipeline

```text
Main VM state
   |
   | publish at the end of a turn
   v
Immutable frame snapshot
   |
   v
romacs-layout-input -> romacs-layout
   |
   v
Scene and drawing data
   |
   v
romacs-display-runtime render thread
   |
   v
romacs-renderer-wgpu -> GPU surface
```

The snapshot is the synchronization boundary. Render work does not traverse live Lisp objects or mutate buffers, and the VM does not call the renderer directly.

## Component boundaries

| Component | Responsibility | Must not contain |
| --- | --- | --- |
| `romacs-display-protocol` | Data exchanged between VM and display | Evaluator or GPU policy |
| `romacs-layout-input` | Owned snapshot input for layout | Evaluator |
| `romacs-layout` | Pure layout pass | Evaluator or window-system event handling |
| `romacs-face` | Face and theme resolution | Evaluator |
| `romacs-font` | Font discovery, shaping support, and metrics | Evaluator |
| `romacs-display-runtime` | Render-thread ownership and display execution | Lisp object mutation |
| `romacs-renderer-wgpu` | GPU drawing through `wgpu` | Editor policy |

These rules allow presentation code to be tested independently and prevent platform rendering requirements from leaking into the evaluator.

## Host boundary

The application host converts native window, keyboard, composition, clipboard, and pointer events into the shared VM contracts. It also owns the window surface and connects it to the display runtime. Host-specific event details belong at this edge; they must not create a second editor model beside the Lisp machine.

The display contract likewise keeps font, GPU, and surface choices out of evaluation. A host can change its native mechanism without changing buffer ownership or Lisp-visible command semantics.

## External surfaces

Romacs can display frames produced by another process, including browser frames. The external-surface design uses explicit wire records and stream ownership so a foreign renderer never gains access to VM memory.

The transport must define shared-resource lifetime, producer and consumer synchronization, device compatibility, backpressure, and failure recovery. Those requirements are part of the contract; a particular operating system's sharing mechanism is an implementation choice.

## Failure and responsiveness rules

- A render thread consumes snapshots; it never owns editor state.
- A slow or failed external frame producer must not block the main VM.
- A dropped frame is preferable to an unbounded queue or a blocking paint loop.
- GPU and window-system errors belong to the host or display runtime, with user-visible recovery where possible.
- New presentation dependencies must preserve the VM's independence from renderer, font, video, and webview crates.

## Sources

- [Display components and invariants](https://github.com/romacs-org/romacs/blob/master/ARCHITECTURE.md)
- [Service and external-process contract](https://github.com/fatfingererr/romacs-windows/blob/windows/master/CONTRACT.md)
