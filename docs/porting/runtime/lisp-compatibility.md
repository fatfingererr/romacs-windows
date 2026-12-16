# Core Lisp Compatibility

The pinned Windows README records a precise core-Lisp comparison rather than a general claim of universal compatibility.

| Evidence at commit `7335923d` | Recorded result |
| --- | ---: |
| Core Lisp cases agreeing with the Linux reference | 2,532 |
| Total compared cases | 2,536 |
| Explicit datum-conversion differences | 4 |

```mermaid
pie showData
    title Recorded core Lisp comparison
    "Agreeing cases" : 2532
    "Explicit datum-conversion differences" : 4
```

**Interpretation.** The four differences are not counted as passes and are not hidden inside an unnamed exclusion. The result concerns the recorded core suite, not every package, GUI workflow, service, image facility, or foreign-call path.

**Static evidence rule.** Any comparison against another source tree must carry its own commit and test record rather than inheriting this table.

---

**Immutable source references:** [Windows design baseline at 7335923d](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/README.md).
