;;; romacs-mail-search.el --- Paged mail thread search view -*- lexical-binding: t -*-
;; SPDX-License-Identifier: GPL-3.0-or-later

;;; Commentary:
;; Thread list view built on `romacs-list-rows-mode' and `romacs-rows-sql'.
;; The daemon compiles a query into SQL (`from', `where', `args') which is
;; passed unchanged to `romacs-rows-sql' over the read-only SQLite index.

;;; Code:

(require 'cl-lib)
(require 'subr-x)
(require 'romacs-mail)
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
  '(("State" 1 3)
    ("Date" 2 10 :align right)
    ("Authors" 3 18)
    ("Subject" 4 fill)
    ("Tags" 5 18))
  "Display columns of `romacs-mail-search-mode'.")

(defvar-local romacs-mail-search--query nil
  "Query string displayed by this search buffer.")

(defvar-local romacs-mail-search--source nil
  "Wrapped `romacs-rows-source' currently shown in this search buffer.")

(defvar-local romacs-mail-search--generation 0
  "Monotonic generation guarding async `search' replies for this buffer.")

(defvar-local romacs-mail-search--search-id nil
  "Materialized `search_results' slot id for this buffer, or nil for direct views.")

;;; Pure row formatting

(defun romacs-mail-search--state-cell (unread-p tags attach)
  "Build the state icon string from UNREAD-P, TAGS list and ATTACH flag."
  (concat
   (if unread-p (romacs-mail-icon 'mail-unread 'romacs-mail-unread-mark) " ")
   (if (member "flagged" tags) (romacs-mail-icon 'mail-flag 'romacs-mail-flag-mark) "")
   (if (or (and (integerp attach) (> attach 0)) (member "attachment" tags))
       (romacs-mail-icon 'mail-attach 'romacs-mail-attach-mark)
     "")
   (if (member "spam" tags) (romacs-mail-icon 'mail-spam 'romacs-mail-spam-mark) "")))

