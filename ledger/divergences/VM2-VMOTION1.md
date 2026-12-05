## Observable by a package

| # | mechanism | GNU | romacs | why |
|---|---|---|---|---|
| VM2-VMOTION1 | `vertical-motion`, `line-pixel-height` and `display--line-is-continued-p` | GNU `Fvertical_motion` (`src/indent.c:2207`) runs the display iterator from the start of point's line (`move_it_by_lines`, `src/xdisp.c:11503`); in batch it runs `vmotion` (`compute_motion`), which moves by buffer lines only and ignores COLS and CUR-COL. `Fline_pixel_height` (`src/xdisp.c:1545`) measures the screen line at point, and `Fdisplay__line_is_continued_p` (`src/xdisp.c:12216`) runs the iterator along it to see whether it continues | Wherever a layout host is attached (a GUI session, and every `romacs --batch` session, which lays out one character cell per column: `crates/romacs-vm-gui/src/batch.rs`), `vertical-motion`, `line-pixel-height` and `display--line-is-continued-p` answer what paint draws, over paint's own layout of the lines they touch (`crates/romacs-vm/src/motion.rs`), with the window's buffer current: from the start of point's line (passing back over invisible newlines), or the window's start where that lies in it before point, reading only what the rows wanted need and doubling that until they are there; a long motion goes in steps of 1024 rows or more, polling for C-g between them. In a window that truncates its lines, where nothing shows, hides or replaces text, the line index answers. With COLS the motion goes on to the byte at that x on the row reached, over the same layout; a window showing another buffer shows the current one for the question. With no host (`Vm::new`), it moves by buffer lines | **Package-observable**: motion answers what paint draws; exotic display cases (display or overlay strings several rows tall, newlines a `display` property or display table replaces, `selective-display`, glyphless boxes, control characters' widths, a tall face on point's row under `auto-hscroll-mode` `current-line`) may differ from GNU, and batch moves over cell rows where GNU's batch vmotion moves over buffer lines (`tests/vertical_motion.rs` compares with pinned GNU over plain continued, truncated, narrowed, empty and non-ASCII lines, long lines and invisible text, and whether point's row continues) | <!-- symbols: vertical-motion, line-pixel-height, display--line-is-continued-p, next-line, previous-line, line-move-visual -->

### Accepted divergences

One line each; no code handles them (motion design, owner 2026-12-03).

- Display or overlay strings several rows tall: no sub-row carry across a 1024-row step.
- Newlines a `display` property or a display table replaces, and `selective-display`: only `invisible` hides a newline from motion.
- Batch cells: control characters, icons and glyphless characters take paint's cells; batch moves over cell rows where GNU's batch vmotion moves over buffer lines.
- Moving into the rows of an ellipsis (an `invisible` spec's or an overlay's, mid-line too) may land elsewhere than GNU.
- `auto-hscroll-mode` `current-line`, and horizontal scrolling with line numbers: the goal column may differ by a column.
- Point past a truncated row's edge with `auto-hscroll-mode` nil: the goal is the row's painted end.
- The cursor at the newline of a line exactly as wide as the window shows at the next row's start (GNU: in the right fringe).
- A row taller than the rest under `auto-hscroll-mode` `current-line`: `line-pixel-height` may read the unscrolled row.
- `display--line-is-continued-p` in a mini window does not see overlay strings.
