# Agents and Local Services

Agent design composes process ownership, bounded protocols, private endpoints, journals, approvals, replay, and service epochs. Each page isolates one part of that contract.

```mermaid
flowchart TD
    Child[Editor-child stdio host] --> Session[Session and journal contract]
    Registry[Shared completion registry] --> Transport[Private local transport]
    Transport --> Relay[MCP relay and delegation]
    Session --> Persistent[Persistent host contract]
    Persistent --> Liveness[Liveness and stop channel]
    Persistent --> Replay[Replay and reattachment]
    Transport --> Security[Lifecycle and security]
```

**Reading path.**

1. [Editor-child Agent Host](/porting/agents/editor-child-host)
2. [Session Contract](/porting/agents/session-contract)
3. [Local Service Integration](/porting/agents/local-services)
4. [Private Local Transport](/porting/agents/local-transport)
5. [Relay and Delegation](/porting/agents/relay-delegation)
6. [Tool Independence](/porting/agents/tool-independence)
7. [Persistent Agent Contract](/porting/agents/persistent-contract)
8. [Liveness and Stop Channel](/porting/agents/liveness-stop)
9. [Endpoint Layout](/porting/agents/endpoint-layout)
10. [Replay and Reattachment](/porting/agents/replay-reattachment)
11. [Agent Lifecycle and Security](/porting/agents/lifecycle-security)

---

**Immutable source references:** [Windows design baseline at 7335923d](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/README.md); [Service contract at 7335923d](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/CONTRACT.md).
