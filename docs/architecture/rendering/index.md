# Display and Rendering

Presentation is a consumer of immutable editor data. These pages follow a frame from the VM to the GPU and then isolate host-specific and external-producer boundaries.

```mermaid
flowchart LR
    VM[Main VM] --> Protocol[Display protocol]
    Protocol --> Input[Owned layout input]
    Input --> Layout[Pure layout]
    Layout --> Scene[Scene data]
    Scene --> Runtime[Display runtime]
    Runtime --> GPU[wgpu and GPU surface]
```

**Reading path.**

1. [Frame Pipeline](/architecture/rendering/frame-pipeline)
2. [Component Boundaries](/architecture/rendering/component-boundaries)
3. [Host Boundary](/architecture/rendering/host-boundary)
4. [External Surfaces](/architecture/rendering/external-surfaces)
5. [Failure and Backpressure](/architecture/rendering/failure-backpressure)

---

**Immutable source references:** [Romacs architecture at d82d94c3](https://github.com/romacs-org/romacs/blob/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac/ARCHITECTURE.md).
