;;; romacs-mail-send.el --- Mail composition and async spool sending -*- lexical-binding: t -*-
;; SPDX-License-Identifier: GPL-3.0-or-later

;;; Commentary:
;; Compose, reply, and forward built on GNU `message.el' (keeping
;; `message-send-hook' and MML signing intact), plus `romacs-mail-user-agent'
;; and non-blocking spool delivery via the `romacs-mail' daemon's `send'.

;;; Code:

(require 'cl-lib)
(require 'subr-x)
(require 'mail-extr)
(require 'mail-parse)
(require 'mail-utils)
(require 'rfc2047)
(require 'sendmail)
(require 'message)
(require 'romacs-mail)
(require 'romacs-mail-show)

(defvar gnus-message-archive-group)

(defvar romacs-mail-send--pending-draft nil
  "Pre-encoding compose buffer text captured before `message-send-hook' runs.")

(defvar romacs-mail-send--last-failed nil
  "Plist (:spool PATH :from ADDR :draft TEXT) of the last failed send.")

;;;###autoload
(define-mail-user-agent 'romacs-mail-user-agent
  'romacs-mail-compose
  'message-send-and-exit
  'message-kill-buffer
  'message-send-hook)

;;; Pure account matching helpers

(defun romacs-mail-send--header-addresses (header-values)
  "Extract lowercase bare addresses from HEADER-VALUES."
  (let ((addrs nil))
    (dolist (val header-values)
      (when (and (stringp val) (not (string-empty-p (string-trim val))))
        (dolist (pair (mail-header-parse-addresses val))
          (when (and (stringp (car pair)) (not (string-empty-p (car pair))))
            (push (downcase (car pair)) addrs)))))
    (nreverse addrs)))

(defun romacs-mail-send--find-account (addrs accounts)
  "Return the first entry in ACCOUNTS whose `:address' appears in ADDRS."
  (cl-find-if (lambda (entry)
                (let ((addr (plist-get (cdr entry) :address)))
                  (and (stringp addr) (member (downcase addr) addrs))))
              accounts))

(defun romacs-mail-send--match-account (header-values accounts &optional fallback-values)
  "Match an account in ACCOUNTS from HEADER-VALUES, FALLBACK-VALUES, or first."
  (or (romacs-mail-send--find-account
       (romacs-mail-send--header-addresses header-values) accounts)
      (and fallback-values
           (romacs-mail-send--find-account
            (romacs-mail-send--header-addresses fallback-values) accounts))
      (car accounts)))

(defun romacs-mail-send--dont-reply-regexp (accounts)
  "Return a `message-dont-reply-to-names' regexp covering all ACCOUNTS."
  (let* ((addrs (delq nil (mapcar (lambda (e) (plist-get (cdr e) :address)) accounts)))
         (own (and addrs (regexp-opt addrs))))
    (cond
     ((and own (stringp message-dont-reply-to-names))
      (concat "\\(?:" message-dont-reply-to-names "\\)\\|\\(?:" own "\\)"))
     (own own)
     (t message-dont-reply-to-names))))

(defun romacs-mail-send--pick-from (&optional prompt-p)
  "Pick a `From' header string from `romacs-mail-accounts', or nil.
Prompts when PROMPT-P is non-nil and more than one account is configured."
  (when romacs-mail-accounts
    (let ((choices (mapcar #'romacs-mail-account-from romacs-mail-accounts)))
      (if (and prompt-p (> (length choices) 1))
          (completing-read "From: " choices nil nil nil nil (car choices))
        (car choices)))))

;;; Original message preparation for message.el reply/forward

(defun romacs-mail-send--insert-synthetic-headers (msg)
  "Insert RFC 5322 headers into current buffer from JSON hash table MSG."
  (dolist (pair `(("From" . ,(gethash "from" msg))
                  ("To" . ,(gethash "to" msg))
                  ("Cc" . ,(gethash "cc" msg))
                  ("Subject" . ,(gethash "subject" msg))
                  ("Message-ID" . ,(let ((id (gethash "message_id" msg)))
                                     (when (and (stringp id) (not (string-empty-p id)))
                                       (if (string-prefix-p "<" id) id (concat "<" id ">")))))))
    (when (and (stringp (cdr pair)) (not (string-empty-p (cdr pair))))
      (insert (car pair) ": " (cdr pair) "\n"))))

(defun romacs-mail-send--prepare-original (msg)
  "Create a temporary buffer holding MSG with decoded headers and body."
  (let* ((path (gethash "path" msg))
         (body (romacs-mail-show-resolve-body msg))
         (buf (generate-new-buffer " *romacs-mail-orig*")))
    (with-current-buffer buf
      (if (and (stringp path) (file-readable-p path))
          (progn
            (insert-file-contents path)
            (goto-char (point-min))
            (while (search-forward "\r\n" nil t)
              (replace-match "\n" t t))
            (goto-char (point-min))
            (let ((sep (if (search-forward "\n\n" nil t) (point) (point-max))))
              (rfc2047-decode-region (point-min) sep)
              (delete-region sep (point-max))
              (goto-char (point-max))
              (unless (string-suffix-p "\n\n" (buffer-substring-no-properties (max (point-min) (- (point-max) 2)) (point-max)))
                (insert "\n\n"))
              (insert (or body ""))))
        (romacs-mail-send--insert-synthetic-headers msg)
        (insert "\n" (or body "")))
      (goto-char (point-min)))
    buf))

(defun romacs-mail-send--buffer-account (orig-buf)
  "Match an account in `romacs-mail-accounts' from ORIG-BUF's headers."
  (with-current-buffer orig-buf
    (save-restriction
      (mail-narrow-to-head)
      (romacs-mail-send--match-account
       (list (mail-fetch-field "delivered-to" nil t)
             (mail-fetch-field "to" nil t)
             (mail-fetch-field "cc" nil t))
       romacs-mail-accounts
       (list (mail-fetch-field "from"))))))

;;; Compose buffer setup and commands

(defun romacs-mail-send--capture-draft ()
  "Record the editable pre-encoding draft text before `message-send-hook' runs."
  (setq romacs-mail-send--pending-draft
        (buffer-substring-no-properties (point-min) (point-max))))

(defun romacs-mail-send--setup-buffer ()
  "Configure the current `message-mode' buffer to send through `romacs-mail'."
  (setq-local message-send-mail-function #'romacs-mail-send-it
              message-fcc-handler-function #'ignore
              gnus-message-archive-group nil)
  (add-hook 'message-send-hook #'romacs-mail-send--capture-draft -90 t)
  (save-excursion
    (save-restriction
      (message-narrow-to-headers)
      (message-remove-header "Fcc"))))

;;;###autoload
(defun romacs-mail-compose (&optional to subject other-headers continue
                                      switch-function yank-action send-actions
                                      return-action)
  "Compose a new mail message sent asynchronously through `romacs-mail'.
Arguments TO, SUBJECT, OTHER-HEADERS, CONTINUE, SWITCH-FUNCTION,
YANK-ACTION, SEND-ACTIONS and RETURN-ACTION follow `compose-mail'."
  (interactive)
  (let ((headers (copy-sequence other-headers)))
    (unless (or continue (assoc-string "From" headers t))
      (when-let* ((from (romacs-mail-send--pick-from (called-interactively-p 'interactive))))
        (push (cons "From" from) headers)))
    (message-mail to subject headers continue switch-function
                  yank-action send-actions return-action)
    (romacs-mail-send--setup-buffer)))

(defun romacs-mail-send--set-from (acc)
  "Set the compose buffer's `From' header from account entry ACC."
  (when acc
    (save-excursion
      (message-replace-header "From" (romacs-mail-account-from acc)))))

;;;###autoload
(defun romacs-mail-reply (msg &optional all)
  "Compose a reply to message hash table MSG using `message-reply'.
When ALL is non-nil, compose a wide reply."
  (let* ((orig (romacs-mail-send--prepare-original msg))
         (acc (romacs-mail-send--buffer-account orig))
         (user-mail-address (or (and acc (plist-get (cdr acc) :address)) user-mail-address))
         (user-full-name (or (and acc (plist-get (cdr acc) :name)) user-full-name))
         (message-dont-reply-to-names (romacs-mail-send--dont-reply-regexp romacs-mail-accounts))
         (reply-buf nil))
    (unwind-protect
        (progn
          (with-current-buffer orig
            (if all (message-wide-reply) (message-reply))
            (setq reply-buf (current-buffer)))
          (when (buffer-live-p reply-buf)
            (set-buffer reply-buf)
            (romacs-mail-send--set-from acc)
            (message-yank-original)
            (romacs-mail-send--setup-buffer)))
      (when (buffer-live-p orig) (kill-buffer orig)))))

;;;###autoload
(defun romacs-mail-forward (msg)
  "Compose a forwarded message for message hash table MSG using `message-forward'."
  (let* ((orig (romacs-mail-send--prepare-original msg))
         (acc (romacs-mail-send--buffer-account orig))
         (user-mail-address (or (and acc (plist-get (cdr acc) :address)) user-mail-address))
         (user-full-name (or (and acc (plist-get (cdr acc) :name)) user-full-name))
         (message-forward-as-mime nil)
         (message-forward-decoded-p t)
         (fwd-buf nil))
    (unwind-protect
        (progn
          (with-current-buffer orig
            (message-forward)
            (setq fwd-buf (current-buffer)))
          (when (buffer-live-p fwd-buf)
            (set-buffer fwd-buf)
            (romacs-mail-send--set-from acc)
            (romacs-mail-send--setup-buffer)))
      (when (buffer-live-p orig) (kill-buffer orig)))))

;;; Async spool delivery and retry

(defun romacs-mail-send--spool-path ()
  "Create the outbox directory if needed and return a fresh spool file path."
  (let ((dir (romacs-mail-outbox-dir)))
    (make-directory dir t)
    (set-file-modes dir #o700)
    (expand-file-name
     (format "msg-%d-%06x.eml" (truncate (* (float-time) 1000)) (random #xffffff))
     dir)))

(defun romacs-mail-send--extract-from (buf)
  "Return the bare sender email address from message buffer BUF."
  (with-current-buffer buf
    (save-restriction
      (message-narrow-to-headers)
      (let* ((raw (mail-fetch-field "from"))
             (parsed (and raw (car (mail-header-parse-addresses raw)))))
        (or (car parsed)
            (and romacs-mail-accounts (plist-get (cdar romacs-mail-accounts) :address))
            user-mail-address
            "")))))

(defun romacs-mail-send--write-spool (mailbuf spool-path)
  "Write RFC 5322 encoded MAILBUF to SPOOL-PATH without Fcc or header separator."
  (let* ((multibyte (with-current-buffer mailbuf enable-multibyte-characters))
         (coding (if multibyte
                     (with-current-buffer mailbuf (select-message-coding-system))
                   'no-conversion)))
    (with-temp-buffer
      (set-buffer-multibyte multibyte)
      (insert-buffer-substring mailbuf)
      (goto-char (point-max))
      (unless (eq (preceding-char) ?\n) (insert ?\n))
      (mail-sendmail-undelimit-header)
      (save-restriction
        (mail-narrow-to-head)
        (message-remove-header "Fcc"))
      (let ((coding-system-for-write (or coding 'utf-8-unix)))
        (write-region (point-min) (point-max) spool-path nil 'silent)))))

(defun romacs-mail-send--format-error (reason)
  "Format a concise send-failure toast string from daemon error REASON."
  (let ((clean (string-trim (replace-regexp-in-string "[\r\n]+" " " (or reason "unknown error")))))
    (if (string-match "recipients? refused by ROMACS_MAIL_ALLOW_RCPT:?\\s-*\\(.*\\)" clean)
        (let ((rcpts (string-trim (match-string 1 clean))))
          (if (string-empty-p rcpts)
              "Send failed: recipient refused (allowlist)"
            (format "Send failed: %s refused (allowlist)"
                    (romacs-mail-truncate-width rcpts 48))))
      (format "Send failed: %s" (romacs-mail-truncate-width clean 72)))))

(defun romacs-mail-send--reopen-draft (draft-text spool-path &optional short-error full-error)
  "Reopen failed DRAFT-TEXT (or SPOOL-PATH fallback) in a `message-mode' buffer.
Shows SHORT-ERROR in the header line and keeps FULL-ERROR in `help-echo'."
  (when (or (stringp draft-text) (and (stringp spool-path) (file-readable-p spool-path)))
    (let ((buf (generate-new-buffer "*romacs-mail-failed-draft*")))
      (with-current-buffer buf
        (if (stringp draft-text)
            (insert draft-text)
          (insert-file-contents spool-path)
          (goto-char (point-min))
          (if (re-search-forward "^$" nil t)
              (insert mail-header-separator)
            (goto-char (point-max))
            (insert "\n" mail-header-separator "\n")))
        (message-mode)
        (romacs-mail-send--setup-buffer)
        (when (and (stringp short-error) (not (string-empty-p short-error)))
          (let ((icon (romacs-mail-icon 'error 'error)))
            (setq-local header-line-format
                        (concat " " (if (string-empty-p icon) "✗" icon) " "
                                (propertize short-error
                                            'face 'error
                                            'help-echo (or full-error short-error))))))
        (set-buffer-modified-p t))
      (pop-to-buffer buf)
      buf)))

(defun romacs-mail-send--dispatch-spool (spool from draft-text)
  "Send spooled file SPOOL from FROM via daemon, reopening DRAFT-TEXT on failure."
  (romacs-mail--notify "Sending...")
  (romacs-mail-request
   "send" (romacs-agent-rpc-object "path" spool "from" from)
   (lambda (_result err)
     (if err
         (let* ((reason (or (gethash "message" err) "unknown error"))
                (short (romacs-mail-send--format-error reason)))
           (setq romacs-mail-send--last-failed
                 (list :spool spool :from from :draft draft-text))
           (let ((inhibit-message t))
             (message "Send failed: %s" reason))
           (romacs-mail--notify "Send failed · draft kept" 'error)
           (romacs-mail-send--reopen-draft draft-text spool short reason))
       (when (equal (plist-get romacs-mail-send--last-failed :spool) spool)
         (setq romacs-mail-send--last-failed nil))
       (romacs-mail--notify "Sent" nil 'mail-sent 'success)))))

(defun romacs-mail-send-it ()
  "Spool the prepared message buffer and ask the daemon to send it asynchronously.
Intended as `message-send-mail-function'; returns immediately without blocking."
  (let* ((mailbuf (current-buffer))
         (from (romacs-mail-send--extract-from mailbuf))
         (draft (prog1 romacs-mail-send--pending-draft
                  (setq romacs-mail-send--pending-draft nil)))
         (spool (romacs-mail-send--spool-path)))
    (romacs-mail-send--write-spool mailbuf spool)
    (romacs-mail-send--dispatch-spool spool from draft)
    t))

;;;###autoload
(defun romacs-mail-resend ()
  "Retry sending the last failed spooled wire message without re-encoding."
  (interactive)
  (let* ((failed romacs-mail-send--last-failed)
         (spool (plist-get failed :spool))
         (from (plist-get failed :from))
         (draft (plist-get failed :draft)))
    (unless (and (stringp spool) (file-readable-p spool))
      (user-error "No failed spooled message to resend"))
    (romacs-mail-send--dispatch-spool spool from draft)))

(provide 'romacs-mail-send)
;;; romacs-mail-send.el ends here
