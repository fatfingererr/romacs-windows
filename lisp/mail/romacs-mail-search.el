;;; romacs-mail-search.el --- Paged mail thread search view -*- lexical-binding: t -*-
;; SPDX-License-Identifier: GPL-3.0-or-later

;;; Commentary:
;; Thread list view built on `romacs-list-rows-mode' and `romacs-rows-sql'.
;; The daemon compiles a query into SQL (`from', `where', `args') which is
;; passed unchanged to `romacs-rows-sql' over the read-only SQLite index.

;;; Code:

(require 'cl-lib)
(require 'subr-x)
(require 'keymap-popup)
(require 'romacs-key-hint)
(require 'romacs-mail)
(require 'romacs-working)
(require 'romacs-rows)
(require 'romacs-list-rows)

(declare-function romacs-mail-show "romacs-mail-show" (thread-id))
(declare-function romacs-mail-compose "romacs-mail-send" (&optional to subject other-headers continue switch-function yank-action send-actions return-action))
(declare-function romacs-mail-reply "romacs-mail-send" (message &optional all))
(declare-function romacs-mail-forward "romacs-mail-send" (message))

(defconst romacs-mail-search--sql-columns
  '("newest" "subject" "authors" "total" "unread" "tags" "attach")
  "Thread columns selected from the daemon's SQL relation (doc/mail-protocol.org).")

(defconst romacs-mail-search--columns
  '(("State" 1 8)
    ("Date" 2 10 :align right)
    ("Thread" 4 nil))
  "Display columns of `romacs-mail-search-mode'.")

(defconst romacs-mail-search--subject-col 40
  "Fixed display column where every row's subject is anchored via `:align-to'.")

(defconst romacs-mail-search--header-hints
  '("\\<romacs-mail-search-mode-map>\\[romacs-mail-search-show-thread] open"
    "\\<romacs-mail-search-mode-map>\\[romacs-mail-search-archive] archive"
    "\\<romacs-mail-search-mode-map>\\[romacs-mail-search-delete] delete"
    "\\<romacs-mail-search-mode-map>\\[romacs-list-rows-filter] filter"
    "\\<romacs-mail-search-mode-map>\\[romacs-mail-search] search"
    "\\<romacs-mail-search-mode-map>\\[romacs-mail-search-help] help")
  "Whole key-hint pairs shown in the search header line as space permits.")

(defconst romacs-mail-search--state-tags
  '("unread" "flagged" "replied" "attachment")
  "Tags already rendered as state glyphs and hidden from tag chips.")

(defvar-local romacs-mail-search--query nil
  "Query string displayed by this search buffer.")

(defvar-local romacs-mail-search--source nil
  "Wrapped `romacs-rows-source' currently shown in this search buffer.")

(defvar-local romacs-mail-search--generation 0
  "Monotonic generation guarding async `search' replies for this buffer.")

(defvar-local romacs-mail-search--search-id nil
  "Materialized `search_results' slot id for this buffer, or nil for direct views.")

;;; Pure row formatting

(defun romacs-mail-search--query-tags (query)
  "Return positive `tag:NAME' values searched by QUERY."
  (let ((tags nil)
        (pos 0)
        (q (or query "")))
    (while (string-match "\\(?:\\`\\|[[:space:](\"]\\)tag:\\([^[:space:])\"]+\\)" q pos)
      (let ((tag (match-string 1 q)))
        (unless (member tag tags) (push tag tags)))
      (setq pos (match-end 0)))
    (nreverse tags)))

(defun romacs-mail-search--hidden-tags (query)
  "Return tags hidden from search chips for QUERY."
  (append romacs-mail-search--state-tags (romacs-mail-search--query-tags query)))

