## Observable by a package

| # | mechanism | GNU | romacs | why |
|---|---|---|---|---|
| VM2-UNDO-GROUP1 | Where an older undo element lies when a `combine-change-calls` group after it is not undone (`undo-make-selective-list`, undo in region) | `simple.el` counts the `(apply DELTA (BEG . END) ...)` element as one change of DELTA at BEG, so an older element between two of the group's changes moves by the whole delta: undoing it refuses it or changes other text | `undo--add-deltas` (`lisp/simple.el`) counts each change the group recorded, the latest first, as had each been recorded alone; a group whose bounds were adjusted since still counts as one. `test/romacs/lisp/undo-group-region-tests.el` | **Package-observable**: undo in a region undoes an older change between a group's changes at its own place, where GNU refuses it or changes other text. | One notice for a command's changes must not corrupt an older undo. | <!-- symbols: undo-make-selective-list, undo--add-deltas -->
