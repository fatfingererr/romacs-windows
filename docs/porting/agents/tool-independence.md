# Agent Tool Independence

Agent checkpoint and journal behavior belongs to native Romacs code rather than to POSIX command-line tools.

| Capability | Native contract | Avoided dependency |
| --- | --- | --- |
| Checkpoint | Read, write, and validate state through Romacs facilities | `sh` |
| Journal query | Parse and filter structured records | `grep` |
| Process control | Use the shared native process runtime | Shell wrappers |
| Endpoint discovery | Validate native paths, identity, and ACLs | POSIX path assumptions |

**Benefit.** Structured implementations preserve error behavior, quoting, path semantics, and testability across hosts.

**Compatibility rule.** Removing a utility dependency does not permit changing the checkpoint format, journal query semantics, or user-visible failure behavior.

---

**Immutable source references:** [Windows design baseline at 7335923d](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/README.md); [Service contract at 7335923d](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/CONTRACT.md).
