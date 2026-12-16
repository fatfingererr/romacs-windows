# Service Contract

A Romacs service is optional, bounded, supervised, and independently packaged. Lisp remains the glue that composes its results.

1. **Discovery:** a command discovers a live endpoint or configured program at runtime.
2. **Framing:** versioned `romacs-record` or bounded NDJSON exchanges data; incompatible protocol ranges are refused by name.
3. **Errors:** a failure carries request identity, an error symbol, and a message rather than an unexplained disconnect.
4. **Supervision:** user-managed, editor-child, keeper-owned, and one-shot stdio lifetimes are explicit.
5. **Sequential effects:** Lisp applies buffer, display, and option changes on their owner.
6. **Packaging:** the core build and boot do not require the service's foreign runtime.

```mermaid
flowchart LR
    Discover[Discover endpoint] --> Hello[Negotiate protocol and limits]
    Hello --> Request[Request with ID]
    Request --> Reply[Reply or structured error]
    Reply --> Owner[Owner applies effects]
```

A service that is absent produces an actionable error at the command boundary, not a load-time failure or a degraded editor core.

---

**Immutable source references:** [Service contract at 7335923d](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/CONTRACT.md).
