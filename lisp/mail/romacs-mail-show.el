;;; romacs-mail-show.el --- Mail thread viewer -*- lexical-binding: t -*-
;; SPDX-License-Identifier: GPL-3.0-or-later

;;; Commentary:
;; Thread view for `romacs-mail': messages oldest first, collapsed except
;; unread ones and the last, full-width theme-derived header strips, sender
;; initial chips, tag chips, clickable attachments via `part', cached GNU
;; mm-decode/EPG decryption/verification, and live `changed' refreshes.

;;; Code:

(require 'cl-lib)
(require 'subr-x)
(require 'keymap-popup)
(require 'romacs-key-hint)
(require 'romacs-list)
(require 'romacs-mail)

(declare-function mm-dissect-buffer "mm-decode" (&optional no-strict-mime loose-mime from))
(declare-function mm-destroy-parts "mm-decode" (handles))
(declare-function mm-get-part "mm-decode" (handle &optional no-cache))
(declare-function shr-render-region "shr" (begin end &optional buffer))
(declare-function romacs-mail-compose "romacs-mail-send" (&optional to subject other-headers continue switch-function yank-action send-actions return-action))
(declare-function romacs-mail-reply "romacs-mail-send" (message &optional all))
(declare-function romacs-mail-forward "romacs-mail-send" (message))
(declare-function romacs-mail-search "romacs-mail-search" (query))

(defvar mm-verify-option)
(defvar mm-decrypt-option)
(defvar shr-width)
(defvar shr-max-width)
(defvar shr-use-fonts)

(defvar-local romacs-mail-show--thread-id nil
  "Integer thread id displayed in this buffer.")

(defvar-local romacs-mail-show--messages nil
  "List of message hash tables currently displayed, oldest first.")

(defvar-local romacs-mail-show--expanded nil
  "Hash table mapping message id to non-nil when expanded.")

(defvar-local romacs-mail-show--body-cache nil
  "Hash table caching decoded body plists (:text :sig-status :sig-info) by msg id.")

(defvar-local romacs-mail-show--generation 0
  "Monotonic generation guarding async `show' replies for this buffer.")

;;; Pure helpers and crypto decoding

(defun romacs-mail-show--msg-tags (msg)
  "Return the list of tag strings on message hash table MSG."
  (let ((tags (gethash "tags" msg)))
    (and (vectorp tags) (append tags nil))))

