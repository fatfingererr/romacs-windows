# Startup and Live Images

A live image carries initialized Lisp and session state across supervised restarts. Its contract covers more than serializing objects: fixed mappings, external resources, atomic replacement, and recovery all participate.

```mermaid
flowchart LR
    World[Initialized Lisp world] --> Snapshot[World snapshot]
    Session[Buffers and session state] --> Image[Atomic session image]
    Snapshot --> Restore[Supervised restore]
    Image --> Restore
    Restore --> Validate[Address and object validation]
    Validate --> Resume[Resumable session]
    Validate --> Recovery[Defined recovery path]
```

**Snapshot contents must have explicit ownership.** Native handles and foreign runtimes do not become valid merely because their identifiers were serialized.

**Atomicity rule.** A new image replaces an old one only after a complete, valid image exists. Failure leaves a usable previous image or a defined source-loading path.

**Recovery rule.** Restoring an image never means pretending that unavailable mapping or resource semantics succeeded. The image format and host capability contract must agree.

---

**Immutable source references:** [Romacs architecture at d82d94c3](https://github.com/romacs-org/romacs/blob/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac/ARCHITECTURE.md).