(defun romacs-mail-search--state-cell (unread-p tags attach)
  "Build fixed-slot state icon string from UNREAD-P, TAGS list and ATTACH flag.
Starts with a default-face space so column 0 keeps baseline cursor alignment."
  (concat
   " "
   (if unread-p (romacs-mail-icon 'mail-unread 'romacs-mail-unread-mark) " ")
   " "
   (cond
    ((member "spam" tags) (romacs-mail-icon 'mail-spam 'romacs-mail-spam-mark))
    ((member "flagged" tags) (romacs-mail-icon 'mail-flag 'romacs-mail-flag-mark))
    (t " "))
   " "
   (if (member "replied" tags) (romacs-mail-icon 'mail-replied 'romacs-mail-replied-mark) " ")
   " "
   (if (or (and (integerp attach) (> attach 0)) (member "attachment" tags))
       (romacs-mail-icon 'mail-attach 'romacs-mail-attach-mark)
     " ")))

(defun romacs-mail-search--truncate-px (text max-px)
  "Truncate TEXT so its pixel width does not exceed MAX-PX, using `…'."
  (if (<= (string-pixel-width text) max-px)
      text
    (let* ((ell-px (string-pixel-width "…"))
           (target (max 0 (- max-px ell-px)))
           (lo 0)
           (hi (length text)))
      (while (< lo hi)
        (let ((mid (/ (+ lo hi 1) 2)))
          (if (<= (string-pixel-width (substring text 0 mid)) target)
              (setq lo mid)
            (setq hi (1- mid)))))
      (concat (substring text 0 lo) "…"))))

(defun romacs-mail-search--fit-subject (subject count-str budget char-px)
  "Fit SUBJECT and COUNT-STR within BUDGET columns (using CHAR-PX when graphic)."
  (let* ((cnt-w (string-width count-str))
         (subj-budget (max 4 (- budget cnt-w)))
         (fitted (if (and char-px (> char-px 0) (fboundp 'string-pixel-width))
                     (let ((max-px (max char-px (- (* budget char-px)
                                                   (string-pixel-width count-str)))))
                       (romacs-mail-search--truncate-px subject max-px))
                   (romacs-mail-truncate-width subject subj-budget))))
    (concat fitted count-str)))

(defun romacs-mail-search--format-row (raw sql-key &optional date-ctx hidden width char-px)
  "Convert RAW SQL thread row and SQL-KEY into a formatted display row vector.
DATE-CTX is from `romacs-mail-date-context', HIDDEN lists omitted tags,
WIDTH is the target row width in columns, and CHAR-PX is the font cell width."
  (let* ((id (nth 0 raw))
         (newest (nth 1 raw))
         (subject (or (nth 2 raw) "(no subject)"))
         (authors (or (nth 3 raw) ""))
         (total (or (nth 4 raw) 1))
         (unread (or (nth 5 raw) 0))
         (tags (split-string (or (nth 6 raw) "") " " t))
         (attach (or (nth 7 raw) 0))
         (unread-p (or (and (integerp unread) (> unread 0)) (member "unread" tags)))
         (avail (max 24 (- (or width 100) romacs-mail-search--subject-col)))
         (tags-str (romacs-mail-format-tags-bounded
                    tags (or hidden romacs-mail-search--state-tags)
                    (min 28 (max 10 (/ avail 3)))))
         (tags-w (string-width tags-str))
         (subj-budget (max 10 (- avail (if (> tags-w 0) (+ tags-w 3) 1))))
         (count-str (if (and (integerp total) (> total 1))
                        (propertize (format " (%d)" total) 'face 'romacs-mail-count)
                      ""))
         (author-fit (propertize (romacs-mail-truncate-width authors 17)
                                 'face (if unread-p 'romacs-mail-author 'romacs-mail-author-read)))
         (subj-styled (propertize subject 'face (if unread-p 'romacs-mail-subject-unread 'romacs-mail-subject)))
         (subj-fit (romacs-mail-search--fit-subject subj-styled count-str subj-budget char-px))
         (subj-anchor (propertize " " 'display `(space :align-to ,romacs-mail-search--subject-col)))
         (body-cell (concat author-fit subj-anchor subj-fit
                            (if (> tags-w 0)
                                (concat (propertize " " 'display `(space :align-to (- right ,(+ tags-w 1))))
                                        tags-str)
                              "")))
         (meta (list :id id :newest newest :subject subject :authors authors
                     :total total :unread unread :tags tags :attach attach)))
    (vector id
            (romacs-mail-search--state-cell unread-p tags attach)
            (propertize (romacs-mail-relative-date newest date-ctx) 'face 'romacs-mail-date)
            author-fit
            body-cell
            tags-str
            meta
            sql-key)))

