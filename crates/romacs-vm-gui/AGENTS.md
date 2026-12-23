# crates/romacs-vm-gui
The GUI host: the native window's keys and display, and the command loop's
host side.

## Contracts
- A host key reaches Lisp as `crates/romacs-vm-gui/src/native.rs` makes it,
  as GNU's X and pgtk frames do, except Ctrl+m, Ctrl+i and Ctrl+[: the
  symbols `C-m`, `C-i` and `C-[`, which `function-key-map` makes RET, TAB
  and ESC where unbound (`ledger/divergences/VM2-GUI-KEYS.md`).

## Tests
- `crates/romacs-vm-gui/tests/lisp_tree_compile_failures.txt` holds stable
  compiler diagnostics on trunk. The tree check reports recovered files
  and fails new or changed errors. The recorder runs the same test with
  ROMACS_RECORD_LISP_COMPILE_FAILURES=1 on beta or under ROMACS_TRUNK_JOB=1.
- The GUI world derives its missing GNU functions and variables at check
  time. Each gap has a reason in a file named for the symbol in
  `ledger/defun-gaps` or `ledger/defvar-gaps`, with `%` and each character
  Windows forbids in a file name written `%XX` (`lcms-jab-%3Ejch` for
  `lcms-jab->jch`). Remove the file when the symbol becomes available.
- A missing DEFUN's fragment lists, after its reason, each place under
  `lisp/` that calls it unguarded (`called: FILE FUNCTION`); such a call
  signals `void-function` when it runs. `tools/lib/gap_callers.py` (run by
  `tools/check-derived`) fails on an unlisted call and on a listed one that
  is gone; `python3 -B tools/lib/gap_callers.py report` prints them all.

## Traps
- A key a test types is the event `native::translate` makes of a host key,
  not one written by hand: Return is `return`, Tab `tab`, Ctrl+m `C-m`, so
  `Character(13)` or `Character(9)` is no key a user can press.
- A keymap with a default (`[t]`) binding takes `C-m`, `C-i`, `C-[`, `tab`
  and `return` before `function-key-map` makes them RET, TAB or ESC.
- Windows: a terminal's conversation is one ordered stream. Once its
  helper's pacer is full (`crates/romacs-vm-gui/src/terminal/helper_windows.rs`),
  acknowledgments, resizes and `CLOSE` behind the next input wait as long
  as the console takes nothing; the editor's close ends the helper two
  seconds on.