(defun romacs-mail-show--initial-expanded (messages)
  "Return a hash table of initially expanded message ids for MESSAGES.
Unread messages and the last message start expanded; others start collapsed."
  (let ((table (make-hash-table :test #'eql))
        (last-idx (1- (length messages)))
        (idx 0))
    (dolist (msg messages table)
      (let ((id (gethash "id" msg))
            (unread-p (member "unread" (romacs-mail-show--msg-tags msg))))
        (when (or unread-p (= idx last-idx))
          (puthash id t table)))
      (setq idx (1+ idx)))))

(defun romacs-mail-show--any-unread-p (messages)
  "Return non-nil when any message in MESSAGES carries the `unread' tag."
  (cl-some (lambda (msg) (member "unread" (romacs-mail-show--msg-tags msg)))
           messages))

(defun romacs-mail-show--html-to-text (html)
  "Render HTML string to plain text using `shr', falling back to tag stripping."
  (with-temp-buffer
    (insert html)
    (if (and (fboundp 'libxml-parse-html-region) (require 'shr nil t))
        (let ((shr-width 78)
              (shr-max-width 78)
              (shr-use-fonts nil))
          (shr-render-region (point-min) (point-max)))
      (goto-char (point-min))
      (while (re-search-forward "<[^>]+>" nil t)
        (replace-match "" t t)))
    (string-trim (buffer-string))))

(defun romacs-mail-show--find-part-by-prefix (handle prefix)
  "Find the first MIME leaf handle in HANDLE whose media type starts with PREFIX."
  (cond
   ((null handle) nil)
   ((stringp (car handle))
    (cl-some (lambda (sub) (romacs-mail-show--find-part-by-prefix sub prefix))
             (cdr handle)))
   ((bufferp (car handle))
    (let ((type (car-safe (nth 1 handle))))
      (and (stringp type) (string-prefix-p prefix type t) handle)))
   ((listp handle)
    (cl-some (lambda (sub) (romacs-mail-show--find-part-by-prefix sub prefix))
             handle))))

(defun romacs-mail-show--extract-part-text (handles)
  "Extract display text from MIME HANDLES, preferring text/plain over text/html."
  (let* ((plain (romacs-mail-show--find-part-by-prefix handles "text/plain"))
         (html (and (not plain) (romacs-mail-show--find-part-by-prefix handles "text/html")))
         (part (or plain html))
         (raw (and part (mm-get-part part)))
         (text (and (stringp raw)
                    (if (multibyte-string-p raw) raw (decode-coding-string raw 'utf-8)))))
    (cond ((not (stringp text)) nil)
          (html (romacs-mail-show--html-to-text text))
          (t text))))

(defun romacs-mail-show--classify-sig (sec-error info)
  "Classify EPG verification SEC-ERROR and INFO as `good', `bad' or `unknown'."
  (cond
   (sec-error 'bad)
   ((not (stringp info)) 'unknown)
   ((string-match-p "\\b\\(Bad\\|Failed\\|Corrupted\\|Expired\\|Revoked\\)\\b" info) 'bad)
   ((string-match-p "\\b\\(Good\\|OK\\)\\b" info) 'good)
   (t 'unknown)))

(defun romacs-mail-show--verify-status (handles)
  "Inspect MIME HANDLES for EPG verification status: (STATUS . INFO)."
  (cond
   ((null handles) (cons 'unknown nil))
   ((stringp (car handles))
    (let* ((ctl (car handles))
           (sec-err (get-text-property 0 'sec-error ctl))
           (info (get-text-property 0 'gnus-info ctl))
           (own (romacs-mail-show--classify-sig sec-err info)))
      (if (not (eq own 'unknown))
          (cons own info)
        (or (cl-some (lambda (sub)
                       (let ((res (romacs-mail-show--verify-status sub)))
                         (and (not (eq (car res) 'unknown)) res)))
                     (cdr handles))
            (cons 'unknown info)))))
   ((listp handles)
    (or (cl-some (lambda (sub)
                   (let ((res (romacs-mail-show--verify-status sub)))
                     (and (not (eq (car res) 'unknown)) res)))
                 handles)
        (cons 'unknown nil)))
   (t (cons 'unknown nil))))

(defun romacs-mail-show--decode-crypto (path)
  "Decode an encrypted or signed RFC 5322 message at PATH via mm-decode/EPG.
Normalizes CRLF to LF and returns (:text :sig-status :sig-info)."
  (when (and (stringp path) (file-readable-p path))
    (require 'mm-decode)
    (condition-case nil
        (with-temp-buffer
          (let ((coding-system-for-read 'no-conversion)
                (mm-verify-option 'always)
                (mm-decrypt-option 'always)
                (handles nil))
            (insert-file-contents path)
            (goto-char (point-min))
            (while (search-forward "\r\n" nil t)
              (replace-match "\n" t t))
            (unwind-protect
                (progn
                  (setq handles (mm-dissect-buffer t))
                  (pcase-let ((`(,status . ,info) (romacs-mail-show--verify-status handles)))
                    (list :text (romacs-mail-show--extract-part-text handles)
                          :sig-status status
                          :sig-info info)))
              (when handles (mm-destroy-parts handles)))))
      (error nil))))

(defun romacs-mail-show--compute-body-data (msg)
  "Compute (:text :sig-status :sig-info) for message hash table MSG."
  (let* ((body (gethash "body" msg))
         (body-file (gethash "body_file" msg))
         (path (gethash "path" msg))
         (crypto-p (or (eq (gethash "encrypted" msg) t)
                       (eq (gethash "signed" msg) t)))
         (crypto (and crypto-p (romacs-mail-show--decode-crypto path)))
         (text (or (plist-get crypto :text)
                   (and (stringp body) body)
                   (and (stringp body-file) (file-readable-p body-file)
                        (with-temp-buffer
                          (insert-file-contents body-file)
                          (buffer-string)))
                   "")))
    (list :text text
          :sig-status (or (plist-get crypto :sig-status) 'unknown)
          :sig-info (plist-get crypto :sig-info))))

(defun romacs-mail-show--message-data (msg &optional decode-if-needed)
  "Return cached body plist for MSG, decoding once when DECODE-IF-NEEDED."
  (let ((id (gethash "id" msg)))
    (or (and romacs-mail-show--body-cache (gethash id romacs-mail-show--body-cache))
        (when decode-if-needed
          (let ((data (romacs-mail-show--compute-body-data msg)))
            (when romacs-mail-show--body-cache
              (puthash id data romacs-mail-show--body-cache))
            data)))))

(defun romacs-mail-show-resolve-body (msg)
  "Return decoded plain-text body for message hash table MSG, using cache if live."
  (plist-get (or (romacs-mail-show--message-data msg t)
                 (romacs-mail-show--compute-body-data msg))
             :text))

;;; Rendering

(defun romacs-mail-show--sig-face (sig-status)
  "Return the semantic face for EPG verification SIG-STATUS."
  (pcase sig-status
    ('good 'success)
    ('bad 'error)
    (_ 'shadow)))

(defun romacs-mail-show--crypto-badges (msg sig-status)
  "Return encrypted/signed icon badges for MSG reflecting real SIG-STATUS."
  (concat
   (if (eq (gethash "encrypted" msg) t)
       (concat " " (romacs-mail-icon 'mail-encrypted 'romacs-mail-flag-mark))
     "")
   (if (eq (gethash "signed" msg) t)
       (concat " " (romacs-mail-icon 'mail-signed (romacs-mail-show--sig-face sig-status)))
     "")))

(defun romacs-mail-show--insert-header (msg expanded sig-status)
  "Insert the full-width summary header strip for MSG."
  (let* ((id (gethash "id" msg))
         (from (or (gethash "from" msg) ""))
         (date (romacs-mail-relative-date (gethash "date" msg)))
         (tags (romacs-mail-show--msg-tags msg))
         (atts (gethash "attachments" msg))
         (att-count (if (vectorp atts) (length atts) 0))
         (start (point)))
    (insert (if expanded " ▾ " " ▸ ")
            (romacs-mail-sender-chip from) " "
            (propertize from 'face (if (member "unread" tags)
                                       'romacs-mail-subject-unread
                                     'romacs-mail-author))
            "  "
            (propertize date 'face 'romacs-mail-date)
            (romacs-mail-show--crypto-badges msg sig-status))
    (when (> att-count 0)
      (insert "  "
              (romacs-mail-icon 'mail-attach 'romacs-mail-attach-mark)
              (propertize (format " %d" att-count) 'face 'romacs-mail-count)))
    (when tags
      (insert "  " (romacs-mail-format-tags tags)))
    (insert "\n")
    (add-face-text-property start (point) 'romacs-mail-header-strip t)
    (add-text-properties start (point)
                         (list 'romacs-mail-header t
                               'romacs-mail-message msg
                               'romacs-mail-message-id id
                               'mouse-face 'highlight))))

(defun romacs-mail-show--insert-field (label value)
  "Insert a message detail header line for LABEL and VALUE when non-empty."
  (when (and (stringp value) (not (string-empty-p value)))
    (insert "  "
            (propertize (concat label ": ") 'face 'romacs-mail-header-label)
            (propertize value 'face 'romacs-mail-header-value)
            "\n")))

(defun romacs-mail-show--insert-attachments (msg)
  "Insert interactive attachment rows for MSG."
  (let ((atts (gethash "attachments" msg))
        (msg-id (gethash "id" msg)))
    (when (and (vectorp atts) (> (length atts) 0))
      (seq-doseq (att atts)
        (let* ((part (gethash "part" att))
               (name (or (gethash "name" att) (format "part-%s" part)))
               (ctype (or (gethash "type" att) "application/octet-stream"))
               (size (gethash "size" att))
               (size-str (if (integerp size) (file-size-human-readable size) ""))
               (icon (romacs-mail-icon 'mail-attach 'romacs-mail-attachment))
               (start (point)))
          (insert "  "
                  (if (string-empty-p icon) "" (concat icon " "))
                  (propertize name 'face 'romacs-mail-attachment)
                  "  "
                  (propertize (format "%s (%s)" ctype size-str) 'face 'shadow)
                  "\n")
          (add-text-properties start (point)
                               (list 'romacs-mail-attachment
                                     (list :message msg-id :part part :name name)
                                     'mouse-face 'highlight)))))))

(defun romacs-mail-show--insert-body (text)
  "Insert message body TEXT, highlighting quoted lines."
  (dolist (line (split-string text "\n"))
    (if (string-prefix-p ">" (string-trim-left line))
        (insert (propertize line 'face 'romacs-mail-quoted) "\n")
      (insert line "\n"))))

(defun romacs-mail-show--rule ()
  "Return a window-width horizontal rule string in `romacs-list-rule'."
  (let* ((win (get-buffer-window (current-buffer)))
         (width (max 20 (1- (if win (window-body-width win) (frame-width))))))
    (propertize (make-string width ?─) 'face 'romacs-list-rule)))

(defun romacs-mail-show--insert-message (msg)
  "Insert MSG into the thread buffer according to its expanded state."
  (let* ((id (gethash "id" msg))
         (expanded (gethash id romacs-mail-show--expanded))
         (data (romacs-mail-show--message-data msg expanded))
         (sig-status (plist-get data :sig-status))
         (sig-info (plist-get data :sig-info))
         (start (point)))
    (romacs-mail-show--insert-header msg expanded sig-status)
    (when expanded
      (romacs-mail-show--insert-field "To" (gethash "to" msg))
      (romacs-mail-show--insert-field "Cc" (gethash "cc" msg))
      (when (and (stringp sig-info) (not (string-empty-p sig-info)))
        (insert "  "
                (propertize "Signature: " 'face 'romacs-mail-header-label)
                (propertize sig-info 'face (romacs-mail-show--sig-face sig-status))
                "\n"))
      (romacs-mail-show--insert-attachments msg)
      (insert "\n")
      (romacs-mail-show--insert-body (or (plist-get data :text) ""))
      (insert "\n"))
    (insert (romacs-mail-show--rule) "\n")
    (put-text-property start (point) 'romacs-mail-message msg)
    (put-text-property start (point) 'romacs-mail-message-id id)))

(defun romacs-mail-show--render (&optional keep-id)
  "Render all messages in `romacs-mail-show--messages', keeping point on KEEP-ID."
  (let* ((inhibit-read-only t)
         (target-id (or keep-id (get-text-property (point) 'romacs-mail-message-id)))
         (subject (or (and romacs-mail-show--messages
                           (gethash "subject" (car romacs-mail-show--messages)))
                      "(no subject)")))
    (setq header-line-format
          (concat " " (propertize subject 'face 'romacs-mail-header-subject)
                  "   "
                  (romacs-key-hint
                   "\\<romacs-mail-show-mode-map>\\[romacs-mail-show-toggle] toggle · \\[romacs-mail-show-reply] reply · \\[romacs-mail-show-reply-all] reply-all · \\[romacs-mail-show-forward] forward · \\[romacs-mail-show-archive] archive · \\[romacs-mail-show-help] help"
                   'shadow)))
    (with-silent-modifications
      (erase-buffer)
      (if (null romacs-mail-show--messages)
          (insert (propertize "Loading thread…\n" 'face 'shadow))
        (dolist (msg romacs-mail-show--messages)
          (romacs-mail-show--insert-message msg))))
    (goto-char (point-min))
    (when target-id
      (when-let* ((pos (text-property-any (point-min) (point-max) 'romacs-mail-message-id target-id)))
        (goto-char pos)))))

;;; Loading and live refresh

(defun romacs-mail-show--fetch (thread-id &optional mark-read)
  "Fetch THREAD-ID asynchronously and render it in the current buffer.
When MARK-READ is non-nil, remove `unread' if any message is unread."
  (let ((buf (current-buffer))
        (gen (cl-incf romacs-mail-show--generation)))
    (setq romacs-mail-show--thread-id thread-id)
    (romacs-mail-request
     "show" (romacs-agent-rpc-object "thread" thread-id)
     (lambda (result err)
       (when (buffer-live-p buf)
         (with-current-buffer buf
           (when (= romacs-mail-show--generation gen)
             (if err
                 (romacs-mail--notify
                  (format "Show failed: %s" (or (gethash "message" err) "error"))
                  'error)
               (let* ((vec (and (hash-table-p result) (gethash "messages" result)))
                      (msgs (and (vectorp vec) (append vec nil))))
                 (setq romacs-mail-show--messages msgs
                       romacs-mail-show--expanded
                       (or romacs-mail-show--expanded
                           (romacs-mail-show--initial-expanded msgs)))
                 (romacs-mail-show--render)
                 (when (and mark-read (romacs-mail-show--any-unread-p msgs))
                   (romacs-mail-tag-thread thread-id nil '("unread"))))))))))))

(defun romacs-mail-show--on-changed (params)
  "Refresh open thread buffers whose thread id appears in `changed' PARAMS."
  (let* ((vec (and (hash-table-p params) (gethash "threads" params)))
         (ids (and (vectorp vec) (append vec nil))))
    (dolist (buf (buffer-list))
      (when (buffer-live-p buf)
        (with-current-buffer buf
          (when (and (derived-mode-p 'romacs-mail-show-mode)
                     romacs-mail-show--thread-id
                     (or (null ids) (member romacs-mail-show--thread-id ids)))
            (romacs-mail-show--fetch romacs-mail-show--thread-id nil)))))))

(defun romacs-mail-show--on-reconnect ()
  "Refresh all open thread buffers after daemon reconnect."
  (dolist (buf (buffer-list))
    (when (buffer-live-p buf)
      (with-current-buffer buf
        (when (and (derived-mode-p 'romacs-mail-show-mode)
                   romacs-mail-show--thread-id)
          (romacs-mail-show--fetch romacs-mail-show--thread-id nil))))))

(add-hook 'romacs-mail-changed-functions #'romacs-mail-show--on-changed)
(add-hook 'romacs-mail-reconnect-functions #'romacs-mail-show--on-reconnect)

;;; Commands

(defun romacs-mail-show--current-message ()
  "Return the message hash table at point, or signal `user-error'."
  (or (get-text-property (point) 'romacs-mail-message)
      (car (last romacs-mail-show--messages))
      (user-error "No message at point")))

(defun romacs-mail-show-next ()
  "Move point to the next message header in the thread."
  (interactive nil romacs-mail-show-mode)
  (let ((cur (get-text-property (point) 'romacs-mail-message-id))
        (pos (point)))
    (while (and (< pos (point-max))
                (let ((at-id (get-text-property pos 'romacs-mail-message-id)))
                  (or (null at-id) (eql at-id cur)
                      (not (get-text-property pos 'romacs-mail-header)))))
      (setq pos (or (next-single-property-change pos 'romacs-mail-header) (point-max))))
    (when (< pos (point-max))
      (goto-char pos))))

(defun romacs-mail-show-previous ()
  "Move point to the previous message header in the thread."
  (interactive nil romacs-mail-show-mode)
  (let ((cur (get-text-property (point) 'romacs-mail-message-id))
        (pos (point)))
    (while (and (> pos (point-min))
                (let ((prev (or (previous-single-property-change pos 'romacs-mail-header)
                                (point-min))))
                  (setq pos prev)
                  (let ((at-id (get-text-property pos 'romacs-mail-message-id)))
                    (or (null at-id) (eql at-id cur)
                        (not (get-text-property pos 'romacs-mail-header)))))))
    (when (get-text-property pos 'romacs-mail-header)
      (goto-char pos))))

(defun romacs-mail-show-toggle ()
  "Toggle collapsed/expanded state of the message at point."
  (interactive nil romacs-mail-show-mode)
  (let* ((msg (romacs-mail-show--current-message))
         (id (gethash "id" msg)))
    (unless romacs-mail-show--expanded
      (setq romacs-mail-show--expanded (make-hash-table :test #'eql)))
    (puthash id (not (gethash id romacs-mail-show--expanded)) romacs-mail-show--expanded)
    (romacs-mail-show--render id)))

(defun romacs-mail-show-open-or-toggle ()
  "Open attachment at point via daemon `part', or toggle message visibility."
  (interactive nil romacs-mail-show-mode)
  (if-let* ((att (get-text-property (point) 'romacs-mail-attachment)))
      (romacs-mail-request
       "part" (romacs-agent-rpc-object
               "message" (plist-get att :message)
               "part" (plist-get att :part))
       (lambda (result err)
         (if err
             (romacs-mail--notify
              (format "Attachment failed: %s" (or (gethash "message" err) "error"))
              'error)
           (when-let* ((path (and (hash-table-p result) (gethash "path" result))))
             (find-file path)))))
    (romacs-mail-show-toggle)))

(defun romacs-mail-show--tag (add remove)
  "Apply ADD and REMOVE tag lists to the current thread."
  (unless romacs-mail-show--thread-id
    (user-error "No thread loaded"))
  (romacs-mail-tag-thread romacs-mail-show--thread-id add remove))

(defun romacs-mail-show-archive ()
  "Archive the current thread (`-inbox -unread +archived')."
  (interactive nil romacs-mail-show-mode)
  (romacs-mail-show--tag '("archived") '("inbox" "unread")))

(defun romacs-mail-show-delete ()
  "Mark the current thread as deleted (`+deleted')."
  (interactive nil romacs-mail-show-mode)
  (romacs-mail-show--tag '("deleted") nil))

(defun romacs-mail-show-spam ()
  "Mark the current thread as spam (`+spam -inbox')."
  (interactive nil romacs-mail-show-mode)
  (romacs-mail-show--tag '("spam") '("inbox")))

(defun romacs-mail-show-not-spam ()
  "Remove the `spam' tag from the current thread (`-spam')."
  (interactive nil romacs-mail-show-mode)
  (romacs-mail-show--tag nil '("spam")))

(defun romacs-mail-show-toggle-flag ()
  "Toggle the `flagged' tag on the current thread."
  (interactive nil romacs-mail-show-mode)
  (let* ((msg (romacs-mail-show--current-message))
         (tags (romacs-mail-show--msg-tags msg)))
    (if (member "flagged" tags)
        (romacs-mail-show--tag nil '("flagged"))
      (romacs-mail-show--tag '("flagged") nil))))

(defun romacs-mail-show-reply ()
  "Reply to the message at point."
  (interactive nil romacs-mail-show-mode)
  (require 'romacs-mail-send)
  (romacs-mail-reply (romacs-mail-show--current-message) nil))

(defun romacs-mail-show-reply-all ()
  "Reply to all recipients of the message at point."
  (interactive nil romacs-mail-show-mode)
  (require 'romacs-mail-send)
  (romacs-mail-reply (romacs-mail-show--current-message) t))

(defun romacs-mail-show-forward ()
  "Forward the message at point."
  (interactive nil romacs-mail-show-mode)
  (require 'romacs-mail-send)
  (romacs-mail-forward (romacs-mail-show--current-message)))

(defun romacs-mail-show-refresh ()
  "Reload the current thread from the daemon, clearing the decode cache."
  (interactive nil romacs-mail-show-mode)
  (when romacs-mail-show--thread-id
    (when romacs-mail-show--body-cache (clrhash romacs-mail-show--body-cache))
    (romacs-mail-show--fetch romacs-mail-show--thread-id nil)))

(keymap-popup-define romacs-mail-show-mode-map
  "Mail Thread"
  :parent special-mode-map
  :group "Read"
  "n" ("Next message" romacs-mail-show-next)
  "p" ("Previous message" romacs-mail-show-previous)
  "TAB" ("Toggle collapse" romacs-mail-show-toggle)
  "RET" ("Open attachment / toggle" romacs-mail-show-open-or-toggle)
  :group "Compose"
  "r" ("Reply" romacs-mail-show-reply)
  "R" ("Reply all" romacs-mail-show-reply-all)
  "f" ("Forward" romacs-mail-show-forward)
  "c" ("New message" romacs-mail-compose)
  :group "Tag"
  "a" ("Archive" romacs-mail-show-archive)
  "d" ("Delete" romacs-mail-show-delete)
  "!" ("Spam" romacs-mail-show-spam)
  "=" ("Not spam" romacs-mail-show-not-spam)
  "*" ("Toggle flag" romacs-mail-show-toggle-flag)
  :group "View"
  "s" ("Search" romacs-mail-search)
  "g" ("Refresh" romacs-mail-show-refresh)
  "?" ("Help" romacs-mail-show-help)
  "q" ("Quit" quit-window))

(defun romacs-mail-show-help ()
  "Open the floating glass command menu for `romacs-mail-show-mode'."
  (interactive nil romacs-mail-show-mode)
  (keymap-popup romacs-mail-show-mode-map))

(define-derived-mode romacs-mail-show-mode special-mode "Mail-Show"
  "Major mode for viewing a mail thread.
\\{romacs-mail-show-mode-map}"
  :interactive nil
  (setq-local word-wrap t
              truncate-lines nil
              romacs-mail-show--body-cache (make-hash-table :test #'eql)
              revert-buffer-function (lambda (&rest _) (romacs-mail-show-refresh))))

;;;###autoload
(defun romacs-mail-show (thread-id)
  "Display mail thread THREAD-ID in `romacs-mail-show-mode'."
  (interactive "nThread ID: ")
  (let ((buf (get-buffer-create (format "*romacs-mail-thread: %s*" thread-id))))
    (with-current-buffer buf
      (unless (derived-mode-p 'romacs-mail-show-mode)
        (romacs-mail-show-mode))
      (setq romacs-mail-show--expanded nil
            romacs-mail-show--messages nil
            romacs-mail-show--body-cache (make-hash-table :test #'eql))
      (romacs-mail-show--render)
      (romacs-mail-show--fetch thread-id t))
    (pop-to-buffer-same-window buf)))

(provide 'romacs-mail-show)
;;; romacs-mail-show.el ends here