(defun romacs-mail-search--buffer-metrics (buf)
  "Return (WIDTH . CHAR-PX) for search buffer BUF."
  (let* ((win (and (buffer-live-p buf) (get-buffer-window buf)))
         (width (if (buffer-live-p buf) (romacs-list-columns buf) 100))
         (char-px (and win (display-graphic-p (window-frame win))
                       (window-font-width win))))
    (cons width char-px)))

(defun romacs-mail-search--format-page (page key-fn &optional buf hidden)
  "Return PAGE with its `:rows' formatted using KEY-FN for BUF and HIDDEN tags."
  (let* ((raw-rows (plist-get page :rows))
         (start (or (plist-get page :start) 0))
         (n (plist-get page :n))
         (slice (if n (seq-subseq raw-rows start (+ start n))
                  (if (> start 0) (seq-subseq raw-rows start) raw-rows)))
         (date-ctx (romacs-mail-date-context))
         (metrics (romacs-mail-search--buffer-metrics buf))
         (first-key (plist-get page :first))
         (idx 0)
         (formatted (vconcat
                     (mapcar (lambda (raw)
                               (prog1 (romacs-mail-search--format-row
                                       raw (funcall key-fn raw first-key idx)
                                       date-ctx hidden (car metrics) (cdr metrics))
                                 (setq idx (1+ idx))))
                             slice))))
    (list :rows formatted
          :first (plist-get page :first)
          :last (plist-get page :last)
          :less (plist-get page :less)
          :more (plist-get page :more)
          :stamp (plist-get page :stamp))))

(defun romacs-mail-search--wrap-source (sql-source &optional query)
  "Wrap `romacs-rows-sql' SQL-SOURCE to yield formatted mail thread rows for QUERY."
  (let ((key-fn (romacs-rows-source-key sql-source))
        (buf (current-buffer))
        (hidden (romacs-mail-search--hidden-tags (or query romacs-mail-search--query))))
    (romacs-rows-source
     (lambda (view anchor n land)
       (let ((page (romacs-rows-ask
                    sql-source view anchor n
                    (lambda (p) (funcall land (romacs-mail-search--format-page p key-fn buf hidden))))))
         (if (romacs-rows-page-p page)
             (romacs-mail-search--format-page page key-fn buf hidden)
           page)))
     :id 0
     :key (lambda (row &rest _) (aref row 7))
     :cancel (lambda (ticket) (romacs-rows-cancel sql-source ticket)))))

;;; Query loading and live updates

