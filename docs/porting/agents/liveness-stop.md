# Liveness and Stop Channel

Liveness is established from the actual lock-holder identity, and termination uses an independent control path rather than a possibly blocked session.

```mermaid
flowchart TD
    Lock[Lock record] --> Check{Owner process and identity valid?}
    Check -->|No| Stale[Stale-lock recovery]
    Check -->|Yes| Live[Live persistent host]
    Live --> Stop[Independent stop connection]
    Stop --> Verify[Confirm process and epoch]
    Verify --> Terminate[Terminate and clean ownership]
```

**Liveness rule.** Lock-file existence alone is not proof of life. Process reuse requires an identity check, not a signal to whichever process owns a reused number.

**Stop rule.** The stop path remains usable when the primary session is congested. Completion confirms the intended host and epoch ended rather than reporting success prematurely.

---

**Immutable source references:** [Service contract at 7335923d](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/CONTRACT.md).
