# lisp/lean
Lean 4 out of the box: `lean-mode` for people, served by Lean's own language
server through Eglot, and Lean's own MCP server for agent sessions started in
a Lean project.

## Boundary
- `lisp/lean/lean-toolchain.el` owns where a project is and which toolchain
  serves it; `lisp/lean/lean-mode.el` the mode and its server;
  `lisp/lean/lean-goal.el` the goal window; `lisp/lean/lean-input.el` the
  input method, over `etc/lean/abbreviations.json` (an outside import,
  `etc/lean/README.md`).
- Agents get Lean through `romacs-agent-directory-functions` only: nothing
  Lean-specific lives in `lisp/agents/`.

## Contracts
- elan is asked with `dump-state --no-net` and programs are run by their
  toolchain's absolute path: the elan proxy downloads a missing pin, which a
  server handshake or a session launch must never wait on.
- An agent's Lean tools are the pinned toolchain's `lean-beam-mcp`, attached
  as is. A toolchain without it gives the session a note naming the pin and
  `lake build` instead; never a beam from another toolchain (each bundles
  its own Lean).
- No toolchain is one message a session, naming elan.

## Tests
- `python3 tools/test-ert --file test/romacs/lisp/lean-mode-tests.el`; with
  `--selector t` and an installed toolchain it also drives a real server.
- The agents' side: `python3 tools/test-ert --file test/romacs/lisp/romacs-agent-mcp-servers-tests.el`.

## Decisions
- Our own mode on Eglot, not upstream's lean4-mode, which needs lsp-mode: one
  LSP client. `lean4-mode` and `lean4-mode-hook` are aliases, nothing more.
- Agents wrap Lean's MCP server rather than repeat it: no `romacs_lean_*`
  tools. It reads the disk, so agents edit files with their own tools and
  Lean buffers revert. Its language server is a second one beside Eglot's on
  the same file; the oleans are mapped and shared, so it costs its own heap
  (about 300 MiB over 1.7 GiB on a file that imports Lean).
- Colours past the keywords are the server's semantic tokens.
