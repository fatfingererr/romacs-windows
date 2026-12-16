# Agents and Local Services

The T-AGENT rounds extend the existing Romacs agent host and service contracts to native Windows. They build on the T-PROC registry and preserve chat, journal, approval, replay, delegation, and lifecycle semantics.

The three rounds have different maturity levels. In particular, T-AGENT-3 remains a **review candidate**, not an accepted or released feature.

## T-AGENT-1: editor-child agent host

**Goal**

Run the existing agent host on Windows while retaining the established editor and agent interaction model.

**Compatibility design**

- Run the agent host as an editor-owned child over standard input and output.
- Reuse the existing chat, journal, approval, and replay paths.
- Tie child lifetime to the editor and use the shared native process runtime.
- Preserve bounded records and structured errors across the standard-I/O boundary.

**Rejected shortcuts**

- A second Windows-only agent protocol.
- Moving agent policy into a shell wrapper.
- Claiming persistent sessions when the editor child has actually exited.
- Bypassing approval or journal behavior to simplify integration.

**Validation focus**

- Session startup and editor-child lifetime.
- Chat and structured event flow.
- Journal and replay behavior.
- Approval requests, errors, and child shutdown.

**Scope**

This round establishes editor-child sessions. It does not by itself establish independent agent persistence, keeper ownership, relay, or delegation.

## T-AGENT-2: local connections and integration

**Goal**

Connect route files, MCP relay, and delegation through the same native asynchronous runtime without weakening endpoint privacy.

**Compatibility design**

- Use WinSock `AF_UNIX` for the local stream transport.
- Integrate those sockets with the existing IOCP-backed registry rather than adding another event loop.
- Preserve private route files, bounded protocol records, reconnect, and epoch behavior.
- Run MCP relay and delegation over the established local-service contracts.
- Remove avoidable tool dependencies: checkpoint behavior must not depend on `sh`, and journal queries must not depend on `grep`.

**Rejected shortcuts**

- An unauthenticated local TCP listener.
- Named pipes as an unexamined drop-in replacement for the socket contract.
- A second socket polling loop or agent-specific process backend.
- Shell scripts that make the core agent runtime depend on POSIX tools.

**Validation focus**

- Same-user endpoint discovery and access control.
- Socket registration, completion, disconnect, and cleanup.
- Route-file handling and reconnection.
- MCP relay and delegation flows.
- Checkpoint and journal-query behavior without POSIX tool assumptions.

**Scope and status**

T-AGENT-2 is a documented integration round, not a release claim. The features must still be read together with current source and review state; the presence of a transport or route-file implementation does not imply persistent-agent acceptance.

## T-AGENT-3: persistent agents

**Goal**

Allow an agent to outlive an editor session and support safe reattachment, replay, and explicit termination.

**Proposed compatibility design**

- Run a persistent agent without a visible console window.
- Determine liveness from the actual lock-holder process rather than treating lock-file existence as proof of life.
- Use an independent stop connection so termination does not depend on the primary session remaining responsive.
- Store runtime endpoints below `%LOCALAPPDATA%\romacs\agents` to keep socket paths within the 107-byte endpoint limit.
- Preserve replay and reattachment across editor restarts, including explicit epoch and stale-handle handling.
- Keep ownership, lock cleanup, reconnect, and termination behavior in the established agent lifecycle.

**Rejected shortcuts**

- Treating a stale lock file as a live agent.
- Killing whichever process happens to use a reused identifier without an ownership check.
- Stopping an agent only through its possibly blocked main connection.
- Long user-specific socket paths that fail intermittently at the endpoint-length boundary.
- Declaring reattachment successful without replay and state reconciliation.

**Evidence collected in the research round**

The research package includes lifecycle, replay, security, runtime-path, and established-platform regression material, together with review dispositions. It specifically exercises the distinction between persistent-agent behavior and the simpler editor-child model.

**Outstanding review and limits**

- **Independent review Round 2 remains Pending.**
- T-AGENT-3 is therefore a **review candidate** and must not be described as accepted, released, or generally supported.
- The research evidence does not supersede the required review disposition.
- Release availability must be determined from the current source and actual published artifacts, not from this design record alone.

## Cross-round invariants

Across all three rounds, the Windows design must retain:

- one native process and completion registry;
- explicit editor-owned or persistent ownership;
- private same-user endpoints and bounded protocols;
- structured failures rather than false success;
- journal, approval, replay, and delegation semantics;
- cleanup, reconnect, epoch, and stale-result handling;
- no WSL, MSYS2, Cygwin, TCP-listener, or named-pipe compatibility shortcut.

Return to [Porting Overview](/porting/) for the status legend and the earlier foundation, runtime, and GUI rounds.
