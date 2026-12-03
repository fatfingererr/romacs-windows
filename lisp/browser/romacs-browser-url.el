;;; romacs-browser-url.el --- What to open: URLs, searches, history  -*- lexical-binding: t; -*-

;; SPDX-License-Identifier: GPL-3.0-or-later

;;; Commentary:

;; The browser's URL prompt and what feeds it.  Text typed at the prompt
;; becomes a URL (`romacs-browser-url-from-input'): a URL or a host is
;; opened, `KEYWORD TERMS' searches an engine of
;; `romacs-browser-search-engines', and anything else searches the default
;; engine.
;;
;; History is one append-only file of `URL TAB TITLE' lines, a line per
;; finished load.  It is read on the first prompt, deduplicated by URL
;; (the newest visit wins), capped at `romacs-browser-history-max', and
;; rewritten only once the file holds twice the cap.

;;; Code:

(require 'url-util)
(require 'bookmark)

(defcustom romacs-browser-search-engines
  '(("w" . "https://en.wikipedia.org/wiki/Special:Search?search=%s")
    ("ddg" . "https://duckduckgo.com/?q=%s")
    ("gh" . "https://github.com/search?q=%s"))
  "Search engines by keyword: each (KEYWORD . FORMAT).
Typing `KEYWORD TERMS' at the URL prompt opens FORMAT with %s replaced
by TERMS, URL-encoded."
  :type '(alist :key-type (string :tag "Keyword") :value-type (string :tag "URL format"))
  :group 'romacs-browser)

(defcustom romacs-browser-default-search-engine "ddg"
  "Keyword of the engine in `romacs-browser-search-engines' that searches
text at the URL prompt that is neither a URL nor a host."
  :type 'string
  :group 'romacs-browser)

(defcustom romacs-browser-history-file (locate-user-emacs-file "browser-history")
  "File of the browser's history: one `URL TAB TITLE' line per visit."
  :type 'file
  :group 'romacs-browser)

(defcustom romacs-browser-history-max 10000
  "How many distinct URLs the browser's history keeps, newest first."
  :type 'natnum
  :group 'romacs-browser)

(defvar romacs-browser--history nil
  "The history as read: ((URL . TITLE) ...), newest first.")

(defvar romacs-browser--history-loaded nil
  "Whether `romacs-browser--history' holds the history file's entries.")

(defvar romacs-browser--history-lines 0
  "The lines in the history file, as last read and appended.")

;;;; URLs

(defconst romacs-browser--scheme-regexp
  "\\`\\(?:[a-zA-Z][a-zA-Z0-9+.-]*://\\|\\(?:about\\|data\\|file\\|mailto\\|javascript\\|view-source\\|chrome\\):\\)"
  "A URL with a scheme.")

(defconst romacs-browser--host-regexp
  (concat "\\`\\(?:localhost\\|[0-9]+\\(?:\\.[0-9]+\\)\\{3\\}\\|\\[[0-9a-fA-F:]+\\]"
          "\\|\\(?:[[:alnum:]-]+\\.\\)+[[:alpha:]][[:alnum:]-]+\\)"
          "\\(?::[0-9]+\\)?\\(?:[/?#].*\\)?\\'")
  "A host, its port and path, without a scheme.")

(defun romacs-browser--local-host-p (text)
  "Whether TEXT names localhost or an IP address, served over plain HTTP."
  (string-match-p "\\`\\(?:localhost\\|[0-9.]+\\|\\[[0-9a-fA-F:]+\\]\\)\\(?:[:/?#]\\|\\'\\)" text))

(defun romacs-browser-search-url (keyword terms)
  "The URL that searches TERMS with the engine KEYWORD names, or nil
when `romacs-browser-search-engines' has no such engine."
  (let ((format (cdr (assoc keyword romacs-browser-search-engines))))
    (and format (format format (url-hexify-string terms)))))

(defun romacs-browser-url-from-input (input)
  "The URL to open for INPUT, text typed at the URL prompt.
Only text with no space in it is a URL or a host.  A URL with a scheme
is itself.  A host (with a port or path) gets
https://, or http:// when it is localhost or an IP address.  `KEYWORD
TERMS' searches TERMS with the engine of `romacs-browser-search-engines'
KEYWORD names; any other text searches the default engine.  Signals a
`user-error' for blank INPUT."
  (let* ((text (string-trim input))
         (one-word (not (string-match-p "[[:space:]]" text))))
    (cond ((string-empty-p text) (user-error "No URL"))
          ((and one-word (string-match-p romacs-browser--scheme-regexp text)) text)
          ((and one-word (string-match-p romacs-browser--host-regexp text))
           (concat (if (romacs-browser--local-host-p text) "http://" "https://") text))
          ((and (string-match "\\`\\(\\S-+\\)\\s-+\\(.+\\)\\'" text)
                (romacs-browser-search-url (match-string 1 text) (match-string 2 text))))
          ((romacs-browser-search-url romacs-browser-default-search-engine text))
          (t (user-error "No search engine `%s' in `romacs-browser-search-engines'"
                         romacs-browser-default-search-engine)))))

