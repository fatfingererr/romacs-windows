# Native Decision Rules

Every platform adaptation can be evaluated by tracing the shared contract to the native mechanism and back to observable behavior.

<ArchifyDiagram name="decision-rules" />

**Acceptable outcomes.** Implement equivalent semantics, expose an honest absence for an optional capability, or change the shared contract deliberately.

**Unacceptable outcomes.** Silent semantic reduction, hidden emulation, a parallel runtime introduced for convenience, or success without the requested effect.

**Evidence rule.** Tests include positive behavior plus rejection, cancellation, cleanup, security, and recovery. A compile result alone is not a semantic proof.

---

<small>See more: [Shared architecture](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/ARCHITECTURE.md) `7335923d` · [Service contract](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/CONTRACT.md) `7335923d`</small>
