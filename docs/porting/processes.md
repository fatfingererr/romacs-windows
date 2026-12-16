# Processes and Hardening

The T-PROC rounds replace temporary wait scaffolding with a native Windows process design inside Romacs's existing process, channel, filter, and sentinel model. T-HOME and the hardening rounds then address user-directory semantics and operational edge cases.

## T-PROC-A/B: one native asynchronous process runtime

**Goal**

Run native processes asynchronously without blocking the VM or introducing a second process architecture.

**Compatibility design**

- Use a process-level I/O completion port registry owned by the existing runtime.
- Register native handles and route completions into the same source, channel, filter, and sentinel flow used by Romacs.
- Launch processes with `CreateProcessW` and an explicit inheritable-handle list.
- Use Windows job and child-process ownership to make cleanup and lifetime explicit.
- Preserve asynchronous filters and sentinels rather than polling a child from Lisp.

**Rejected shortcuts**

- POSIX `fork` or signal emulation.
- A second spawner or asynchronous runtime beside the Romacs process model.
- Broad handle inheritance that leaks unrelated resources into a child.
- Busy polling or a nested event loop that stalls unrelated editor work.

**Validation focus**

- stdout and stderr completion, EOF, and ordering at the protocol boundary.
- Filter and sentinel delivery.
- Cancellation, termination, child cleanup, and stale completion handling.
- Handle-list containment and no unintended inherited handles.

## T-PROC-C/D: synchronous API and development workflows

**Goal**

Complete the process surface needed by ordinary Lisp and Windows development commands while retaining the same native backend.

**Compatibility design**

- Add `call-process` behavior on top of the established process runtime.
- Handle native executable lookup and command-line construction explicitly.
- Support `cmd` and batch execution only where the requested semantics actually require a shell.
- Implement the Windows null device through the existing `null-device` interface.
- Enable development workflows without requiring POSIX shell wrappers around every operation.

**Rejected shortcuts**

- Passing every command through `cmd` regardless of its semantics.
- Using `sh` as a hidden runtime dependency.
- Returning success before process creation or completion has actually occurred.
- Building a separate synchronous process implementation that bypasses shared filters, errors, and cleanup.

**Validation focus**

- Exit status and output capture for `call-process`.
- Executable, `cmd`, batch, and null-device cases.
- Failure to start, nonzero exit, cancellation, and resource cleanup.
- Native development-command workflows without a POSIX runtime dependency.

## T-HOME: home-directory semantics

**Goal**

Give Lisp and native components a consistent Windows home-directory contract.

**Compatibility design**

- Resolve the user's home through the Windows capability boundary.
- Keep expansion and filesystem access consistent with that resolved identity.
- Avoid assuming a Unix passwd database or a POSIX directory layout.

**Rejected shortcuts**

- Hard-coded profile paths.
- Depending on whichever environment variable happens to be set by a launcher.
- Allowing different subsystems to disagree about the same user's home.

## Hardening and regression evidence

The process rounds are not complete merely because a child prints output. Their evidence must cover the behavior that protects editor correctness:

- normal output, large or split output, and EOF;
- nonzero exit and failure to launch;
- cancellation, termination, and sentinel delivery;
- parent and child lifetime, including editor shutdown;
- handle inheritance and cleanup;
- stale source or completion rejection;
- preservation of the shared architecture and regression behavior on the established platform.

## Status and limits

The recorded T-PROC, T-HOME, and hardening work is accepted within its documented process scope. That scope does not prove every agent persistence or local-service feature, and it does not make optional transports available by implication.

The next rounds reuse this same runtime for [Agents and Local Services](/porting/agents) rather than adding an agent-specific process backend.
