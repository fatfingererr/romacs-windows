# Source Generations

Generation-tagged source identity prevents a late completion from an earlier resource lifetime from resuming a newer operation.

<ArchifyDiagram name="porting-runtime-source-generations" />

**Identity includes incarnation.** A reused numeric handle or pathname is insufficient.

**Lifecycle coverage.** Close, replacement, cancellation, and completion all consult the same registry. Stale events are discarded or reported according to the protocol rather than applied to the wrong owner.

**Runtime integration.** Native completion registration feeds the existing Romacs wait model; polling is not a substitute for source identity.

---

<small>See more: [Shared architecture](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/ARCHITECTURE.md) `7335923d`</small>
