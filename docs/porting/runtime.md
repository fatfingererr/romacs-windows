# Runtime — Tasks 007–010

These rounds connect native Windows capabilities to the Romacs VM and then verify evaluator, collector, reader, compiler, and core Lisp behavior. Security and file semantics are prerequisites for runtime parity, not follow-up polish.

## Task 007-A/B: VM capability boundaries

**Goal**

Represent sources and endpoints explicitly, with native identity and access control beneath VM operations.

**Compatibility design**

- Introduce `Source` and `Endpoint` capability boundaries rather than passing unclassified strings through the VM.
- Resolve the current user's SID and use Windows ACLs for private files and directories.
- Create security-sensitive files and stores with explicit ownership and access rules.
- Keep platform checks beneath the existing VM operation so Lisp does not acquire a second Windows-only policy layer.

**Rejected shortcuts**

- Treating a path string as proof of identity or permission.
- POSIX permission-bit emulation that does not enforce Windows access control.
- World-readable state or endpoint directories for convenience.

**Validation focus**

- Same-user access and rejection of unauthorized principals.
- Secure creation, reopen, and failure behavior for protected state.

## Task 007-C: native path, file, time, and library semantics

This round is divided into six capability groups. Each group preserves an editor contract while replacing its platform mechanism.

### 1. WTF-8 path representation

- Represent Windows path text without forcing every native path through a UTF-8-only assumption.
- Convert at explicit host boundaries and retain round-trip behavior.
- Do not silently replace unrepresentable path data with a different path.

### 2. Stable file and user identity

- Use the 128-bit Windows file identifier where stable file identity is required.
- Represent user identity with a SID rather than a synthetic Unix UID.
- Keep identity comparisons within the native capability layer.

### 3. Save, replace, ACL, streams, and recovery

- Use `ReplaceFileW` for the appropriate replacement operation.
- Preserve ACLs and account for alternate streams instead of reducing a file to only its primary byte stream.
- Retain backup and restore behavior across replacement failures.
- Surface lock and sharing violations rather than overwriting through them.

### 4. Conservative editor locks

- Treat lock creation and acquisition as correctness mechanisms.
- Handle stale or contested locks conservatively; do not bypass another editor's lock merely to complete a save.

### 5. Time-zone behavior

- Retain the ICU-based historical time-zone behavior used by the existing design.
- Add Windows future-time-zone data only where the native platform contract requires it.
- Do not replace historical semantics with a current-offset shortcut.

### 6. DLL and `libffi` loading

- Resolve native libraries explicitly and constrain DLL search behavior.
- Do not search implicitly through `PATH` or the current directory.
- Keep foreign calls within the existing synchronous C ABI boundary; library presence alone is not proof that the full foreign-call suite has passed.

## Task 007-D: source identity and wait registration

**Goal**

Prevent stale wait completions from being applied to a newer source and establish a native registration path for asynchronous work.

**Compatibility design**

- Use generation-tagged `SourceKey` values so reuse of a name or handle does not make an old completion current.
- Track source lifetime and generation at the wait boundary.
- Preserve cancellation, close, and stale-result checks.

**Rejected shortcuts**

- Identifying a source only by a reused numeric handle.
- Allowing a late event from an earlier generation to resume the wrong operation.

**Validation and evolution**

- Generation and stale-event behavior are part of the test focus.
- The later T-PROC design uses its own IOCP-backed registry rather than adopting polling as the final architecture. See [Processes and Hardening](/porting/processes).

## Tasks 007-E and 008: native VM link and first evaluation

**Goal**

Link the actual Romacs VM into the native Windows application and reach the first genuine Lisp evaluation.

**Compatibility design**

- Reuse the shared reader, evaluator, collector, primitives, and Lisp load path.
- Resolve native link and startup blockers at their owning layer.
- Keep the batch path and graphical host on the same VM implementation.

**Rejected shortcuts**

- Evaluating a small demonstration language in place of Emacs Lisp.
- Replacing the VM with a host-side script to make startup appear successful.

**Validation**

- Native linkage succeeds and the VM performs its first real evaluation.
- This milestone is narrower than full Lisp or editor parity; later rounds provide that evidence.

## Tasks 009, R, and C: runtime parity and bounded stack growth

**Goal**

Validate garbage-collector and evaluator behavior, then make deeply nested reader and compiler execution safe under Windows stack constraints.

**Compatibility design**

- Preserve GC rooting and evaluator semantics across the native port.
- Add bounded stack-growth handling for recursive reader and compiler paths.
- Treat stack growth as an explicit runtime mechanism with limits and failure behavior, not unbounded recursion.

**Rejected shortcuts**

- Merely increasing a stack size and declaring all nesting safe.
- Suppressing deep-input tests or converting stack failures into incorrect partial results.

**Validation focus**

- GC and evaluator parity checks.
- Deeply nested reader and compiler cases, including the bounded failure path.

## Task 010: core Lisp compatibility evidence

**Goal**

Measure the native VM against the recorded core Lisp compatibility suite and make every remaining difference explicit.

**Validation result**

- **2,532 of 2,536** core Lisp parity cases pass in the recorded run.
- The remaining **4** cases are documented datum-conversion limitations accepted for that scope.
- They are not counted as passes and must not disappear into an unexplained exclusion list.

**Compatibility rule**

The result supports the tested core Lisp scope only. It does not establish completion of every package, GUI workflow, external service, image facility, or release requirement.

## Outcome and remaining boundaries

Tasks 007–010 establish a real native Romacs VM with explicit Windows security, file, identity, and stack behavior. They do not remove these separate constraints:

- shared file heap and dependent worker startup remain pending;
- live-image support must not be assumed without its own mapping and recovery evidence;
- platform capability tests do not replace end-to-end editor validation.

Continue with the [Task 011 GUI developer preview](/porting/editor).
