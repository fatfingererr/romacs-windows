## Observable by a package

| # | mechanism | GNU | romacs | why |
|---|---|---|---|---|
| LISP-TABULATED-LIST | What a `tabulated-list-mode` list is | `tabulated-list-mode` derives from `special-mode`; `tabulated-list-print-entry` gives each entry's line the properties `tabulated-list-id` and `tabulated-list-entry` (`lisp/emacs-lisp/tabulated-list.el`). | `tabulated-list-mode` derives from `romacs-list-mode` (`lisp/ui/romacs-list.el`, loaded by `lisp/loadup.el` just before it). `tabulated-list-print-entry` also gives the line `romacs-list-row` `(:id ID :kind entry)`, so each entry is a row of the list (`romacs-list-row`, `-shown-rows`, `-next`, `-goto`); a mark over a row's first columns leaves it a row. Every tabulated list highlights its row (`hl-line-mode` in face `romacs-list-row`, the theme's `hl-line` background), and `tabulated-list-print` moves the highlight to where it leaves point. UPDATE, REMEMBER-POS, groups and the fake header are GNU's; a whole print by the default printer is native (`romacs-insert-rows`), and printing, the header, sorting and filtering differ as the section below says. A line printed other than through `tabulated-list-print-entry` (a printer of a list's own that does not call it) is not a row. A banner (`romacs-list-banner`) is not drawn on a tabulated list: its packages read its lines from `point-min` as entries. `test/romacs/lisp/romacs-list-tabulated-tests.el` | **Package-observable:** `derived-mode-p 'romacs-list-mode` holds for every tabulated list; `hl-line-mode` is on in it, with its overlay; entries' lines carry one more text property. Buffer text, ids, entries, tags, point and UPDATE are GNU's; GNU's tabulated-list, package, buff-menu, dired, shell, keymap and simple tests and the bundled gnosis and jabber suites give the same outcomes (gnosis's dashboard snapshot leaves out hl-line's overlay, which follows point after each command). One list mechanism: tabulated lists are Romacs lists, with the list's row highlight and row API. | <!-- symbols: tabulated-list-mode, tabulated-list-print, tabulated-list-print-entry, tabulated-list-print-col, tabulated-list-init-header, tabulated-list-widen-current-column, tabulated-list-filter, tabulated-list-format, romacs-list-mode, romacs-list-row, romacs-list-row-inactive, hl-line-mode -->

## LISP-TABULATED-LIST — native printing, faces, sorting and filtering

**Printing.** `tabulated-list-print` prints its entries natively
(`romacs-insert-rows`, through `romacs-list-insert-rows`) when the printer
is `tabulated-list-print-entry`, it is no UPDATE, and no column has a
negative `:pad-right`; `tabulated-list-print-entry` prints its one row the
same way.  A row native refuses (an image, strong right-to-left text, a
cell wider than a column before a right-aligned one, which borrows its
spare room) prints in Lisp, with its neighbours as `tabulated-list--near-rows`;
the following row is probed natively on its own, and bulk native printing
resumes as soon as a row succeeds.  Button
cells `(LABEL . PROPS)` print natively as `make-text-button` strings.
Lisp output (`tabulated-list--native` nil, `tabulated-list-print-col`)
is the native output, property for property
(`test/romacs/lisp/romacs-list-tabulated-tests.el`), so it differs from
GNU's in what follows.

- `help-echo` is the one function `tabulated-list--help-echo`, which
  answers GNU's `"NAME: LABEL"` from the cell's column and entry when
  asked, instead of a string made for every cell; it goes under a cell's
  own `help-echo`, run by run, where GNU checked only the cell's first
  character.  No GNU or Romacs test reads the string.  After
  `tabulated-list-set-col` without CHANGE-ENTRY-DATA it shows the entry's
  old label.
- A column's `:face` (new, in `tabulated-list-format`'s PROPS) goes under
  the face a cell's text has of its own.
- A cut cell drops the dots stacked before its ellipsis (`ab.…` shows
  as `ab…`): a last `.` or `…`, and a `?` or `!` after one, go into the
  tail the ellipsis shows.  A cell cut with no ellipsis is padded
  to its column.
- The spaces after a cell are all one `(space :align-to NEXT-X)`, where
  GNU's `:pad-right` spaces had none; a cell that ran over (borrowing)
  keeps GNU's plain ones.  A right-aligned cell's leading spaces align by
  `display` only after a column that ran over.

**Header.** Labels have `tabulated-list-header`, the sorted column's
`tabulated-list-header-sort` and its indicator a run of its own in
`tabulated-list-sort-indicator`; the hover is `tabulated-list-header-hover`
(GNU: `bold` and `header-line-highlight`).  A right-aligned sorted
column's indicator leads its label (`▼ PID`, GNU `PID ▼`), followed by a
space where the column has room for one and a space aligned to where the
label starts, so the label ends over its cells and an indicator glyph
drawn wider than its column cannot run into it or the next column's
label; where label and indicator do not fit the column, the label shows
alone, in the sorted face.

**Row at point.** `cursor-type` is nil and `hl-line-sticky-flag` is nil
in every list: the selected window highlights its row at point in
`hl-line-face` (`romacs-list-row`, inheriting `romacs-ui-row-active`, or
`romacs-list-row-marked-active` when a marked overlay carries
`romacs-list-marked`), and each other window showing the list highlights
its own row at point, in an overlay shown in that window alone, in
`romacs-list-row-inactive` (`window-selection-change-functions`,
`window-scroll-functions`).  Modes that disable `hl-line-mode` (such as
Mail lists that draw their own band) receive no inactive overlay.

**Sorting.** A column with SORT `t` sorts by its cells' text as `sort`
keys (`:key`, `:reverse`, in place, stable as GNU's predicate and its
flip); a predicate column sorts as GNU's.  `tabulated-list--get-sorter`
returns nil for an unsortable column even with a flipped
`tabulated-list-sort-key`, where GNU returned a closure calling nil.

**Filtering.** `/` (`tabulated-list-filter`) shows the entries whose
cells' text matches words read as they are typed (`romacs-match-rows`,
`romacs-list-read-filter`), shown as ` /WORDS` in `mode-line-process`;
`tabulated-list-entries` keeps them all.  A mode that binds `/` (package
menu, bookmark list) keeps its own.

**Widening.** `tabulated-list-widen-current-column` widens the column
whose `tabulated-list-column-name` is at point, GNU's count of widths
only where there is none.
