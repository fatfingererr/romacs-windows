;;; romacs-mail-home.el --- Mail home dashboard view -*- lexical-binding: t -*-
;; SPDX-License-Identifier: GPL-3.0-or-later

;;; Commentary:
;; The `romacs-mail' home buffer: saved searches with semantic icons,
;; key pills, live async thread counts updated in place, per-account
;; `romacs-working' sync indicators, and a `keymap-popup' help menu.

;;; Code:

(require 'cl-lib)
(require 'subr-x)
(require 'keymap-popup)
(require 'romacs-key-hint)
(require 'romacs-mail)
(require 'romacs-working)

(declare-function romacs-mail-search "romacs-mail-search" (query))
(declare-function romacs-mail-compose "romacs-mail-send" (&optional to subject other-headers continue switch-function yank-action send-actions return-action))

(defconst romacs-mail-home-buffer-name "*romacs-mail*"
  "Name of the `romacs-mail' home buffer.")

(defconst romacs-mail-home--working-cols 8
  "Width in columns of each account's `romacs-working' indicator.")

(defconst romacs-mail-home--header-cols 6
  "Width in columns of the header indexing `romacs-working' indicator.")

(defvar-local romacs-mail-home--counts nil
  "Hash table mapping saved-search query strings to integer counts or nil.")

(defvar-local romacs-mail-home--generation 0
  "Monotonic generation token guarding async replies for this buffer.")

(defvar-local romacs-mail-home--working-ids nil
  "List of `romacs-working' ids owned by this home buffer.")

(defvar-local romacs-mail-home--account-names nil
  "Ordered list of account names currently rendered in this home buffer.")

(defvar-local romacs-mail-home--index-done nil
  "Last `indexing.done' value observed, for advancing the header bead.")

(defun romacs-mail-home--account-work (state)
  "Map daemon account STATE string to a `romacs-working' state symbol."
  (pcase state
    ("syncing" 'running)
    ("failed" 'failed)
    (_ 'idle)))

(defun romacs-mail-home--stop-working ()
  "Stop all `romacs-working' indicators owned by the current home buffer."
  (dolist (id romacs-mail-home--working-ids)
    (romacs-working-stop id))
  (setq romacs-mail-home--working-ids nil))

(defun romacs-mail-home--format-summary (status)
  "Format the index summary string from daemon STATUS hash table."
  (let* ((index (and (hash-table-p status) (gethash "index" status)))
         (msgs (and (hash-table-p index) (gethash "messages" index)))
         (threads (and (hash-table-p index) (gethash "threads" index)))
         (indexing (and (hash-table-p index) (gethash "indexing" index))))
    (cond
     ((hash-table-p indexing)
      (format "indexing %s/%s" (or (gethash "done" indexing) 0)
              (or (gethash "total" indexing) 0)))
     ((and (integerp threads) (integerp msgs))
      (format "%d threads · %d messages" threads msgs))
     (t "connecting…"))))

(defun romacs-mail-home--indexing-work (status)
  "Return `running' when STATUS reports active indexing, else `idle'."
  (let ((index (and (hash-table-p status) (gethash "index" status))))
    (if (and (hash-table-p index) (hash-table-p (gethash "indexing" index)))
        'running
      'idle)))

(defun romacs-mail-home--account-entries (status)
  "Return a list of account status hash tables from STATUS or configured accounts."
  (let ((from-status (and (hash-table-p status) (gethash "accounts" status))))
    (if (and (vectorp from-status) (> (length from-status) 0))
        (append from-status nil)
      (mapcar (lambda (entry)
                (romacs-agent-rpc-object "name" (car entry) "state" "idle" "error" :null))
              romacs-mail-accounts))))

(defun romacs-mail-home--format-account-state (acc)
  "Format state and optional error string for account hash table ACC."
  (let* ((state (or (gethash "state" acc) "idle"))
         (err (gethash "error" acc))
         (face (pcase state
                 ("syncing" 'romacs-working-running)
                 ("failed" 'error)
                 (_ 'shadow))))
    (concat (propertize state 'face face)
            (if (and (stringp err) (not (string-empty-p err)))
                (concat "  " (propertize err 'face 'error))
              ""))))

(defun romacs-mail-home--insert-search-row (entry count)
  "Insert one saved-search row for ENTRY with integer COUNT or nil."
  (let* ((name (plist-get entry :name))
         (query (plist-get entry :query))
         (key (or (plist-get entry :key) " "))
         (icon-face (or (plist-get entry :face) 'romacs-icons-blue))
         (icon (romacs-mail-icon (or (plist-get entry :icon) 'mail) icon-face))
         (count-str (format "%8s" (if (integerp count) (number-to-string count) "…")))
         (name-face (if (and (integerp count) (> count 0))
                        'romacs-mail-subject-unread
                      'romacs-mail-subject))
         (start (point)))
    (insert "  "
            (propertize (format " %s " key) 'face 'romacs-popup-key)
            "  "
            (if (string-empty-p icon) " " icon)
            " "
            (propertize (format "%-18s" name)
                        'face name-face
                        'romacs-mail-home-name query)
            " "
            (propertize count-str
                        'face 'romacs-mail-count
                        'romacs-mail-home-count query)
            "\n")
    (add-text-properties start (point)
                         (list 'romacs-mail-search-query query
                               'mouse-face 'highlight))))

(defun romacs-mail-home--insert-account-row (acc)
  "Insert one account status row for ACC with a `romacs-working' indicator."
  (let* ((name (or (gethash "name" acc) ""))
         (work (romacs-mail-home--account-work (or (gethash "state" acc) "idle")))
         (wid (list 'romacs-mail-home (current-buffer) name))
         (start nil))
    (insert "  ")
    (setq start (point))
    (insert (romacs-working-still romacs-mail-home--working-cols work)
            "  "
            (propertize (format "%-16s" name) 'face 'romacs-mail-header-value)
            " "
            (propertize (romacs-mail-home--format-account-state acc)
                        'romacs-mail-home-account-state name)
            "\n")
    (push wid romacs-mail-home--working-ids)
    (romacs-working-show wid (current-buffer) start romacs-mail-home--working-cols work)))

(defun romacs-mail-home--goto-first-search ()
  "Place point on the first saved-search line, if present."
  (when-let* ((pos (text-property-not-all (point-min) (point-max) 'romacs-mail-search-query nil)))
    (goto-char pos)))

(defun romacs-mail-home--insert-header ()
  "Insert the title banner, indexing `romacs-working' thread, and summary."
  (let* ((icon (romacs-mail-icon 'mail 'romacs-mail-section))
         (hdr-work (romacs-mail-home--indexing-work romacs-mail--status))
         (hdr-wid (list 'romacs-mail-home-header (current-buffer)))
         (hdr-start nil))
    (insert (if (string-empty-p icon) "" (concat icon " "))
            (propertize "Mail" 'face 'romacs-mail-header-subject)
            "  ")
    (setq hdr-start (point))
    (insert (romacs-working-still romacs-mail-home--header-cols hdr-work)
            "  "
            (propertize (romacs-mail-home--format-summary romacs-mail--status)
                        'face 'shadow
                        'romacs-mail-home-summary t)
            "\n\n")
    (push hdr-wid romacs-mail-home--working-ids)
    (romacs-working-show hdr-wid (current-buffer) hdr-start romacs-mail-home--header-cols hdr-work)))

(defun romacs-mail-home--build (&optional keep-query)
  "Build the `romacs-mail' home buffer layout from scratch.
Preserves point on KEEP-QUERY when given, else starts on the first search."
  (let ((inhibit-read-only t)
        (accounts (romacs-mail-home--account-entries romacs-mail--status)))
    (romacs-mail-home--stop-working)
    (with-silent-modifications
      (erase-buffer)
      (romacs-mail-home--insert-header)
      (insert (propertize "Saved searches" 'face 'romacs-mail-section) "\n")
      (dolist (entry romacs-mail-saved-searches)
        (romacs-mail-home--insert-search-row
         entry (and romacs-mail-home--counts
                    (gethash (plist-get entry :query) romacs-mail-home--counts))))
      (insert "\n" (propertize "Accounts" 'face 'romacs-mail-section) "\n")
      (setq romacs-mail-home--account-names
            (mapcar (lambda (a) (or (gethash "name" a) "")) accounts))
      (if accounts
          (dolist (acc accounts) (romacs-mail-home--insert-account-row acc))
        (insert "  " (propertize "No accounts configured (use `romacs-mail-account')" 'face 'shadow) "\n"))
      (insert "\n"
              (romacs-key-hint
               "\\<romacs-mail-home-mode-map>\\[romacs-mail-search] search · \\[romacs-mail-compose] compose · \\[romacs-mail-home-refresh] refresh · \\[romacs-mail-home-sync] sync · \\[romacs-mail-home-help] help · \\[quit-window] quit"
               'shadow)
              "\n"))
    (if-let* ((span (and keep-query (romacs-mail-home--find-span 'romacs-mail-search-query keep-query))))
        (goto-char (car span))
      (romacs-mail-home--goto-first-search))))

;;; In-place updates

(defun romacs-mail-home--find-span (prop value)
  "Find (START . END) of the first span where PROP equals VALUE, or nil."
  (let ((pos (point-min)) (found nil))
    (while (and (< pos (point-max)) (not found))
      (if (equal (get-text-property pos prop) value)
          (setq found (cons pos (or (next-single-property-change pos prop) (point-max))))
        (setq pos (or (next-single-property-change pos prop) (point-max)))))
    found))

(defun romacs-mail-home--replace-span (prop value new-text)
  "Replace the text of the span where PROP equals VALUE with NEW-TEXT in place."
  (when-let* ((span (romacs-mail-home--find-span prop value)))
    (let ((inhibit-read-only t)
          (keep (text-properties-at (car span))))
      (with-silent-modifications
        (save-excursion
          (goto-char (car span))
          (delete-region (car span) (cdr span))
          (let ((s (point)))
            (insert new-text)
            (put-text-property s (point) prop value)
            (when-let* ((q (plist-get keep 'romacs-mail-search-query)))
              (add-text-properties s (point) (list 'romacs-mail-search-query q 'mouse-face 'highlight)))))))))

(defun romacs-mail-home--update-count (query count)
  "Update saved-search QUERY's displayed COUNT and name weight in place."
  (romacs-mail-home--replace-span
   'romacs-mail-home-count query
   (propertize (format "%8s" (if (integerp count) (number-to-string count) "…"))
               'face 'romacs-mail-count))
  (when-let* ((span (romacs-mail-home--find-span 'romacs-mail-home-name query)))
    (let ((inhibit-read-only t))
      (with-silent-modifications
        (put-text-property (car span) (cdr span) 'face
                           (if (and (integerp count) (> count 0))
                               'romacs-mail-subject-unread
                             'romacs-mail-subject))))))

(defun romacs-mail-home--update-status (status)
  "Update header and account indicators in place from STATUS."
  (let* ((accounts (romacs-mail-home--account-entries status))
         (names (mapcar (lambda (a) (or (gethash "name" a) "")) accounts)))
    (if (not (equal names romacs-mail-home--account-names))
        (romacs-mail-home--build (get-text-property (pos-bol) 'romacs-mail-search-query))
      (let* ((hdr-wid (list 'romacs-mail-home-header (current-buffer)))
             (hdr-work (romacs-mail-home--indexing-work status))
             (index (and (hash-table-p status) (gethash "index" status)))
             (indexing (and (hash-table-p index) (gethash "indexing" index)))
             (done (and (hash-table-p indexing) (gethash "done" indexing))))
        (romacs-working-set hdr-wid hdr-work)
        (when (and (eq hdr-work 'running) (integerp done) (not (eql done romacs-mail-home--index-done)))
          (setq romacs-mail-home--index-done done)
          (romacs-working-advance hdr-wid))
        (romacs-mail-home--replace-span
         'romacs-mail-home-summary t
         (propertize (romacs-mail-home--format-summary status) 'face 'shadow))
        (dolist (acc accounts)
          (let* ((name (or (gethash "name" acc) ""))
                 (work (romacs-mail-home--account-work (or (gethash "state" acc) "idle")))
                 (wid (list 'romacs-mail-home (current-buffer) name)))
            (romacs-working-set wid work)
            (when (eq work 'running) (romacs-working-advance wid))
            (romacs-mail-home--replace-span
             'romacs-mail-home-account-state name
             (romacs-mail-home--format-account-state acc))))))))

;;; Async requests and hooks

(defun romacs-mail-home--fetch-counts ()
  "Request live thread counts asynchronously for every saved search."
  (let ((buf (current-buffer))
        (gen (cl-incf romacs-mail-home--generation)))
    (dolist (entry romacs-mail-saved-searches)
      (let ((query (plist-get entry :query)))
        (romacs-mail-request
         "count" (romacs-agent-rpc-object "query" query
                                          "utc_offset" (or (car (current-time-zone)) 0))
         (lambda (result err)
           (when (and (not err) (hash-table-p result) (buffer-live-p buf))
             (with-current-buffer buf
               (when (= romacs-mail-home--generation gen)
                 (let ((n (gethash "count" result)))
                   (puthash query n romacs-mail-home--counts)
                   (romacs-mail-home--update-count query n)))))))))))

(defun romacs-mail-home--fetch-status ()
  "Request current daemon status asynchronously."
  (let ((buf (current-buffer)))
    (romacs-mail-request
     "status" (romacs-agent-rpc-object)
     (lambda (result err)
       (when (and (not err) (hash-table-p result) (buffer-live-p buf))
         (setq romacs-mail--status result)
         (with-current-buffer buf
           (romacs-mail-home--update-status result)))))))

(defun romacs-mail-home--on-status (params)
  "Update any live home buffer in place when a `status' event arrives."
  (when-let* ((buf (get-buffer romacs-mail-home-buffer-name)))
    (when (buffer-live-p buf)
      (with-current-buffer buf
        (when (derived-mode-p 'romacs-mail-home-mode)
          (romacs-mail-home--update-status params))))))

(defun romacs-mail-home--on-changed (_params)
  "Refresh saved-search counts when the home buffer is visible."
  (when-let* ((buf (get-buffer romacs-mail-home-buffer-name)))
    (when (and (buffer-live-p buf) (get-buffer-window buf 'visible))
      (with-current-buffer buf
        (when (derived-mode-p 'romacs-mail-home-mode)
          (romacs-mail-home--fetch-counts))))))

(defun romacs-mail-home--on-reconnect ()
  "Refresh any live home buffer after the daemon reconnects."
  (when-let* ((buf (get-buffer romacs-mail-home-buffer-name)))
    (when (buffer-live-p buf)
      (with-current-buffer buf
        (when (derived-mode-p 'romacs-mail-home-mode)
          (romacs-mail-home-refresh))))))

(add-hook 'romacs-mail-status-functions #'romacs-mail-home--on-status)
(add-hook 'romacs-mail-changed-functions #'romacs-mail-home--on-changed)
(add-hook 'romacs-mail-reconnect-functions #'romacs-mail-home--on-reconnect)

;;; Commands

(defun romacs-mail-home-open-at-point ()
  "Open the saved search on the current line."
  (interactive nil romacs-mail-home-mode)
  (if-let* ((query (get-text-property (pos-bol) 'romacs-mail-search-query)))
      (romacs-mail-search query)
    (user-error "No saved search on this line")))

(defun romacs-mail-home-next ()
  "Move to the next saved search line."
  (interactive nil romacs-mail-home-mode)
  (let ((start (point)))
    (forward-line 1)
    (while (and (not (eobp)) (not (get-text-property (pos-bol) 'romacs-mail-search-query)))
      (forward-line 1))
    (unless (get-text-property (pos-bol) 'romacs-mail-search-query)
      (goto-char start))))

(defun romacs-mail-home-previous ()
  "Move to the previous saved search line."
  (interactive nil romacs-mail-home-mode)
  (let ((start (point)))
    (forward-line -1)
    (while (and (not (bobp)) (not (get-text-property (pos-bol) 'romacs-mail-search-query)))
      (forward-line -1))
    (unless (get-text-property (pos-bol) 'romacs-mail-search-query)
      (goto-char start))))

(defun romacs-mail-home-refresh ()
  "Refresh saved-search counts and daemon sync status."
  (interactive nil romacs-mail-home-mode)
  (romacs-mail-home--fetch-status)
  (romacs-mail-home--fetch-counts))

(defun romacs-mail-home-sync ()
  "Ask the daemon to sync all configured accounts in the background."
  (interactive nil romacs-mail-home-mode)
  (romacs-mail--notify "Syncing mail…" nil 'mail-inbox 'romacs-working-running)
  (romacs-mail-request
   "sync" (romacs-agent-rpc-object)
   (lambda (_res err)
     (when err
       (romacs-mail--notify
        (format "Sync failed: %s" (or (gethash "message" err) "error"))
        'error)))))

(keymap-popup-define romacs-mail-home-mode-map
  "Mail"
  :parent special-mode-map
  :group "Navigate"
  "RET" ("Open search" romacs-mail-home-open-at-point)
  "n" ("Next search" romacs-mail-home-next)
  "p" ("Previous search" romacs-mail-home-previous)
  "s" ("New search" romacs-mail-search)
  :group "Actions"
  "c" ("Compose" romacs-mail-compose)
  "g" ("Refresh" romacs-mail-home-refresh)
  "G" ("Sync all accounts" romacs-mail-home-sync)
  "?" ("Help" romacs-mail-home-help)
  "q" ("Quit" quit-window))

(defun romacs-mail-home-help ()
  "Open the floating glass command menu for `romacs-mail-home-mode'."
  (interactive nil romacs-mail-home-mode)
  (keymap-popup romacs-mail-home-mode-map))

(defun romacs-mail-home--bind-searches ()
  "Install a local keymap binding each saved search's `:key'."
  (let ((map (make-sparse-keymap)))
    (set-keymap-parent map romacs-mail-home-mode-map)
    (dolist (entry romacs-mail-saved-searches)
      (when-let* ((key (plist-get entry :key))
                  (query (plist-get entry :query)))
        (define-key map (kbd key)
                    (lambda ()
                      (interactive)
                      (romacs-mail-search query)))))
    (use-local-map map)))

(define-derived-mode romacs-mail-home-mode special-mode "Mail"
  "Major mode for the `romacs-mail' home dashboard.
\\{romacs-mail-home-mode-map}"
  :interactive nil
  (setq-local romacs-mail-home--counts (make-hash-table :test #'equal)
              truncate-lines t
              hl-line-face 'romacs-list-row
              revert-buffer-function (lambda (&rest _) (romacs-mail-home-refresh)))
  (hl-line-mode 1)
  (add-hook 'kill-buffer-hook #'romacs-mail-home--stop-working nil t)
  (add-hook 'change-major-mode-hook #'romacs-mail-home--stop-working nil t)
  (romacs-mail-home--bind-searches))

;;;###autoload
(defun romacs-mail ()
  "Open the built-in Romacs mail home dashboard."
  (interactive)
  (let ((buf (get-buffer-create romacs-mail-home-buffer-name)))
    (with-current-buffer buf
      (unless (derived-mode-p 'romacs-mail-home-mode)
        (romacs-mail-home-mode))
      (romacs-mail-home--bind-searches)
      (romacs-mail-home--build)
      (romacs-mail-home-refresh))
    (pop-to-buffer-same-window buf)))

(provide 'romacs-mail-home)
;;; romacs-mail-home.el ends here
