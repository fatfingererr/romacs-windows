;;; romacs-mail-tree.el --- Mail thread tree with a message pane -*- lexical-binding: t -*-
;; SPDX-License-Identifier: GPL-3.0-or-later

;;; Commentary:
;; A thread as a tree, one row per message in reply order (the daemon's
;; `tree' request, doc/mail-protocol.org): state icons, date, the author in
;; a colour that stays with them, the reply graph, the subject where it
;; changes and a one-line snippet.  A pane below shows the selected message
;; alone (`romacs-mail-show-mode' over `show {message}'), following point
;; once motion rests.  Rows are a `romacs-rows-sequence' in a
;; `romacs-list-rows-mode' list, so `/' filters them.

;;; Code:

(require 'cl-lib)
(require 'subr-x)
(require 'keymap-popup)
(require 'romacs-mail)
(require 'romacs-mail-show)
(require 'romacs-rows)
(require 'romacs-list-rows)

(declare-function romacs-mail-compose "romacs-mail-send" (&optional to subject other-headers continue switch-function yank-action send-actions return-action))
(declare-function romacs-mail-reply "romacs-mail-send" (message &optional all))
(declare-function romacs-mail-forward "romacs-mail-send" (message))
(declare-function romacs-mail-search "romacs-mail-search" (query))

(defface romacs-mail-tree-graph '((t :inherit romacs-mail-muted))
  "Face of the reply graph in a thread tree."
  :group 'romacs-mail)

(defface romacs-mail-snippet '((t :inherit romacs-mail-muted))
  "Face of a read message's snippet in a thread tree."
  :group 'romacs-mail)

(defface romacs-mail-snippet-unread '((t :inherit default))
  "Face of an unread message's snippet in a thread tree."
  :group 'romacs-mail)

(defconst romacs-mail-tree--columns
  '(("State" 1 4)
    ("Date" 2 10 :align right)
    ("Author" 3 22)
    ("Thread" 4 nil))
  "Display columns of `romacs-mail-tree-mode'.")

(defconst romacs-mail-tree--narrow-columns
  '(("State" 1 4)
    ("Date" 2 10 :align right)
    ("Author" 3 14)
    ("Thread" 4 nil))
  "Display columns of a tree narrower than `romacs-mail-tree--narrow-width'.")

(defconst romacs-mail-tree--narrow-width 110
  "Columns under which a tree shows `romacs-mail-tree--narrow-columns'.")

(defconst romacs-mail-tree-pane-delay 0.08
  "Idle seconds before the pane follows the row at point.")

(defconst romacs-mail-tree-pane-share 0.4
  "Share of the window height the tree keeps over its pane.")

(defconst romacs-mail-tree--header-hints
  '("\\<romacs-mail-tree-mode-map>\\[romacs-mail-tree-next-unread] unread"
    "\\<romacs-mail-tree-mode-map>\\[romacs-list-rows-filter] filter"
    "\\<romacs-mail-tree-mode-map>\\[romacs-mail-tree-only-author] author"
    "\\<romacs-mail-tree-mode-map>\\[romacs-mail-tree-toggle-subtree] fold"
    "\\<romacs-mail-tree-mode-map>\\[romacs-mail-tree-toggle-view] flat"
    "\\<romacs-mail-tree-mode-map>\\[romacs-mail-tree-help] help")
  "Whole key-hint pairs shown in the tree header line as space permits.")

(defvar-local romacs-mail-tree--thread-id nil "Thread id this tree shows.")
(defvar-local romacs-mail-tree--rows nil "Vector of the daemon's row hash tables, in tree order.")
(defvar-local romacs-mail-tree--by-id nil "Hash table from message id to its row.")
(defvar-local romacs-mail-tree--visible nil "Vector of the rows shown, in order.")
(defvar-local romacs-mail-tree--index nil "Hash table from a shown message id to its index in `romacs-mail-tree--visible'.")
(defvar-local romacs-mail-tree--formatted nil
  "Vector of the shown rows as list rows, each nil until a page asks for it.")
(defvar-local romacs-mail-tree--source nil "The source of the shown rows.")
(defvar-local romacs-mail-tree--collapsed nil "Hash table of message ids whose replies are hidden.")
(defvar-local romacs-mail-tree--only nil "Sender (`from') whose messages alone show, or nil.")
(defvar-local romacs-mail-tree--pane nil "The buffer showing the selected message.")
(defvar-local romacs-mail-tree--wanted nil "Message id the pane is to show.")
(defvar-local romacs-mail-tree--timer nil "Idle timer loading the pane.")
(defvar-local romacs-mail-tree--generation 0 "Monotonic generation guarding async `tree' replies.")
(defvar-local romacs-mail-tree--own-changes 0
  "`changed' events still to come from tags this tree applied and already shows.")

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

(defun romacs-mail-tree--visible-rows (rows collapsed only)
  "Return the vector of ROWS that show: none under an id in COLLAPSED (a
hash table or nil) and, with ONLY, only those whose sender is ONLY."
  (let ((out nil) (skip nil))
    (seq-doseq (row rows)
      (let ((depth (romacs-mail-tree--depth row)))
        (when (and skip (<= depth skip)) (setq skip nil))
        (unless skip
          (when (or (null only) (equal (gethash "from" row) only))
            (push row out))
          (when (and collapsed (gethash (gethash "id" row) collapsed))
            (setq skip depth)))))
    (vconcat (nreverse out))))

(defun romacs-mail-tree--descendants (rows index)
  "Return how many rows of ROWS after INDEX reply under it."
  (let ((depth (romacs-mail-tree--depth (aref rows index)))
        (n 0) (i (1+ index)))
    (while (and (< i (length rows)) (> (romacs-mail-tree--depth (aref rows i)) depth))
      (setq n (1+ n) i (1+ i)))
    n))

(defun romacs-mail-tree--find-unread (rows from step)
  "Return the index of the first unread row of ROWS past FROM going STEP, or nil."
  (let ((i (+ from step)) (found nil))
    (while (and (not found) (>= i 0) (< i (length rows)))
      (if (romacs-mail-tree--unread-p (aref rows i)) (setq found i) (setq i (+ i step))))
    found))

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

(defun romacs-mail-tree--state-cell (unread tags)
  "Return the four-column state of a message: UNREAD, then flag or spam in TAGS."
  (concat " "
          (if unread (romacs-mail-icon 'mail-unread 'romacs-mail-unread-mark) " ")
          " "
          (cond ((member "spam" tags) (romacs-mail-icon 'mail-spam 'romacs-mail-spam-mark))
                ((member "flagged" tags) (romacs-mail-icon 'mail-flag 'romacs-mail-flag-mark))
                (t " "))))

(defun romacs-mail-tree--fit-graph (graph max-cols)
  "Return GRAPH cut to its last levels so it fits MAX-COLS, led by `┄'."
  (if (or (null max-cols) (<= (length graph) max-cols))
      graph
    (let* ((keep (* 2 (/ (1- max-cols) 2)))
           (tail (substring graph (- (length graph) keep))))
      (concat "┄" tail))))

(defun romacs-mail-tree--format-row (row date-ctx &optional hidden graph-cols)
  "Return tree ROW as a list row vector, dates per DATE-CTX.
HIDDEN, when non-nil, counts the replies folded under it; GRAPH-COLS, when
non-nil, is the most columns its reply graph takes."
  (let* ((unread (romacs-mail-tree--unread-p row))
         (from (or (gethash "from" row) ""))
         (author-face (romacs-mail-author-face from))
         (graph (romacs-mail-tree--fit-graph (or (gethash "graph" row) "") graph-cols))
         (subject (or (gethash "subject" row) ""))
         (snippet (or (gethash "snippet" row) "")))
    (vector
     (gethash "id" row)
     (romacs-mail-tree--state-cell unread (romacs-mail-tree--tags row))
     (propertize (romacs-mail-relative-date (gethash "date" row) date-ctx) 'face 'romacs-mail-date)
     (concat (romacs-mail-sender-chip from) " "
             (propertize (romacs-mail-tree--name row)
                         'face (if unread (list 'bold author-face) author-face)))
     (concat (if (string-empty-p graph) "" (propertize graph 'face 'romacs-mail-tree-graph))
             " "
             (if hidden (propertize (format "▸ %d " hidden) 'face 'romacs-mail-count) "")
             (if (eq (gethash "subject_changed" row) t)
                 (concat (propertize (if (string-empty-p subject) "(no subject)" subject)
                                     'face (if unread 'romacs-mail-subject-unread 'romacs-mail-subject))
                         "  ")
               "")
             (propertize snippet 'face (if unread 'romacs-mail-snippet-unread 'romacs-mail-snippet))))))

(defun romacs-mail-tree--summary (rows)
  "Return a plist summarising ROWS: :count, :unread, :first, :last dates,
:authors (the three names with most messages) and :others (how many more)."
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
            :others (max 0 (- (length names) 3))))))

(defun romacs-mail-tree--summary-string (summary &optional date-ctx)
  "Return SUMMARY as one line, dates per DATE-CTX.
SUMMARY is what `romacs-mail-tree--summary' returns."
  (let* ((count (plist-get summary :count))
         (unread (plist-get summary :unread))
         (first (plist-get summary :first))
         (last (plist-get summary :last))
         (others (plist-get summary :others))
         (sep (propertize " · " 'face 'romacs-mail-muted)))
    (concat
     (propertize (format "%d message%s" count (if (= count 1) "" "s")) 'face 'romacs-mail-count)
     sep
     (propertize (string-join (plist-get summary :authors) ", ") 'face 'romacs-mail-author)
     (if (> others 0) (propertize (format " +%d" others) 'face 'romacs-mail-muted) "")
     (if first
         (concat sep (propertize (if (equal (romacs-mail-relative-date first date-ctx)
                                            (romacs-mail-relative-date last date-ctx))
                                     (romacs-mail-relative-date last date-ctx)
                                   (concat (romacs-mail-relative-date first date-ctx) " – "
                                           (romacs-mail-relative-date last date-ctx)))
                                 'face 'romacs-mail-date))
       "")
     (if (> unread 0)
         (concat sep (propertize (format "%d unread" unread) 'face 'romacs-mail-unread-mark))
       ""))))

;;; Drawing

;; Rows are formatted when a page asks for them, not all at once: a long
;; thread's first rows show without formatting the rest.

(defun romacs-mail-tree--lazy-source (rows format)
  "A source over the vector ROWS, each made a list row by FORMAT when asked for.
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
             (unless (aref cache i) (aset cache i (funcall format (aref rows i))))))
         page))
     :id 0
     :key (romacs-rows-source-key inner))))

(defun romacs-mail-tree--formatter (columns width)
  "Return a function making a shown row a list row, its COLUMNS in WIDTH."
  (let ((ctx (romacs-mail-date-context))
        (collapsed romacs-mail-tree--collapsed)
        (rows romacs-mail-tree--rows)
        ;; The graph takes at most a third of what the fixed columns leave.
        (graph-cols (max 8 (/ (- width (apply #'+ (delq nil (mapcar #'caddr columns)))) 3))))
    (lambda (row)
      (romacs-mail-tree--format-row
       row ctx
       (and collapsed (gethash (gethash "id" row) collapsed)
            (romacs-mail-tree--descendants rows (cl-position row rows :test #'eq)))
       graph-cols))))

(defun romacs-mail-tree--index-visible ()
  "Map each shown message id to its index in `romacs-mail-tree--visible'."
  (let ((index (make-hash-table :test #'eql)))
    (seq-do-indexed (lambda (row i) (puthash (gethash "id" row) i index)) romacs-mail-tree--visible)
    (setq romacs-mail-tree--index index)))

(defun romacs-mail-tree--redisplay (&optional keep-id)
  "Show the rows that show, point on KEEP-ID's row when it shows."
  (setq romacs-mail-tree--visible
        (romacs-mail-tree--visible-rows romacs-mail-tree--rows romacs-mail-tree--collapsed romacs-mail-tree--only))
  (romacs-mail-tree--index-visible)
  (let ((width (romacs-list-columns (current-buffer))))
    (setq romacs-list-rows-columns (if (< width romacs-mail-tree--narrow-width)
                                       romacs-mail-tree--narrow-columns
                                     romacs-mail-tree--columns))
    (setq romacs-mail-tree--source
          (romacs-mail-tree--lazy-source romacs-mail-tree--visible
                                         (romacs-mail-tree--formatter romacs-list-rows-columns width))))
  (romacs-list-rows-show romacs-mail-tree--source)
  (when keep-id (romacs-mail-tree--goto keep-id)))

(defun romacs-mail-tree--refresh-in-place (&optional ids)
  "Draw the shown rows again from their rows' current state, each in its place.
With IDS, only the rows of those message ids changed."
  (let ((visible romacs-mail-tree--visible))
    (dotimes (i (length visible))
      (let ((row (aref visible i)))
        (when (or (null ids) (memq (gethash "id" row) ids))
          (aset visible i (gethash (gethash "id" row) romacs-mail-tree--by-id row))
          (aset romacs-mail-tree--formatted i nil)))))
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

(defun romacs-mail-tree--header-line ()
  "Build the header line of a tree buffer."
  (let* ((rows romacs-mail-tree--rows)
         (subject (or (and (> (length rows) 0) (gethash "subject" (aref rows 0))) "Loading thread…"))
         (lead (concat " " (propertize subject 'face 'romacs-mail-header-subject)))
         (summary (if (> (length rows) 0)
                      (concat "  " (romacs-mail-tree--summary-string (romacs-mail-tree--summary rows)))
                    ""))
         (only (if romacs-mail-tree--only
                   (concat "  " (propertize (concat "only " romacs-mail-tree--only) 'face 'romacs-mail-tag-flagged))
                 ""))
         (win (get-buffer-window (current-buffer)))
         (room (- (if win (window-body-width win) (frame-width))
                  (string-width lead) (string-width summary) (string-width only) 6))
         (hints (if (> room 6)
                    (romacs-mail-fit-key-hints romacs-mail-tree--header-hints room 'romacs-mail-muted)
                  "")))
    (concat lead summary only (if (string-empty-p hints) "" (concat "   " hints)))))

;;; Loading

(defun romacs-mail-tree--fetch (&optional first)
  "Fetch this tree's rows; FIRST places point on the first unread row."
  (let ((buf (current-buffer))
        (gen (cl-incf romacs-mail-tree--generation)))
    (romacs-mail-request
     "tree" (romacs-agent-rpc-object "thread" romacs-mail-tree--thread-id)
     (lambda (result err)
       (when (buffer-live-p buf)
         (with-current-buffer buf
           (when (= romacs-mail-tree--generation gen)
             (if err
                 (romacs-mail--notify (format "Tree failed: %s" (or (gethash "message" err) "error")) 'error)
               (romacs-mail-tree--apply (gethash "rows" result) first)))))))))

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
    (let ((in-place (and (not first) romacs-mail-tree--source
                         (romacs-mail-tree--same-shape-p romacs-mail-tree--rows rows))))
      (setq romacs-mail-tree--rows rows
            romacs-mail-tree--by-id by-id)
      (if in-place
          (romacs-mail-tree--refresh-in-place)
        (romacs-mail-tree--redisplay keep)
        (when first
          (let ((unread (romacs-mail-tree--find-unread romacs-mail-tree--visible -1 1)))
            (when (> (length romacs-mail-tree--visible) 0)
              (romacs-mail-tree--goto (gethash "id" (aref romacs-mail-tree--visible (or unread 0)))))
            (romacs-mail-tree--load-pane (current-buffer))))))
    (force-mode-line-update)))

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
(add-hook 'romacs-mail-reconnect-functions #'romacs-mail-tree--on-reconnect)

;;; The pane

(defun romacs-mail-tree--pane-window ()
  "Return the window showing this tree's pane, splitting one off when none does."
  (let ((pane romacs-mail-tree--pane))
    (or (get-buffer-window pane)
        (when-let* ((tree-win (get-buffer-window (current-buffer))))
          (let ((win (split-window tree-win
                                   (max 4 (round (* romacs-mail-tree-pane-share (window-total-height tree-win))))
                                   'below)))
            (set-window-buffer win pane)
            win)))))

(defun romacs-mail-tree--mark-read-locally (row)
  "Show ROW read now; the daemon's `changed' for it is then not refetched."
  (when (romacs-mail-tree--unread-p row)
    (puthash "tags" (vconcat (remove "unread" (romacs-mail-tree--tags row))) row)
    (cl-incf romacs-mail-tree--own-changes)
    (romacs-mail-tree--refresh-in-place (list (gethash "id" row)))))

(defun romacs-mail-tree--load-pane (tree)
  "Show TREE's wanted message (else the one at point) in its pane."
  (when (buffer-live-p tree)
    (with-current-buffer tree
      (setq romacs-mail-tree--timer nil)
      (let* ((id (or (romacs-mail-tree--id-at-point) romacs-mail-tree--wanted))
             (row (and id romacs-mail-tree--by-id (gethash id romacs-mail-tree--by-id))))
        (when row
          (setq romacs-mail-tree--wanted id)
          (romacs-mail-tree--pane-window)
          (romacs-mail-show-message-in romacs-mail-tree--pane romacs-mail-tree--thread-id id tree)
          (romacs-mail-tree--mark-read-locally row))))))

(defun romacs-mail-tree--follow ()
  "After a command, load the row at point into the pane once motion rests."
  (let ((id (romacs-mail-tree--id-at-point)))
    (when (and id (not (eql id romacs-mail-tree--wanted)))
      (setq romacs-mail-tree--wanted id)
      (when (timerp romacs-mail-tree--timer) (cancel-timer romacs-mail-tree--timer))
      (setq romacs-mail-tree--timer
            (run-with-idle-timer romacs-mail-tree-pane-delay nil
                                 #'romacs-mail-tree--load-pane (current-buffer))))))

(defun romacs-mail-tree-pane-step (tree n)
  "Move TREE's point N rows and show that message in its pane now."
  (when-let* ((win (get-buffer-window tree)))
    (with-selected-window win
      (romacs-list-next n)
      (setq romacs-mail-tree--wanted (romacs-mail-tree--id-at-point))
      (romacs-mail-tree--load-pane tree))))

(defun romacs-mail-tree--with-message (fn)
  "Call FN with the full message (as `show' gives it) of the row at point."
  (let* ((id (gethash "id" (romacs-mail-tree--row-at-point)))
         (pane romacs-mail-tree--pane)
         (shown (and (buffer-live-p pane)
                     (with-current-buffer pane
                       (and (eql romacs-mail-show--message-id id) (car romacs-mail-show--messages))))))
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

;;; Commands

(defun romacs-mail-tree--move-to-index (index)
  "Move to the shown row at INDEX, or say there is none."
  (if index
      (romacs-mail-tree--goto (gethash "id" (aref romacs-mail-tree--visible index)))
    (message "No such message")))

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
    (unless romacs-mail-tree--collapsed
      (setq romacs-mail-tree--collapsed (make-hash-table :test #'eql)))
    (if (gethash id romacs-mail-tree--collapsed)
        (remhash id romacs-mail-tree--collapsed)
      (puthash id t romacs-mail-tree--collapsed))
    (romacs-mail-tree--redisplay id)))

(defun romacs-mail-tree-only-author ()
  "Show only the messages from the sender at point; again, show all."
  (interactive nil romacs-mail-tree-mode)
  (let ((id (gethash "id" (romacs-mail-tree--row-at-point))))
    (setq romacs-mail-tree--only
          (and (not romacs-mail-tree--only)
               (gethash "from" (romacs-mail-tree--row-at-point))))
    (romacs-mail-tree--redisplay id)
    (force-mode-line-update)))

(defun romacs-mail-tree-show-message ()
  "Show the message at point in the pane now and select the pane."
  (interactive nil romacs-mail-tree-mode)
  (setq romacs-mail-tree--wanted (romacs-mail-tree--id-at-point))
  (romacs-mail-tree--load-pane (current-buffer))
  (when-let* ((win (get-buffer-window romacs-mail-tree--pane)))
    (select-window win)))

(defun romacs-mail-tree-scroll-pane-up ()
  "Scroll the pane forward; at its end, show the next message."
  (interactive nil romacs-mail-tree-mode)
  (let ((win (romacs-mail-tree--pane-window)))
    (if (and win (pos-visible-in-window-p (with-current-buffer romacs-mail-tree--pane (point-max)) win))
        (romacs-list-next 1)
      (when win (with-selected-window win (scroll-up-command))))))

(defun romacs-mail-tree-scroll-pane-down ()
  "Scroll the pane back."
  (interactive nil romacs-mail-tree-mode)
  (when-let* ((win (romacs-mail-tree--pane-window)))
    (with-selected-window win
      (condition-case nil (scroll-down-command) (beginning-of-buffer nil)))))

(defun romacs-mail-tree-reply ()
  "Reply to the message at point."
  (interactive nil romacs-mail-tree-mode)
  (romacs-mail-tree--with-message (lambda (m) (romacs-mail-reply m nil))))

(defun romacs-mail-tree-reply-all ()
  "Reply to all recipients of the message at point."
  (interactive nil romacs-mail-tree-mode)
  (romacs-mail-tree--with-message (lambda (m) (romacs-mail-reply m t))))

(defun romacs-mail-tree-forward ()
  "Forward the message at point."
  (interactive nil romacs-mail-tree-mode)
  (romacs-mail-tree--with-message #'romacs-mail-forward))

(defun romacs-mail-tree--tag-thread (add remove)
  "Apply ADD and REMOVE to every message of this thread."
  (romacs-mail-tag-thread romacs-mail-tree--thread-id add remove))

(defun romacs-mail-tree-archive ()
  "Archive the thread (`-inbox -unread +archived')."
  (interactive nil romacs-mail-tree-mode)
  (romacs-mail-tree--tag-thread '("archived") '("inbox" "unread")))

(defun romacs-mail-tree-delete ()
  "Mark the thread as deleted (`+deleted')."
  (interactive nil romacs-mail-tree-mode)
  (romacs-mail-tree--tag-thread '("deleted") nil))

(defun romacs-mail-tree-spam ()
  "Mark the thread as spam (`+spam -inbox')."
  (interactive nil romacs-mail-tree-mode)
  (romacs-mail-tree--tag-thread '("spam") '("inbox")))

(defun romacs-mail-tree-not-spam ()
  "Remove the `spam' tag from the thread (`-spam')."
  (interactive nil romacs-mail-tree-mode)
  (romacs-mail-tree--tag-thread nil '("spam")))

(defun romacs-mail-tree--toggle-message-tag (tag)
  "Toggle TAG on the message at point."
  (let ((row (romacs-mail-tree--row-at-point)))
    (romacs-mail-tree--with-message
     (lambda (m)
       (if (member tag (romacs-mail-tree--tags row))
           (romacs-mail-tag-message (gethash "message_id" m) nil (list tag))
         (romacs-mail-tag-message (gethash "message_id" m) (list tag) nil))))))

(defun romacs-mail-tree-toggle-flag ()
  "Toggle the `flagged' tag on the message at point."
  (interactive nil romacs-mail-tree-mode)
  (romacs-mail-tree--toggle-message-tag "flagged"))

(defun romacs-mail-tree-toggle-unread ()
  "Toggle the `unread' tag on the message at point."
  (interactive nil romacs-mail-tree-mode)
  (romacs-mail-tree--toggle-message-tag "unread"))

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
    (romacs-mail-tree--close-pane)
    (romacs-mail-show-flat thread t)))

(defun romacs-mail-tree-quit ()
  "Close the pane and quit the tree's window."
  (interactive nil romacs-mail-tree-mode)
  (romacs-mail-tree--close-pane)
  (quit-window))

(keymap-popup-define romacs-mail-tree-mode-map
  "Mail Tree"
  :parent romacs-list-rows-mode-map
  :group "Move"
  "n" ("Next message" romacs-list-next)
  "p" ("Previous message" romacs-list-previous)
  "N" ("Next unread" romacs-mail-tree-next-unread)
  "P" ("Previous unread" romacs-mail-tree-previous-unread)
  "]" ("Next sibling" romacs-mail-tree-next-sibling)
  "[" ("Previous sibling" romacs-mail-tree-previous-sibling)
  "^" ("Parent" romacs-mail-tree-parent)
  :group "Read"
  "RET" ("Read in pane" romacs-mail-tree-show-message)
  "SPC" ("Scroll pane / next" romacs-mail-tree-scroll-pane-up)
  "DEL" ("Scroll pane back" romacs-mail-tree-scroll-pane-down)
  "TAB" ("Fold replies" romacs-mail-tree-toggle-subtree)
  "/" ("Filter rows" romacs-list-rows-filter)
  "o" ("Only this author" romacs-mail-tree-only-author)
  "v" ("Flat view" romacs-mail-tree-toggle-view)
  :group "Compose"
  "r" ("Reply" romacs-mail-tree-reply)
  "R" ("Reply all" romacs-mail-tree-reply-all)
  "f" ("Forward" romacs-mail-tree-forward)
  "c" ("New message" romacs-mail-compose)
  :group "Tag"
  "a" ("Archive thread" romacs-mail-tree-archive)
  "d" ("Delete thread" romacs-mail-tree-delete)
  "!" ("Spam thread" romacs-mail-tree-spam)
  "=" ("Not spam" romacs-mail-tree-not-spam)
  "*" ("Toggle flag" romacs-mail-tree-toggle-flag)
  "u" ("Toggle unread" romacs-mail-tree-toggle-unread)
  :group "View"
  "s" ("Search" romacs-mail-search)
  "g" ("Refresh" romacs-mail-tree-refresh)
  "?" ("Help" romacs-mail-tree-help)
  "q" ("Quit" romacs-mail-tree-quit))

(defun romacs-mail-tree-help ()
  "Open the floating glass command menu for `romacs-mail-tree-mode'."
  (interactive nil romacs-mail-tree-mode)
  (keymap-popup romacs-mail-tree-mode-map))

(define-derived-mode romacs-mail-tree-mode romacs-list-rows-mode "Mail-Tree"
  "Major mode for a mail thread as a tree over a message pane.
\\{romacs-mail-tree-mode-map}"
  :interactive nil
  (setq-local romacs-list-rows-columns romacs-mail-tree--columns
              truncate-string-ellipsis "…"
              header-line-format '(:eval (romacs-mail-tree--header-line))
              romacs-list-empty-function (lambda () (propertize "Loading thread…" 'face 'romacs-mail-muted))
              revert-buffer-function (lambda (&rest _) (romacs-mail-tree-refresh)))
  (add-hook 'post-command-hook #'romacs-mail-tree--follow nil t))

;;;###autoload
(defun romacs-mail-tree (thread-id)
  "Show mail thread THREAD-ID as a tree over a pane with the selected message."
  (interactive "nThread ID: ")
  (let ((buf (get-buffer-create (format "*romacs-mail-tree: %s*" thread-id))))
    (with-current-buffer buf
      (unless (derived-mode-p 'romacs-mail-tree-mode)
        (romacs-mail-tree-mode))
      (setq romacs-mail-tree--thread-id thread-id
            romacs-mail-tree--wanted nil
            romacs-mail-tree--pane (get-buffer-create (format "*romacs-mail-message: %s*" thread-id))))
    (pop-to-buffer-same-window buf)
    (with-current-buffer buf
      (romacs-mail-tree--pane-window)
      (romacs-mail-tree--fetch t))
    buf))

(provide 'romacs-mail-tree)
;;; romacs-mail-tree.el ends here
