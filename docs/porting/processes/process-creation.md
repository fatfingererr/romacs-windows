# Process Creation and Ownership

`CreateProcessW` launches native children with an explicit inheritable-handle list and defined job or parent ownership.

**Creation contract.**

- Construct the native command line and environment deliberately.
- Mark only intended handles as inheritable.
- Pass an explicit handle list to the child.
- Establish stdio endpoints and close unused parent or child ends.
- Associate child lifetime with the declared editor, job, or service owner.

<ArchifyDiagram name="porting-processes-process-creation" />

**Security and resource rule.** Broad inheritance can leak unrelated resources. Handle-list containment and cleanup are part of process correctness, not optional hardening.

---

<small>See more: [Windows design baseline](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/README.md) `7335923d`</small>
