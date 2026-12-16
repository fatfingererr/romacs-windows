# Native Build Environment

The build uses the existing Rust workspace and MSVC-native dependency graph while keeping build utilities separate from runtime dependencies.

| Dependency class | Role | Runtime consequence |
| --- | --- | --- |
| MSVC and Windows SDK | Compile native C, C++, and Rust targets | Native Windows binaries |
| Rust toolchain | Build the pinned workspace | No language-runtime shim |
| Native libraries | Provide allocator, font, FFI, and parser facilities | Explicit native dependency |
| Build utilities | Run configure or auxiliary build steps | Never a POSIX runtime requirement |

**Provenance rule.** Dependency source, target triple, compiler, and configuration are auditable. A shell used to execute a native library's build script does not become a shell required by the editor.

**Architecture rule.** Build convenience cannot justify replacing a Romacs subsystem or introducing a second runtime.

---

**Immutable source references:** [Windows design baseline at 7335923d](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/README.md).
