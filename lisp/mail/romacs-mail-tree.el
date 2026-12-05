;;; romacs-mail-tree.el --- Mail thread tree with a message pane -*- lexical-binding: t -*-
;; SPDX-License-Identifier: GPL-3.0-or-later

;;; Commentary:
;; A thread as a tree, one row per message in reply order (the daemon's
;; `tree' request, doc/mail-protocol.org): state glyphs, a compact date,
;; the author in a colour that stays with them, the reply graph, the
;; subject where it changes, tags and a one-line snippet.  A pane below
;; shows the selected message alone (`romacs-mail-show-mode' over `show
;; {message}'), following point once motion rests.
;;
;; The tree filters itself (`l', `/', `t', `O'): matches show with their
;; ancestors as dim context rows, and the graph is drawn for the rows
;; that show, so it never points at a row that is gone.  A filter's words
;; go to the daemon (`filter'), which matches them in each message's
;; author, subject and own lines as they are typed and gives the line a
;; word is in, shown in place of the row's snippet.  Opened from a search,
;; every row shows, those the query does not match dim, point on the
;; first match.  The pane marks the words of both.  Keys follow
;; notmuch-tree's (lisp/mail/AGENTS.md).

;;; Code:

(require 'cl-lib)
(require 'subr-x)
(require 'keymap-popup)
(require 'romacs-mail)
(require 'romacs-mail-commands)
(require 'romacs-mail-find)
(require 'romacs-mail-show)
(require 'romacs-rows)
(require 'romacs-list-rows)

(declare-function romacs-mail-compose "romacs-mail-send" (&optional to subject other-headers continue switch-function yank-action send-actions return-action))
(declare-function romacs-mail-reply "romacs-mail-send" (message &optional all))
(declare-function romacs-mail-forward "romacs-mail-send" (message))
(declare-function romacs-mail-search "romacs-mail-search" (query))
(declare-function romacs-mail-search-read "romacs-mail-search" (prompt &optional initial))

(defconst romacs-mail-tree--columns
  '(("State" 1 9) ("Date" 2 6 :align right) ("Author" 3 22) ("Thread" 4 fill))
  "Display columns of `romacs-mail-tree-mode'.")

(defconst romacs-mail-tree--narrow-columns
  '(("State" 1 5) ("Date" 2 6 :align right) ("Author" 3 9) ("Thread" 4 fill))
  "Display columns of a tree narrower than `romacs-mail-tree--narrow-width'.")

(defconst romacs-mail-tree--narrow-width 90
  "Columns under which a tree is narrow: badges without names, short graphs.")

(defconst romacs-mail-tree--narrow-levels 4
  "Reply levels a narrow tree's graph draws before it cuts deeper ones.")

(defconst romacs-mail-tree--state-tags '("unread" "flagged" "replied" "attachment" "spam")
  "Tags the state column shows as glyphs, never as chips.")

(defconst romacs-mail-tree-pane-delay 0.08
  "Idle seconds before the pane follows the row at point.")

(defconst romacs-mail-tree-pane-share 0.4
  "Share of the window height the tree keeps over its pane.")

(defconst romacs-mail-tree--header-hints
  '(romacs-mail-tree-filter romacs-mail-tree-help romacs-mail-tree-next-unread
    romacs-mail-tree-toggle-subtree romacs-mail-tree-toggle-view)
  "Commands the tree header line names as space permits, in order.")

(defvar-local romacs-mail-tree--thread-id nil "Thread id this tree shows.")
(defvar-local romacs-mail-tree--rows nil "Vector of the daemon's row hash tables, in tree order.")
(defvar-local romacs-mail-tree--by-id nil "Hash table from message id to its row.")
(defvar-local romacs-mail-tree--visible nil "Vector of the rows shown, in order.")
(defvar-local romacs-mail-tree--context nil "Hash table of the ids shown only as context.")
(defvar-local romacs-mail-tree--index nil "Hash table from a shown message id to its index in `romacs-mail-tree--visible'.")
(defvar-local romacs-mail-tree--formatted nil
  "Vector of the shown rows as list rows, each nil until a page asks for it.")
(defvar-local romacs-mail-tree--source nil "The source of the shown rows.")
(defvar-local romacs-mail-tree--format nil "Function making shown row I a list row.")
(defvar-local romacs-mail-tree--summary-cache nil
  "`romacs-mail-tree--summary' of the rows, until they or their tags change.")
(defvar-local romacs-mail-tree--collapsed nil "Hash table of message ids whose replies are hidden.")
(defvar-local romacs-mail-tree--only nil "Sender (`from') whose messages alone match, or nil.")
(defvar-local romacs-mail-tree--filter nil "Filter text the messages match, or nil.")
(defvar-local romacs-mail-tree--found nil
  "The daemon's messages for the filter's words: a hash table from a
message id to why it matched (a `filter' match), or nil to match them here.")
(defvar-local romacs-mail-tree--filter-generation 0 "Generation guarding `filter' replies.")
(defvar-local romacs-mail-tree--query nil "The search this tree was opened from, or nil.")
(defvar-local romacs-mail-tree--query-matches nil
  "Hash table of the message ids the search matches, or nil.")
(defvar-local romacs-mail-tree--query-terms nil "The search's text terms.")
(defvar-local romacs-mail-tree--snippets nil
  "Snippets by message id, as the daemon sends them after the rows: a
message's never changes, so a refetch keeps them.")
(defvar-local romacs-mail-tree--truncated nil
  "Non-nil when the thread is too long for one reply: the rows are its first.")
(defvar-local romacs-mail-tree--pane nil "The buffer showing the selected message.")
(defvar-local romacs-mail-tree--wanted nil "Message id the pane is to show.")
(defvar-local romacs-mail-tree--timer nil "Idle timer loading the pane.")
(defvar-local romacs-mail-tree--generation 0 "Monotonic generation guarding async `tree' replies.")
(defvar-local romacs-mail-tree--own-changes 0
  "`changed' events still to come from tags this tree applied and already shows.")
(defvar-local romacs-mail-tree--marks nil "(LINE . GLYPH) overlays marking the row at point.")

(defvar romacs-mail-tree--filter-history nil "Tree filters read.")

;;; Pure row logic

(defun romacs-mail-tree--tags (row)
  "Return the tag strings of tree ROW."
  (let ((tags (gethash "tags" row)))
    (and (vectorp tags) (append tags nil))))

(defun romacs-mail-tree--unread-p (row)
  "Return non-nil when tree ROW is unread."
  (member "unread" (romacs-mail-tree--tags row)))

(defun romacs-mail-tree--depth (row)
  "Return the depth of tree ROW."
  (or (gethash "depth" row) 0))

(defun romacs-mail-tree--terms (filter)
  "Return FILTER's words, downcased; `tag:T' words match a tag."
  (and filter (split-string (downcase filter) nil t)))

(defun romacs-mail-tree--text-terms (filter)
  "Return FILTER's words that match text, not tags."
  (seq-remove (lambda (term) (string-prefix-p "tag:" term)) (romacs-mail-tree--terms filter)))

(defun romacs-mail-tree--matcher (filter only &optional found)
  "Return a predicate over rows for FILTER and sender ONLY, or nil when neither.
A row matches when it is from ONLY, has every `tag:T' of FILTER as a tag,
and FILTER's words: as FOUND (a hash table of message ids) says, else
each in its author, subject or snippet."
  (let ((terms (romacs-mail-tree--terms filter)))
    (when (or terms only)
      (lambda (row)
        (and (or (null only) (equal (gethash "from" row) only))
             (cl-every
              (lambda (term)
                (cond
                 ((string-prefix-p "tag:" term)
                  (member (substring term 4) (romacs-mail-tree--tags row)))
                 (found (gethash (gethash "id" row) found))
                 (t (cl-some (lambda (key)
                               (let ((text (gethash key row)))
                                 (and (stringp text) (string-search term (downcase text)))))
                             '("name" "from" "subject" "snippet")))))
              terms))))))

(defun romacs-mail-tree--dimmed (rows by-id collapsed matches)
  "Return (SHOWN . CONTEXT) for ROWS as `romacs-mail-tree--shown' does,
every row showing, those not in MATCHES (a hash table of ids) as context."
  (let ((shown (car (romacs-mail-tree--shown rows by-id collapsed nil)))
        (context (make-hash-table :test #'eql)))
    (seq-doseq (row shown)
      (unless (gethash (gethash "id" row) matches)
        (puthash (gethash "id" row) t context)))
    (cons shown context)))

(defun romacs-mail-tree--shown (rows by-id collapsed match)
  "Return (SHOWN . CONTEXT) for ROWS, the vector of a thread's rows in order.
SHOWN is the vector of rows that show: those MATCH keeps (all when nil)
and their ancestors (BY-ID finds a parent's row), none under an id in
COLLAPSED (a hash table or nil).  CONTEXT is a hash table of the ids
shown only as ancestors."
  (let ((keep (and match (make-hash-table :test #'eql)))
        (context (make-hash-table :test #'eql))
        (out nil) (skip nil))
    (when match
      (seq-doseq (row rows)
        (when (funcall match row)
          (puthash (gethash "id" row) 'match keep)
          (let ((parent (gethash "parent" row)))
            (while (and (integerp parent) (not (gethash parent keep)))
              (puthash parent 'context keep)
              (setq parent (let ((up (gethash parent by-id))) (and up (gethash "parent" up)))))))))
    (seq-doseq (row rows)
      (let ((depth (romacs-mail-tree--depth row))
            (id (gethash "id" row)))
        (when (and skip (<= depth skip)) (setq skip nil))
        (unless skip
          (let ((kind (if keep (gethash id keep) 'match)))
            ;; A fold hides replies only under a row that shows with its count.
            (when kind
              (push row out)
              (when (eq kind 'context) (puthash id t context))
              (when (and collapsed (gethash id collapsed)) (setq skip depth)))))))
    (cons (vconcat (nreverse out)) context)))

(defun romacs-mail-tree--graphs (rows levels)
  "Return a vector of the reply graph of each of ROWS, at most LEVELS wide.
ROWS are shown rows in tree order, each one's parent shown above it.  A
graph is `│ ' or two spaces per ancestor level, then `├─' or `╰─' (roots:
empty); one deeper than LEVELS leads with the `deep' glyph and draws the
last LEVELS levels."
  (let* ((n (length rows))
         (depths (vconcat (mapcar #'romacs-mail-tree--depth rows)))
         (top (if (> n 0) (seq-max depths) 0))
         (flags (make-vector (+ 2 top) nil))
         (later (make-vector n nil))
         (graphs (make-vector n ""))
         (high 0))
    ;; Backwards: whether a row has a later sibling before its parent's ends.
    (cl-loop for i from (1- n) downto 0
             for d = (aref depths i)
             do (aset later i (aref flags d))
                (aset flags d t)
                (cl-loop for k from (1+ d) to high do (aset flags k nil))
                (setq high d))
    ;; Forwards: a rail per ancestor level that has a later sibling.
    (let ((rails (make-vector (+ 2 top) nil))
          (deep (romacs-mail-glyph 'deep)))
      (dotimes (i n)
        (let ((d (aref depths i)))
          (when (> d 0)
            (let ((from (max 1 (- d (1- levels)))))
              (aset graphs i
                    (concat (if (> from 1)
                                (propertize deep 'help-echo (format "%d reply levels not drawn" (1- from)))
                              "")
                            (mapconcat (lambda (k) (if (aref rails k) "│ " "  "))
                                       (number-sequence from (1- d)) "")
                            (if (aref later i) "├─" "╰─")))))
          (aset rails d (aref later i)))))
    graphs))

(defun romacs-mail-tree--descendants (rows index)
  "Return how many rows of ROWS after INDEX reply under it."
  (let ((depth (romacs-mail-tree--depth (aref rows index)))
        (n 0) (i (1+ index)))
    (while (and (< i (length rows)) (> (romacs-mail-tree--depth (aref rows i)) depth))
      (setq n (1+ n) i (1+ i)))
    n))

(defun romacs-mail-tree--find (rows from step pred)
  "Return the index of the first row of ROWS past FROM going STEP that PRED keeps."
  (let ((i (+ from step)) (found nil))
    (while (and (not found) (>= i 0) (< i (length rows)))
      (if (funcall pred (aref rows i)) (setq found i) (setq i (+ i step))))
    found))

(defun romacs-mail-tree--find-unread (rows from step)
  "Return the index of the first unread row of ROWS past FROM going STEP, or nil."
  (romacs-mail-tree--find rows from step #'romacs-mail-tree--unread-p))

(defun romacs-mail-tree--sibling (rows index step)
  "Return the index of the sibling of row INDEX in ROWS going STEP, or nil."
  (let ((depth (romacs-mail-tree--depth (aref rows index)))
        (i (+ index step)) (found nil) (done nil))
    (while (and (not done) (>= i 0) (< i (length rows)))
      (let ((d (romacs-mail-tree--depth (aref rows i))))
        (cond ((< d depth) (setq done t))
              ((= d depth) (setq found i done t))
              (t (setq i (+ i step))))))
    found))

(defun romacs-mail-tree--parent-index (rows index)
  "Return the index of the nearest row above INDEX in ROWS that it replies under."
  (let ((depth (romacs-mail-tree--depth (aref rows index)))
        (i (1- index)) (found nil))
    (while (and (not found) (>= i 0))
      (if (< (romacs-mail-tree--depth (aref rows i)) depth) (setq found i) (setq i (1- i))))
    found))

(defun romacs-mail-tree--name (row)
  "Return the display name of tree ROW's sender."
  (let ((name (gethash "name" row)))
    (if (and (stringp name) (not (string-empty-p name)) (not (equal name "Unknown")))
        name
      (or (gethash "from" row) "?"))))

(defun romacs-mail-tree--common-tags (rows)
  "Return the tags every one of ROWS has."
  (if (= (length rows) 0)
      nil
    (seq-reduce (lambda (common row) (seq-intersection common (romacs-mail-tree--tags row)))
                rows (romacs-mail-tree--tags (aref rows 0)))))

(defun romacs-mail-tree--slots (glyphs)
  "GLYPHS (strings or nil) in slots two columns apart from column 1, each
slot ending at a fixed column: a glyph a font draws wider than its one
column then moves nothing after it.  An empty slot is two plain spaces,
so a row with no glyph has no display property, and the list prints it
natively.  As wide as the State column."
  (let ((col 1) (out (list " ")))
    (dolist (glyph glyphs)
      (setq col (+ col 2))
      (push (if glyph
                (concat glyph (propertize " " 'display `(space :align-to ,col)))
              "  ")
            out))
    (apply #'concat (nreverse out))))

(defun romacs-mail-tree--state-cell (tags narrow &optional hit)
  "Return the state glyphs of a message with TAGS; NARROW keeps the first mark.
Wide: unread, flag or spam, replied, attachment, each in its own slot.
HIT, while a search or filter shows, leads with a slot of its own: `match'
draws the `hit' glyph there, anything else leaves it empty."
  (let ((unread (and (member "unread" tags) (romacs-mail-glyph 'unread 'romacs-mail-unread-mark)))
        (flag (cond ((member "spam" tags) (romacs-mail-icon 'mail-spam 'romacs-mail-spam-mark))
                    ((member "flagged" tags) (romacs-mail-icon 'mail-flag 'romacs-mail-flag-mark))))
        (replied (and (member "replied" tags) (romacs-mail-glyph 'replied 'romacs-mail-replied-mark)))
        (attach (and (member "attachment" tags) (romacs-mail-icon 'mail-attach 'romacs-mail-attach-mark))))
    (romacs-mail-tree--slots (append (and hit (list (and (eq hit 'match) (romacs-mail-glyph 'hit 'romacs-mail-hit-mark))))
                                     (if narrow
                                         (list unread (or flag replied attach))
                                       (list unread flag replied attach))))))

(defun romacs-mail-tree--highlight (text terms)
  "Return TEXT with each of TERMS in it in `romacs-mail-match'."
  (if (null terms)
      text
    (let ((text (copy-sequence text)) (case-fold-search t))
      (dolist (term terms)
        (let ((start 0))
          (while (string-match (regexp-quote term) text start)
            (add-face-text-property (match-beginning 0) (match-end 0) 'romacs-mail-match nil text)
            (setq start (max (1+ start) (match-end 0))))))
      text)))

(defun romacs-mail-tree--columns-for (narrow searching)
  "The tree's columns, NARROW or not; SEARCHING widens the State column
by the slot of the `hit' glyph."
  (let ((columns (if narrow romacs-mail-tree--narrow-columns romacs-mail-tree--columns)))
    (if (not searching)
        columns
      (cons (pcase-let ((`(,name ,key ,width . ,rest) (car columns))) `(,name ,key ,(+ width 2) ,@rest))
            (cdr columns)))))

(defun romacs-mail-tree--searching-p ()
  "Whether rows show as matches of a search or a filter, others as context."
  (and (or romacs-mail-tree--filter romacs-mail-tree--only romacs-mail-tree--query-matches) t))

(defun romacs-mail-tree--fold-mark (hidden)
  "The mark of a row with HIDDEN replies folded under it, or \"\"."
  (if hidden
      (concat (romacs-mail-glyph 'closed 'romacs-mail-count)
              (propertize (format " +%d " hidden) 'face 'romacs-mail-count))
    ""))

(defun romacs-mail-tree--snippet-face (searching context)
  "The face of a row's line.  SEARCHING, a match's line reads as text; a
CONTEXT row, kept for its place, stays readable, its date and rails
quieter instead."
  (cond (context 'romacs-mail-context) (searching 'default) (t 'romacs-mail-snippet)))

(defun romacs-mail-tree--lead-cell (tags narrow searching context)
  "The State cell of a row with TAGS: empty slots for a CONTEXT row, else
its state, behind the hit mark when SEARCHING.  NARROW has fewer slots."
  (if context
      (romacs-mail-tree--slots (append (and searching '(nil)) (if narrow '(nil nil) '(nil nil nil nil))))
    (romacs-mail-tree--state-cell tags narrow (and searching 'match))))

(defun romacs-mail-tree--format-row (row ctx graph &optional hidden context)
  "Return tree ROW as a list row vector drawn with its reply GRAPH.
CTX is a plist: :now (for dates), :narrow, :terms (filter words to
highlight), :common (tags not to chip) and :root (the id whose subject the
header shows).  HIDDEN counts replies folded under it; CONTEXT means it
shows only as an ancestor of a match.  The list cuts the last cell where
its room ends."
  (let* ((unread (and (not context) (romacs-mail-tree--unread-p row)))
         (tags (romacs-mail-tree--tags row))
         (from (or (gethash "from" row) ""))
         (narrow (plist-get ctx :narrow))
         (terms (plist-get ctx :terms))
         (author (if context 'romacs-mail-context (romacs-mail-author-face from)))
         (subject (and (eq (gethash "subject_changed" row) t)
                       (not (eql (gethash "id" row) (plist-get ctx :root)))
                       (let ((s (or (gethash "subject" row) "")))
                         (if (string-empty-p s) "(no subject)" s))))
         (chips (and (not context)
                     (romacs-mail-format-tags-bounded
                      tags (append romacs-mail-tree--state-tags (plist-get ctx :common))
                      (if narrow 14 28))))
         (snippet (or (gethash "snippet" row) ""))
         (found (let ((f (plist-get ctx :found))) (and f (gethash (gethash "id" row) f))))
         (searching (plist-get ctx :searching))
         (snippet-face (romacs-mail-tree--snippet-face searching context)))
    (vector
     (gethash "id" row)
     (romacs-mail-tree--lead-cell tags narrow searching context)
     (propertize (romacs-mail-compact-date (gethash "date" row) (plist-get ctx :now))
                 'face (if context 'romacs-mail-rail 'romacs-mail-date))
     (concat (romacs-mail-sender-chip from (and context 'romacs-mail-context))
             " "
             (romacs-mail-tree--highlight
              (propertize (let ((name (romacs-mail-tree--name row)))
                            ;; Narrow: the first name, as much as fits.
                            (if narrow (romacs-mail-truncate-width (car (split-string name)) 5) name))
                          'face (if unread (list 'bold author) author))
              terms))
     (concat (if (string-empty-p graph) "" (propertize graph 'face 'romacs-mail-rail))
             " "
             (romacs-mail-tree--fold-mark hidden)
             (if subject
                 (concat (romacs-mail-tree--highlight
                          (propertize subject 'face (cond (context '(italic romacs-mail-context))
                                                          (unread 'romacs-mail-subject-unread)
                                                          (t 'romacs-mail-subject)))
                          terms)
                         (if context (propertize " · " 'face 'romacs-mail-context) "  "))
               "")
             (if (or (null chips) (string-empty-p chips)) "" (concat chips "  "))
             (or (romacs-mail-find-hit-text found snippet-face)
                 (romacs-mail-tree--highlight (propertize snippet 'face snippet-face) terms))))))

(defun romacs-mail-tree--summary (rows)
  "Return a plist summarising ROWS: :count, :unread, :first, :last dates,
:authors (the three names with most messages), :others (how many more)
and :common, the tags every row has."
  (let ((counts (make-hash-table :test #'equal))
        (unread 0) (first nil) (last nil))
    (seq-doseq (row rows)
      (let ((date (gethash "date" row)))
        (when (romacs-mail-tree--unread-p row) (setq unread (1+ unread)))
        (when (integerp date)
          (setq first (if first (min first date) date)
                last (if last (max last date) date)))
        (cl-incf (gethash (romacs-mail-tree--name row) counts 0))))
    (let ((names nil))
      (maphash (lambda (name n) (push (cons name n) names)) counts)
      (setq names (sort names (lambda (a b) (or (> (cdr a) (cdr b))
                                                (and (= (cdr a) (cdr b)) (string< (car a) (car b)))))))
      (list :count (length rows) :unread unread :first first :last last
            :authors (mapcar #'car (take 3 names))
            :others (max 0 (- (length names) 3))
            :common (romacs-mail-tree--common-tags rows)))))

(defun romacs-mail-tree--thread-summary ()
  "`romacs-mail-tree--summary' of this tree's rows, kept until they change."
  (or romacs-mail-tree--summary-cache
      (setq romacs-mail-tree--summary-cache (romacs-mail-tree--summary romacs-mail-tree--rows))))

(defun romacs-mail-tree--summary-parts (summary &optional now)
  "Return SUMMARY as (COUNTS . DETAILS), two strings, years relative to NOW.
COUNTS is the message count and, when some are, the unread count;
DETAILS the top authors and the date span.  SUMMARY is what
`romacs-mail-tree--summary' returns."
  (let* ((count (plist-get summary :count))
         (unread (plist-get summary :unread))
         (first (plist-get summary :first))
         (last (plist-get summary :last))
         (others (plist-get summary :others))
         (sep (propertize " · " 'face 'romacs-mail-muted))
         ;; One style at both ends: days, with the year when not this one.
         (day (lambda (secs)
                (format-time-string (if (equal (format-time-string "%Y" secs)
                                               (format-time-string "%Y" (or now (float-time))))
                                        "%b %-d" "%b %-d %Y")
                                    secs)))
         (span (and first (let ((a (funcall day first)) (b (funcall day last)))
                            (if (equal a b) b (concat a " – " b))))))
    (cons
     (concat (propertize (format "%d message%s" count (if (= count 1) "" "s")) 'face 'romacs-mail-count)
             (if (> unread 0)
                 (concat sep (propertize (format "%d unread" unread) 'face '(bold romacs-mail-unread-mark)))
               ""))
     (concat (propertize (string-join (plist-get summary :authors) ", ") 'face 'romacs-mail-author)
             (if (> others 0) (propertize (format " +%d" others) 'face 'romacs-mail-muted) "")
             (if span (concat sep (propertize span 'face 'romacs-mail-date)) "")))))

;;; Drawing

;; Rows are formatted when a page asks for them, not all at once: a long
;; thread's first rows show without formatting the rest.

(defun romacs-mail-tree--lazy-source (rows format)
  "A source over the vector ROWS, row I made a list row by (FORMAT I) on demand.
The list rows are kept in `romacs-mail-tree--formatted'."
  (let* ((cache (make-vector (length rows) nil))
         (inner (romacs-rows-sequence cache :id 0)))
    (setq romacs-mail-tree--formatted cache)
    (romacs-rows-source
     (lambda (view anchor n land)
       (let* ((page (funcall (romacs-rows-source-ask inner) view anchor n land))
              (start (plist-get page :start)))
         (dotimes (k (plist-get page :n))
           (let ((i (+ start k)))
             (unless (aref cache i) (aset cache i (funcall format i)))))
         page))
     :id 0
     :key (romacs-rows-source-key inner))))

(defun romacs-mail-tree--narrow-p (width)
  "Return non-nil when a tree WIDTH columns wide is narrow."
  (< width romacs-mail-tree--narrow-width))

(defun romacs-mail-tree--fold-count (rows id)
  "Return how many of ROWS reply under message ID, found by its id: a
refresh in place gives the rows new objects."
  (let ((index (cl-position id rows :key (lambda (r) (gethash "id" r)))))
    (if index (romacs-mail-tree--descendants rows index) 0)))

(defun romacs-mail-tree--formatter (visible width)
  "Return a function making shown row I of VISIBLE a list row, WIDTH wide."
  (let* ((narrow (romacs-mail-tree--narrow-p width))
         (columns (if narrow romacs-mail-tree--narrow-columns romacs-mail-tree--columns))
         ;; The graph takes at most a third of what the fixed columns leave.
         (levels (if narrow romacs-mail-tree--narrow-levels
                   (max 4 (/ (- width (apply #'+ (seq-filter #'numberp (mapcar #'caddr columns)))) 6))))
         (graphs (romacs-mail-tree--graphs visible levels))
         (buffer (current-buffer))
         (rows romacs-mail-tree--rows)
         (collapsed romacs-mail-tree--collapsed)
         (context romacs-mail-tree--context)
         (ctx (list :now (float-time) :narrow narrow
                    :searching (romacs-mail-tree--searching-p)
                    :terms (romacs-mail-tree--marked-terms)
                    :found romacs-mail-tree--found
                    :common (plist-get (romacs-mail-tree--thread-summary) :common)
                    :root (and (> (length rows) 0) (gethash "id" (aref rows 0))))))
    (lambda (i)
      (let* ((row (aref visible i))
             (id (gethash "id" row))
             (romacs-mail-author-palette (buffer-local-value 'romacs-mail-author-palette buffer)))
        (romacs-mail-tree--format-row
         row ctx (aref graphs i)
         (and collapsed (gethash id collapsed)
              (let ((n (romacs-mail-tree--fold-count
                        (buffer-local-value 'romacs-mail-tree--rows buffer) id)))
                (and (> n 0) n)))
         (gethash id context))))))

(defun romacs-mail-tree--redisplay (&optional keep-id)
  "Show the rows that show, point on KEEP-ID's row when it shows."
  (pcase-let ((`(,visible . ,context)
               (if (and romacs-mail-tree--query-matches
                        (not (or romacs-mail-tree--filter romacs-mail-tree--only)))
                   (romacs-mail-tree--dimmed romacs-mail-tree--rows romacs-mail-tree--by-id
                                             romacs-mail-tree--collapsed romacs-mail-tree--query-matches)
                 (romacs-mail-tree--shown romacs-mail-tree--rows romacs-mail-tree--by-id
                                          romacs-mail-tree--collapsed
                                          (romacs-mail-tree--matcher romacs-mail-tree--filter romacs-mail-tree--only
                                                                     romacs-mail-tree--found)))))
    (setq romacs-mail-tree--visible visible
          romacs-mail-tree--context context))
  (let ((index (make-hash-table :test #'eql)))
    (seq-do-indexed (lambda (row i) (puthash (gethash "id" row) i index)) romacs-mail-tree--visible)
    (setq romacs-mail-tree--index index))
  (let ((width (romacs-list-columns (current-buffer))))
    (setq romacs-list-rows-columns (romacs-mail-tree--columns-for (romacs-mail-tree--narrow-p width)
                                                                  (romacs-mail-tree--searching-p))
          romacs-mail-tree--format (romacs-mail-tree--formatter romacs-mail-tree--visible width)
          romacs-mail-tree--source (romacs-mail-tree--lazy-source romacs-mail-tree--visible
                                                                  romacs-mail-tree--format)))
  (romacs-list-rows-show romacs-mail-tree--source romacs-list-rows--view)
  (when keep-id (romacs-mail-tree--goto keep-id))
  (romacs-mail-tree--mark-selection))

(defun romacs-mail-tree--resized (window)
  "Lay the tree out again when WINDOW's width crosses into narrow or out."
  (with-current-buffer (window-buffer window)
    (when (and romacs-mail-tree--source
               (not (eq (romacs-mail-tree--narrow-p (romacs-list-columns (current-buffer)))
                        (eq romacs-list-rows-columns romacs-mail-tree--narrow-columns))))
      ;; The pane's message stays the selected row: the buffer's point
      ;; need not be this window's.
      (romacs-mail-tree--redisplay
       (or romacs-mail-tree--wanted
           (save-excursion (goto-char (window-point window)) (romacs-mail-tree--id-at-point))))
      (set-window-point window (point)))))

(defun romacs-mail-tree--refresh-in-place (&optional ids)
  "Draw the shown rows again from their rows' current state, each in its place.
With IDS, only the rows of those message ids changed.  A row already
drawn is formatted again at once, so the list finds it by its id."
  (let ((visible romacs-mail-tree--visible)
        (formatted romacs-mail-tree--formatted))
    (dotimes (i (length visible))
      (let ((row (aref visible i)))
        (when (or (null ids) (memq (gethash "id" row) ids))
          (aset visible i (gethash (gethash "id" row) romacs-mail-tree--by-id row))
          (when (aref formatted i)
            (aset formatted i (funcall romacs-mail-tree--format i)))))))
  (romacs-rows-changed romacs-mail-tree--source ids))

(defun romacs-mail-tree--goto (id)
  "Move to the row of message ID, growing the list to it; return its start.
Say so when the row is not shown, as under a filter."
  (or (romacs-list-goto id)
      (progn (romacs-list-rows-grow) (romacs-list-goto id))
      (progn (message "That message is not shown here") nil)))

(defun romacs-mail-tree--id-at-point ()
  "Return the message id of the row at point, or nil."
  (get-text-property (pos-bol) 'romacs-list-id))

(defun romacs-mail-tree--row-at-point ()
  "Return the row hash at point, or signal `user-error'."
  (or (and romacs-mail-tree--by-id
           (gethash (romacs-mail-tree--id-at-point) romacs-mail-tree--by-id))
      (user-error "No message on this line")))

(defun romacs-mail-tree--visible-index ()
  "Return the index in `romacs-mail-tree--visible' of the row at point."
  (or (gethash (gethash "id" (romacs-mail-tree--row-at-point)) romacs-mail-tree--index)
      (user-error "No message on this line")))

(defun romacs-mail-tree--matching-p (row)
  "Return non-nil when ROW shows as a match, not only as context."
  (not (gethash (gethash "id" row) romacs-mail-tree--context)))

;;; The row being read

(defvar-local romacs-mail-tree--lifted nil
  "Overlays keeping the selected row's matches above its band.")

(defun romacs-mail-tree--mark-selection (&rest _)
  "Mark the row at point: a stronger line and the `selected' glyph in its
gutter, dimmer while the focus is in another window."
  (let ((bol (pos-bol)))
    (if (not (get-text-property bol 'romacs-list-id))
        (when romacs-mail-tree--marks
          (delete-overlay (car romacs-mail-tree--marks))
          (delete-overlay (cdr romacs-mail-tree--marks)))
      (unless romacs-mail-tree--marks
        (setq romacs-mail-tree--marks (cons (make-overlay 1 1) (make-overlay 1 1)))
        (overlay-put (car romacs-mail-tree--marks) 'priority -40))
      (let ((focused (eq (window-buffer (selected-window)) (current-buffer))))
        (move-overlay (car romacs-mail-tree--marks) bol (min (point-max) (1+ (pos-eol))))
        (overlay-put (car romacs-mail-tree--marks) 'face
                     (if focused 'romacs-mail-selected 'romacs-mail-selected-away))
        (setq romacs-mail-tree--lifted (romacs-mail-find-lift-matches bol (pos-eol) romacs-mail-tree--lifted))
        (move-overlay (cdr romacs-mail-tree--marks) bol (min (pos-eol) (1+ bol)))
        (overlay-put (cdr romacs-mail-tree--marks) 'display
                     (romacs-mail-glyph 'selected (if focused 'romacs-mail-selected-mark 'romacs-mail-context)))))))

(defun romacs-mail-tree--focus-changed (_window)
  "Mark the row at point for where the focus now is."
  (romacs-mail-tree--mark-selection))

(defun romacs-mail-tree--header-filter ()
  "What narrows this tree, for its header line: the filter, an only-author
view or a search's query, each with how many messages match."
  (let ((matches (lambda (n) (propertize (concat " " (romacs-mail-find-count n "match" "matches"))
                                         'face 'romacs-mail-count))))
    (concat
     (if romacs-mail-tree--filter
         (concat "  " (propertize (concat "/ " romacs-mail-tree--filter) 'face 'romacs-mail-match)
                 (funcall matches (- (length romacs-mail-tree--visible)
                                     (hash-table-count romacs-mail-tree--context))))
       "")
     (if romacs-mail-tree--only
         (concat "  " (propertize (concat "only " romacs-mail-tree--only) 'face 'romacs-mail-match))
       "")
     (if (and romacs-mail-tree--query-matches (not (or romacs-mail-tree--filter romacs-mail-tree--only)))
         (concat "  " (romacs-mail-icon 'search 'romacs-mail-match) " "
                 (propertize (romacs-mail-truncate-width romacs-mail-tree--query 30) 'face 'romacs-mail-match)
                 (funcall matches (hash-table-count romacs-mail-tree--query-matches)))
       ""))))

(defun romacs-mail-tree--header-line ()
  "Build the header line of a tree buffer."
  (let* ((rows romacs-mail-tree--rows)
         (win (get-buffer-window (current-buffer)))
         (width (if win (window-body-width win) (frame-width)))
         (narrow (romacs-mail-tree--narrow-p width))
         (subject (or (and (> (length rows) 0) (gethash "subject" (aref rows 0))) "Loading thread…"))
         (parts (and (> (length rows) 0)
                     (romacs-mail-tree--summary-parts (romacs-mail-tree--thread-summary))))
         (filter (romacs-mail-tree--header-filter))
         (counts (concat (if parts (concat "  " (car parts)) "")
                         (if romacs-mail-tree--truncated
                             (propertize (format " · first %d shown" (length rows)) 'face 'romacs-mail-count)
                           "")))
         (lead-room (max 12 (- width (string-width counts) (string-width filter) 14)))
         (lead (concat " " (propertize (romacs-mail-truncate-width subject (min lead-room (if narrow 30 70)))
                                       'face 'romacs-mail-header-subject)))
         (common (if narrow "" (romacs-mail-format-tags-bounded
                                (plist-get (romacs-mail-tree--thread-summary) :common)
                                romacs-mail-tree--state-tags 30)))
         (details (if (and parts (not narrow)) (concat "  " (cdr parts)) ""))
         (used (+ (string-width lead) (string-width counts) (string-width filter)))
         (details (if (<= (+ used (string-width details) 20) width) details ""))
         (common (if (and (not (string-empty-p common))
                          (<= (+ used (string-width details) (string-width common) 22) width))
                     (concat "  " common)
                   ""))
         (room (- width used (string-width details) (string-width common) 5))
         (hints (if (> room 6)
                    (romacs-key-hints romacs-mail-tree--header-hints 'romacs-mail-muted room)
                  "")))
    (concat lead counts filter details common (if (string-empty-p hints) "" (concat "   " hints)))))

;;; Loading

(defun romacs-mail-tree--fetch (&optional first)
  "Fetch this tree's rows; FIRST places point on the first unread row."
  (let ((buf (current-buffer))
        (gen (cl-incf romacs-mail-tree--generation)))
    (romacs-mail-request
     "tree" (if romacs-mail-tree--query
                (romacs-agent-rpc-object "thread" romacs-mail-tree--thread-id
                                         "query" romacs-mail-tree--query
                                         "utc_offset" (or (car (current-time-zone)) 0))
              (romacs-agent-rpc-object "thread" romacs-mail-tree--thread-id))
     (lambda (result err)
       (when (buffer-live-p buf)
         (with-current-buffer buf
           (when (= romacs-mail-tree--generation gen)
             (if err
                 (romacs-mail--notify (format "Tree failed: %s" (or (gethash "message" err) "error")) 'error)
               (setq romacs-mail-tree--truncated (eq (gethash "truncated" result) t))
               (romacs-mail-tree--take-matches result)
               (romacs-mail-tree--apply (gethash "rows" result) first)))))))))

(defun romacs-mail-tree--take-matches (result)
  "Keep the search's matches and terms a `tree' RESULT gives."
  (let ((matches (gethash "matches" result))
        (terms (gethash "terms" result)))
    (setq romacs-mail-tree--query-terms (and (vectorp terms) (append terms nil))
          romacs-mail-tree--query-matches
          (and (vectorp matches) (> (length matches) 0)
               (let ((table (make-hash-table :test #'eql)))
                 (seq-doseq (id matches) (puthash id t table))
                 table)))))

(defun romacs-mail-tree--same-shape-p (old new)
  "Return non-nil when row vectors OLD and NEW hold the same ids in order."
  (and (= (length old) (length new))
       (cl-every (lambda (a b) (eql (gethash "id" a) (gethash "id" b))) old new)))

(defun romacs-mail-tree--apply (rows first)
  "Take ROWS (a vector) as this tree's; FIRST places point on the first unread row."
  (let ((rows (if (vectorp rows) rows []))
        (by-id (make-hash-table :test #'eql))
        (keep (romacs-mail-tree--id-at-point)))
    (seq-doseq (row rows) (puthash (gethash "id" row) row by-id))
    (romacs-mail-tree--fill-snippets by-id)
    ;; Under a filter, a changed tag can change what matches: what shows
    ;; is worked out again, not only drawn again.
    (let ((in-place (and (not first) romacs-mail-tree--source
                         (not (or romacs-mail-tree--filter romacs-mail-tree--only
                                  romacs-mail-tree--query-matches))
                         (romacs-mail-tree--same-shape-p romacs-mail-tree--rows rows))))
      (setq romacs-mail-tree--rows rows
            romacs-mail-tree--by-id by-id
            romacs-mail-tree--summary-cache nil)
      (setq-local romacs-mail-author-palette (romacs-mail-author-palette rows))
      (if in-place
          (romacs-mail-tree--refresh-in-place)
        (romacs-mail-tree--redisplay keep)
        (when first
          (let ((at (romacs-mail-tree--first-row romacs-mail-tree--visible)))
            (when (> (length romacs-mail-tree--visible) 0)
              (romacs-mail-tree--goto (gethash "id" (aref romacs-mail-tree--visible at)))
              (romacs-mail-tree--mark-selection)))
          (romacs-mail-tree--load-pane (current-buffer)))))
    (force-mode-line-update)))

(defun romacs-mail-tree--first-row (visible)
  "Index in VISIBLE of the row a tree opens on: the first unread match,
else the first match (rows that show as context do not match), else the
first unread row, else the first."
  (let ((match (lambda (row) (romacs-mail-tree--matching-p row))))
    (or (and romacs-mail-tree--query-matches
             (or (romacs-mail-tree--find visible -1 1
                                         (lambda (row) (and (funcall match row) (romacs-mail-tree--unread-p row))))
                 (romacs-mail-tree--find visible -1 1 match)))
        (romacs-mail-tree--find-unread visible -1 1)
        0)))

(defun romacs-mail-tree--on-changed (params)
  "Refetch open trees whose thread appears in `changed' PARAMS."
  (let* ((vec (and (hash-table-p params) (gethash "threads" params)))
         (ids (and (vectorp vec) (append vec nil))))
    (dolist (buf (buffer-list))
      (with-current-buffer buf
        (when (and (derived-mode-p 'romacs-mail-tree-mode)
                   romacs-mail-tree--thread-id
                   (or (null ids) (memq romacs-mail-tree--thread-id ids)))
          (if (and ids (> romacs-mail-tree--own-changes 0))
              (cl-decf romacs-mail-tree--own-changes)
            (romacs-mail-tree--fetch)))))))

(defun romacs-mail-tree--on-reconnect ()
  "Refetch every open tree after the daemon reconnects."
  (dolist (buf (buffer-list))
    (with-current-buffer buf
      (when (and (derived-mode-p 'romacs-mail-tree-mode) romacs-mail-tree--thread-id)
        (setq romacs-mail-tree--own-changes 0)
        (romacs-mail-tree--fetch)))))

(add-hook 'romacs-mail-changed-functions #'romacs-mail-tree--on-changed)

(defun romacs-mail-tree--fill-snippets (by-id)
  "Give the rows of BY-ID the snippets this tree has."
  (when romacs-mail-tree--snippets
    (maphash (lambda (id text)
               (when-let* ((row (gethash id by-id)))
                 (puthash "snippet" text row)))
             romacs-mail-tree--snippets)))

(defun romacs-mail-tree--on-snippets (params)
  "Fill the snippets of `snippets' event PARAMS into the open tree of its
thread, its rows each in its place."
  (let ((thread (gethash "thread" params))
        (snippets (gethash "snippets" params)))
    (when (hash-table-p snippets)
      (dolist (buf (buffer-list))
        (with-current-buffer buf
          (when (and (derived-mode-p 'romacs-mail-tree-mode)
                     (eql romacs-mail-tree--thread-id thread))
            (unless romacs-mail-tree--snippets
              (setq romacs-mail-tree--snippets (make-hash-table :test #'eql)))
            (maphash (lambda (id text)
                       (puthash (string-to-number id) text romacs-mail-tree--snippets))
                     snippets)
            (when romacs-mail-tree--source
              (romacs-mail-tree--fill-snippets romacs-mail-tree--by-id)
              (setq romacs-mail-tree--summary-cache nil)
              ;; A filter matches snippets too: what shows is worked out again.
              (if (or romacs-mail-tree--filter romacs-mail-tree--only)
                  (romacs-mail-tree--redisplay
                   (or romacs-mail-tree--wanted (romacs-mail-tree--id-at-point)))
                (romacs-mail-tree--refresh-in-place)))))))))

(add-hook 'romacs-mail-snippets-functions #'romacs-mail-tree--on-snippets)
(add-hook 'romacs-mail-reconnect-functions #'romacs-mail-tree--on-reconnect)

;;; The pane

(defun romacs-mail-tree--pane-buffer ()
  "Return this tree's pane buffer, made again when it was killed."
  (unless (buffer-live-p romacs-mail-tree--pane)
    (setq romacs-mail-tree--pane
          (get-buffer-create (format "*romacs-mail-message: %s*" romacs-mail-tree--thread-id))))
  romacs-mail-tree--pane)

(defun romacs-mail-tree--pane-window ()
  "Return the window showing this tree's pane, splitting one off below the
tree when none does; a tree window too small to split shows it elsewhere."
  (let ((pane (romacs-mail-tree--pane-buffer)))
    (or (get-buffer-window pane)
        (when-let* ((tree-win (get-buffer-window (current-buffer))))
          (let ((win (ignore-errors
                       (split-window tree-win
                                     (max 4 (round (* romacs-mail-tree-pane-share (window-total-height tree-win))))
                                     'below))))
            (if win
                (progn (set-window-buffer win pane) win)
              (display-buffer pane '(nil (inhibit-same-window . t)))))))))

(defun romacs-mail-tree--mark-read-locally (row)
  "Show ROW read now; the daemon's `changed' for it is then not refetched."
  (when (romacs-mail-tree--unread-p row)
    (puthash "tags" (vconcat (remove "unread" (romacs-mail-tree--tags row))) row)
    (setq romacs-mail-tree--summary-cache nil)
    (cl-incf romacs-mail-tree--own-changes)
    (romacs-mail-tree--refresh-in-place (list (gethash "id" row)))))

(defun romacs-mail-tree--cancel-timer ()
  "Cancel a pending pane load."
  (when (timerp romacs-mail-tree--timer) (cancel-timer romacs-mail-tree--timer))
  (setq romacs-mail-tree--timer nil))

(defun romacs-mail-tree--load-pane (tree)
  "Show TREE's wanted message (else the one at point) in its pane."
  (when (buffer-live-p tree)
    (with-current-buffer tree
      (romacs-mail-tree--cancel-timer)
      (let* ((id (or (romacs-mail-tree--id-at-point) romacs-mail-tree--wanted))
             (row (and id romacs-mail-tree--by-id (gethash id romacs-mail-tree--by-id))))
        (when row
          (setq romacs-mail-tree--wanted id)
          (romacs-mail-tree--pane-window)
          (romacs-mail-show-message-in romacs-mail-tree--pane romacs-mail-tree--thread-id id tree
                                       (romacs-mail-tree--marked-terms)))))))

(defun romacs-mail-tree--marked-terms ()
  "The words rows and the pane mark: the filter's, else the search's."
  (mapcar (lambda (term) (string-trim-right term "\\*"))
          (or (romacs-mail-tree--text-terms romacs-mail-tree--filter)
              romacs-mail-tree--query-terms)))

(defun romacs-mail-tree--mark-pane ()
  "Mark the words of `romacs-mail-tree--marked-terms' in the pane."
  (when (buffer-live-p romacs-mail-tree--pane)
    (let ((terms (romacs-mail-tree--marked-terms)))
      (with-current-buffer romacs-mail-tree--pane (romacs-mail-show-mark-terms terms)))))

(defun romacs-mail-tree--load-pane-if-shown (tree)
  "Load TREE's pane after motion rests, unless TREE is no longer shown."
  (when (and (buffer-live-p tree) (get-buffer-window tree t))
    (romacs-mail-tree--load-pane tree)))

(defun romacs-mail-tree-message-read (tree id)
  "Show message ID read in TREE: its pane has just asked the daemon to."
  (when (buffer-live-p tree)
    (with-current-buffer tree
      (when-let* ((row (and romacs-mail-tree--by-id (gethash id romacs-mail-tree--by-id))))
        (romacs-mail-tree--mark-read-locally row)))))

(defun romacs-mail-tree--follow ()
  "After a command, mark the row at point; load it in the pane once motion rests."
  (romacs-mail-tree--mark-selection)
  (let ((id (romacs-mail-tree--id-at-point)))
    (when (and id (not (eql id romacs-mail-tree--wanted)))
      (setq romacs-mail-tree--wanted id)
      (romacs-mail-tree--cancel-timer)
      (setq romacs-mail-tree--timer
            (run-with-idle-timer romacs-mail-tree-pane-delay nil
                                 #'romacs-mail-tree--load-pane-if-shown (current-buffer))))))

(defun romacs-mail-tree-pane-step (tree n)
  "Move TREE's point to the next matching row (the previous when N is
negative), as `n' and `p' do in the tree, and show its message now."
  (when-let* ((win (get-buffer-window tree)))
    (with-selected-window win
      (let ((before (romacs-mail-tree--id-at-point)))
        (romacs-mail-tree--move-to-index
         (romacs-mail-tree--find romacs-mail-tree--visible (romacs-mail-tree--visible-index)
                                 (if (< n 0) -1 1) #'romacs-mail-tree--matching-p))
        (unless (eql before (romacs-mail-tree--id-at-point))
          (setq romacs-mail-tree--wanted (romacs-mail-tree--id-at-point))
          (romacs-mail-tree--load-pane tree))))
    (with-current-buffer tree (romacs-mail-tree--mark-selection))))

(defun romacs-mail-tree--pane-message (id)
  "Return the message the pane shows when it is message ID, else nil."
  (let ((pane romacs-mail-tree--pane))
    (and (buffer-live-p pane)
         (with-current-buffer pane
           (and (eql romacs-mail-show--message-id id) (car romacs-mail-show--messages))))))

(defun romacs-mail-tree--with-message (fn &optional id)
  "Call FN with the full message (as `show' gives it) of message ID, else
of the row at point."
  (let* ((id (or id (gethash "id" (romacs-mail-tree--row-at-point))))
         (shown (romacs-mail-tree--pane-message id)))
    (require 'romacs-mail-send)
    (if shown
        (funcall fn shown)
      (romacs-mail-request
       "show" (romacs-agent-rpc-object "message" id)
       (lambda (result err)
         (let ((msgs (and (hash-table-p result) (gethash "messages" result))))
           (if (or err (not (vectorp msgs)) (= (length msgs) 0))
               (romacs-mail--notify "Could not load the message" 'error)
             (funcall fn (aref msgs 0)))))))))

(defun romacs-mail-tree-selected-target (tree)
  "What the shared mail commands act on in TREE's pane: the message TREE
selected, whether or not its body has come."
  (with-current-buffer tree
    (romacs-mail-tree--target (or romacs-mail-tree--wanted (romacs-mail-tree--id-at-point)))))

(defun romacs-mail-tree--target (&optional id)
  "What the shared mail commands act on: message ID's row, else the one at point."
  (let* ((row (if id
                  (or (gethash id romacs-mail-tree--by-id) (user-error "No such message here"))
                (romacs-mail-tree--row-at-point)))
         (thread (format "thread:%d" romacs-mail-tree--thread-id))
         (shown (romacs-mail-tree--pane-message (gethash "id" row))))
    (list :query (format "id:%S" (gethash "message_id" row))
          :tags (romacs-mail-tree--tags row)
          :all (if (or romacs-mail-tree--filter romacs-mail-tree--only)
                   ;; A filter's matches; its dim context rows are not.
                   (romacs-mail-query-within
                    thread (cl-loop for shown across romacs-mail-tree--visible
                                    unless (gethash (gethash "id" shown) romacs-mail-tree--context)
                                    collect (format "id:%S" (gethash "message_id" shown))))
                 thread)
          :with-message (let ((tree (current-buffer)) (id (gethash "id" row)))
                          (lambda (fn) (with-current-buffer tree (romacs-mail-tree--with-message fn id))))
          :stash (list :id (gethash "message_id" row) :from (gethash "from" row)
                       :to (and shown (gethash "to" shown)) :subject (gethash "subject" row)
                       :path (and shown (gethash "path" shown))
                       :tags (romacs-mail-tree--tags row) :query thread))))

;;; Commands

(defun romacs-mail-tree--move-to-index (index)
  "Move to the shown row at INDEX, or say there is none."
  (if index
      (romacs-mail-tree--goto (gethash "id" (aref romacs-mail-tree--visible index)))
    (message "No such message")))

(defun romacs-mail-tree-next-matching ()
  "Move to the next message matching the filter (any, without one)."
  (interactive nil romacs-mail-tree-mode)
  (romacs-mail-tree--move-to-index
   (romacs-mail-tree--find romacs-mail-tree--visible (romacs-mail-tree--visible-index) 1
                           #'romacs-mail-tree--matching-p)))

(defun romacs-mail-tree-previous-matching ()
  "Move to the previous message matching the filter (any, without one)."
  (interactive nil romacs-mail-tree-mode)
  (romacs-mail-tree--move-to-index
   (romacs-mail-tree--find romacs-mail-tree--visible (romacs-mail-tree--visible-index) -1
                           #'romacs-mail-tree--matching-p)))

(defun romacs-mail-tree-next-unread ()
  "Move to the next unread message."
  (interactive nil romacs-mail-tree-mode)
  (romacs-mail-tree--move-to-index
   (romacs-mail-tree--find-unread romacs-mail-tree--visible (romacs-mail-tree--visible-index) 1)))

(defun romacs-mail-tree-previous-unread ()
  "Move to the previous unread message."
  (interactive nil romacs-mail-tree-mode)
  (romacs-mail-tree--move-to-index
   (romacs-mail-tree--find-unread romacs-mail-tree--visible (romacs-mail-tree--visible-index) -1)))

(defun romacs-mail-tree-next-sibling ()
  "Move to the next reply to the same message."
  (interactive nil romacs-mail-tree-mode)
  (romacs-mail-tree--move-to-index
   (romacs-mail-tree--sibling romacs-mail-tree--visible (romacs-mail-tree--visible-index) 1)))

(defun romacs-mail-tree-previous-sibling ()
  "Move to the previous reply to the same message."
  (interactive nil romacs-mail-tree-mode)
  (romacs-mail-tree--move-to-index
   (romacs-mail-tree--sibling romacs-mail-tree--visible (romacs-mail-tree--visible-index) -1)))

(defun romacs-mail-tree-parent ()
  "Move to the message this one replies to."
  (interactive nil romacs-mail-tree-mode)
  (romacs-mail-tree--move-to-index
   (romacs-mail-tree--parent-index romacs-mail-tree--visible (romacs-mail-tree--visible-index))))

(defun romacs-mail-tree-toggle-subtree ()
  "Hide or show the replies under the message at point."
  (interactive nil romacs-mail-tree-mode)
  (let ((id (gethash "id" (romacs-mail-tree--row-at-point))))
    (when (and (not (and romacs-mail-tree--collapsed (gethash id romacs-mail-tree--collapsed)))
               (= 0 (romacs-mail-tree--fold-count romacs-mail-tree--rows id)))
      (user-error "No replies to fold"))
    (unless romacs-mail-tree--collapsed
      (setq romacs-mail-tree--collapsed (make-hash-table :test #'eql)))
    (if (gethash id romacs-mail-tree--collapsed)
        (remhash id romacs-mail-tree--collapsed)
      (puthash id t romacs-mail-tree--collapsed))
    (romacs-mail-tree--redisplay id)))

(defun romacs-mail-tree--refilter (&optional keep-id)
  "Show the rows the filter keeps, point on KEEP-ID's row, else the first match."
  (let ((keep (or keep-id (romacs-mail-tree--id-at-point))))
    (romacs-mail-tree--redisplay)
    (let* ((at (and keep (gethash keep romacs-mail-tree--index)))
           (index (if (and at (romacs-mail-tree--matching-p (aref romacs-mail-tree--visible at)))
                      at
                    (romacs-mail-tree--find romacs-mail-tree--visible -1 1 #'romacs-mail-tree--matching-p))))
      (when index (romacs-mail-tree--goto (gethash "id" (aref romacs-mail-tree--visible index))))
      ;; Typed in the minibuffer, the tree's windows keep their own points.
      (dolist (window (get-buffer-window-list nil nil t))
        (set-window-point window (point)))
      ;; As after a motion: marked now, its message in the pane once typing rests.
      (romacs-mail-tree--follow)
      (romacs-mail-tree--tell-reader)
      (force-mode-line-update))))

(defun romacs-mail-tree--set-filter (text)
  "Filter the tree by TEXT; nil or blank shows every message.
Its words go to the daemon, the tree following its answer."
  (let ((text (and text (not (string-blank-p text)) (string-trim text))))
    (unless (equal text romacs-mail-tree--filter)
      (setq romacs-mail-tree--filter text)
      (let ((words (romacs-mail-tree--text-terms text)))
        (if (and words (romacs-mail-find-capable-p "filter"))
            (romacs-mail-tree--ask-filter words)
          (setq romacs-mail-tree--found nil)
          (cl-incf romacs-mail-tree--filter-generation)
          (romacs-mail-tree--refilter)
          (romacs-mail-tree--mark-pane))))))

(defun romacs-mail-tree--ask-filter (words)
  "Ask the daemon which messages hold WORDS; filter by its answer."
  (let ((tree (current-buffer))
        (gen (cl-incf romacs-mail-tree--filter-generation)))
    (romacs-mail-tree--tell-reader t)
    (romacs-mail-request
     "filter" (romacs-agent-rpc-object "thread" romacs-mail-tree--thread-id "words" (vconcat words))
     (lambda (result err)
       (when (buffer-live-p tree)
         (with-current-buffer tree
           (when (= gen romacs-mail-tree--filter-generation)
             (let ((found (make-hash-table :test #'eql)))
               (unless err
                 (seq-doseq (m (gethash "matches" result))
                   (puthash (gethash "id" m) m found)))
               (setq romacs-mail-tree--found found))
             (romacs-mail-tree--refilter)
             (romacs-mail-tree--mark-pane))))))))

(defvar-local romacs-mail-tree--reader nil
  "The minibuffer reading this tree's filter, told how many messages match.")

(defun romacs-mail-tree--tell-reader (&optional asking)
  "Tell the filter's reader how many messages match, or `…' when ASKING."
  (when (buffer-live-p romacs-mail-tree--reader)
    (romacs-mail-find-status
     (cond (asking "…")
           ((not romacs-mail-tree--filter) "")
           (t (romacs-mail-find-count (- (length romacs-mail-tree--visible)
                                         (hash-table-count romacs-mail-tree--context))
                                      "match" "matches")))
     romacs-mail-tree--reader)))

(defun romacs-mail-tree--read-filter ()
  "Read a filter over the tree's header line, the tree following each change."
  (let ((tree (current-buffer))
        (old romacs-mail-tree--filter))
    (unwind-protect
        (condition-case nil
            (minibuffer-with-setup-hook
                (lambda ()
                  (let ((minibuffer (current-buffer)))
                    (with-current-buffer tree
                      (setq romacs-mail-tree--reader minibuffer)
                      (romacs-mail-tree--tell-reader)))
                  (add-hook 'after-change-functions
                            (lambda (&rest _)
                              (let ((text (minibuffer-contents-no-properties)))
                                (with-current-buffer tree (romacs-mail-tree--set-filter text))))
                            nil t))
              (romacs-mail-find-over-window
               (lambda () (read-from-minibuffer "Filter (words, tag:T; empty shows all): " old nil nil
                                                'romacs-mail-tree--filter-history))))
          (quit (with-current-buffer tree (romacs-mail-tree--set-filter old))
                (signal 'quit nil)))
      (when (buffer-live-p tree)
        (with-current-buffer tree (setq romacs-mail-tree--reader nil))))))

(defun romacs-mail-tree-filter (text)
  "Show the messages matching TEXT, words in the author, subject or snippet
and `tag:T', their ancestors dim for context.  Empty TEXT shows all."
  (interactive (list (romacs-mail-tree--read-filter)) romacs-mail-tree-mode)
  (romacs-mail-tree--set-filter text))

(defun romacs-mail-tree-filter-by-tag (tag)
  "Show the messages tagged TAG, read from this thread's tags."
  (interactive (list (completing-read "Filter by tag: "
                                      (delete-dups (mapcan #'romacs-mail-tree--tags
                                                           (append romacs-mail-tree--rows nil)))
                                      nil nil nil 'romacs-mail-tag-history))
               romacs-mail-tree-mode)
  (romacs-mail-tree--set-filter (concat "tag:" tag)))

(defun romacs-mail-tree-only-author ()
  "Show only the messages from the sender at point; again, show all."
  (interactive nil romacs-mail-tree-mode)
  (let ((row (romacs-mail-tree--row-at-point)))
    (setq romacs-mail-tree--only (and (not romacs-mail-tree--only) (gethash "from" row)))
    (romacs-mail-tree--refilter (gethash "id" row))))

(defun romacs-mail-tree-show-message ()
  "Show the message at point in the pane now and select the pane."
  (interactive nil romacs-mail-tree-mode)
  (setq romacs-mail-tree--wanted (romacs-mail-tree--id-at-point))
  (romacs-mail-tree--load-pane (current-buffer))
  (when-let* ((win (get-buffer-window romacs-mail-tree--pane)))
    (select-window win)))

(defun romacs-mail-tree-scroll-pane-up ()
  "Scroll the pane forward; at its end, show the next matching message."
  (interactive nil romacs-mail-tree-mode)
  (when-let* ((win (romacs-mail-tree--pane-window)))
    (when (or (pos-visible-in-window-p (with-current-buffer (window-buffer win) (point-max)) win)
              (not (with-selected-window win
                     (condition-case nil (progn (scroll-up-command) t) (end-of-buffer nil)))))
      (romacs-mail-tree-next-matching))))

(defun romacs-mail-tree-scroll-pane-down ()
  "Scroll the pane back."
  (interactive nil romacs-mail-tree-mode)
  (when-let* ((win (romacs-mail-tree--pane-window)))
    (with-selected-window win
      (condition-case nil (scroll-down-command) (beginning-of-buffer nil)))))

(defun romacs-mail-tree-next-button ()
  "Move the pane's point to its next fold or attachment."
  (interactive nil romacs-mail-tree-mode)
  (when-let* ((win (romacs-mail-tree--pane-window)))
    (with-selected-window win (romacs-mail-show-next-button))))

(defun romacs-mail-tree-reply ()
  "Reply to all recipients of the message at point."
  (interactive nil romacs-mail-tree-mode)
  (romacs-mail-tree--with-message (lambda (m) (romacs-mail-reply m t))))

(defun romacs-mail-tree-reply-sender ()
  "Reply to the sender of the message at point."
  (interactive nil romacs-mail-tree-mode)
  (romacs-mail-tree--with-message (lambda (m) (romacs-mail-reply m nil))))

(defun romacs-mail-tree-forward ()
  "Forward the message at point."
  (interactive nil romacs-mail-tree-mode)
  (romacs-mail-tree--with-message #'romacs-mail-forward))

(defun romacs-mail-tree--last-matching-p ()
  "Return non-nil when no matching message follows the one at point."
  (null (romacs-mail-tree--find romacs-mail-tree--visible (romacs-mail-tree--visible-index) 1
                                #'romacs-mail-tree--matching-p)))

(defun romacs-mail-tree-archive-message-then-next ()
  "Archive the message at point, then move to the next matching one."
  (interactive nil romacs-mail-tree-mode)
  (romacs-mail-archive)
  (unless (romacs-mail-tree--last-matching-p) (romacs-mail-tree-next-matching)))

(defun romacs-mail-tree-archive-message-then-next-or-exit ()
  "Archive the message at point, then move to the next matching one or quit."
  (interactive nil romacs-mail-tree-mode)
  (let ((last (romacs-mail-tree--last-matching-p)))
    (romacs-mail-archive)
    (if last (romacs-mail-tree-quit) (romacs-mail-tree-next-matching))))

(defun romacs-mail-tree-archive-thread ()
  "Archive every message of the thread."
  (interactive nil romacs-mail-tree-mode)
  (romacs-mail-tag-thread romacs-mail-tree--thread-id '("archived") '("inbox" "unread")))

(defun romacs-mail-tree-archive-thread-then-exit ()
  "Archive every message of the thread, then quit."
  (interactive nil romacs-mail-tree-mode)
  (romacs-mail-tree-archive-thread)
  (romacs-mail-tree-quit))

(defun romacs-mail-tree-refresh ()
  "Fetch the tree again."
  (interactive nil romacs-mail-tree-mode)
  (setq romacs-mail-tree--own-changes 0)
  (romacs-mail-tree--fetch))

(defun romacs-mail-tree--close-pane ()
  "Delete the pane's window, when it has one and is not the only window."
  (when-let* ((win (and (buffer-live-p romacs-mail-tree--pane) (get-buffer-window romacs-mail-tree--pane))))
    (unless (one-window-p) (delete-window win))))

(defun romacs-mail-tree-toggle-view ()
  "Show this thread flat, every message in one buffer."
  (interactive nil romacs-mail-tree-mode)
  (let ((thread romacs-mail-tree--thread-id))
    (romacs-mail-tree--cancel-timer)
    (romacs-mail-tree--close-pane)
    (romacs-mail-show-flat thread t)))

(defun romacs-mail-tree-quit ()
  "Close the pane and quit the tree's window."
  (interactive nil romacs-mail-tree-mode)
  (romacs-mail-tree--cancel-timer)
  (romacs-mail-tree--close-pane)
  (quit-window))

(defun romacs-mail-tree--search-here (query)
  "Remove this tree's pane, then show the search for QUERY here."
  (romacs-mail-tree--cancel-timer)
  (romacs-mail-tree--close-pane)
  (romacs-mail-search query))

(defun romacs-mail-tree-search (query)
  "Search mail for QUERY in place of this tree and its pane.
The query is read first, its threads shown as it is typed:
\\[keyboard-quit] leaves the tree and pane as they were."
  (interactive (progn (require 'romacs-mail-search)
                      (list (romacs-mail-search-read "Mail search: ")))
               romacs-mail-tree-mode)
  (romacs-mail-tree--search-here query))

(defun romacs-mail-tree-jump ()
  "Open a saved search in place of this tree and its pane.
The search is picked first: \\[keyboard-quit] leaves the tree and pane
as they were."
  (interactive nil romacs-mail-tree-mode)
  (romacs-mail-jump-with #'romacs-mail-tree--search-here))

(keymap-popup-define romacs-mail-tree-mode-map
  "Mail Tree"
  :parent romacs-list-rows-mode-map
  :group "Move"
  "n" ("Next matching" romacs-mail-tree-next-matching)
  "p" ("Previous matching" romacs-mail-tree-previous-matching)
  "N" ("Next message" romacs-list-next)
  "P" ("Previous message" romacs-list-previous)
  "}" ("Next unread" romacs-mail-tree-next-unread)
  "{" ("Previous unread" romacs-mail-tree-previous-unread)
  "]" ("Next sibling" romacs-mail-tree-next-sibling)
  "[" ("Previous sibling" romacs-mail-tree-previous-sibling)
  "^" ("Parent" romacs-mail-tree-parent)
  :group "Read"
  "RET" ("Read in pane" romacs-mail-tree-show-message)
  "SPC" ("Scroll pane / next" romacs-mail-tree-scroll-pane-up)
  "DEL" ("Scroll pane back" romacs-mail-tree-scroll-pane-down)
  "TAB" ("Next button in pane" romacs-mail-tree-next-button)
  :group "View"
  "l" ("Filter" romacs-mail-tree-filter)
  "t" ("Filter by tag" romacs-mail-tree-filter-by-tag)
  "O" ("Only this author" romacs-mail-tree-only-author)
  "H" ("Fold replies" romacs-mail-tree-toggle-subtree)
  "T" ("Flat view" romacs-mail-tree-toggle-view)
  :group "Tag"
  "a" ("Archive, next" romacs-mail-tree-archive-message-then-next)
  "x" ("Archive, next or quit" romacs-mail-tree-archive-message-then-next-or-exit)
  "A" ("Archive thread" romacs-mail-tree-archive-thread)
  "X" ("Archive thread, quit" romacs-mail-tree-archive-thread-then-exit)
  "+" ("Add tags" romacs-mail-add-tag)
  "-" ("Remove tags" romacs-mail-remove-tag)
  "*" ("Tag thread" romacs-mail-tag-all)
  "k" ("Tag menu…" romacs-mail-tag-jump)
  :group "Message"
  "d" ("Delete" romacs-mail-delete)
  "c" ("Copy…" :keymap romacs-mail-stash-map)
  "V" ("Raw message" romacs-mail-view-raw)
  "w" ("Save attachment" romacs-mail-save-attachment)
  "|" ("Pipe message" romacs-mail-pipe-message)
  :group "Compose"
  "r" ("Reply" romacs-mail-tree-reply-sender)
  "R" ("Reply all" romacs-mail-tree-reply)
  "f" ("Forward" romacs-mail-tree-forward)
  "m" ("New message" romacs-mail-compose)
  :group "Mail"
  "s" ("Search" romacs-mail-tree-search)
  "j" ("Saved search" romacs-mail-tree-jump)
  "G" ("Sync" romacs-mail-sync)
  "=" ("Refresh" romacs-mail-tree-refresh)
  "?" ("Help" romacs-mail-tree-help)
  "q" ("Quit" romacs-mail-tree-quit))
;; Keys that repeat another's command: bound, not listed in the menu.
(keymap-set romacs-mail-tree-mode-map "/" #'romacs-mail-tree-filter)
(keymap-set romacs-mail-tree-mode-map "g" #'romacs-mail-tree-refresh)

(defun romacs-mail-tree-help ()
  "Open the floating glass command menu for `romacs-mail-tree-mode'."
  (interactive nil romacs-mail-tree-mode)
  (keymap-popup romacs-mail-tree-mode-map))

(defun romacs-mail-tree--one-band ()
  "Leave the row band to `romacs-mail-tree--mark-selection': the list's
own `hl-line' moves only after a command in the tree, so a filter typed
in the minibuffer would leave it on a row point left."
  (hl-line-mode -1))

(define-derived-mode romacs-mail-tree-mode romacs-list-rows-mode "Mail-Tree"
  "Major mode for a mail thread as a tree over a message pane.
\\{romacs-mail-tree-mode-map}"
  :interactive nil
  (setq-local romacs-list-rows-columns romacs-mail-tree--columns
              truncate-string-ellipsis "…"
              romacs-mail-target-function #'romacs-mail-tree--target
              header-line-format '(:eval (romacs-mail-tree--header-line))
              romacs-list-empty-function (lambda () (propertize "Loading thread…" 'face 'romacs-mail-muted))
              revert-buffer-function (lambda (&rest _) (romacs-mail-tree-refresh)))
  (add-hook 'kill-buffer-hook #'romacs-mail-tree--cancel-timer nil t)
  (add-hook 'window-size-change-functions #'romacs-mail-tree--resized nil t)
  (add-hook 'post-command-hook #'romacs-mail-tree--follow nil t)
  (add-hook 'window-selection-change-functions #'romacs-mail-tree--focus-changed nil t)
  ;; A draw replaces the rows' text, and the marks on it with it.
  (add-hook 'romacs-list-highlight-hook #'romacs-mail-tree--mark-selection nil t))

;;;###autoload
(defun romacs-mail-tree (thread-id &optional query)
  "Show mail thread THREAD-ID as a tree over a pane with the selected message.
QUERY, the search it was found by, marks the messages it matches."
  (interactive "nThread ID: ")
  (let ((buf (get-buffer-create (format "*romacs-mail-tree: %s*" thread-id))))
    (with-current-buffer buf
      (unless (derived-mode-p 'romacs-mail-tree-mode)
        (romacs-mail-tree-mode))
      (setq romacs-mail-tree--thread-id thread-id
            romacs-mail-tree--wanted nil
            romacs-mail-tree--query (and query (not (member (string-trim query) '("" "*"))) query)
            romacs-mail-tree--query-matches nil
            romacs-mail-tree--query-terms nil
            ;; Opened anew, a buried tree forgets how it was narrowed.
            romacs-mail-tree--filter nil
            romacs-mail-tree--found nil
            romacs-mail-tree--only nil)
      (cl-incf romacs-mail-tree--filter-generation)
      (romacs-mail-tree--pane-buffer))
    (pop-to-buffer-same-window buf)
    (with-current-buffer buf
      (romacs-mail-tree--pane-window)
      (romacs-mail-tree--fetch t))
    buf))

;; A mode hook: `romacs-list-mode' turns `hl-line-mode' on after the mode's body.
(add-hook 'romacs-mail-tree-mode-hook #'romacs-mail-tree--one-band)

(provide 'romacs-mail-tree)
;;; romacs-mail-tree.el ends here