(defun romacs-mail-search--format-row (raw sql-key &optional now)
  "Convert RAW SQL thread row and SQL-KEY into a formatted display row vector.
NOW is Unix seconds for relative date formatting (default current time)."
  (let* ((id (nth 0 raw))
         (newest (nth 1 raw))
         (subject (or (nth 2 raw) "(no subject)"))
         (authors (or (nth 3 raw) ""))
         (total (or (nth 4 raw) 1))
         (unread (or (nth 5 raw) 0))
         (tags (split-string (or (nth 6 raw) "") " " t))
         (attach (or (nth 7 raw) 0))
         (unread-p (or (and (integerp unread) (> unread 0)) (member "unread" tags)))
         (subj-str (concat (propertize subject 'face (if unread-p 'romacs-mail-subject-unread 'romacs-mail-subject))
                           (if (and (integerp total) (> total 1))
                               (propertize (format " (%d)" total) 'face 'romacs-mail-count)
                             "")))
         (meta (list :id id :newest newest :subject subject :authors authors
                     :total total :unread unread :tags tags :attach attach)))
    (vector id
            (romacs-mail-search--state-cell unread-p tags attach)
            (propertize (romacs-mail-relative-date newest now) 'face 'romacs-mail-date)
            (propertize authors 'face (if unread-p 'romacs-mail-author 'romacs-mail-author-read))
            subj-str
            (romacs-mail-format-tags tags)
            meta
            sql-key)))

(defun romacs-mail-search--format-page (page key-fn)
  "Return PAGE with its `:rows' formatted using KEY-FN."
  (let* ((raw-rows (plist-get page :rows))
         (start (or (plist-get page :start) 0))
         (n (plist-get page :n))
         (slice (if n (seq-subseq raw-rows start (+ start n))
                  (if (> start 0) (seq-subseq raw-rows start) raw-rows)))
         (now (float-time))
         (first-key (plist-get page :first))
         (idx 0)
         (formatted (vconcat
                     (mapcar (lambda (raw)
                               (prog1 (romacs-mail-search--format-row
                                       raw (funcall key-fn raw first-key idx) now)
                                 (setq idx (1+ idx))))
                             slice))))
    (list :rows formatted
          :first (plist-get page :first)
          :last (plist-get page :last)
          :less (plist-get page :less)
          :more (plist-get page :more)
          :stamp (plist-get page :stamp))))

(defun romacs-mail-search--wrap-source (sql-source)
  "Wrap `romacs-rows-sql' SQL-SOURCE to yield formatted mail thread rows."
  (let* ((key-fn (romacs-rows-source-key sql-source))
         (wrapped (romacs-rows-source
                   (lambda (view anchor n land)
                     (let ((page (romacs-rows-ask
                                  sql-source view anchor n
                                  (lambda (p) (funcall land (romacs-mail-search--format-page p key-fn))))))
                       (if (romacs-rows-page-p page)
                           (romacs-mail-search--format-page page key-fn)
                         page)))
                   :id 0
                   :key (lambda (row &rest _) (aref row 7))
                   :cancel (lambda (ticket) (romacs-rows-cancel sql-source ticket)))))
    (romacs-rows-listen sql-source wrapped
                        (lambda (ids) (romacs-rows-changed wrapped ids)))
    wrapped))

;;; Query loading and live updates

(defun romacs-mail-search--header-line ()
  "Build the header line string for the current search buffer."
  (let ((icon (romacs-mail-icon 'search 'romacs-mail-section)))
    (concat (if (string-empty-p icon) " " (concat " " icon " "))
            (propertize (or romacs-mail-search--query "") 'face 'romacs-mail-header-subject)
            "   "
            (propertize (substitute-command-keys
                         "\\[romacs-mail-search-show-thread] open  \\[romacs-mail-search-archive] archive  \\[romacs-mail-search-delete] delete  \\[romacs-list-rows-filter] filter  \\[romacs-mail-search] search  \\[romacs-mail-compose] compose")
                        'face 'shadow))))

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
    (setq romacs-mail-search--query query
          header-line-format (romacs-mail-search--header-line))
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

(add-hook 'romacs-mail-changed-functions #'romacs-mail-search--on-changed)

;;; Row inspection and actions

(defun romacs-mail-search--current-meta ()
  "Return the metadata plist of the thread row at point, or signal `user-error'."
  (let* ((row (romacs-list-row))
         (cells (and row (plist-get row :cells))))
    (unless (and (vectorp cells) (>= (length cells) 7))
      (user-error "No thread on this line"))
    (aref cells 6)))

(defun romacs-mail-search--tag-thread (add remove)
  "Apply ADD and REMOVE tag lists to the thread at point via the daemon."
  (let* ((meta (romacs-mail-search--current-meta))
         (id (plist-get meta :id)))
    (romacs-mail-request
     "tag" (romacs-agent-rpc-object
            "query" (format "thread:%d" id)
            "add" (vconcat add)
            "remove" (vconcat remove))
     (lambda (_res err)
       (when err
         (romacs-mail--notify
          (format "Tag failed: %s" (or (gethash "message" err) "error"))
          'error))))))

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

(defvar-keymap romacs-mail-search-mode-map
  :doc "Keymap for `romacs-mail-search-mode'."
  :parent romacs-list-rows-mode-map
  "RET" #'romacs-mail-search-show-thread
  "a" #'romacs-mail-search-archive
  "d" #'romacs-mail-search-delete
  "!" #'romacs-mail-search-spam
  "=" #'romacs-mail-search-not-spam
  "u" #'romacs-mail-search-toggle-unread
  "*" #'romacs-mail-search-toggle-flag
  "+" #'romacs-mail-search-add-tag
  "-" #'romacs-mail-search-remove-tag
  "s" #'romacs-mail-search
  "g" #'romacs-mail-search-refresh
  "c" #'romacs-mail-compose
  "r" #'romacs-mail-search-reply
  "R" #'romacs-mail-search-reply-all
  "f" #'romacs-mail-search-forward)

(define-derived-mode romacs-mail-search-mode romacs-list-rows-mode "Mail-Search"
  "Major mode for paged mail thread search results.
\\{romacs-mail-search-mode-map}"
  :interactive nil
  (setq-local romacs-list-rows-columns romacs-mail-search--columns
              romacs-list-empty-function (lambda () (propertize "No matching threads." 'face 'shadow))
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
