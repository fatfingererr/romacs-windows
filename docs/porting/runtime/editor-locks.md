# Conservative Editor Locks

Editor locks coordinate competing writers independently of operating-system sharing modes.

```mermaid
stateDiagram-v2
    [*] --> Unlocked
    Unlocked --> Owned: Acquire lock
    Owned --> Released: Successful save or close
    Owned --> Contested: Another owner holds lock
    Unlocked --> Stale: Lock-holder identity is invalid
    Stale --> Unlocked: Defined stale-lock recovery
    Contested --> Released: Explicit user or owner resolution
```

**Creation and acquisition are distinct.** The editor verifies ownership and identity instead of treating lock-file existence as a simple Boolean.

**Contention rule.** A competing valid lock is not bypassed merely to complete a save. The user receives the conflict and available resolution.

**Stale-lock rule.** Recovery requires proof that the recorded owner no longer has a valid claim. Cleanup preserves auditability and avoids deleting another writer's state.

---

**Immutable source references:** [Windows design baseline at 7335923d](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/README.md).
