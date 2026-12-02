## Observable by a package: documents

| # | mechanism | GNU | romacs | why |
|---|---|---|---|---|
| LISP-DOCUMENTS | Visiting a PDF (`find-file-noselect`, `find-file-viewer-functions`, `documents-mode`), and `docview:` links to one | `find-file-noselect` reads the file into a buffer, asking first if it is large; `doc-view-mode` converts every page to an image through external programs. | A file a `find-file-viewer-functions` function takes is visited without being read: a PDF's buffer is in `documents-mode`, shows one page, made by Poppler in a process of its own, and is never written to its file. A file visited literally, and every format `documents-backends` does not name, goes to GNU's code and doc-view. `docview:` and `pdfview:` links open in it. | A 2 GB book opens at once, and a book that crashes its library does not take the session. Tests: `test/romacs/lisp/documents-tests.el`. | <!-- symbols: find-file-noselect, doc-view-mode, find-file-viewer-functions -->
