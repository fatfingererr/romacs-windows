# Process and Service Boundaries

Romacs keeps its core machine self-contained: Rust and Emacs Lisp are sufficient to build, boot, and use the editor. Capabilities that require a foreign runtime, independent state, or a separate failure domain are optional external services.

## Choosing the boundary

| Kind of work | Boundary | Reason |
| --- | --- | --- |
| VM, buffers, text, search, display, and per-key paths | In-process Rust | Hot path and direct access to native machine state |
| Commands, modes, UI, policy, and service composition | Emacs Lisp | User extensibility and sequential editor semantics |
| Short, pure call into an existing stable C library | `libffi` C ABI | Avoids custom glue for a bounded synchronous call |
| Stateful protocol, long call, foreign runtime, or crash-prone engine | External service | Independent ownership, isolation, and lifecycle |

A foreign C call executes on the calling VM. A crash can terminate the process and a slow call can stall the VM. It is therefore unsuitable for work that blocks, owns independent long-lived state, or loads another language runtime.

## Service contract

The service contract defines a private, local, record-oriented boundary with these rules:

1. **Optional discovery:** Romacs boots without the service. A command discovers a live endpoint or configured program at runtime and reports actionable absence.
2. **Bounded framing:** `romacs-record` carries descriptors and bulk payloads; NDJSON is used otherwise. Protocol versions, capabilities, and size limits are negotiated.
3. **Errors as data:** A failed request receives a structured error tied to its request ID. Malformed requests do not cause an unexplained disconnect.
4. **Explicit supervision:** A service is user-managed, editor-owned, keeper-owned, or a one-shot standard-I/O process. No hidden second supervisor is introduced.
5. **Sequential application of effects:** Lisp receives replies and events, then applies buffer, display, or option changes on the owner of that state.
6. **Independent packaging:** A service ships separately and never adds a foreign runtime requirement to the core Romacs build.

A restarted service begins a new epoch. Handles from the old epoch are invalid, and clients must reconcile rather than assume continuity.

## Established examples

The browser helper isolates CEF, the agent host supervises agent harnesses, and the keeper retains selected process and descriptor state across editor restarts. These examples demonstrate why process boundaries exist: they keep independent runtimes and lifetimes out of the VM.

They also demonstrate that not every service has the same lifetime. An editor child should end with the editor, while a keeper-owned service can deliberately survive a restart. Persistence is a declared ownership choice, not an accidental leaked process.

## Transport and lifecycle requirements

The established local-service contract uses private `AF_UNIX` stream sockets and rejects an unauthenticated TCP listener as a substitute. Regardless of the native transport, an implementation must preserve:

- private, same-user endpoint discovery and access control;
- bounded framing and protocol negotiation;
- asynchronous, cancellable I/O;
- explicit ownership and supervision;
- endpoint cleanup, reconnect, and epoch semantics;
- descriptor or handle transfer where the protocol requires it.

A transport adaptation is a contract-level design task. If those guarantees cannot be provided, the service remains optional and reports that it is unavailable rather than silently weakening security or lifecycle behavior.

## Sources

- [Romacs architecture](https://github.com/romacs-org/romacs/blob/master/ARCHITECTURE.md)
- [Romacs service boundary contract](https://github.com/fatfingererr/romacs-windows/blob/windows/master/CONTRACT.md)
