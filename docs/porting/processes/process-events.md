# Process Events

Native bytes and lifecycle transitions become the channel, filter, sentinel, and wait events that Lisp already understands.

| Native event | Romacs event |
| --- | --- |
| stdout or stderr bytes | Channel input and process filter |
| EOF | Stream closure and remaining-input handling |
| Child exit | Exit status and sentinel |
| Cancellation or quit | Native termination or cancellation path |
| Invalid source generation | Stale-event rejection |

**Ordering rule.** Output, EOF, exit status, and sentinel delivery have a defined relationship. A child exit does not justify discarding unread buffered output.

**Ownership rule.** Events notify the VM; they do not mutate buffers independently. The process filter or command applies visible effects sequentially.

---

**Immutable source references:** [Windows design baseline at 7335923d](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/README.md).