;;;; History

(defun romacs-browser--sanitize-title (title)
  "TITLE as one history field: tabs, newlines and returns made spaces."
  (replace-regexp-in-string "[\t\n\r]" " " (or title "")))

(defun romacs-browser--history-line-entry (line)
  "The (URL . TITLE) of a history file LINE, or nil for a blank line."
  (unless (string-empty-p line)
    (let ((tab (string-search "\t" line)))
      (if tab (cons (substring line 0 tab) (substring line (1+ tab))) (cons line "")))))

(defun romacs-browser--history-dedupe (entries max)
  "ENTRIES, newest first, each URL kept once (its newest), at most MAX."
  (let ((seen (make-hash-table :test #'equal)) (kept nil) (count 0))
    (while (and entries (< count max))
      (let ((entry (pop entries)))
        (unless (gethash (car entry) seen)
          (puthash (car entry) t seen)
          (push entry kept)
          (setq count (1+ count)))))
    (nreverse kept)))

(defun romacs-browser--history-read (file)
  "FILE's history entries, newest first, and its line count: (ENTRIES . LINES).
A missing FILE has none."
  (if (not (file-readable-p file)) (cons nil 0)
    (with-temp-buffer
      (let ((coding-system-for-read 'utf-8-unix)) (insert-file-contents file))
      (let ((lines (split-string (buffer-string) "\n" t)))
        (cons (nreverse (delq nil (mapcar #'romacs-browser--history-line-entry lines)))
              (length lines))))))

(defun romacs-browser--history-format (entries)
  "ENTRIES, newest first, as the history file's text, oldest first."
  (mapconcat (lambda (entry) (concat (car entry) "\t" (cdr entry) "\n")) (reverse entries) ""))

(defun romacs-browser--history-write (file entries)
  "Write ENTRIES, newest first, as FILE's whole history; their count."
  (make-directory (file-name-directory (expand-file-name file)) t)
  (let ((coding-system-for-write 'utf-8-unix))
    (write-region (romacs-browser--history-format entries) nil file nil 'silent))
  (length entries))

(defun romacs-browser--history-compact ()
  "Rewrite the history file with the kept entries once it holds more
than twice `romacs-browser-history-max' lines."
  (when (> romacs-browser--history-lines (* 2 romacs-browser-history-max))
    (setq romacs-browser--history-lines
          (romacs-browser--history-write romacs-browser-history-file romacs-browser--history))))

(defun romacs-browser-history ()
  "The browser's history, ((URL . TITLE) ...) newest first: read from
`romacs-browser-history-file' the first time, deduplicated by URL and
capped at `romacs-browser-history-max', compacting the file when it has
grown past twice the cap."
  (unless romacs-browser--history-loaded
    (let ((read (romacs-browser--history-read romacs-browser-history-file)))
      (setq romacs-browser--history (romacs-browser--history-dedupe (car read) romacs-browser-history-max)
            romacs-browser--history-lines (cdr read)
            romacs-browser--history-loaded t)
      (romacs-browser--history-compact)))
  romacs-browser--history)

(defun romacs-browser--history-recordable-p (url)
  "Whether a visit to URL belongs in the history: not about: or data:."
  (and (stringp url) (not (string-empty-p url))
       (not (string-match-p "\\`\\(?:about\\|data\\|chrome\\|devtools\\):" url))))

(defun romacs-browser-history-add (url title)
  "Append a visit to URL titled TITLE to the history file.
A read history moves URL to its front; one not yet read stays unread."
  (when (romacs-browser--history-recordable-p url)
    (let ((entry (cons url (romacs-browser--sanitize-title title))))
      (make-directory (file-name-directory (expand-file-name romacs-browser-history-file)) t)
      (let ((coding-system-for-write 'utf-8-unix))
        (write-region (concat (car entry) "\t" (cdr entry) "\n") nil romacs-browser-history-file 'append 'silent))
      (when romacs-browser--history-loaded
        (setq romacs-browser--history
              (romacs-browser--history-dedupe (cons entry romacs-browser--history) romacs-browser-history-max)
              romacs-browser--history-lines (1+ romacs-browser--history-lines))
        (romacs-browser--history-compact)))))

;;;; The prompt

(defun romacs-browser--bookmarks ()
  "The browser's bookmarks: ((URL . NAME) ...), in `bookmark-alist' order."
  (bookmark-maybe-load-default-file)
  (delq nil (mapcar (lambda (bookmark)
                      (let ((url (bookmark-prop-get bookmark 'location)))
                        (and url (eq (bookmark-prop-get bookmark 'handler) 'romacs-browser-bookmark-jump)
                             (cons url (car bookmark)))))
                    bookmark-alist)))

(defun romacs-browser--candidate (entry group)
  "ENTRY, (URL . TITLE), as a prompt candidate in GROUP: `URL  TITLE',
the title in a face, the URL and GROUP as properties."
  (let ((text (if (string-empty-p (cdr entry)) (car entry)
                (concat (car entry) "  " (propertize (cdr entry) 'face 'completions-annotations)))))
    (propertize text 'romacs-browser-url (car entry) 'romacs-browser-group group)))

(defun romacs-browser--candidates ()
  "The URL prompt's candidates: bookmarks, then history newest first."
  (append (mapcar (lambda (entry) (romacs-browser--candidate entry "Bookmarks")) (romacs-browser--bookmarks))
          (mapcar (lambda (entry) (romacs-browser--candidate entry "History")) (romacs-browser-history))))

(defun romacs-browser--completion-table (candidates)
  "A completion table over CANDIDATES, kept in order and grouped by their
`romacs-browser-group' property."
  (lambda (string predicate action)
    (if (eq action 'metadata)
        `(metadata (display-sort-function . identity) (cycle-sort-function . identity)
                   (category . url)
                   (group-function . ,(lambda (candidate transform)
                                        (if transform candidate
                                          (get-text-property 0 'romacs-browser-group candidate)))))
      (complete-with-action action candidates string predicate))))

(defun romacs-browser--candidate-url (text)
  "The URL of TEXT when it is a candidate's text, `URL  TITLE' (as the
prompt's history recalls one whose title has changed since), else nil."
  (let ((field (car (split-string text "  "))))
    (and (not (equal field text))
         (not (string-match-p "[[:space:]]" field))
         (string-match-p romacs-browser--scheme-regexp field)
         field)))

(defvar romacs-browser-url-history nil
  "Text typed at the browser's URL prompt, for `completing-read'.")

(defun romacs-browser-read-url (prompt &optional initial)
  "Read what to open with PROMPT, completing over bookmarks and history,
and return its URL (`romacs-browser-url-from-input').  INITIAL is the
starting text."
  (let* ((candidates (romacs-browser--candidates))
         (text (completing-read prompt (romacs-browser--completion-table candidates) nil nil initial
                                'romacs-browser-url-history))
         (chosen (car (member text candidates))))
    (or (and chosen (get-text-property 0 'romacs-browser-url chosen))
        (romacs-browser--candidate-url text)
        (romacs-browser-url-from-input text))))

(provide 'romacs-browser-url)
;;; romacs-browser-url.el ends here
