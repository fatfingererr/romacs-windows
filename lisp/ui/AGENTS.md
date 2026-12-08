# lisp/ui

Romacs's native UI layer: pane chrome, child-frame layers, floating popups,
themes and face roles, live key hints, lists, foldable sections, and icons.
Full UI language and `7+1` surface contract: `doc/ui.org`.

## Boundary

- Chrome & themes: `lisp/ui/romacs-faces.el`, `lisp/ui/romacs-chrome.el`,
  `lisp/ui/romacs-theme.el`, `lisp/ui/romacs-theme-roles.el`, `lisp/ui/romacs-mode-line.el`.
- Layers & popups: `lisp/ui/romacs-layer.el` (child-frame placement, glass,
  toasts, workspace window), `lisp/ui/romacs-floater.el` (kinds, focus, the
  hide seam, key-taking), `lisp/ui/romacs-popup.el` (menus, hints, prefix
  cards, drawers), and `lisp/ui/romacs-input.el` (floating inputs).
- Buffer UI primitives: `lisp/ui/romacs-key-hint.el`, `lisp/ui/romacs-list.el`,
  `lisp/ui/romacs-sections.el`, `lisp/ui/romacs-grid.el`, `lisp/ui/romacs-truncate.el`,
  `lisp/ui/romacs-working.el`, `lisp/ui/romacs-search-floater.el`.
- Reusable UI mechanisms only; never imports domain packages (`lisp/agents/`,
  `lisp/packages/gnosis/`, `lisp/mail/`, `lisp/browser/`).

## Contracts

- Workspace buffers stay pure read-only views; transient prompts, menus, and
  inputs live in child-frame layers and never split or resize root windows.
- `7+1` floating surfaces (`doc/ui.org`): 7 non-focusing menu kinds and 1
  focusable `input` (`romacs-input`), all tagged `romacs-popup-kind`, share
  `romacs-floater-hide-frame`, logical focus and `romacs-layer-workspace-window`.
- Theme face roles only (zero raw hex); derived faces update on
  `romacs-chrome-faces-functions` and floor contrast against their own realized
  background (`romacs-color-legible`, `romacs-theme-roles-floors`).
- Footers/headers resolve live bindings via `lisp/ui/romacs-key-hint.el`, never
  hardcoded key strings.
- Clean fallback: `romacs-layer-glass` nil uses a 1px child frame (or
  `read-string` for single-line `romacs-input`); `--batch` skips frames.

## Tests

- Focused ERT: `make check-romacs-input`, `make check-romacs-popup`,
  `make check-romacs-key-hint`, `make check-romacs-list`, `make check-romacs-sections`.
- Lint: `tools/romacs-lint` on every touched file.

## Traps

- `lisp/ui/romacs-popup.el` exceeds 800 lines and must not grow, and
  `lisp/ui/romacs-layer.el` is at the limit; new floater mechanism goes in
  `lisp/ui/romacs-floater.el`.
- Window-anchored layers derive their parent frame, metrics, and clamp rect
  from the anchor window's root frame, decide focus by `romacs-floater-focused-frame`
  (never `(selected-frame)`), and hide their frame regardless of selection.
- Fringeless layer windows reserve one trailing column for continuation glyphs
  (`romacs-layer-display-table`); skip no-op resizes and text scans when sizes
  are supplied.
- Keep window-tracking hooks installed while any live session needs tracking
  (visible input, visible pill, or pending pill), removing them only when none remain.

## Decisions

- One shared floating input (`romacs-input`, in `doc/ui.org`) replaces
  per-package child-frame boilerplate (`lisp/agents/romacs-agent-composer.el`)
  and minibuffer-position overrides.
