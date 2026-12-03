;;; romacs-browser-eww.el --- EWW's entry points, opening the Romacs browser  -*- lexical-binding: t -*-

;; SPDX-License-Identifier: GPL-3.0-or-later
;; Maintainer: Thanos Apollo <public@thanosapollo.org>

;;; Commentary:

;; The Romacs browser replaces EWW (ledger/divergences/LISP-BROWSER-EWW.md).
;; Code and keys that call EWW's entry points open the browser instead:
;; `eww', `eww-open-file', `eww-browse', `eww-browse-url' and
;; `eww-search-words', and
;; GNU's `browse-web', once an alias of `eww'.
;; `eww-mode' and the rest of EWW are gone, and so is the `eww' feature.

;;; Code:

(require 'romacs-browser-mode)

(declare-function browse-url-file-url "browse-url" (file))

;;;###autoload
(defun eww (url &optional new-buffer _buffer)
  "Open URL in the Romacs browser: in this browser buffer's page, else
(or with NEW-BUFFER) in a new browser buffer.  URL may be a URL, a host
or words to search, as at the browser's prompt."
  (interactive (list (romacs-browser-read-url "Open: ") current-prefix-arg))
  (romacs-browser-open-url (romacs-browser-url-from-input url) new-buffer))
(make-obsolete 'eww 'romacs-browser "0.0.23")

;;;###autoload
(defun eww-open-file (file &optional new-buffer)
  "Open FILE in the Romacs browser, by its file:// URL: in this browser
buffer's page, else (or with NEW-BUFFER) in a new browser buffer."
  (interactive "fFile: \nP")
  (require 'browse-url)
  (romacs-browser-open-url (browse-url-file-url (expand-file-name file)) new-buffer))
(make-obsolete 'eww-open-file 'browse-url-of-file "0.0.23")

;;;###autoload
(defun eww-browse ()
  "Open the next command-line argument's URL in a new browser buffer:
`emacs -f eww-browse URL'.  Signals an error when no argument is left."
  (interactive)
  (if command-line-args-left
      (romacs-browser-open-url (romacs-browser-url-from-input (pop command-line-args-left)) t)
    (error "No URL given")))
(make-obsolete 'eww-browse 'romacs-browser "0.0.23")

;;;###autoload
(defalias 'browse-web #'romacs-browser)

;;;###autoload
(define-obsolete-function-alias 'eww-browse-url #'romacs-browser-browse-url "0.0.23")

;;;###autoload
(define-obsolete-function-alias 'eww-search-words #'romacs-browser-search-words "0.0.23")

(provide 'romacs-browser-eww)

;;; romacs-browser-eww.el ends here
