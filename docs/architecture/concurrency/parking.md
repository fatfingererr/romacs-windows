# Parking Instead of Nested Blocking

Parking removes a suspended computation from the native stack. The host can schedule another turn without entering a recursive event loop.

<ArchifyDiagram name="architecture-concurrency-parking" />

**A complete parking contract includes:** source identity, completion identity, cancellation, timeout, quit behavior, and a defined owner for visible effects.

**Stale completions are not applied.** Restart, source replacement, or ownership change invalidates the identity associated with an earlier wait.

---

<small>See more: [Romacs architecture](https://github.com/romacs-org/romacs/blob/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac/ARCHITECTURE.md) `d82d94c3`</small>
