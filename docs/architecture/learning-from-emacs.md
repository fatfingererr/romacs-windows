# Immutable Frames in Romacs

An **immutable frame** is a stable display result captured at one point in time. Think of it as a **photograph of the editor**: the buffer can continue changing, but the photograph being laid out or painted does not change underneath the renderer.

The implementation calls the boundary value `FrameSnapshot`. “Immutable frame” emphasizes the displayed result; “immutable snapshot” emphasizes the versioned data. Immutability applies to that handed-off version, **not** to the editor's ability to keep editing.

This guide explains what the snapshot is, why Romacs needs it, its benefits and costs, and how its approach differs from GNU Emacs redisplay.

## 1. Where the immutable frame sits

`romacs-store` owns mutable, versioned editor state: buffer text, markers, text properties, overlays, undo information, and transactions. The main VM and Emacs Lisp commands change that state. Once display preparation is complete, Romacs hands a stable result to presentation:

```text
mutable editor state in romacs-store
   ↓
main VM: commands and Emacs Lisp display preparation
   ↓
immutable FrameSnapshot
   ↓
pure Rust layout
   ↓
scene
   ↓
render thread / GPU
```

The boundary has one direction:

- The editing side may produce newer state.
- The presentation side reads the version it received.
- Layout and rendering cannot mutate a buffer or call back into Lisp while drawing.

So “immutable” does not mean the screen is frozen forever. It means that **one frame is internally stable; a newer state gets a newer snapshot**.

