# Agent Session Contract

A session combines a harness, an owner, a journal, approval decisions, and a replayable record of protocol events.

| Concern | Contract |
| --- | --- |
| Chat | Ordered user and harness messages |
| Approvals | Explicit request and decision identity |
| Control | Interrupt, stop, resume, and fork through defined records |
| Journal | Durable event sequence sufficient for reconstruction |
| Replay | Deterministic projection of recorded events |
| Ownership | Editor-child or persistent lifetime declared by the host shape |

**Sequential UI rule.** The host emits events; Lisp applies chat, buffer, board, and option changes on their owners.

**Failure rule.** Disconnect, malformed records, missing approvals, and harness exit become explicit session events rather than silent state changes.

---

**Immutable source references:** [Windows design baseline at 7335923d](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/README.md); [Service contract at 7335923d](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/CONTRACT.md).
