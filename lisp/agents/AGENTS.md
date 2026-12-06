# lisp/agents

An interface to agent harnesses (Claude Code, Codex, agy): their sessions,
drivers, the MCP bridge, and the chat/board UI.

## Boundary

- Session DAG (strictly acyclic, zero upward refs; no harness-specific options):
  `lisp/agents/romacs-agent-core.el` -> `lisp/agents/romacs-agent-drivers.el`
  -> `lisp/agents/romacs-agent-providers.el` -> `lisp/agents/romacs-agent-transport.el`
  -> `lisp/agents/romacs-agent-journal.el` -> `lisp/agents/romacs-agent.el`.
- Focused submodules: `lisp/agents/romacs-agent-driver.el` (JSON-RPC/mode/image),
  `lisp/agents/romacs-agent-pools.el` (pools/usage/auth), `lisp/agents/romacs-agent-queue.el`
  (queue/draft), `lisp/agents/romacs-agent-kept.el` (snapshots), `lisp/agents/romacs-agent-fold.el`
  (folding), `lisp/agents/romacs-agent-wake.el` (wakes/asks), `lisp/agents/romacs-agent-reap.el`
  (reaping), `lisp/agents/romacs-agent-delegate.el` (delegation), `lisp/agents/romacs-agent-task-read.el`
  (history), `lisp/agents/romacs-agent-tools.el` (MCP/tools); chat log DAG:
  `lisp/agents/romacs-agent-log-core.el` -> `lisp/agents/romacs-agent-log-blocks.el`
  -> `lisp/agents/romacs-agent-log-render.el` -> `lisp/agents/romacs-agent-log-source.el`
  -> `lisp/agents/romacs-agent-log-draft.el` -> `lisp/agents/romacs-agent-log.el`.
- Each harness lives in one driver file (`lisp/agents/romacs-agent-claude.el`,
  `lisp/agents/romacs-agent-codex.el`, `lisp/agents/romacs-agent-agy.el`)
  that owns its own `defcustom` options and calls `romacs-agent-define-harness`.

## Contracts

- Drivers decode records purely via `:decode` and `:decode-context`
  (`romacs-agent--decode-driver-record`); `:input-events` is retired.
- Workers discover registered driver features dynamically via
  `romacs-agent--driver-features`; adding a new harness requires only its
  driver file, a glyph in `lisp/agents/romacs-agent-glyphs.el`, and a
  `require` at the end of `lisp/agents/romacs-agent.el`.
- All hooks in `lisp/agents/` run through `romacs-agent--run-hook` so draft
  admission defers observers (`romacs-agent-submit-admission-tests.el`).
- Chat reasoning (`lisp/agents/romacs-agent-log-blocks.el`) keeps full text in
  the buffer and folds via `buffer-invisibility-spec` (`summary`, `full`, `hide`).
- Floating chat drafts live in `lisp/agents/romacs-agent-composer.el`; read via
  `romacs-agent-log--draft-raw` and mutate via `romacs-agent-log--edit-draft`.

## Tests

- Focused ERT: `make check-romacs-agent` (or `tools/test-ert --module romacs-agent`).
- Golden transcript properties: `test/romacs/lisp/romacs-agent-log-golden-tests.el`.

## Traps

- `romacs-agent-chat-mode` is an obsolete major-mode alias for
  `romacs-agent-log-mode` used by desktop restore; never reuse that name
  for a command (permission mode switching is `romacs-agent-chat-permission-mode`).
- `romacs-agent--restart` commits `pending-selection`; non-selection
  restarts (such as mode switches) must use `romacs-agent--relaunch`.

## Decisions

- The harness is the source of truth: Romacs rides on its work.  A
  session's history is the harness's own log (Claude's and Codex's `.jsonl`,
  agy's conversation database), read through its driver; no second copy.
- Nothing writes the old SQLite store; old chats are read from it, read
  only.  Romacs keeps only what is its own (who answered, messages between
  sessions, the queue, titles) and what speeds a view up.
