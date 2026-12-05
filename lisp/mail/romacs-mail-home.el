;;; romacs-mail-home.el --- Mail home dashboard view -*- lexical-binding: t -*-
;; SPDX-License-Identifier: GPL-3.0-or-later

;;; Commentary:
;; The `romacs-mail' home buffer: saved searches with icons and live async
;; thread counts, plus per-account sync status rendered with `romacs-working'.

;;; Code:

(require 'cl-lib)
(require 'subr-x)
(require 'romacs-mail)
(require 'romacs-working)

(declare-function romacs-mail-search "romacs-mail-search" (query))
(declare-function romacs-mail-compose "romacs-mail-send" (&optional to subject other-headers continue switch-function yank-action send-actions return-action))

(defconst romacs-mail-home-buffer-name "*romacs-mail*"
  "Name of the `romacs-mail' home buffer.")

(defconst romacs-mail-home--working-cols 8
  "Width in columns of each account's `romacs-working' indicator.")

(defvar-local romacs-mail-home--counts nil
  "Hash table mapping saved-search query strings to integer counts or nil.")

(defvar-local romacs-mail-home--generation 0
  "Monotonic generation token guarding async replies for this buffer.")

(defvar-local romacs-mail-home--working-ids nil
  "List of `romacs-working' ids owned by this home buffer.")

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

(defun romacs-mail-home--insert-search-row (entry count)
  "Insert one saved-search row for ENTRY with integer COUNT or nil."
  (let* ((name (plist-get entry :name))
         (query (plist-get entry :query))
         (key (or (plist-get entry :key) " "))
         (icon (romacs-mail-icon (or (plist-get entry :icon) 'mail) 'romacs-mail-unread-mark))
         (count-str (if (integerp count) (number-to-string count) "…"))
         (name-face (if (and (integerp count) (> count 0))
                        'romacs-mail-subject-unread
                      'romacs-mail-subject))
         (line (format "  %s  %s %-18s %8s\n"
                       (propertize (format "[%s]" key) 'face 'help-key-binding)
                       (if (string-empty-p icon) " " icon)
                       (propertize name 'face name-face)
                       (propertize count-str 'face 'romacs-mail-count))))
    (insert (propertize line
                        'romacs-mail-search-query query
                        'mouse-face 'highlight))))

(defun romacs-mail-home--account-entries (status)
  "Return a list of account status hash tables from STATUS or configured accounts."
  (let ((from-status (and (hash-table-p status) (gethash "accounts" status))))
    (if (and (vectorp from-status) (> (length from-status) 0))
        (append from-status nil)
      (mapcar (lambda (entry)
                (romacs-agent-rpc-object "name" (car entry) "state" "idle" "error" :null))
              romacs-mail-accounts))))

(defun romacs-mail-home--insert-account-row (acc)
  "Insert one account status row for ACC and attach its `romacs-working' thread."
  (let* ((name (or (gethash "name" acc) ""))
         (state (or (gethash "state" acc) "idle"))
         (err (gethash "error" acc))
         (work (romacs-mail-home--account-work state))
         (wid (list 'romacs-mail-home (current-buffer) name))
         (start nil))
    (insert "  ")
    (setq start (copy-marker (point)))
    (insert (romacs-working-still romacs-mail-home--working-cols work))
    (insert (format "  %-16s %s"
                    (propertize name 'face 'romacs-mail-header-value)
                    (propertize state 'face (pcase state
                                              ("syncing" 'romacs-working-running)
                                              ("failed" 'error)
                                              (_ 'shadow)))))
    (when (and (stringp err) (not (string-empty-p err)))
      (insert "  " (propertize err 'face 'error)))
    (insert "\n")
    (push wid romacs-mail-home--working-ids)
    (romacs-working-show wid (current-buffer) start romacs-mail-home--working-cols work)))

(defun romacs-mail-home--render ()
  "Render the `romacs-mail' home buffer from cached counts and status."
  (let ((inhibit-read-only t)
        (line (line-number-at-pos))
        (icon (romacs-mail-icon 'mail 'romacs-mail-section)))
    (romacs-mail-home--stop-working)
    (erase-buffer)
    (insert (if (string-empty-p icon) "" (concat icon " "))
            (propertize "Mail" 'face 'romacs-mail-header-subject)
            "  "
            (propertize (romacs-mail-home--format-summary romacs-mail--status)
                        'face 'shadow)
            "\n\n")
    (insert (propertize "Saved searches" 'face 'romacs-mail-section) "\n")
    (dolist (entry romacs-mail-saved-searches)
      (romacs-mail-home--insert-search-row
       entry (and romacs-mail-home--counts
                  (gethash (plist-get entry :query) romacs-mail-home--counts))))
    (insert "\n" (propertize "Accounts" 'face 'romacs-mail-section) "\n")
    (let ((accounts (romacs-mail-home--account-entries romacs-mail--status)))
      (if accounts
          (dolist (acc accounts) (romacs-mail-home--insert-account-row acc))
        (insert "  " (propertize "No accounts configured (use `romacs-mail-account')" 'face 'shadow) "\n")))
    (insert "\n"
            (propertize
             (substitute-command-keys
              "\\[romacs-mail-search] search  \\[romacs-mail-compose] compose  \\[romacs-mail-home-refresh] refresh  \\[romacs-mail-home-sync] sync  \\[quit-window] quit")
             'face 'shadow)
            "\n")
    (goto-char (point-min))
    (forward-line (max 0 (1- line)))))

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
                 (puthash query (gethash "count" result) romacs-mail-home--counts)
                 (romacs-mail-home--render))))))))))

(defun romacs-mail-home--fetch-status ()
  "Request current daemon status asynchronously."
  (let ((buf (current-buffer)))
    (romacs-mail-request
     "status" (romacs-agent-rpc-object)
     (lambda (result err)
       (when (and (not err) (hash-table-p result) (buffer-live-p buf))
         (setq romacs-mail--status result)
         (with-current-buffer buf
           (romacs-mail-home--render)))))))

(defun romacs-mail-home--on-status (_params)
  "Re-render any live home buffer when a `status' event arrives."
  (when-let* ((buf (get-buffer romacs-mail-home-buffer-name)))
    (when (buffer-live-p buf)
      (with-current-buffer buf
        (when (derived-mode-p 'romacs-mail-home-mode)
          (romacs-mail-home--render))))))

(defun romacs-mail-home--on-changed (_params)
  "Refresh saved-search counts when a `changed' event arrives."
  (when-let* ((buf (get-buffer romacs-mail-home-buffer-name)))
    (when (buffer-live-p buf)
      (with-current-buffer buf
        (when (derived-mode-p 'romacs-mail-home-mode)
          (romacs-mail-home--fetch-counts))))))

(add-hook 'romacs-mail-status-functions #'romacs-mail-home--on-status)
(add-hook 'romacs-mail-changed-functions #'romacs-mail-home--on-changed)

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
  (romacs-mail--notify "Syncing mail…")
  (romacs-mail-request
   "sync" (romacs-agent-rpc-object)
   (lambda (_res err)
     (when err
       (romacs-mail--notify
        (format "Sync failed: %s" (or (gethash "message" err) "error"))
        'error)))))

(defvar-keymap romacs-mail-home-mode-map
  :doc "Keymap for `romacs-mail-home-mode'."
  :parent special-mode-map
  "RET" #'romacs-mail-home-open-at-point
  "n" #'romacs-mail-home-next
  "p" #'romacs-mail-home-previous
  "s" #'romacs-mail-search
  "c" #'romacs-mail-compose
  "g" #'romacs-mail-home-refresh
  "G" #'romacs-mail-home-sync)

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
              revert-buffer-function (lambda (&rest _) (romacs-mail-home-refresh)))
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
      (romacs-mail-home--render)
      (romacs-mail-home-refresh))
    (pop-to-buffer-same-window buf)))

(provide 'romacs-mail-home)
;;; romacs-mail-home.el ends here
