## Observable by a package

| # | mechanism | GNU | romacs | why |
|---|---|---|---|---|
| LISP-LEGACY-UI | Legacy bundled input/display utilities: `lisp/strokes.el`, `lisp/talk.el`, and `lisp/vcursor.el` | Ships `strokes-mode` (mouse gesture recognition), `talk-connect` (multi-X-display shared-buffer talk), and `vcursor-mode` (virtual cursor) | `lisp/strokes.el`, `lisp/talk.el` and `lisp/vcursor.el` are deleted | **User-observable:** `M-x strokes-mode`, `M-x talk-connect`, `M-x vcursor-toggle-copy` and related commands are not bundled. **Package-observable:** `(require 'strokes)`, `(require 'talk)` and `(require 'vcursor)` signal `file-missing`. None had any caller in Romacs or bundled packages | <!-- symbols: strokes, strokes-mode, talk, talk-connect, vcursor, vcursor-toggle-copy -->
