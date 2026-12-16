# Foundation — Tasks 001–006

The foundation rounds establish path correctness, reproducible native builds, memory policy, and explicit capability boundaries before higher-level editor work builds on them.

## Tasks 001–003: paths and build hygiene

### Task 001: canonical path handling

**Goal**

- Make encoded and decoded path handling deterministic on Windows.
- Prevent a path from changing identity merely because it crosses a native or protocol boundary more than once.

**Compatibility design**

- Percent-decode encoded path input through one canonical path boundary.
- Preserve the distinction between path syntax and arbitrary text.
- Make repeated conversion idempotent so an already decoded path is not decoded again.
- Keep platform path rules in native code instead of distributing ad hoc conversions through Lisp.

**Rejected shortcuts**

- Assuming POSIX separators, case behavior, or inheritance rules.
- Repeated decoding or encoding until the result “looks right.”
- Lossy string substitution that can silently address a different file.

**Verification focus**

- Round-trip and idempotence coverage for encoded paths.
- Canonical decoding cases and resistance to duplicate conversion.

### Task 002: native build environment

**Goal**

- Build native Windows executables with MSVC and make dependency provenance explicit.
- Separate build-time utilities from runtime requirements.

**Compatibility design**

- Use the existing Rust workspace and native dependency graph.
- Audit compiler and dependency behavior instead of hiding failures behind a compatibility shell.
- Allow a build utility only where it does not become a runtime compatibility layer for Romacs.

**Rejected shortcuts**

- Shipping a WSL, MSYS2, or Cygwin runtime dependency.
- Replacing native components solely to make an unsuitable build environment appear successful.

### Task 003: line endings and compiler audit

**Goal**

- Prevent checkout and compiler defaults from changing source or test behavior.

**Compatibility design**

- Keep LF source line endings and make the checkout convention explicit.
- Audit compiler diagnostics and platform conditional compilation.
- Preserve pinned test inputs rather than normalizing them into different test cases.

**Verification focus**

- Clean native compilation and source-format checks.
- No accidental CRLF rewrite of compatibility fixtures.

## Task 004: native compilation boundaries

**Goal**

Compile the existing tree-sitter and runtime design with MSVC without weakening ownership semantics.

**Compatibility design**

- Remove the unsupported C `[static N]` parameter syntax from the affected tree-sitter interface rather than replacing the parser subsystem.
- Keep `OwnedFd` Unix-only; do not pretend that a Windows handle is interchangeable with a Unix descriptor.
- Introduce `WaitSource` only as a temporary wait abstraction while the native process design is still being established.

**Rejected shortcuts**

- Defining Unix descriptor ownership on Windows without the underlying contract.
- Treating the temporary `WaitSource` abstraction as permission for a permanent second runtime.

**Validation and limits**

- The affected native code compiles with MSVC.
- The temporary wait abstraction is superseded by the process-level I/O design documented in [Processes and Hardening](/porting/processes); it is not the final Windows process architecture.

## Task 005: allocator and memory policy

**Goal**

Retain Romacs's allocator behavior on Windows and identify memory mechanisms that cannot yet be provided honestly.

**Compatibility design**

- Keep native jemalloc rather than silently switching to the system allocator.
- Vendor the patched crate required by the port and enable the `retain` behavior needed by the existing memory design.
- Record the shared file heap as unavailable until its mapping, address, ownership, and recovery contracts can be implemented.

**Rejected shortcuts**

- Silent allocator substitution.
- A simulated shared file heap that does not provide the required snapshot or worker-startup semantics.
- Conditional compilation that hides the missing capability while claiming feature parity.

**Validation and limits**

- The allocator choice remains explicit and auditable.
- The shared file heap is **pending**. Worker VM startup and live-image behavior that depend on it must not be inferred from the presence of jemalloc.

## Task 006: records, keeper, and remote boundaries

**Goal**

Reuse portable protocol and state types without falsely advertising services whose native transport or supervision is incomplete.

**Compatibility design**

- Preserve the portable `romacs-record` types and framing boundaries.
- Retain keeper and remote data models where they are platform-independent.
- Treat keeper and remote connectivity as capabilities discovered at runtime, not guarantees of the core build.

**Rejected shortcuts**

- Fabricating descriptors, remote connections, or keeper ownership.
- Making the editor fail to boot because an optional service is absent.
- Introducing a second service protocol for Windows.

**Validation and limits**

- Portable types remain reusable and testable.
- No Windows keeper is claimed by this round.
- Remote manager code does not imply an active remote connection; unsupported transports remain unavailable.

## Outcome

Tasks 001–006 establish the rule used by later rounds: adapt mechanisms beneath the existing Romacs contracts, and expose missing capabilities honestly. They do not, by themselves, establish GUI, process, agent, snapshot, or release completeness.

Continue with [Runtime — Tasks 007–010](/porting/runtime).
