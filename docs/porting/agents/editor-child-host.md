# Editor-child Agent Host

The editor-child shape runs `romacs-agent-host` as a child of the editor and exchanges bounded records over standard input and output.

```mermaid
flowchart LR
    Lisp[Agent Lisp UI] --> Editor[Editor process]
    Editor -->|stdin and stdout| Host[romacs-agent-host]
    Host --> Harness[Agent harness]
    Host --> Journal[Chat and journal records]
    Editor --> Ownership[Editor-child lifetime]
    Ownership --> Host
```

**Preserved behavior.** Chat, approvals, interrupt, stop, resume, fork, journal, replay, and the agent board use the established host protocol.

**Ownership.** The session lifetime follows the editor. Closing the editor does not magically turn this shape into a persistent service.

**Protocol.** Structured records and errors cross stdio; shell wrappers do not redefine agent policy.

---

**Immutable source references:** [Windows design baseline at 7335923d](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/README.md); [Service contract at 7335923d](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/CONTRACT.md).
