# Execution and Integration

Execution and integration components implement native parsing, foreign calls, records, services, agents, mail, and remote protocols.

| Area | Location |
| --- | --- |
| Tree-sitter | `crates/romacs-vm/src/treesit/`, `crates/romacs-grammars` |
| Direct C FFI | `crates/romacs-vm/src/foreign/`, `lisp/romacs-foreign.el` |
| Interprocess records | `crates/romacs-record` |
| Keeper | `crates/romacs-keeper` |
| Browser helper and protocol | `crates/romacs-browser`, `crates/romacs-browser-proto` |
| Agents and MCP | `crates/romacs-mcp`, `lisp/agents/` |
| Mail | `crates/romacs-mail`, `lisp/mail/` |
| Remote protocol and UI | `crates/romacs-remote-proto`, `crates/romacs-remote`, `lisp/remote/` |
| Generic service registry | `lisp/session/romacs-service*.el` |

**Integration rule.** Protocol crates and process boundaries are part of the architecture, not auxiliary packaging code. Their ownership, framing, and epoch rules belong in the same review as the feature.

---

**Immutable source references:** [Romacs architecture at d82d94c3](https://github.com/romacs-org/romacs/blob/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac/ARCHITECTURE.md); [Service contract at 7335923d](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/CONTRACT.md).
