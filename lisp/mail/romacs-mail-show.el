;;; romacs-mail-show.el --- Mail thread viewer -*- lexical-binding: t -*-
;; SPDX-License-Identifier: GPL-3.0-or-later

;;; Commentary:
;; Thread view for `romacs-mail': messages oldest first, collapsed except
;; unread ones and the last, with sender initial chips, tag chips,
;; clickable attachments fetched via `part', and GNU mm-decode/EPG
;; decryption/verification for encrypted or signed mail.

;;; Code:

(require 'cl-lib)
(require 'subr-x)
(require 'romacs-mail)

(declare-function mm-dissect-buffer "mm-decode" (&optional no-strict-mime loose-mime from))
(declare-function mm-destroy-parts "mm-decode" (handles))
(declare-function mm-get-part "mm-decode" (handle &optional no-cache))
(declare-function romacs-mail-compose "romacs-mail-send" (&optional to subject other-headers continue switch-function yank-action send-actions return-action))
(declare-function romacs-mail-reply "romacs-mail-send" (message &optional all))
(declare-function romacs-mail-forward "romacs-mail-send" (message))
(declare-function romacs-mail-search "romacs-mail-search" (query))

(defvar mm-verify-option)
(defvar mm-decrypt-option)

(defvar-local romacs-mail-show--thread-id nil
  "Integer thread id displayed in this buffer.")

(defvar-local romacs-mail-show--messages nil
  "List of message hash tables currently displayed, oldest first.")

(defvar-local romacs-mail-show--expanded nil
  "Hash table mapping message id to non-nil when expanded.")

(defvar-local romacs-mail-show--generation 0
  "Monotonic generation guarding async `show' replies for this buffer.")

;;; Pure helpers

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

(defun romacs-mail-show--extract-part-text (handle)
  "Extract plain text from MIME HANDLE (or nested multipart list), or nil."
  (cond
   ((null handle) nil)
   ((stringp (car handle))
    (cl-some #'romacs-mail-show--extract-part-text (cdr handle)))
   ((bufferp (car handle))
    (let* ((type (car (nth 1 handle)))
           (raw (and (stringp type)
                     (or (string-prefix-p "text/plain" type)
                         (string-prefix-p "text/html" type))
                     (mm-get-part handle))))
      (and (stringp raw)
           (if (multibyte-string-p raw) raw (decode-coding-string raw 'utf-8)))))
   ((listp handle)
    (cl-some #'romacs-mail-show--extract-part-text handle))))

(defun romacs-mail-show--decode-crypto (path)
  "Decode an encrypted or signed RFC 5322 message at PATH using mm-decode/EPG.
Return the decoded text string, or nil when decoding is unavailable or fails."
  (when (and (stringp path) (file-readable-p path))
    (require 'mm-decode)
    (condition-case nil
        (with-temp-buffer
          (let ((coding-system-for-read 'no-conversion)
                (mm-verify-option 'always)
                (mm-decrypt-option 'always)
                (handles nil))
            (insert-file-contents path)
            (unwind-protect
                (progn
                  (setq handles (mm-dissect-buffer t))
                  (romacs-mail-show--extract-part-text handles))
              (when handles (mm-destroy-parts handles)))))
      (error nil))))

(defun romacs-mail-show--resolve-body (msg)
  "Return the display body string for message hash table MSG."
  (let ((body (gethash "body" msg))
        (body-file (gethash "body_file" msg))
        (path (gethash "path" msg))
        (crypto-p (or (eq (gethash "encrypted" msg) t)
                      (eq (gethash "signed" msg) t))))
    (or (and crypto-p (romacs-mail-show--decode-crypto path))
        (and (stringp body) body)
        (and (stringp body-file) (file-readable-p body-file)
             (with-temp-buffer
               (insert-file-contents body-file)
               (buffer-string)))
        "")))

;;; Rendering

(defun romacs-mail-show--crypto-badges (msg)
  "Return encrypted/signed icon badges for MSG."
  (concat
   (if (eq (gethash "encrypted" msg) t)
       (concat " " (romacs-mail-icon 'mail-encrypted 'romacs-mail-flag-mark))
     "")
   (if (eq (gethash "signed" msg) t)
       (concat " " (romacs-mail-icon 'mail-signed 'success))
     "")))

(defun romacs-mail-show--insert-header (msg expanded)
  "Insert the summary header line for MSG, styled for EXPANDED state."
  (let* ((id (gethash "id" msg))
         (from (or (gethash "from" msg) ""))
         (date (romacs-mail-relative-date (gethash "date" msg)))
         (tags (romacs-mail-show--msg-tags msg))
         (atts (gethash "attachments" msg))
         (att-count (if (vectorp atts) (length atts) 0))
         (start (point)))
    (insert (if expanded "▾ " "▸ ")
            (romacs-mail-sender-chip from) " "
            (propertize from 'face (if (member "unread" tags)
                                       'romacs-mail-subject-unread
                                     'romacs-mail-author))
            "  "
            (propertize date 'face 'romacs-mail-date)
            (romacs-mail-show--crypto-badges msg))
    (when (> att-count 0)
      (insert "  "
              (romacs-mail-icon 'mail-attach 'romacs-mail-attach-mark)
              (propertize (format " %d" att-count) 'face 'romacs-mail-count)))
    (when tags
      (insert "  " (romacs-mail-format-tags tags)))
    (insert "\n")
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

(defun romacs-mail-show--insert-message (msg)
  "Insert MSG into the thread buffer according to its expanded state."
  (let* ((id (gethash "id" msg))
         (expanded (gethash id romacs-mail-show--expanded))
         (start (point)))
    (romacs-mail-show--insert-header msg expanded)
    (when expanded
      (romacs-mail-show--insert-field "To" (gethash "to" msg))
      (romacs-mail-show--insert-field "Cc" (gethash "cc" msg))
      (romacs-mail-show--insert-attachments msg)
      (insert "\n")
      (romacs-mail-show--insert-body (romacs-mail-show--resolve-body msg))
      (insert "\n"))
    (insert (propertize (make-string 72 ?─) 'face 'shadow) "\n")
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
                  (propertize (substitute-command-keys
                               "\\[romacs-mail-show-toggle] toggle  \\[romacs-mail-show-reply] reply  \\[romacs-mail-show-reply-all] reply-all  \\[romacs-mail-show-forward] forward  \\[romacs-mail-show-archive] archive")
                              'face 'shadow)))
    (erase-buffer)
    (if (null romacs-mail-show--messages)
        (insert (propertize "Loading thread…\n" 'face 'shadow))
      (dolist (msg romacs-mail-show--messages)
        (romacs-mail-show--insert-message msg)))
    (goto-char (point-min))
    (when target-id
      (when-let* ((pos (text-property-any (point-min) (point-max) 'romacs-mail-message-id target-id)))
        (goto-char pos)))))

;;; Loading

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
                   (romacs-mail-request
                    "tag" (romacs-agent-rpc-object
                           "query" (format "thread:%d" thread-id)
                           "add" []
                           "remove" ["unread"])
                    #'ignore)))))))))))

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

(defun romacs-mail-show--tag-thread (add remove)
  "Apply ADD and REMOVE tag lists to the current thread."
  (unless romacs-mail-show--thread-id
    (user-error "No thread loaded"))
  (romacs-mail-request
   "tag" (romacs-agent-rpc-object
          "query" (format "thread:%d" romacs-mail-show--thread-id)
          "add" (vconcat add)
          "remove" (vconcat remove))
   (lambda (_res err)
     (when err
       (romacs-mail--notify (format "Tag failed: %s" (or (gethash "message" err) "error")) 'error)))))

(defun romacs-mail-show-archive ()
  "Archive the current thread (`-inbox -unread +archived')."
  (interactive nil romacs-mail-show-mode)
  (romacs-mail-show--tag-thread '("archived") '("inbox" "unread")))

(defun romacs-mail-show-delete ()
  "Mark the current thread as deleted (`+deleted')."
  (interactive nil romacs-mail-show-mode)
  (romacs-mail-show--tag-thread '("deleted") nil))

(defun romacs-mail-show-spam ()
  "Mark the current thread as spam (`+spam -inbox')."
  (interactive nil romacs-mail-show-mode)
  (romacs-mail-show--tag-thread '("spam") '("inbox")))

(defun romacs-mail-show-not-spam ()
  "Remove the `spam' tag from the current thread (`-spam')."
  (interactive nil romacs-mail-show-mode)
  (romacs-mail-show--tag-thread nil '("spam")))

(defun romacs-mail-show-toggle-flag ()
  "Toggle the `flagged' tag on the current thread."
  (interactive nil romacs-mail-show-mode)
  (let* ((msg (romacs-mail-show--current-message))
         (tags (romacs-mail-show--msg-tags msg)))
    (if (member "flagged" tags)
        (romacs-mail-show--tag-thread nil '("flagged"))
      (romacs-mail-show--tag-thread '("flagged") nil))))

(defun romacs-mail-show-reply ()
  "Reply to the message at point."
  (interactive nil romacs-mail-show-mode)
  (romacs-mail-reply (romacs-mail-show--current-message) nil))

(defun romacs-mail-show-reply-all ()
  "Reply to all recipients of the message at point."
  (interactive nil romacs-mail-show-mode)
  (romacs-mail-reply (romacs-mail-show--current-message) t))

(defun romacs-mail-show-forward ()
  "Forward the message at point."
  (interactive nil romacs-mail-show-mode)
  (romacs-mail-forward (romacs-mail-show--current-message)))

(defun romacs-mail-show-refresh ()
  "Reload the current thread from the daemon."
  (interactive nil romacs-mail-show-mode)
  (when romacs-mail-show--thread-id
    (romacs-mail-show--fetch romacs-mail-show--thread-id nil)))

(defvar-keymap romacs-mail-show-mode-map
  :doc "Keymap for `romacs-mail-show-mode'."
  :parent special-mode-map
  "n" #'romacs-mail-show-next
  "p" #'romacs-mail-show-previous
  "TAB" #'romacs-mail-show-toggle
  "RET" #'romacs-mail-show-open-or-toggle
  "r" #'romacs-mail-show-reply
  "R" #'romacs-mail-show-reply-all
  "f" #'romacs-mail-show-forward
  "a" #'romacs-mail-show-archive
  "d" #'romacs-mail-show-delete
  "!" #'romacs-mail-show-spam
  "=" #'romacs-mail-show-not-spam
  "*" #'romacs-mail-show-toggle-flag
  "c" #'romacs-mail-compose
  "s" #'romacs-mail-search
  "g" #'romacs-mail-show-refresh)

(define-derived-mode romacs-mail-show-mode special-mode "Mail-Show"
  "Major mode for viewing a mail thread.
\\{romacs-mail-show-mode-map}"
  :interactive nil
  (setq-local word-wrap t
              truncate-lines nil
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
            romacs-mail-show--messages nil)
      (romacs-mail-show--render)
      (romacs-mail-show--fetch thread-id t))
    (pop-to-buffer-same-window buf)))

(provide 'romacs-mail-show)
;;; romacs-mail-show.el ends here