(defun romacs-mail-search--header-line ()
  "Build the header line string for the current search buffer."
  (let* ((icon (romacs-mail-icon 'search 'romacs-mail-section))
         (busy (or (null romacs-mail-search--source) (romacs-mail-syncing-p)))
         (indicator (if busy (concat " " (romacs-working-still 4 'running)) ""))
         (lead (concat (if (string-empty-p icon) " " (concat " " icon " "))
                       (propertize (or romacs-mail-search--query "") 'face 'romacs-mail-header-subject)
                       indicator))
         (win (get-buffer-window (current-buffer)))
         (room (- (if win (window-body-width win) (frame-width)) (string-width lead) 5))
         (hints (if (> room 6)
                    (romacs-mail-fit-key-hints romacs-mail-search--header-hints room 'romacs-mail-muted)
                  "")))
    (if (string-empty-p hints) lead (concat lead "   " hints))))

(defun romacs-mail-search--apply-reply (result)
  "Show SQL search RESULT (`from', `where', `args') in the current buffer."
  (let* ((db (romacs-mail-index-db))
         (from (gethash "from" result))
         (raw-where (gethash "where" result))
         (where (and (stringp raw-where) (not (string-empty-p raw-where)) raw-where))
         (raw-args (gethash "args" result))
         (args (and raw-args (not (eq raw-args :null)) (append raw-args nil))))
    (unless db
      (error "Mail SQLite index is not open"))
    (let* ((sql-source (romacs-rows-sql db
                                        :from from
                                        :columns romacs-mail-search--sql-columns
                                        :id "id"
                                        :order '(("newest" . desc) ("id" . asc))
                                        :where where
                                        :args args))
           (source (romacs-mail-search--wrap-source sql-source))
           (sid (gethash "search" result)))
      (setq romacs-mail-search--source source
            romacs-mail-search--search-id (and (integerp sid) sid))
      (romacs-list-rows-show source))))

(defun romacs-mail-search--run (query)
  "Run daemon `search' for QUERY in the current search buffer."
  (let* ((buf (current-buffer))
         (gen (cl-incf romacs-mail-search--generation))
         (utc-offset (or (car (current-time-zone)) 0))
         (params (if (integerp romacs-mail-search--search-id)
                     (romacs-agent-rpc-object "query" query
                                              "utc_offset" utc-offset
                                              "replace" romacs-mail-search--search-id)
                   (romacs-agent-rpc-object "query" query
                                            "utc_offset" utc-offset))))
    (setq romacs-mail-search--query query)
    (force-mode-line-update)
    (romacs-mail-request
     "search" params
     (lambda (result err)
       (when (buffer-live-p buf)
         (with-current-buffer buf
           (when (= romacs-mail-search--generation gen)
             (if err
                 (romacs-mail--notify
                  (format "Search error: %s" (or (gethash "message" err) "unknown"))
                  'error)
               (romacs-mail-search--apply-reply result)))))))))

(defun romacs-mail-search--on-changed (params)
  "Notify every live search buffer that thread rows in PARAMS changed.
Direct views refresh via `romacs-rows-changed'; materialized views re-run
`search' with `replace' so archived or deleted rows leave the list."
  (let ((ids (let ((v (and (hash-table-p params) (gethash "threads" params))))
               (and (vectorp v) (append v nil)))))
    (dolist (buf (buffer-list))
      (when (buffer-live-p buf)
        (with-current-buffer buf
          (when (and (derived-mode-p 'romacs-mail-search-mode)
                     romacs-mail-search--source)
            (if (and (integerp romacs-mail-search--search-id)
                     romacs-mail-search--query)
                (romacs-mail-search--run romacs-mail-search--query)
              (romacs-rows-changed romacs-mail-search--source ids))))))))

(defun romacs-mail-search--on-status (_params)
  "Refresh header-line busy indicators on open search buffers."
  (dolist (buf (buffer-list))
    (when (and (buffer-live-p buf)
               (with-current-buffer buf (derived-mode-p 'romacs-mail-search-mode)))
      (with-current-buffer buf (force-mode-line-update)))))

(defun romacs-mail-search--on-reconnect ()
  "Re-run searches in all open search buffers after daemon reconnect."
  (dolist (buf (buffer-list))
    (when (buffer-live-p buf)
      (with-current-buffer buf
        (when (and (derived-mode-p 'romacs-mail-search-mode)
                   romacs-mail-search--query)
          (romacs-mail-search-refresh))))))

(add-hook 'romacs-mail-changed-functions #'romacs-mail-search--on-changed)
(add-hook 'romacs-mail-status-functions #'romacs-mail-search--on-status)
(add-hook 'romacs-mail-reconnect-functions #'romacs-mail-search--on-reconnect)

;;; Row inspection and actions

(defun romacs-mail-search--current-meta ()
  "Return the metadata plist of the thread row at point, or signal `user-error'."
  (let* ((row (romacs-list-row))
         (cells (and row (plist-get row :cells))))
    (unless (and (vectorp cells) (>= (length cells) 7))
      (user-error "No thread on this line"))
    (aref cells 6)))

(defun romacs-mail-search--tag-thread (add remove)
  "Apply ADD and REMOVE tag lists to the thread at point."
  (romacs-mail-tag-thread (plist-get (romacs-mail-search--current-meta) :id) add remove))

(defun romacs-mail-search-show-thread ()
  "Open the thread at point in `romacs-mail-show-mode'."
  (interactive nil romacs-mail-search-mode)
  (romacs-mail-show (plist-get (romacs-mail-search--current-meta) :id)))

(defun romacs-mail-search-archive ()
  "Archive the thread at point (`-inbox -unread +archived')."
  (interactive nil romacs-mail-search-mode)
  (romacs-mail-search--tag-thread '("archived") '("inbox" "unread")))

(defun romacs-mail-search-delete ()
  "Mark the thread at point as deleted (`+deleted')."
  (interactive nil romacs-mail-search-mode)
  (romacs-mail-search--tag-thread '("deleted") nil))

(defun romacs-mail-search-spam ()
  "Mark the thread at point as spam (`+spam -inbox')."
  (interactive nil romacs-mail-search-mode)
  (romacs-mail-search--tag-thread '("spam") '("inbox")))

(defun romacs-mail-search-not-spam ()
  "Remove the `spam' tag from the thread at point (`-spam')."
  (interactive nil romacs-mail-search-mode)
  (romacs-mail-search--tag-thread nil '("spam")))

(defun romacs-mail-search-toggle-unread ()
  "Toggle the `unread' tag on the thread at point."
  (interactive nil romacs-mail-search-mode)
  (let* ((meta (romacs-mail-search--current-meta))
         (unread-p (or (> (or (plist-get meta :unread) 0) 0)
                       (member "unread" (plist-get meta :tags)))))
    (if unread-p
        (romacs-mail-search--tag-thread nil '("unread"))
      (romacs-mail-search--tag-thread '("unread") nil))))

(defun romacs-mail-search-toggle-flag ()
  "Toggle the `flagged' tag on the thread at point."
  (interactive nil romacs-mail-search-mode)
  (let ((tags (plist-get (romacs-mail-search--current-meta) :tags)))
    (if (member "flagged" tags)
        (romacs-mail-search--tag-thread nil '("flagged"))
      (romacs-mail-search--tag-thread '("flagged") nil))))

(defun romacs-mail-search-add-tag (tag)
  "Prompt for TAG and add it to the thread at point."
  (interactive "sAdd tag: " romacs-mail-search-mode)
  (let ((clean (string-trim tag)))
    (when (string-empty-p clean) (user-error "Tag cannot be empty"))
    (romacs-mail-search--tag-thread (list (string-remove-prefix "+" clean)) nil)))

(defun romacs-mail-search-remove-tag ()
  "Prompt for an existing tag and remove it from the thread at point."
  (interactive nil romacs-mail-search-mode)
  (let* ((tags (plist-get (romacs-mail-search--current-meta) :tags))
         (tag (completing-read "Remove tag: " tags nil nil)))
    (when (string-empty-p (string-trim tag)) (user-error "Tag cannot be empty"))
    (romacs-mail-search--tag-thread nil (list (string-remove-prefix "-" (string-trim tag))))))

(defun romacs-mail-search-refresh ()
  "Re-run the current search query."
  (interactive nil romacs-mail-search-mode)
  (when romacs-mail-search--query
    (romacs-mail-search--run romacs-mail-search--query)))

(defun romacs-mail-search--with-last-message (action)
  "Fetch the thread at point asynchronously and pass its last message to ACTION."
  (require 'romacs-mail-send)
  (let ((id (plist-get (romacs-mail-search--current-meta) :id)))
    (romacs-mail-request
     "show" (romacs-agent-rpc-object "thread" id)
     (lambda (result err)
       (if err
           (romacs-mail--notify (format "Show failed: %s" (or (gethash "message" err) "error")) 'error)
         (let* ((msgs (and (hash-table-p result) (gethash "messages" result)))
                (last-msg (and (vectorp msgs) (> (length msgs) 0) (aref msgs (1- (length msgs))))))
           (if last-msg
               (funcall action last-msg)
             (romacs-mail--notify "Thread has no messages" 'error))))))))

(defun romacs-mail-search-reply ()
  "Reply to the last message in the thread at point."
  (interactive nil romacs-mail-search-mode)
  (romacs-mail-search--with-last-message (lambda (m) (romacs-mail-reply m nil))))

(defun romacs-mail-search-reply-all ()
  "Reply to all recipients of the last message in the thread at point."
  (interactive nil romacs-mail-search-mode)
  (romacs-mail-search--with-last-message (lambda (m) (romacs-mail-reply m t))))

(defun romacs-mail-search-forward ()
  "Forward the last message in the thread at point."
  (interactive nil romacs-mail-search-mode)
  (romacs-mail-search--with-last-message #'romacs-mail-forward))

;;; Mode and entry point

(keymap-popup-define romacs-mail-search-mode-map
  "Mail Search"
  :parent romacs-list-rows-mode-map
  :group "Read"
  "RET" ("Open thread" romacs-mail-search-show-thread)
  "s" ("New search" romacs-mail-search)
  "/" ("Filter rows" romacs-list-rows-filter)
  "g" ("Refresh" romacs-mail-search-refresh)
  :group "Tag"
  "a" ("Archive" romacs-mail-search-archive)
  "d" ("Delete" romacs-mail-search-delete)
  "!" ("Spam" romacs-mail-search-spam)
  "=" ("Not spam" romacs-mail-search-not-spam)
  "u" ("Toggle unread" romacs-mail-search-toggle-unread)
  "*" ("Toggle flag" romacs-mail-search-toggle-flag)
  "+" ("Add tag" romacs-mail-search-add-tag)
  "-" ("Remove tag" romacs-mail-search-remove-tag)
  :group "Compose"
  "c" ("New message" romacs-mail-compose)
  "r" ("Reply" romacs-mail-search-reply)
  "R" ("Reply all" romacs-mail-search-reply-all)
  "f" ("Forward" romacs-mail-search-forward)
  :group "View"
  "?" ("Help" romacs-mail-search-help)
  "q" ("Quit" quit-window))

(defun romacs-mail-search-help ()
  "Open the floating glass command menu for `romacs-mail-search-mode'."
  (interactive nil romacs-mail-search-mode)
  (keymap-popup romacs-mail-search-mode-map))

(define-derived-mode romacs-mail-search-mode romacs-list-rows-mode "Mail-Search"
  "Major mode for paged mail thread search results.
\\{romacs-mail-search-mode-map}"
  :interactive nil
  (setq-local romacs-list-rows-columns romacs-mail-search--columns
              truncate-string-ellipsis "…"
              header-line-format '(:eval (romacs-mail-search--header-line))
              romacs-list-empty-function (lambda () (propertize "No matching threads." 'face 'romacs-mail-muted))
              revert-buffer-function (lambda (&rest _) (romacs-mail-search-refresh))))

;;;###autoload
(defun romacs-mail-search (query)
  "Search mail threads matching QUERY."
  (interactive "sMail search: ")
  (let* ((q (string-trim query))
         (q (if (string-empty-p q) "*" q))
         (buf (get-buffer-create (format "*romacs-mail-search: %s*" q))))
    (with-current-buffer buf
      (unless (derived-mode-p 'romacs-mail-search-mode)
        (romacs-mail-search-mode))
      (romacs-mail-search--run q))
    (pop-to-buffer-same-window buf)))

(provide 'romacs-mail-search)
;;; romacs-mail-search.el ends here
