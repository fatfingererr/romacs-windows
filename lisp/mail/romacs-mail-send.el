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
(require 'mail-utils)
(require 'sendmail)
(require 'message)
(require 'romacs-mail)

(defvar gnus-message-archive-group)

;;;###autoload
(define-mail-user-agent 'romacs-mail-user-agent
  'romacs-mail-compose
  'message-send-and-exit
  'message-kill-buffer
  'message-send-hook)

;;; Pure account and header helpers

(defun romacs-mail-send--extract-addresses (header-value)
  "Extract lowercase bare email addresses from RFC 5322 HEADER-VALUE."
  (when (and (stringp header-value) (not (string-empty-p (string-trim header-value))))
    (let ((result nil))
      (dolist (part (split-string header-value "," t))
        (let ((addr (or (cadr (mail-extract-address-components (string-trim part)))
                        (and (string-match "\\([^[:space:]<>]+@[^[:space:]<>]+\\)" part)
                             (match-string 1 part)))))
          (when (and (stringp addr) (not (string-empty-p addr)))
            (push (downcase addr) result))))
      (nreverse result))))

(defun romacs-mail-send--match-account (header-values accounts)
  "Return the account in ACCOUNTS whose address appears in HEADER-VALUES.
Falls back to the first entry in ACCOUNTS, or nil when ACCOUNTS is empty."
  (let ((addrs (apply #'append (mapcar #'romacs-mail-send--extract-addresses header-values))))
    (or (cl-find-if (lambda (entry)
                      (let ((addr (plist-get (cdr entry) :address)))
                        (and (stringp addr) (member (downcase addr) addrs))))
                    accounts)
        (car accounts))))

(defun romacs-mail-send--pick-from (&optional prompt-p)
  "Pick a `From' header string from `romacs-mail-accounts', or nil.
Prompts when PROMPT-P is non-nil and more than one account is configured."
  (when romacs-mail-accounts
    (let ((choices (mapcar #'romacs-mail-account-from romacs-mail-accounts)))
      (if (and prompt-p (> (length choices) 1))
          (completing-read "From: " choices nil nil nil nil (car choices))
        (car choices)))))

(defun romacs-mail-send--ensure-prefix (prefix subject)
  "Prepend PREFIX to SUBJECT unless SUBJECT already begins with it."
  (let ((subj (string-trim (or subject ""))))
    (if (let ((case-fold-search t))
          (string-prefix-p prefix subj t))
        subj
      (concat prefix " " subj))))

(defun romacs-mail-send--angle-id (msg-id)
  "Return MSG-ID wrapped in angle brackets when non-empty."
  (when (and (stringp msg-id) (not (string-empty-p (string-trim msg-id))))
    (let ((id (string-trim msg-id)))
      (if (and (string-prefix-p "<" id) (string-suffix-p ">" id))
          id
        (concat "<" id ">")))))

(defun romacs-mail-send--filter-cc (raw-list exclude-addrs)
  "Return comma-joined addresses from RAW-LIST excluding EXCLUDE-ADDRS."
  (let ((seen (mapcar #'downcase exclude-addrs))
        (kept nil))
    (dolist (val raw-list)
      (when (and (stringp val) (not (string-empty-p (string-trim val))))
        (dolist (part (split-string val "," t))
          (let* ((trimmed (string-trim part))
                 (bare (car (romacs-mail-send--extract-addresses trimmed))))
            (when (and bare (not (member bare seen)))
              (push bare seen)
              (push trimmed kept))))))
    (when kept (string-join (nreverse kept) ", "))))

(defun romacs-mail-send--reply-headers (hdrs accounts all)
  "Compute reply header plist from original HDRS plist, ACCOUNTS, and ALL flag."
  (let* ((from-acc (romacs-mail-send--match-account
                    (list (plist-get hdrs :to) (plist-get hdrs :cc)
                          (plist-get hdrs :delivered-to))
                    accounts))
         (from-str (and from-acc (romacs-mail-account-from from-acc)))
         (own-addr (and from-acc (plist-get (cdr from-acc) :address)))
         (to-str (or (plist-get hdrs :reply-to) (plist-get hdrs :from) ""))
         (cc-str (and all
                      (romacs-mail-send--filter-cc
                       (list (plist-get hdrs :to) (plist-get hdrs :cc))
                       (append (and own-addr (list own-addr))
                               (romacs-mail-send--extract-addresses to-str)))))
         (msg-id (romacs-mail-send--angle-id (plist-get hdrs :message-id)))
         (old-refs (string-trim (or (plist-get hdrs :references) "")))
         (refs (cond ((and (not (string-empty-p old-refs)) msg-id) (concat old-refs " " msg-id))
                     (msg-id msg-id)
                     ((not (string-empty-p old-refs)) old-refs))))
    (list :from from-str
          :to to-str
          :cc cc-str
          :subject (romacs-mail-send--ensure-prefix "Re:" (plist-get hdrs :subject))
          :in-reply-to msg-id
          :references refs)))

(defun romacs-mail-send--file-headers (path)
  "Read reply-relevant RFC 5322 headers from message file PATH as a plist."
  (when (and (stringp path) (file-readable-p path))
    (with-temp-buffer
      (insert-file-contents path nil 0 32768)
      (save-restriction
        (mail-narrow-to-head)
        (list :from (mail-fetch-field "from")
              :reply-to (mail-fetch-field "reply-to")
              :to (mail-fetch-field "to")
              :cc (mail-fetch-field "cc")
              :delivered-to (mail-fetch-field "delivered-to")
              :subject (mail-fetch-field "subject")
              :message-id (mail-fetch-field "message-id")
              :references (mail-fetch-field "references"))))))

(defun romacs-mail-send--merge-headers (msg)
  "Return a header plist combining message file headers with JSON MSG fields."
  (let ((file-hdrs (romacs-mail-send--file-headers (gethash "path" msg))))
    (list :from (or (plist-get file-hdrs :from) (gethash "from" msg))
          :reply-to (plist-get file-hdrs :reply-to)
          :to (or (plist-get file-hdrs :to) (gethash "to" msg))
          :cc (or (plist-get file-hdrs :cc) (gethash "cc" msg))
          :delivered-to (plist-get file-hdrs :delivered-to)
          :subject (or (plist-get file-hdrs :subject) (gethash "subject" msg))
          :message-id (or (plist-get file-hdrs :message-id) (gethash "message_id" msg))
          :references (plist-get file-hdrs :references))))

(defun romacs-mail-send--quote-body (from body)
  "Format BODY as a quoted reply attributed to FROM."
  (let ((lines (split-string (or body "") "\n")))
    (concat (format "On mail, %s wrote:\n" (or from "someone"))
            (mapconcat (lambda (line)
                         (if (string-empty-p line) ">" (concat "> " line)))
                       lines "\n")
            "\n")))

;;; Compose buffer setup and commands

(defun romacs-mail-send--setup-buffer ()
  "Configure the current `message-mode' buffer to send through `romacs-mail'."
  (setq-local message-send-mail-function #'romacs-mail-send-it
              message-fcc-handler-function #'ignore
              gnus-message-archive-group nil)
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

(defun romacs-mail-reply (msg &optional all)
  "Compose a reply to message hash table MSG; reply-all when ALL is non-nil."
  (let* ((hdrs (romacs-mail-send--merge-headers msg))
         (reply (romacs-mail-send--reply-headers hdrs romacs-mail-accounts all))
         (extra (delq nil
                      (list (and (plist-get reply :from) (cons "From" (plist-get reply :from)))
                            (and (plist-get reply :cc) (cons "Cc" (plist-get reply :cc)))
                            (and (plist-get reply :in-reply-to) (cons "In-Reply-To" (plist-get reply :in-reply-to)))
                            (and (plist-get reply :references) (cons "References" (plist-get reply :references)))))))
    (romacs-mail-compose (plist-get reply :to) (plist-get reply :subject) extra)
    (save-excursion
      (message-goto-body)
      (insert "\n" (romacs-mail-send--quote-body (plist-get hdrs :from) (gethash "body" msg))))))

(defun romacs-mail-forward (msg)
  "Compose a forwarded message for message hash table MSG."
  (let* ((hdrs (romacs-mail-send--merge-headers msg))
         (acc (romacs-mail-send--match-account
               (list (plist-get hdrs :to) (plist-get hdrs :cc)
                     (plist-get hdrs :delivered-to))
               romacs-mail-accounts))
         (extra (and acc (list (cons "From" (romacs-mail-account-from acc)))))
         (subject (romacs-mail-send--ensure-prefix "Fwd:" (plist-get hdrs :subject))))
    (romacs-mail-compose nil subject extra)
    (save-excursion
      (message-goto-body)
      (insert "\n---------- Forwarded message ----------\n"
              (format "From: %s\nTo: %s\nSubject: %s\n\n%s\n"
                      (or (plist-get hdrs :from) "")
                      (or (plist-get hdrs :to) "")
                      (or (plist-get hdrs :subject) "")
                      (or (gethash "body" msg) ""))))))

;;; Async spool delivery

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
             (addr (and raw (cadr (mail-extract-address-components raw)))))
        (or addr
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

(defun romacs-mail-send--reopen-draft (spool-path)
  "Reopen failed spooled RFC 5322 message SPOOL-PATH in a `message-mode' buffer."
  (when (file-readable-p spool-path)
    (let ((buf (generate-new-buffer "*romacs-mail-failed-draft*")))
      (with-current-buffer buf
        (insert-file-contents spool-path)
        (goto-char (point-min))
        (if (re-search-forward "^$" nil t)
            (insert mail-header-separator)
          (goto-char (point-max))
          (insert "\n" mail-header-separator "\n"))
        (message-mode)
        (romacs-mail-send--setup-buffer)
        (set-buffer-modified-p t))
      (pop-to-buffer buf)
      buf)))

(defun romacs-mail-send-it ()
  "Spool the prepared message buffer and ask the daemon to send it asynchronously.
Intended as `message-send-mail-function'; returns immediately without blocking."
  (let* ((mailbuf (current-buffer))
         (from (romacs-mail-send--extract-from mailbuf))
         (spool (romacs-mail-send--spool-path)))
    (romacs-mail-send--write-spool mailbuf spool)
    (romacs-mail--notify "Sending…")
    (romacs-mail-request
     "send" (romacs-agent-rpc-object "path" spool "from" from)
     (lambda (_result err)
       (if err
           (let ((reason (or (gethash "message" err) "unknown error")))
             (romacs-mail--notify (format "Failed: %s" reason) 'error)
             (romacs-mail-send--reopen-draft spool))
         (romacs-mail--notify "Sent"))))
    t))

(provide 'romacs-mail-send)
;;; romacs-mail-send.el ends here
