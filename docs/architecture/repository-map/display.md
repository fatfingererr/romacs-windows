# Display and Content

Display and content crates transform editor data into layout, scenes, images, documents, and GPU output without acquiring evaluation ownership.

| Area | Location |
| --- | --- |
| VM/display exchange | `crates/romacs-display-protocol` |
| Owned input and layout pass | `crates/romacs-layout-input`, `crates/romacs-layout` |
| Faces, themes, fonts | `crates/romacs-face`, `crates/romacs-font` |
| Render thread, scene, GPU drawing | `crates/romacs-display-runtime`, `crates/romacs-scene`, `crates/romacs-renderer-wgpu` |
| Images and 3D models | `crates/romacs-imaging`, `crates/romacs-model` |
| Icons and logo | `crates/romacs-icon-font`, `crates/romacs-logo` |
| PDF engine | `crates/romacs-documents` |

**Boundary reminder.** The map mirrors the dependency rule: protocol and pure layout come before display runtime and GPU drawing, and none of these components owns Lisp evaluation.

---

**Immutable source references:** [Romacs architecture at d82d94c3](https://github.com/romacs-org/romacs/blob/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac/ARCHITECTURE.md).
