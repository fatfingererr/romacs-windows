# Native VM Evaluation

The Windows application links the actual Romacs reader, evaluator, collector, primitives, and Lisp load path. Batch and graphical entry points share the same VM implementation.

```mermaid
flowchart LR
    Host[Windows application host] --> Load[Shared Lisp load path]
    Load --> Reader[Shared reader]
    Reader --> Eval[Shared evaluator and compiler]
    Eval --> GC[Shared object memory and collector]
    Eval --> Prims[Native primitives]
    Prims --> Windows[Windows capability boundaries]
```

**No demonstration language.** A small evaluator or host-side script cannot stand in for Emacs Lisp compatibility.

**Native integration boundary.** Platform-specific code supplies path, file, process, display, and security mechanisms. The evaluator and Lisp-visible semantics remain shared.

**Evidence progression.** Linking, first evaluation, loadup, primitive behavior, and integrated editing are separate evidence layers; success at one layer is not automatically evidence for the next.

---

**Immutable source references:** [Windows design baseline at 7335923d](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/README.md); [Shared architecture at 7335923d](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/ARCHITECTURE.md).
