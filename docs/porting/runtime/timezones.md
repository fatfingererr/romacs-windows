# Time-zone Semantics

Correct time-zone behavior distinguishes historical rules from future Windows rule data. A current UTC offset cannot represent both.

| Input | Rule source | Purpose |
| --- | --- | --- |
| Historical timestamp | ICU historical transitions | Preserve past local-time behavior |
| Future timestamp | Windows future-oriented rule data | Apply the platform's future transitions |
| Zone identifier | Canonical zone mapping | Avoid display-name ambiguity |

```mermaid
flowchart LR
    Timestamp[Timestamp and zone] --> Era{Historical or future rule?}
    Era -->|Historical| ICU[ICU rule history]
    Era -->|Future| Windows[Windows future rules]
    ICU --> Result[Local-time result]
    Windows --> Result
```

**Compatibility rule.** Converting a zone to its present offset discards transition semantics. Tests therefore include dates across transitions rather than only the present offset.

---

**Immutable source references:** [Windows design baseline at 7335923d](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/README.md).