See [`frame.rs`](https://github.com/romacs-org/romacs/blob/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac/crates/romacs-vm/src/display/frame.rs), [Editor State](/architecture/runtime/editor-state), and [Frame Pipeline](/architecture/rendering/frame-pipeline).

## 2. Why Romacs needs this boundary

The requirement is not simply “make drawing faster.” It is to let editing, programmable display preparation, and presentation work through an explicit ownership boundary.

### A consistent view during concurrent change

An older frame may still be in layout or on the render thread while a command creates newer text. If both sides shared mutable state, the renderer could observe half old and half new content. Avoiding that would require single-threaded ordering, locks, or fine-grained version checks.

A snapshot instead gives every consumer one coherent version. If it becomes obsolete, Romacs can discard it rather than trying to patch a frame halfway through painting.

### Presentation independent of the live Lisp world

Emacs Lisp remains responsible for commands, modes, and display-related policy. But after the snapshot is handed off, the renderer does not need to traverse live Lisp objects, evaluate mode-line forms, or ask a major mode for faces.

This makes the render side simpler to schedule and reason about. A slow paint delays presentation; it does not rewrite editor history or require the renderer to synchronize with arbitrary Lisp execution.

### Explicit staleness and backpressure

A versioned hand-off makes “this result is old” representable. That matters when new input arrives while earlier display work is unfinished. The system can choose to drop obsolete work instead of allowing an unbounded queue of stale frames.

Agent-driven editing benefits from the same property: background or automated commands can produce newer state while an older frame is being presented. The snapshot is not an agent-specific feature, however; ordinary typing, window changes, and rendering use the same boundary.

### A stable input for the rendering pipeline

GPU drawing benefits from stable, prepared input, but **the GPU is not the fundamental reason for immutable frames**. A mutable renderer can also target a GPU. Romacs uses the snapshot primarily to define ownership, consistency, and concurrency rules.

Likewise, this design is not forced by having a Lisp VM. A Lisp VM could use many display architectures. Romacs chooses this one to separate presentation from the live Lisp machine.

## 3. What happens before the snapshot becomes immutable?

Romacs does not remove programmable redisplay. It performs Lisp-dependent preparation **before** the pure presentation boundary:

```text
frame_snapshot
   ↓
prepare_redisplay
   ├─ pre-redisplay-functions
   └─ window-change hooks
   ↓
for each window
   ├─ optional early fontification
   ├─ adjust point visibility
   ├─ window-scroll-functions if window-start changed
   ├─ fontify visible ranges
   └─ expand mode-line / header-line :eval
   ↓
immutable FrameSnapshot
   ↓
pure Rust layout → scene → render thread / GPU
```

All Lisp evaluation in this diagram runs in the main VM before or while the snapshot is prepared. None runs on the render thread or GPU.

### Fontification

Rust finds visible ranges that still need fontification and calls Lisp. The call is guarded against recursive redisplay and recursive fontification. After Lisp changes text properties, Rust rereads the resulting state and performs bounded retries rather than assuming one call succeeded.

For large files, a worker VM can fontify a buffer snapshot while the editor is idle and return text properties in batches. The main VM applies valid results, rejects stale ones, and can finish incomplete ranges itself rather than waiting for the worker.

For small `self-insert-command` edits in classic C modes, Romacs may display an inserted character with inherited faces first and fontify it on a following frame. This intentional difference is recorded in [`VM2-CC-FONTIFY-AFTER-FRAME.md`](https://github.com/romacs-org/romacs/blob/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac/ledger/divergences/VM2-CC-FONTIFY-AFTER-FRAME.md).

### Mode lines and window hooks

Fixed `%` mode-line constructs are handled by Rust. An `:eval` item still calls the Lisp evaluator in [`mode_line.rs`](https://github.com/romacs-org/romacs/blob/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac/crates/romacs-vm/src/mode_line.rs), but it does so as display preparation, not as a callback from the GPU renderer.

Rust checks relevant state before entering Lisp for window-size changes. For scrolling, it detects a changed `window-start`, invokes the hook, and rereads window state because Lisp may have changed it. See [`redisplay.rs`](https://github.com/romacs-org/romacs/blob/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac/crates/romacs-vm/src/display/redisplay.rs) and [`window_change.rs`](https://github.com/romacs-org/romacs/blob/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac/crates/romacs-vm/src/window_change.rs).

The execution roles are therefore distinct:

| Role | Responsibility |
| --- | --- |
| Main VM | Own authoritative editor state and execute commands and redisplay-related Lisp. |
| Worker VM | Compute isolated work, such as fontification, from a buffer snapshot. |
| Render thread / GPU | Consume layout and scene data without evaluating Lisp or mutating buffers. |

## 4. Benefits and costs

| Benefits | Costs and limitations |
| --- | --- |
| Every consumer sees one consistent display version. | Display data must be prepared and transferred. |
| Ownership is explicit; rendering has no mutation path back into buffers. | Old frames can retain memory until consumers release them. |
| Work can cross threads without callbacks into the live Lisp machine. | Work spent on an obsolete frame can be wasted. |
| Stale frames can be identified and discarded. | A visible frame can temporarily be older than the newest editor state. |
| Slow presentation does not require arbitrary Lisp synchronization. | Slow Lisp during snapshot preparation can still delay a new frame. |

The last limitation matters: **immutable frames do not eliminate slow mode-line Lisp or every fontification delay**. They separate those costs from pure layout and rendering; they do not make all display preparation free.

Persistent or versioned data structures may reduce copying, but that is a separate implementation choice. This design neither requires nor establishes that Romacs uses a rope.

Performance results also cannot be attributed to immutable frames alone. Responsiveness depends on bounded work, version checks, worker isolation, scheduling, rendering, and other implementation decisions; a benchmark needs profiling before one mechanism receives credit.

## 5. How GNU Emacs differs

GNU Emacs **redisplay** determines which text, window positions, faces, mode lines, and other elements should be visible. During this work, it can call Lisp directly:

| Redisplay situation | Lisp entry |
| --- | --- |
| Visible text is not yet fontified | `fontification-functions`, normally leading to JIT Lock, Font Lock, and the major mode |
| A mode-line item contains `:eval` | Arbitrary Lisp in that item |
| A window scrolls or changes size | Relevant window-scroll or window-change hooks |

These are conditional entries, not calls made for every frame.

### Why GNU's approach is useful

**JIT Font Lock avoids unnecessary work.** Fontifying an entire large file when it opens can be expensive, so GNU can fontify only the visible portion on demand. See the [Font Lock manual](https://www.gnu.org/software/emacs/manual/html_node/emacs/Font-Lock.html).

**Display-time evaluation is fresh and highly extensible.** A mode-line `:eval` form may inspect point, the current buffer, window or frame, narrowing, processes, version-control state, or anything else available to Lisp. Evaluating it in that context avoids needing a universal dependency system for arbitrary user-defined computations. See [Mode Line Data](https://www.gnu.org/software/emacs/manual/html_node/elisp/Mode-Line-Data.html).

### The trade-off

The same design tightly couples display decisions to the live Lisp machine. Slow Lisp can directly delay redisplay; evaluated code can change global state being used by display code; and a separate rendering thread cannot independently call back into the single Lisp machine.

The central difference is therefore not “Emacs has mutable pixels, Romacs has immutable pixels.” It is **where Lisp execution and live editor state sit relative to presentation**:

| Question | Romacs | GNU Emacs |
| --- | --- | --- |
| When does display-related Lisp run? | Before or during snapshot preparation | During redisplay decisions |
| What crosses into pure layout and rendering? | An immutable `FrameSnapshot` | No equivalent Romacs-style ownership boundary |
| Does the Romacs render thread evaluate Lisp? | No | Not applicable; GNU display code and the Lisp machine are tightly coupled |
| What is gained? | Stable hand-off and independent presentation | On-demand computation, freshness, and direct extensibility |
| What is the main cost? | Snapshot preparation and explicit freshness management | Synchronous delay and shared-state coupling |

Romacs retains Lisp display preparation. It changes the boundary after that preparation; it does not remove Lisp from editing or display policy.

## 6. Why GNU Emacs cannot simply move drawing to another thread

Moving only the final drawing operation would leave redisplay's calls into Lisp and its use of Lisp objects in place.

In a [2025 emacs-devel discussion](https://lists.gnu.org/r/emacs-devel/2025-08/msg00209.html), Gerd Möllmann described stopping at redisplay's calls back into Lisp, while Eli Zaretskii described the display code's tight coupling to the Lisp machine and Lisp objects. A related [concurrent-redisplay discussion](https://lists.gnu.org/archive/html/emacs-devel/2025-08/msg00240.html) considered preparing versioned text and display information before handing it to GUI code. Eli also cautioned that moving the last drawing step has limited value if `redisplay_windows` still waits for the main Lisp command.

Compatibility is another cost. In [2023](https://lists.gnu.org/archive/html/emacs-devel/2023-07/msg00400.html), Eli discussed global-state bugs involving redisplay hooks and mode-line `:eval`, including selected windows or frames being deleted during evaluation. A [slow-mode-line discussion](https://lists.gnu.org/archive/html/emacs-devel/2023-09/msg01190.html) considered debouncing `:eval`, trading fewer expensive evaluations against potentially stale information.

Adopting a Romacs-like boundary in GNU would therefore require preserving or deliberately redefining programmable redisplay semantics, not merely adding a thread.

## 7. The short version

> Romacs prepares a stable, versioned snapshot before pure layout and rendering. Like a photograph, that frame stays unchanged even if the editor produces newer state. This gives presentation a consistent input and removes renderer callbacks into Lisp. The costs are snapshot preparation, possible stale work, and the need to manage freshness. GNU Emacs instead allows redisplay to call Lisp directly, gaining freshness and flexibility while accepting tighter coupling.

## 8. Check your understanding

1. Why does an immutable frame not prevent further editing?
2. What ownership changes at the `FrameSnapshot` boundary?
3. Why can an obsolete snapshot be discarded instead of patched?
4. Which Lisp callbacks still run before a Romacs snapshot is complete?
5. What costs remain even after presentation is separated from Lisp?
6. Why does GNU Emacs evaluate fontification and mode-line code during redisplay?
7. Why would moving only GNU's final drawing call to another thread be insufficient?

### Continue reading

- [Primary Interaction Path](/architecture/interaction-path)
- [The Romacs Execution Environment](/architecture/execution-environment)
- [Frame Pipeline](/architecture/rendering/frame-pipeline)
- [Worker Isolation](/architecture/concurrency/worker-isolation)
- [`VM2-REDISPLAY2.md`](https://github.com/romacs-org/romacs/blob/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac/ledger/divergences/VM2-REDISPLAY2.md) for recorded redisplay differences
