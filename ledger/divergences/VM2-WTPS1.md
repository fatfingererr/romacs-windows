## Observable by a package

| # | mechanism | GNU | romacs | why |
|---|---|---|---|---|
| VM2-WTPS1 | `window-text-pixel-size`, `buffer-text-pixel-size`, `pos-visible-in-window-p`, `posn-at-point` and `posn-at-x-y` | GNU `window_text_pixel_size` (`src/xdisp.c:11742`), `pos_visible_p` and `make_lispy_position` run the display iterator (`move_it_to`, `src/xdisp.c:10928`) over the window's buffer: on batch's initial terminal frame in columns and lines (`src/term.c` `produce_glyphs`), on a GUI frame with its fonts and images | Each answers what paint draws: the VM asks the attached `LayoutHost` (`romacs-layout` `LayoutEngine::ask`) to lay out the rows the question touches, with the same snapshot and elements a paint publishes (`Leaf::shown_elements`, `crates/romacs-vm/src/prim/leaf/display_hosted.rs`), and reads its answer: the cursor's rectangle at a position, the widest row, and the byte at a goal x (`crates/romacs-vm/src/prim/leaf/text_pixel_size.rs`). `romacs --batch` attaches a host of one character cell per column (`crates/romacs-vm-gui/src/batch.rs`). Without a host (`Vm::new`), `window-text-pixel-size` counts the text's lines and characters in frame cells, and `posn-at-point` and `pos-visible-in-window-p` answer nil. X-LIMIT is the text width with GNU's last visible x (a column for the continuation glyph without a right fringe), and without it the width is at most that x; TO's row counts once it shows a glyph before TO. VM2 draws no tab line, so MODE-LINES adds only the header and mode lines (VM2-WIN3). A position past a truncated row's right edge is not visible | **Package-observable**: answers are paint's rows, so the exotic cases below differ from GNU's iterator. `crates/romacs-vm/tests/window_text_pixel_size.rs` and `crates/romacs-vm/tests/point_visibility.rs` compare with pinned GNU; `crates/romacs-vm-gui/src/measure.rs` compares with what the host paints | <!-- symbols: window-text-pixel-size, buffer-text-pixel-size, pos-visible-in-window-p, posn-at-point, posn-at-x-y -->

### Accepted divergences

One line each; no code handles them (motion design, owner 2026-12-03).

- FROM as (POS . VERTICAL-OFFSET): the offset moves nothing; the three-element answer still names POS.
- FROM inside a row measures from that row's start; TO inside a word under `word-wrap` measures the row as painted.
- `display` strings, overlay strings, invisibility specs and ellipses inside a measured range measure as painted.
- `:align-to`, `:relative-width` and wide `(space ...)` stretches measure as painted.
- `line-prefix` and `wrap-prefix` are not drawn, so they are not measured.
- Batch cells: control characters, TABs and wide characters at a row's edge; the column a `split-window` border takes; horizontal scrolling.
- Y-LIMIT with IGNORE-LINE-AT-END: Y-LIMIT alone limits the height.
- A truncated line measured to its newline counts its own row only (GNU counts the next row too).
- A continued line is as wide as its widest painted row (GNU: the last visible x, under `word-wrap` too).
- A truncated line is as wide as GNU's last visible x whatever the truncation glyph's width.
- `posn-at-point` and `posn-at-x-y` carry `display` image/surface specs and single-row unescaped `display` strings (`(STRING . POS)`), not overlay `before-string`/`after-string` objects or wrapped/multi-line/escaped display strings; `posn-object-x-y` inside a display string counts from the string's first glyph rather than the clicked glyph.
- A posn's object inside a compound, vector, `when` or margin display spec is nil.
- `posn-at-point`'s width and height are the painted cursor's (GNU: the glyph's, so a stretch's whole width or a short glyph on a tall row differ).
- `posn-at-point`'s COL counts characters from the row's start (GNU counts glyphs, so horizontal scrolling and line numbers differ).
- Batch `posn-at-x-y` with no layout answers the window's start.
