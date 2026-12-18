# Native VM Evaluation

The Windows application links the actual Romacs reader, evaluator, collector, primitives, and Lisp load path. Batch and graphical entry points share the same VM implementation.

<ArchifyDiagram name="porting-runtime-native-vm" />

**No demonstration language.** A small evaluator or host-side script cannot stand in for Emacs Lisp compatibility.

**Native integration boundary.** Platform-specific code supplies path, file, process, display, and security mechanisms. The evaluator and Lisp-visible semantics remain shared.

**Evidence progression.** Linking, first evaluation, loadup, primitive behavior, and integrated editing are separate evidence layers; success at one layer is not automatically evidence for the next.

---

<small>See more: [Windows design baseline](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/README.md) `7335923d` · [Shared architecture](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/ARCHITECTURE.md) `7335923d`</small>
