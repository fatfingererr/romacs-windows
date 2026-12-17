# Process Failure and Recovery

Process correctness includes the paths where execution does not produce ordinary output.

| Case | Required evidence |
| --- | --- |
| Normal output | Bytes arrive through the correct channels |
| Split or large output | Framing and backpressure remain correct |
| EOF and exit | Buffered output, status, and sentinel complete in order |
| Failure to launch | Actionable error and full cleanup |
| Nonzero exit | Status preserved without false success |
| Cancellation | Wait ends and native ownership is resolved |
| Parent shutdown | Child and handle behavior follows declared ownership |
| Stale completion | Old generation cannot resume a new wait |

**Regression scope.** Native process changes also exercise the shared behavior on the reference platform, because the same Lisp contracts sit above both native mechanisms.

---

<small>See more: [Windows design baseline](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/README.md) `7335923d` · [Upstream architecture](https://github.com/romacs-org/romacs/blob/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac/ARCHITECTURE.md) `d82d94c3`</small>
