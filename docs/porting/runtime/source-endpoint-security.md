# Source and Endpoint Security

Sources and endpoints are capabilities with identity and access rules, not unclassified path strings passed through the VM.

<ArchifyDiagram name="porting-runtime-source-endpoint-security" />

**Source capability** identifies an asynchronous producer and its owner. **Endpoint capability** identifies a local connection target with private discovery and bounded protocol behavior.

**Windows identity.** The user's SID and ACLs define access. POSIX mode bits or a synthetic UID are not used as substitutes.

**Secure storage.** State files and directories are created with explicit ownership and access rules. Reopen and unauthorized-principal cases belong to the same security contract as creation.

---

<small>See more: [Shared architecture](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/ARCHITECTURE.md) `7335923d` · [Service contract](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/CONTRACT.md) `7335923d`</small>
