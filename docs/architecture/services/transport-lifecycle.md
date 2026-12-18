# Transport and Lifecycle

Transport choice must preserve privacy, bounded framing, asynchronous operation, and epoch semantics. A different native transport does not permit weaker guarantees.

**Required transport properties:**

- private same-user discovery and access control;
- protocol version and size-limit negotiation;
- asynchronous, cancellable I/O with bounded waits;
- explicit supervision and endpoint cleanup;
- reconnect behavior and a new epoch after service restart;
- descriptor or handle transfer only where the protocol defines it.

<ArchifyDiagram name="architecture-services-transport-lifecycle" />

**Epoch rule.** Handles from an earlier service incarnation are invalid. Clients reconcile state instead of assuming continuity across a new connection.

---

<small>See more: [Service contract](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/CONTRACT.md) `7335923d`</small>
