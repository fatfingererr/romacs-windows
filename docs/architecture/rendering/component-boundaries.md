# Display Component Boundaries

Each display crate has a narrow input and output. The absence of an evaluator in pure presentation components is an architectural feature.

| Component | Responsibility | Forbidden dependency |
| --- | --- | --- |
| `romacs-display-protocol` | VM/display exchange data | Evaluator or GPU policy |
| `romacs-layout-input` | Owned snapshot input | Evaluator |
| `romacs-layout` | Pure layout pass | Window-system events |
| `romacs-face` | Face and theme resolution | Evaluator |
| `romacs-font` | Discovery, shaping support, metrics | Evaluator |
| `romacs-display-runtime` | Render-thread and display execution | Lisp object mutation |
| `romacs-renderer-wgpu` | GPU drawing | Editor policy |

**Dependency direction.** VM and host code depend on display data contracts. Pure display components do not depend back on the VM. This makes layout, face, font, and regex behavior testable in isolation.

---

**Immutable source references:** [Romacs architecture at d82d94c3](https://github.com/romacs-org/romacs/blob/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac/ARCHITECTURE.md).
