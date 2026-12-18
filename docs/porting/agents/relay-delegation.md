# MCP Relay and Delegation

MCP relay and delegation compose local connections with explicit worktree, session, and epoch ownership.

<ArchifyDiagram name="porting-agents-relay-delegation" />

**Reconnect rule.** A new relay connection negotiates a new epoch and invalidates old handles. Automatic reconnect does not imply automatic state continuity.

**Delegation rule.** Worktree and harness ownership remain explicit, and a delegated result is applied only if its identity still matches the requesting session.

---

<small>See more: [Service contract](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/CONTRACT.md) `7335923d`</small>
