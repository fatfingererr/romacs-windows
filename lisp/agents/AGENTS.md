# lisp/agents

An interface to agent harnesses (Claude Code, Codex, agy): their sessions,
drivers, the MCP bridge, and the chat/board UI.

## Boundary

- `lisp/agents/romacs-agent.el` owns session structs, the session registry
  and lookups, lifecycle, record application, and the driver registry; it
  holds no harness-specific options.
- Focused submodules own separate domains: `lisp/agents/romacs-agent-driver.el`
  (pure JSON-RPC, mode, and image helpers), `lisp/agents/romacs-agent-pools.el`
  (account pools, usage polling, sign-in refusals), `lisp/agents/romacs-agent-queue.el`
  (queue admission, dispatch, draft submission, and queue editing), `lisp/agents/romacs-agent-kept.el`
  (state snapshots and restore), `lisp/agents/romacs-agent-fold.el`
  (background journal folding and lazy loading), and
  `lisp/agents/romacs-agent-task-read.el` (a task's progress and history for MCP).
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
- All hooks in `lisp/agents/` run through `romacs-agent--run-hook` so
  draft admission can defer observers; `romacs-agent-submit-admission-tests.el`
  enforces this.
- Chat reasoning in `lisp/agents/romacs-agent-log.el` keeps full text in
  the buffer and folds via `buffer-invisibility-spec` (`summary`, `full`,
  `hide`), so streaming stays O(1) per chunk and copy keeps full text.
- Floating chat drafts live in a companion buffer (`lisp/agents/romacs-agent-composer.el`);
  read drafts through `romacs-agent-log--draft-raw` and mutate them through
  `romacs-agent-log--edit-draft`, never as `--input`..`point-max` in the chat.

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
