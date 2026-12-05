;;; romacs-mail.el --- Built-in mail client and daemon protocol -*- lexical-binding: t -*-
;; SPDX-License-Identifier: GPL-3.0-or-later

;;; Commentary:
;; Core options, account configuration, theme-derived faces, formatting
;; helpers, and the asynchronous JSON-RPC 2.0 client for the `romacs-mail'
;; daemon (doc/mail-protocol.org).  Every daemon call is non-blocking;
;; thread lists are paged directly from the daemon's SQLite index.

;;; Code:

(require 'cl-lib)
(require 'subr-x)
(require 'romacs-agent-rpc)
(require 'romacs-icons)

(declare-function romacs-layer-notify "romacs-layer" (text &optional kind))
(declare-function sqlite-open "sqlite.c")
(declare-function sqlite-close "sqlite.c")

(defgroup romacs-mail nil
  "Built-in mail client for Romacs."
  :group 'mail
  :prefix "romacs-mail-")

;;; Options

(defcustom romacs-mail-program nil
  "Path to the `romacs-mail' helper binary.
When nil, look beside `invocation-directory' and then on `exec-path'."
  :type '(choice (const :tag "Auto-detect" nil) file)
  :group 'romacs-mail)

(defcustom romacs-mail-root "~/Mail"
  "Root directory holding Maildirs indexed by `romacs-mail'."
  :type 'directory
  :group 'romacs-mail)

(defcustom romacs-mail-ignore '(".notmuch" "bin" "git")
  "Directory names under `romacs-mail-root' excluded from indexing."
  :type '(repeat string)
  :group 'romacs-mail)

(defcustom romacs-mail-readonly nil
  "When non-nil, tell the daemon never to modify files under `romacs-mail-root'."
  :type 'boolean
  :group 'romacs-mail)

(defcustom romacs-mail-accounts nil
  "Configured mail accounts, each (NAME . PLIST).
Use `romacs-mail-account' to add or replace entries.  Sent to the daemon
on every connect as `configure'."
  :type '(repeat (cons :tag "Account"
                       (string :tag "Account name")
                       (plist :key-type symbol :value-type sexp)))
  :group 'romacs-mail)

(defcustom romacs-mail-saved-searches
  '((:name "Inbox"  :query "tag:inbox"  :key "i" :icon mail-inbox)
    (:name "Unread" :query "tag:unread" :key "u" :icon mail-unread)
    (:name "Today"  :query "date:today" :key "t" :icon mail-today)
    (:name "Sent"   :query "tag:sent"   :key "S" :icon mail-sent)
    (:name "Drafts" :query "tag:draft"  :key "d" :icon mail-draft)
    (:name "All"    :query "*"          :key "a" :icon mail-all))
  "Saved searches displayed in the `romacs-mail' home view.
Each element is a plist with :name, :query, :key and optional :icon role."
  :type '(repeat (plist :key-type symbol :value-type sexp))
  :group 'romacs-mail)

;;; Faces

(defface romacs-mail-subject '((t :inherit default))
  "Face for a read thread's subject."
  :group 'romacs-mail)

(defface romacs-mail-subject-unread '((t :inherit bold))
  "Face for an unread thread's subject."
  :group 'romacs-mail)

(defface romacs-mail-author '((t :inherit font-lock-variable-name-face))
  "Face for an unread thread's authors."
  :group 'romacs-mail)

(defface romacs-mail-author-read '((t :inherit shadow))
  "Face for a read thread's authors."
  :group 'romacs-mail)

(defface romacs-mail-date '((t :inherit shadow))
  "Face for dates in mail views."
  :group 'romacs-mail)

(defface romacs-mail-count '((t :inherit shadow))
  "Face for message counts in mail views."
  :group 'romacs-mail)

(defface romacs-mail-section '((t :inherit (bold font-lock-keyword-face)))
  "Face for section headings in mail views."
  :group 'romacs-mail)

(defface romacs-mail-header-label '((t :inherit shadow))
  "Face for message header field names."
  :group 'romacs-mail)

(defface romacs-mail-header-value '((t :inherit default))
  "Face for message header values."
  :group 'romacs-mail)

(defface romacs-mail-header-subject '((t :inherit bold :height 1.1))
  "Face for the thread subject banner."
  :group 'romacs-mail)

(defface romacs-mail-attachment '((t :inherit link))
  "Face for clickable attachment lines."
  :group 'romacs-mail)

(defface romacs-mail-quoted '((t :inherit font-lock-comment-face))
  "Face for quoted reply lines in message bodies."
  :group 'romacs-mail)

(defface romacs-mail-unread-mark '((t :inherit romacs-working-running))
  "Face for the unread indicator icon."
  :group 'romacs-mail)

(defface romacs-mail-flag-mark '((t :inherit warning))
  "Face for the flagged indicator icon."
  :group 'romacs-mail)

(defface romacs-mail-spam-mark '((t :inherit error))
  "Face for the spam indicator icon."
  :group 'romacs-mail)

(defface romacs-mail-attach-mark '((t :inherit shadow))
  "Face for the attachment indicator icon."
  :group 'romacs-mail)

(defface romacs-mail-tag '((t :inherit romacs-layer-glass))
  "Base face for mail tag chips."
  :group 'romacs-mail)

(defface romacs-mail-tag-inbox '((t :inherit (romacs-working-running romacs-mail-tag)))
  "Tag chip face for `inbox'."
  :group 'romacs-mail)

(defface romacs-mail-tag-unread '((t :inherit (font-lock-keyword-face romacs-mail-tag) :weight bold))
  "Tag chip face for `unread'."
  :group 'romacs-mail)

(defface romacs-mail-tag-flagged '((t :inherit (warning romacs-mail-tag) :weight bold))
  "Tag chip face for `flagged'."
  :group 'romacs-mail)

(defface romacs-mail-tag-spam '((t :inherit (error romacs-mail-tag)))
  "Tag chip face for `spam'."
  :group 'romacs-mail)

(defface romacs-mail-tag-deleted '((t :inherit (error romacs-mail-tag) :strike-through t))
  "Tag chip face for `deleted'."
  :group 'romacs-mail)

(defface romacs-mail-tag-sent '((t :inherit (success romacs-mail-tag)))
  "Tag chip face for `sent'."
  :group 'romacs-mail)

(defface romacs-mail-tag-draft '((t :inherit (romacs-working-waiting romacs-mail-tag)))
  "Tag chip face for `draft'."
  :group 'romacs-mail)

(defface romacs-mail-tag-replied '((t :inherit (shadow romacs-mail-tag)))
  "Tag chip face for `replied'."
  :group 'romacs-mail)

(defface romacs-mail-tag-attachment '((t :inherit (font-lock-constant-face romacs-mail-tag)))
  "Tag chip face for `attachment'."
  :group 'romacs-mail)

(defface romacs-mail-tag-0 '((t :inherit (font-lock-type-face romacs-mail-tag)))
  "Theme-derived palette chip face 0."
  :group 'romacs-mail)

(defface romacs-mail-tag-1 '((t :inherit (font-lock-function-name-face romacs-mail-tag)))
  "Theme-derived palette chip face 1."
  :group 'romacs-mail)

(defface romacs-mail-tag-2 '((t :inherit (font-lock-string-face romacs-mail-tag)))
  "Theme-derived palette chip face 2."
  :group 'romacs-mail)

(defface romacs-mail-tag-3 '((t :inherit (font-lock-builtin-face romacs-mail-tag)))
  "Theme-derived palette chip face 3."
  :group 'romacs-mail)

(defface romacs-mail-tag-4 '((t :inherit (font-lock-constant-face romacs-mail-tag)))
  "Theme-derived palette chip face 4."
  :group 'romacs-mail)

(defface romacs-mail-tag-5 '((t :inherit (font-lock-variable-name-face romacs-mail-tag)))
  "Theme-derived palette chip face 5."
  :group 'romacs-mail)

(defface romacs-mail-avatar '((t :weight bold :inverse-video t))
  "Base face for sender initial chips."
  :group 'romacs-mail)

(defconst romacs-mail--tag-faces
  '(("inbox" . romacs-mail-tag-inbox)
    ("unread" . romacs-mail-tag-unread)
    ("flagged" . romacs-mail-tag-flagged)
    ("spam" . romacs-mail-tag-spam)
    ("deleted" . romacs-mail-tag-deleted)
    ("sent" . romacs-mail-tag-sent)
    ("draft" . romacs-mail-tag-draft)
    ("replied" . romacs-mail-tag-replied)
    ("attachment" . romacs-mail-tag-attachment))
  "Built-in tag names mapped to semantic faces.")

(defconst romacs-mail--palette-faces
  [romacs-mail-tag-0 romacs-mail-tag-1 romacs-mail-tag-2
   romacs-mail-tag-3 romacs-mail-tag-4 romacs-mail-tag-5]
  "Theme-derived faces cycled for custom tags.")

(defconst romacs-mail--avatar-faces
  [font-lock-keyword-face font-lock-function-name-face font-lock-type-face
   font-lock-constant-face font-lock-string-face font-lock-builtin-face]
  "Theme-derived faces cycled for sender initial chips.")

;;; Account configuration (pure expansion)

(defun romacs-mail--provider-defaults (provider)
  "Return default plist keys for PROVIDER symbol, or nil."
  (pcase provider
    ('gmail '(:imap "imap.gmail.com:993"
              :smtp "smtp.gmail.com:465"
              :sent "[Gmail]/Sent Mail"))
    (_ nil)))

(defun romacs-mail--plist-get-or (plist key defaults &optional fallback)
  "Return KEY from PLIST if present, else from DEFAULTS, else FALLBACK."
  (cond ((plist-member plist key) (plist-get plist key))
        ((plist-member defaults key) (plist-get defaults key))
        (t fallback)))

(defun romacs-mail--parse-host-port (spec default-port)
  "Split SPEC (`\"host[:port]\"') into (HOST . PORT) using DEFAULT-PORT."
  (if (string-match "\\`\\(.+\\):\\([0-9]+\\)\\'" spec)
      (cons (match-string 1 spec) (string-to-number (match-string 2 spec)))
    (cons spec default-port)))

(defun romacs-mail--default-tls (port)
  "Return default TLS mode string for PORT."
  (if (memq port '(465 993)) "tls" "starttls"))

(defun romacs-mail--mode-string (mode)
  "Normalize sync MODE symbol or string to a JSON wire value."
  (cond ((null mode) :null)
        ((symbolp mode) (symbol-name mode))
        (t mode)))

(defun romacs-mail--expand-folders (folders)
  "Expand FOLDERS into a JSON array of [PATTERN MODE] pairs."
  (let ((items (cond ((null folders) '("*"))
                     ((stringp folders) (list folders))
                     (t folders))))
    (vconcat
     (mapcar (lambda (item)
               (if (consp item)
                   (vector (car item) (romacs-mail--mode-string (cdr item)))
                 (vector item :null)))
             items))))

(defun romacs-mail--normalize-maildir (name maildir root)
  "Return MAILDIR for account NAME relative to ROOT when under ROOT."
  (cond
   ((null maildir) name)
   ((file-name-absolute-p maildir)
    (let ((abs-dir (directory-file-name (expand-file-name maildir)))
          (abs-root (file-name-as-directory (expand-file-name root))))
      (if (string-prefix-p abs-root (file-name-as-directory abs-dir))
          (directory-file-name (file-relative-name abs-dir abs-root))
        abs-dir)))
   (t (directory-file-name maildir))))

(defun romacs-mail--expand-smtp (spec address user pass tls)
  "Expand SMTP endpoint SPEC into a JSON object or `:null'."
  (if (null spec)
      :null
    (pcase-let* ((`(,host . ,port) (romacs-mail--parse-host-port spec 587))
                 (tls-mode (or (and tls (romacs-mail--mode-string tls))
                               (romacs-mail--default-tls port))))
      (romacs-agent-rpc-object
       "host" host "port" port "tls" tls-mode
       "user" (or user address "")
       "pass" (or pass :null)))))

(defun romacs-mail--expand-imap (spec address user pass tls sync folders idle)
  "Expand IMAP endpoint SPEC into a JSON object or `:null'."
  (if (null spec)
      :null
    (pcase-let* ((`(,host . ,port) (romacs-mail--parse-host-port spec 993))
                 (tls-mode (or (and tls (romacs-mail--mode-string tls))
                               (romacs-mail--default-tls port))))
      (romacs-agent-rpc-object
       "host" host "port" port "tls" tls-mode
       "user" (or user address "")
       "pass" (or pass :null)
       "sync" (romacs-mail--mode-string (or sync 'two-way))
       "folders" (romacs-mail--expand-folders folders)
       "idle" (or idle :null)))))

(defun romacs-mail--expand-account (entry root)
  "Expand account ENTRY (NAME . PLIST) against ROOT into wire JSON."
  (let* ((name (car entry))
         (plist (cdr entry))
         (defs (romacs-mail--provider-defaults (plist-get plist :provider)))
         (address (or (plist-get plist :address) ""))
         (display (or (plist-get plist :name) ""))
         (maildir (romacs-mail--normalize-maildir name (plist-get plist :maildir) root))
         (pass (plist-get plist :pass))
         (imap-spec (romacs-mail--plist-get-or plist :imap defs))
         (smtp-spec (romacs-mail--plist-get-or plist :smtp defs))
         (sent (romacs-mail--plist-get-or plist :sent defs "Sent"))
         (idle (romacs-mail--plist-get-or plist :idle defs "INBOX")))
    (romacs-agent-rpc-object
     "name" name "address" address "display" display "maildir" maildir
     "smtp" (romacs-mail--expand-smtp smtp-spec address
                                      (plist-get plist :smtp-user)
                                      (or (plist-get plist :smtp-pass) pass)
                                      (plist-get plist :smtp-tls))
     "imap" (romacs-mail--expand-imap imap-spec address
                                      (plist-get plist :imap-user)
                                      (or (plist-get plist :imap-pass) pass)
                                      (plist-get plist :imap-tls)
                                      (plist-get plist :sync)
                                      (plist-get plist :folders)
                                      idle)
     "sent" sent)))

(defun romacs-mail--configure-params ()
  "Build the `configure' RPC parameter table from current options."
  (romacs-agent-rpc-object
   "root" romacs-mail-root
   "ignore" (vconcat romacs-mail-ignore)
   "readonly" (if romacs-mail-readonly t :false)
   "accounts" (vconcat (mapcar (lambda (entry)
                                 (romacs-mail--expand-account entry romacs-mail-root))
                               romacs-mail-accounts))))

;;;###autoload
(defun romacs-mail-account (name &rest plist)
  "Register or replace mail account NAME in `romacs-mail-accounts' with PLIST.
PLIST accepts :address, :name (display name), :imap \"host[:port]\",
:smtp \"host[:port]\", :maildir, :sync (two-way, pull or pull-push),
:folders, :sent, :pass, :idle and :provider (gmail)."
  (let ((entry (cons name plist)))
    (setq romacs-mail-accounts
          (if (assoc name romacs-mail-accounts)
              (mapcar (lambda (old) (if (equal (car old) name) entry old))
                      romacs-mail-accounts)
            (append romacs-mail-accounts (list entry)))))
  (when (romacs-mail-connected-p)
    (romacs-mail--send-configure))
  romacs-mail-accounts)

(defun romacs-mail-account-from (entry)
  "Format the RFC 5322 From string for account ENTRY."
  (let ((address (plist-get (cdr entry) :address))
        (display (plist-get (cdr entry) :name)))
    (if (and display (not (string-empty-p display)))
        (format "%s <%s>" display address)
      (or address ""))))

;;; Formatting helpers (pure)

(defun romacs-mail-tag-face (tag)
  "Return the theme-derived face symbol for TAG."
  (or (cdr (assoc tag romacs-mail--tag-faces))
      (aref romacs-mail--palette-faces
            (mod (sxhash-equal tag) (length romacs-mail--palette-faces)))))

(defun romacs-mail-format-tag (tag)
  "Format TAG as a coloured chip string."
  (propertize (concat " " tag " ") 'face (romacs-mail-tag-face tag)))

(defun romacs-mail-format-tags (tags)
  "Format TAGS (a list or vector of strings) as space-separated chips."
  (mapconcat #'romacs-mail-format-tag (append tags nil) " "))

(defun romacs-mail-relative-date (unix-seconds &optional now)
  "Format UNIX-SECONDS relative to NOW (default current time)."
  (if (not (numberp unix-seconds))
      ""
    (let* ((now-sec (or now (float-time)))
           (msg-time (seconds-to-time unix-seconds))
           (now-time (seconds-to-time now-sec))
           (msg-day (format-time-string "%Y-%m-%d" msg-time))
           (today (format-time-string "%Y-%m-%d" now-time))
           (yesterday (format-time-string "%Y-%m-%d" (seconds-to-time (- now-sec 86400)))))
      (cond
       ((equal msg-day today) (format-time-string "%H:%M" msg-time))
       ((equal msg-day yesterday) "Yesterday")
       ((equal (format-time-string "%Y" msg-time) (format-time-string "%Y" now-time))
        (format-time-string "%b %d" msg-time))
       (t (format-time-string "%Y-%m-%d" msg-time))))))

(defun romacs-mail-sender-chip (from)
  "Return a single-initial coloured badge string for sender FROM."
  (let* ((clean (string-trim (replace-regexp-in-string "[\"'<>]" "" (or from ""))))
         (letter (if (string-empty-p clean) "?" (upcase (substring clean 0 1))))
         (hue (aref romacs-mail--avatar-faces
                    (mod (sxhash-equal (downcase (or from "")))
                         (length romacs-mail--avatar-faces)))))
    (propertize (concat " " letter " ") 'face (list hue 'romacs-mail-avatar))))

(defun romacs-mail-icon (role &optional face)
  "Return the icon string for ROLE in FACE, or empty string."
  (or (romacs-icon role face) ""))

(defun romacs-mail--notify (text &optional kind)
  "Log TEXT in *Messages* and show a toast of KIND when layers are loaded."
  (let ((inhibit-message (fboundp 'romacs-layer-notify)))
    (message "%s" text))
  (when (fboundp 'romacs-layer-notify)
    (romacs-layer-notify text kind)))

;;; Daemon connection and RPC

(defvar romacs-mail-connect-hook nil
  "Hook run after the daemon connection completes its `hello' handshake.")

(defvar romacs-mail-status-functions nil
  "Functions called with `status' event params (a hash table).")

(defvar romacs-mail-changed-functions nil
  "Functions called with `changed' event params (a hash table).")

(defvar romacs-mail-arrived-functions nil
  "Functions called with `arrived' event params (a hash table).")

(defvar romacs-mail--status nil
  "Most recent `status' event params received from the daemon.")

(cl-defstruct (romacs-mail--conn (:constructor romacs-mail--conn-make) (:copier nil))
  "State of the single connection to the `romacs-mail' daemon."
  rpc ready hello index-path db
  (next 0)
  (pending (make-hash-table :test #'eql))
  queued retry-timer (retry-left 0) spawned)

(defvar romacs-mail--conn nil
  "Active `romacs-mail--conn' instance, or nil.")

(defconst romacs-mail--retry-interval 0.05
  "Seconds between async socket reconnect attempts after starting the daemon.")

(defconst romacs-mail--retry-max 40
  "Maximum async reconnect attempts before failing queued requests.")

(defun romacs-mail-socket-path ()
  "Return the Unix socket path of the `romacs-mail' daemon."
  (let ((runtime (or (getenv "XDG_RUNTIME_DIR") temporary-file-directory)))
    (expand-file-name "romacs/services/mail.sock" runtime)))

(defun romacs-mail-outbox-dir ()
  "Return the spool directory for outgoing messages."
  (let ((runtime (or (getenv "XDG_RUNTIME_DIR") temporary-file-directory)))
    (expand-file-name "romacs/mail/outbox" runtime)))

(defun romacs-mail--program ()
  "Locate the `romacs-mail' executable, or nil when not found."
  (or romacs-mail-program
      (let ((beside (and invocation-directory
                         (expand-file-name "romacs-mail" invocation-directory))))
        (and beside (file-executable-p beside) beside))
      (executable-find "romacs-mail")))

(defun romacs-mail-connected-p ()
  "Return non-nil when connected to the daemon and `hello' was received."
  (and romacs-mail--conn
       (romacs-mail--conn-ready romacs-mail--conn)
       (romacs-mail--conn-rpc romacs-mail--conn)
       (romacs-agent-rpc-live-p (romacs-mail--conn-rpc romacs-mail--conn))))

(defun romacs-mail-index-db ()
  "Return the read-only SQLite handle for the daemon's index, or nil."
  (when-let* ((conn romacs-mail--conn)
              (path (romacs-mail--conn-index-path conn)))
    (or (romacs-mail--conn-db conn)
        (when (file-readable-p path)
          (setf (romacs-mail--conn-db conn) (sqlite-open path t))))))

(defun romacs-mail--error (kind message)
  "Construct a synthetic JSON-RPC error hash table with KIND and MESSAGE."
  (romacs-agent-rpc-object
   "code" -32603 "message" message
   "data" (romacs-agent-rpc-object "kind" kind)))

(defun romacs-mail--fail-callbacks (callbacks err)
  "Invoke every callback in CALLBACKS with nil and ERR."
  (dolist (cb callbacks)
    (when (functionp cb)
      (ignore-errors (funcall cb nil err)))))

(defun romacs-mail-disconnect ()
  "Close the daemon connection, cancel retries, and release SQLite."
  (when-let* ((conn romacs-mail--conn))
    (setq romacs-mail--conn nil)
    (when-let* ((timer (romacs-mail--conn-retry-timer conn)))
      (cancel-timer timer)
      (setf (romacs-mail--conn-retry-timer conn) nil))
    (when-let* ((db (romacs-mail--conn-db conn)))
      (setf (romacs-mail--conn-db conn) nil)
      (ignore-errors (sqlite-close db)))
    (let ((queued (mapcar #'caddr (nreverse (romacs-mail--conn-queued conn))))
          (pending (hash-table-values (romacs-mail--conn-pending conn))))
      (setf (romacs-mail--conn-queued conn) nil)
      (clrhash (romacs-mail--conn-pending conn))
      (when-let* ((rpc (romacs-mail--conn-rpc conn)))
        (romacs-agent-rpc-close rpc))
      (let ((err (romacs-mail--error "disconnected" "Mail daemon disconnected")))
        (romacs-mail--fail-callbacks (append pending queued) err)))))

(defun romacs-mail--spawn-daemon ()
  "Start `romacs-mail serve' detached without blocking the main loop."
  (when-let* ((program (romacs-mail--program)))
    (let ((cmd (if (executable-find "setsid")
                   (list "setsid" "--fork" program "serve")
                 (list program "serve"))))
      (ignore-errors
        (make-process :name "romacs-mail-serve" :command cmd
                      :connection-type 'pipe :noquery t
                      :buffer nil :sentinel #'ignore))
      t)))

(defun romacs-mail--try-socket (conn)
  "Attempt a non-blocking local socket connection for CONN; non-nil on success."
  (let ((socket (romacs-mail-socket-path)))
    (condition-case nil
        (let ((proc (make-network-process
                     :name "romacs-mail" :family 'local :service socket
                     :noquery t :coding 'no-conversion
                     :filter #'romacs-mail--filter
                     :sentinel #'romacs-mail--sentinel)))
          (process-put proc 'romacs-mail-conn conn)
          (setf (romacs-mail--conn-rpc conn) (romacs-agent-rpc-make proc conn))
          t)
      (error nil))))

(defun romacs-mail--retry-connect ()
  "Timer callback retrying socket connection after spawning the daemon."
  (when-let* ((conn romacs-mail--conn))
    (setf (romacs-mail--conn-retry-timer conn) nil)
    (cond
     ((romacs-mail--try-socket conn) nil)
     ((> (romacs-mail--conn-retry-left conn) 0)
      (cl-decf (romacs-mail--conn-retry-left conn))
      (setf (romacs-mail--conn-retry-timer conn)
            (run-at-time romacs-mail--retry-interval nil #'romacs-mail--retry-connect)))
     (t
      (let ((queued (mapcar #'caddr (nreverse (romacs-mail--conn-queued conn)))))
        (setf (romacs-mail--conn-queued conn) nil)
        (setq romacs-mail--conn nil)
        (romacs-mail--notify "Mail daemon did not answer" 'error)
        (romacs-mail--fail-callbacks
         queued (romacs-mail--error "unavailable" "Mail daemon did not answer")))))))

(defun romacs-mail-connect ()
  "Ensure a non-blocking connection to the `romacs-mail' daemon is active."
  (if (and romacs-mail--conn
           (or (and (romacs-mail--conn-rpc romacs-mail--conn)
                    (romacs-agent-rpc-live-p (romacs-mail--conn-rpc romacs-mail--conn)))
               (romacs-mail--conn-retry-timer romacs-mail--conn)))
      romacs-mail--conn
    (let ((conn (romacs-mail--conn-make)))
      (setq romacs-mail--conn conn)
      (unless (romacs-mail--try-socket conn)
        (unless (romacs-mail--conn-spawned conn)
          (setf (romacs-mail--conn-spawned conn) t)
          (romacs-mail--spawn-daemon))
        (setf (romacs-mail--conn-retry-left conn) romacs-mail--retry-max
              (romacs-mail--conn-retry-timer conn)
              (run-at-time romacs-mail--retry-interval nil #'romacs-mail--retry-connect)))
      conn)))

(defun romacs-mail--dispatch-request (conn method params callback)
  "Write JSON-RPC request METHOD with PARAMS on CONN and record CALLBACK."
  (let ((id (cl-incf (romacs-mail--conn-next conn))))
    (when callback
      (puthash id callback (romacs-mail--conn-pending conn)))
    (romacs-agent-rpc-send
     (romacs-mail--conn-rpc conn)
     (romacs-agent-rpc-request id method (or params (romacs-agent-rpc-object))))
    id))

(defun romacs-mail--send-configure (&optional callback)
  "Send current account options to the daemon via `configure'."
  (when (romacs-mail-connected-p)
    (romacs-mail--dispatch-request
     romacs-mail--conn "configure" (romacs-mail--configure-params) callback)))

(defun romacs-mail-request (method params &optional callback)
  "Send async RPC METHOD with PARAMS; call CALLBACK with (RESULT ERROR).
Connects and queues the request if the handshake has not finished yet."
  (let ((conn (romacs-mail-connect)))
    (if (romacs-mail-connected-p)
        (romacs-mail--dispatch-request conn method params callback)
      (push (list method params callback) (romacs-mail--conn-queued conn))
      nil)))

(defun romacs-mail--handle-hello (conn msg)
  "Process daemon welcome MSG on CONN, send `configure', and flush queued calls."
  (let ((index (gethash "index" msg)))
    (setf (romacs-mail--conn-hello conn) msg
          (romacs-mail--conn-index-path conn) (and (stringp index) index)
          (romacs-mail--conn-ready conn) t)
    (romacs-mail--dispatch-request conn "configure" (romacs-mail--configure-params) nil)
    (let ((queued (nreverse (romacs-mail--conn-queued conn))))
      (setf (romacs-mail--conn-queued conn) nil)
      (dolist (req queued)
        (romacs-mail--dispatch-request conn (nth 0 req) (nth 1 req) (nth 2 req))))
    (run-hooks 'romacs-mail-connect-hook)))

(defun romacs-mail--notify-arrived (params)
  "Show a notification toast for `arrived' event PARAMS."
  (let ((count (gethash "count" params))
        (folder (or (gethash "folder" params) "Inbox")))
    (when (and (integerp count) (> count 0))
      (romacs-mail--notify (format "%d new in %s" count folder)))))

(defun romacs-mail--handle-event (method params)
  "Dispatch daemon notification METHOD with PARAMS."
  (pcase method
    ("status"
     (setq romacs-mail--status params)
     (run-hook-with-args 'romacs-mail-status-functions params))
    ("changed"
     (run-hook-with-args 'romacs-mail-changed-functions params))
    ("arrived"
     (romacs-mail--notify-arrived params)
     (run-hook-with-args 'romacs-mail-arrived-functions params))))

(defun romacs-mail--receive (conn msg)
  "Route parsed JSON hash table MSG received on CONN."
  (let ((id (gethash "id" msg))
        (method (gethash "method" msg)))
    (cond
     ((gethash "hello" msg)
      (romacs-mail--handle-hello conn msg))
     ((integerp id)
      (when-let* ((cb (gethash id (romacs-mail--conn-pending conn))))
        (remhash id (romacs-mail--conn-pending conn))
        (funcall cb (gethash "result" msg) (gethash "error" msg))))
     ((stringp method)
      (romacs-mail--handle-event method (or (gethash "params" msg) (romacs-agent-rpc-object)))))))

(defun romacs-mail--filter (process chunk)
  "Process filter for the `romacs-mail' socket PROCESS receiving CHUNK."
  (when-let* ((conn (process-get process 'romacs-mail-conn)))
    (let ((lines (romacs-agent-rpc-lines (romacs-mail--conn-rpc conn) chunk)))
      (if (eq lines 'over)
          (romacs-mail-disconnect)
        (dolist (line lines)
          (when-let* ((msg (romacs-agent-rpc-parse line)))
            (romacs-mail--receive conn msg)))))))

(defun romacs-mail--sentinel (process _event)
  "Process sentinel for the `romacs-mail' socket PROCESS."
  (unless (process-live-p process)
    (when (eq (process-get process 'romacs-mail-conn) romacs-mail--conn)
      (romacs-mail-disconnect))))

(provide 'romacs-mail)
;;; romacs-mail.el ends here
