;;; romacs-mail-tests.el --- Tests for built-in Romacs mail UI -*- lexical-binding: t -*-
;; SPDX-License-Identifier: GPL-3.0-or-later

;;; Commentary:
;; Unit and integration tests for `romacs-mail*.el': pure account expansion,
;; defaults, SQLite list paging via `romacs-rows-sql', and async RPC against
;; an in-process local-socket fake daemon.

;;; Code:

(require 'ert)
(require 'cl-lib)
(require 'romacs-agent-rpc)
(require 'romacs-defaults)
(require 'romacs-mail)
(require 'romacs-mail-home)
(require 'romacs-mail-search)
(require 'romacs-mail-show)
(require 'romacs-mail-send)

(declare-function sqlite-open "sqlite.c")
(declare-function sqlite-execute "sqlite.c")
(declare-function sqlite-close "sqlite.c")

;;; Pure account expansion tests

(ert-deftest romacs-mail-account-expansion-defaults-and-tls ()
  (let* ((entry '("Work" :address "me@example.org" :name "Me"
                  :imap "imap.example.org" :smtp "smtp.example.org:587"
                  :maildir "~/Mail/Work" :sync two-way))
         (wire (romacs-mail--expand-account entry "~/Mail"))
         (smtp (gethash "smtp" wire))
         (imap (gethash "imap" wire)))
    (should (equal (gethash "name" wire) "Work"))
    (should (equal (gethash "address" wire) "me@example.org"))
    (should (equal (gethash "display" wire) "Me"))
    (should (equal (gethash "maildir" wire) "Work"))
    (should (equal (gethash "sent" wire) "Sent"))
    (should (equal (gethash "host" smtp) "smtp.example.org"))
    (should (eql (gethash "port" smtp) 587))
    (should (equal (gethash "tls" smtp) "starttls"))
    (should (equal (gethash "user" smtp) "me@example.org"))
    (should (eq (gethash "pass" smtp) :null))
    (should (equal (gethash "host" imap) "imap.example.org"))
    (should (eql (gethash "port" imap) 993))
    (should (equal (gethash "tls" imap) "tls"))
    (should (equal (gethash "user" imap) "me@example.org"))
    (should (eq (gethash "pass" imap) :null))
    (should (equal (gethash "sync" imap) "two-way"))
    (should (equal (gethash "folders" imap) [["*" :null]]))
    (should (equal (gethash "idle" imap) "INBOX"))))

(ert-deftest romacs-mail-account-expansion-gmail-and-folders ()
  (let* ((gmail (romacs-mail--expand-account
                 '("Gmail" :address "u@example.com" :name "User"
                   :provider gmail :pass "mail/gmail")
                 "~/Mail"))
         (g-imap (gethash "imap" gmail))
         (g-smtp (gethash "smtp" gmail))
         (domain (romacs-mail--expand-account
                  '("Domain" :address "u@example.org" :name "User"
                    :imap "imap.example.org:993" :smtp "smtp.example.org"
                    :sync pull :folders ("INBOX" ("Sent" . pull-push)))
                  "~/Mail"))
         (d-imap (gethash "imap" domain))
         (archive (romacs-mail--expand-account
                   '("Archive" :address "old@example.org")
                   "~/Mail")))
    (should (equal (gethash "maildir" gmail) "Gmail"))
    (should (equal (gethash "sent" gmail) "[Gmail]/Sent Mail"))
    (should (equal (gethash "host" g-imap) "imap.gmail.com"))
    (should (eql (gethash "port" g-imap) 993))
    (should (equal (gethash "tls" g-imap) "tls"))
    (should (equal (gethash "pass" g-imap) "mail/gmail"))
    (should (equal (gethash "host" g-smtp) "smtp.gmail.com"))
    (should (eql (gethash "port" g-smtp) 465))
    (should (equal (gethash "tls" g-smtp) "tls"))
    (should (equal (gethash "sync" d-imap) "pull"))
    (should (equal (gethash "folders" d-imap) [["INBOX" :null] ["Sent" "pull-push"]]))
    (should (eq (gethash "imap" archive) :null))
    (should (eq (gethash "smtp" archive) :null))))

(ert-deftest romacs-mail-account-replaces-by-name ()
  (let ((romacs-mail-accounts nil)
        (romacs-mail--conn nil))
    (romacs-mail-account "Work" :address "a@example.org" :name "A")
    (romacs-mail-account "Home" :address "b@example.org" :name "B")
    (romacs-mail-account "Work" :address "a2@example.org" :name "A2")
    (should (= (length romacs-mail-accounts) 2))
    (should (equal (mapcar #'car romacs-mail-accounts) '("Work" "Home")))
    (should (equal (plist-get (cdr (assoc "Work" romacs-mail-accounts)) :address)
                   "a2@example.org"))))

;;; Pure formatting and From matching tests

(ert-deftest romacs-mail-formatting-and-reply-from-matching ()
  (let* ((now 1764936000)
         (accounts '(("Work" :address "work@example.org" :name "Work User")
                     ("Home" :address "home@example.net" :name "Home User")))
         (hdrs '(:from "Alice <alice@example.com>"
                 :to "Home User <home@example.net>, Bob <bob@example.com>"
                 :cc "Carol <carol@example.com>"
                 :subject "Hello"
                 :message-id "msg-1@example.com"
                 :references "<root@example.com>"))
         (reply (romacs-mail-send--reply-headers hdrs accounts t)))
    (should (equal (romacs-mail-relative-date now now)
                   (format-time-string "%H:%M" (seconds-to-time now))))
    (should (equal (romacs-mail-relative-date (- now 86400) now) "Yesterday"))
    (should (eq (romacs-mail-tag-face "inbox") 'romacs-mail-tag-inbox))
    (should (eq (romacs-mail-tag-face "custom-x") (romacs-mail-tag-face "custom-x")))
    (should (string-match-p "A" (substring-no-properties (romacs-mail-sender-chip "Alice <alice@example.com>"))))
    (should (equal (plist-get reply :from) "Home User <home@example.net>"))
    (should (equal (plist-get reply :to) "Alice <alice@example.com>"))
    (should (equal (plist-get reply :cc) "Bob <bob@example.com>, Carol <carol@example.com>"))
    (should (equal (plist-get reply :subject) "Re: Hello"))
    (should (equal (plist-get reply :in-reply-to) "<msg-1@example.com>"))
    (should (equal (plist-get reply :references) "<root@example.com> <msg-1@example.com>"))))

(ert-deftest romacs-mail-defaults-bind-cx-m-and-agent ()
  (let ((was romacs-defaults-mode)
        (orig-key (lookup-key ctl-x-map "m")))
    (mapc #'custom-reevaluate-setting romacs-defaults--session-options)
    (unwind-protect
        (progn
          (define-key ctl-x-map "m" 'compose-mail)
          (romacs-defaults-mode 1)
          (should (eq (lookup-key ctl-x-map "m") #'romacs-mail))
          (should (eq read-mail-command 'romacs-mail))
          (should (eq mail-user-agent 'romacs-mail-user-agent))
          (romacs-defaults-mode -1)
          (should (eq (lookup-key ctl-x-map "m") 'compose-mail)))
      (define-key ctl-x-map "m" orig-key)
      (when was (romacs-defaults-mode 1)))))

;;; Fake daemon + SQLite fixture harness

(defun romacs-mail-tests--make-db (path)
  "Create a fixture SQLite index at PATH matching doc/mail-protocol.org."
  (let ((db (sqlite-open path)))
    (unwind-protect
        (progn
          (sqlite-execute db "pragma journal_mode=WAL")
          (sqlite-execute
           db
           "create table threads (
              id integer primary key,
              newest integer not null,
              subject text not null,
              authors text not null,
              total integer not null,
              unread integer not null,
              tags text not null,
              attach integer not null)")
          (sqlite-execute db "create index threads_newest on threads (newest desc, id asc)")
          (sqlite-execute db "insert into threads values (1, 1764900300, 'Alpha Subject', 'Alice', 2, 1, 'inbox unread', 1)")
          (sqlite-execute db "insert into threads values (2, 1764900200, 'Beta Subject', 'Bob', 1, 0, 'inbox flagged', 0)")
          (sqlite-execute db "insert into threads values (3, 1764900100, 'Gamma Archive', 'Carol', 3, 0, 'archived', 0)"))
      (sqlite-close db))))

(defun romacs-mail-tests--wait (pred &optional timeout)
  "Pump process output until PRED returns non-nil or TIMEOUT seconds elapse."
  (let ((deadline (+ (float-time) (or timeout 3.0))))
    (while (and (not (funcall pred)) (< (float-time) deadline))
      (accept-process-output nil 0.02)))
  (funcall pred))

(defmacro romacs-mail-tests--with-daemon (handler &rest body)
  "Run BODY against a local fake daemon whose request handler is HANDLER.
Binds `fake-db', `fake-requests', `fake-peer', `fake-send-event',
and `fake-toasts'."
  (declare (indent 1) (debug t))
  `(let* ((runtime (make-temp-file "rmail" t))
          (svc-dir (expand-file-name "romacs/services" runtime))
          (sock (expand-file-name "mail.sock" svc-dir))
          (fake-db (expand-file-name "index.sqlite" runtime))
          (fake-requests nil)
          (fake-peer nil)
          (fake-toasts nil)
          (fake-server nil)
          (process-environment (cons (concat "XDG_RUNTIME_DIR=" runtime) process-environment))
          (romacs-mail-accounts '(("Work" :address "me@example.org" :name "Me"
                                   :imap "imap.example.org" :smtp "smtp.example.org:587")))
          (romacs-mail--status nil)
          (romacs-mail--conn nil))
     (make-directory svc-dir t)
     (romacs-mail-tests--make-db fake-db)
     (cl-letf (((symbol-function 'romacs-layer-notify)
                (lambda (text &optional kind) (push (cons text kind) fake-toasts))))
       (unwind-protect
           (progn
             (setq fake-server
                   (make-network-process
                    :name "fake-mail-daemon" :server t :family 'local :service sock
                    :noquery t :coding 'no-conversion
                    :log (lambda (_srv peer _msg)
                           (let ((rpc (romacs-agent-rpc-make peer)))
                             (process-put peer 'rpc rpc)
                             (setq fake-peer rpc)
                             (set-process-filter
                              peer
                              (lambda (p chunk)
                                (let* ((r (process-get p 'rpc))
                                       (lines (romacs-agent-rpc-lines r chunk)))
                                  (when (listp lines)
                                    (dolist (line lines)
                                      (when-let* ((msg (romacs-agent-rpc-parse line)))
                                        (let ((id (gethash "id" msg))
                                              (method (gethash "method" msg))
                                              (params (gethash "params" msg)))
                                          (push (list method params id) fake-requests)
                                          (let ((reply (funcall ,handler method params id)))
                                            (when reply (romacs-agent-rpc-send r reply))))))))))
                             (romacs-agent-rpc-send
                              rpc
                              (romacs-agent-rpc-object
                               "hello" "romacs-mail" "version" [1 1]
                               "capabilities" ["search" "count" "show" "part" "tag" "send" "sync" "status" "configure"]
                               "max_line" 1048576 "index" fake-db))))))
             (cl-flet ((fake-send-event (method params)
                         (romacs-agent-rpc-send fake-peer (romacs-agent-rpc-notification method params))))
               ,@body))
         (romacs-mail-disconnect)
         (when (and fake-peer (romacs-agent-rpc-live-p fake-peer))
           (romacs-agent-rpc-close fake-peer))
         (when (and fake-server (process-live-p fake-server))
           (delete-process fake-server))
         (dolist (b (buffer-list))
           (when (string-prefix-p "*romacs-mail" (buffer-name b))
             (kill-buffer b)))
         (delete-directory runtime t)))))

(defun romacs-mail-tests--default-handler (method params id)
  "Standard fake daemon responder for METHOD, PARAMS, and ID."
  (pcase method
    ("configure" (romacs-agent-rpc-result id (romacs-agent-rpc-object)))
    ("status"
     (romacs-agent-rpc-result
      id (romacs-agent-rpc-object
          "accounts" (vector (romacs-agent-rpc-object "name" "Work" "state" "idle" "error" :null "last" 1764900300))
          "index" (romacs-agent-rpc-object "messages" 6 "threads" 3 "indexing" :null))))
    ("count"
     (let ((q (gethash "query" params)))
       (romacs-agent-rpc-result
        id (romacs-agent-rpc-object
            "count" (cond ((equal q "tag:inbox") 2)
                          ((equal q "tag:unread") 1)
                          ((equal q "*") 3)
                          (t 0))))))
    ("search"
     (let ((q (gethash "query" params)))
       (if (equal q "tag:inbox")
           (romacs-agent-rpc-result
            id (romacs-agent-rpc-object "from" "threads" "where" "tags like ?" "args" ["%inbox%"]))
         (romacs-agent-rpc-result
          id (romacs-agent-rpc-object "from" "threads" "where" :null "args" [])))))
    ("tag" (romacs-agent-rpc-result id (romacs-agent-rpc-object "messages" 1)))
    (_ (romacs-agent-rpc-result id (romacs-agent-rpc-object)))))

;;; Integration tests

(ert-deftest romacs-mail-connect-configures-and-home-updates ()
  (romacs-mail-tests--with-daemon #'romacs-mail-tests--default-handler
    (save-window-excursion
      (romacs-mail)
      (should (romacs-mail-tests--wait
               (lambda ()
                 (and (romacs-mail-connected-p)
                      (cl-some (lambda (r) (equal (car r) "configure")) fake-requests)
                      (with-current-buffer romacs-mail-home-buffer-name
                        (eql (gethash "tag:inbox" romacs-mail-home--counts) 2))))))
      (with-current-buffer romacs-mail-home-buffer-name
        (should (string-match-p "Inbox" (buffer-string)))
        (should (string-match-p "3 threads" (buffer-string)))
        (should (string-match-p "Work" (buffer-string)))
        ;; Push a live syncing status event and verify `romacs-working' transitions.
        (fake-send-event
         "status"
         (romacs-agent-rpc-object
          "accounts" (vector (romacs-agent-rpc-object "name" "Work" "state" "syncing" "error" :null "last" 1764900300))
          "index" (romacs-agent-rpc-object "messages" 6 "threads" 3 "indexing" :null)))
        (should (romacs-mail-tests--wait
                 (lambda () (string-match-p "syncing" (buffer-string)))))
        (let ((wid (list 'romacs-mail-home (current-buffer) "Work")))
          (should (eq (nth 1 (plist-get (romacs-working--element wid) :kind)) 'running)))))))

(ert-deftest romacs-mail-search-pages-sqlite-tags-and-events ()
  (romacs-mail-tests--with-daemon #'romacs-mail-tests--default-handler
    (save-window-excursion
      (romacs-mail-search "tag:inbox")
      (let ((buf (get-buffer "*romacs-mail-search: tag:inbox*")))
        (should buf)
        (should (romacs-mail-tests--wait
                 (lambda ()
                   (with-current-buffer buf
                     (and romacs-mail-search--source
                          (= (length (romacs-list-shown-rows)) 2))))))
        (with-current-buffer buf
          (should (= (plist-get (romacs-list-row) :id) 1))
          (should (string-match-p "Alpha Subject" (buffer-string)))
          (should (string-match-p "(2)" (buffer-string)))
          ;; Archive key sends `-inbox -unread +archived' on `thread:1'.
          (call-interactively #'romacs-mail-search-archive)
          (should (romacs-mail-tests--wait
                   (lambda ()
                     (cl-some (lambda (r)
                                (and (equal (car r) "tag")
                                     (equal (gethash "query" (cadr r)) "thread:1")
                                     (equal (gethash "add" (cadr r)) ["archived"])
                                     (equal (gethash "remove" (cadr r)) ["inbox" "unread"])))
                              fake-requests))))
          ;; Mutate fixture DB and push `changed' event -> row list updates.
          (let ((wdb (sqlite-open fake-db)))
            (unwind-protect
                (sqlite-execute wdb "update threads set tags = 'archived', unread = 0 where id = 1")
              (sqlite-close wdb)))
          (fake-send-event "changed" (romacs-agent-rpc-object "threads" [1]))
          (should (romacs-mail-tests--wait
                   (lambda ()
                     (with-current-buffer buf
                       (romacs-list-rows-redraw)
                       (= (length (romacs-list-shown-rows)) 1)))))
          (should (= (plist-get (romacs-list-row) :id) 2))
          ;; Push `arrived' event -> toast fired.
          (fake-send-event "arrived" (romacs-agent-rpc-object "account" "Work" "folder" "Inbox" "count" 3 "threads" [9]))
          (should (romacs-mail-tests--wait
                   (lambda () (cl-some (lambda (x) (equal (car x) "3 new in Inbox")) fake-toasts)))))))))

(ert-deftest romacs-mail-show-collapse-unread-body-file-and-part ()
  (let* ((tmp-dir (make-temp-file "rmail-show" t))
         (body-file (expand-file-name "big.txt" tmp-dir))
         (att-file (expand-file-name "doc.txt" tmp-dir)))
    (unwind-protect
        (progn
          (with-temp-file body-file (insert "Loaded from body_file successfully."))
          (with-temp-file att-file (insert "Attachment content."))
          (romacs-mail-tests--with-daemon
              (lambda (method params id)
                (pcase method
                  ("show"
                   (romacs-agent-rpc-result
                    id (romacs-agent-rpc-object
                        "messages"
                        (vector
                         (romacs-agent-rpc-object
                          "id" 10 "message_id" "m10@example.org" "date" 1764900100
                          "from" "Alice <alice@example.org>" "to" "me@example.org" "cc" ""
                          "subject" "Thread Topic" "tags" ["inbox"] "path" ""
                          "body" "First collapsed body." "body_file" :null
                          "encrypted" :false "signed" :false "attachments" [])
                         (romacs-agent-rpc-object
                          "id" 11 "message_id" "m11@example.org" "date" 1764900200
                          "from" "Bob <bob@example.org>" "to" "me@example.org" "cc" ""
                          "subject" "Re: Thread Topic" "tags" ["inbox" "unread"] "path" ""
                          "body" :null "body_file" body-file
                          "encrypted" :false "signed" :false
                          "attachments" (vector (romacs-agent-rpc-object
                                                 "part" 2 "name" "doc.txt"
                                                 "type" "text/plain" "size" 19)))))))
                  ("part"
                   (romacs-agent-rpc-result id (romacs-agent-rpc-object "path" att-file)))
                  (_ (romacs-mail-tests--default-handler method params id))))
            (save-window-excursion
              (romacs-mail-show 1)
              (let ((buf (get-buffer "*romacs-mail-thread: 1*")))
                (should (romacs-mail-tests--wait
                         (lambda ()
                           (with-current-buffer buf
                             (= (length romacs-mail-show--messages) 2)))))
                ;; Unread removed automatically on open.
                (should (romacs-mail-tests--wait
                         (lambda ()
                           (cl-some (lambda (r)
                                      (and (equal (car r) "tag")
                                           (equal (gethash "query" (cadr r)) "thread:1")
                                           (equal (gethash "remove" (cadr r)) ["unread"])))
                                    fake-requests))))
                (with-current-buffer buf
                  ;; Msg 10 (read, non-last) is collapsed; msg 11 (unread, last) expanded with body_file.
                  (should-not (string-match-p "First collapsed body" (buffer-string)))
                  (should (string-match-p "Loaded from body_file successfully" (buffer-string)))
                  ;; Toggle msg 10 expands it.
                  (goto-char (point-min))
                  (romacs-mail-show-toggle)
                  (should (string-match-p "First collapsed body" (buffer-string)))
                  ;; RET on attachment asks `part' and visits returned path.
                  (let ((pos (text-property-not-all (point-min) (point-max) 'romacs-mail-attachment nil)))
                    (should pos)
                    (goto-char pos)
                    (romacs-mail-show-open-or-toggle)
                    (should (romacs-mail-tests--wait
                             (lambda () (get-file-buffer att-file))))
                    (kill-buffer (get-file-buffer att-file))))))))
      (delete-directory tmp-dir t))))

(ert-deftest romacs-mail-send-spools-returns-immediately-and-reopens-on-fail ()
  (let ((send-replies nil))
    (romacs-mail-tests--with-daemon
        (lambda (method params id)
          (if (equal method "send")
              (progn
                ;; Defer reply to prove send returns immediately without blocking.
                (push (list id params) send-replies)
                nil)
            (romacs-mail-tests--default-handler method params id)))
      (save-window-excursion
        ;; Ensure connected first.
        (romacs-mail-connect)
        (should (romacs-mail-tests--wait #'romacs-mail-connected-p))
        ;; 1. Success path: spools, strips Fcc, toasts Sending..., then Sent.
        (romacs-mail-compose "dest@example.org" "Test OK" '(("Fcc" . "/tmp/should-not-write")))
        (should (eq message-send-mail-function #'romacs-mail-send-it))
        (message-goto-body)
        (insert "Hello body.")
        (let ((returned (romacs-mail-send-it)))
          (should returned))
        (should (equal (caar fake-toasts) "Sending…"))
        (should (romacs-mail-tests--wait (lambda () send-replies)))
        (let* ((req (pop send-replies))
               (req-id (car req))
               (req-params (cadr req))
               (spool (gethash "path" req-params)))
          (should (equal (gethash "from" req-params) "me@example.org"))
          (should (file-readable-p spool))
          (let ((content (with-temp-buffer (insert-file-contents spool) (buffer-string))))
            (should-not (string-match-p "^Fcc:" content))
            (should-not (string-match-p (regexp-quote mail-header-separator) content))
            (should (string-match-p "Hello body\\." content)))
          (romacs-agent-rpc-send
           fake-peer
           (romacs-agent-rpc-result req-id (romacs-agent-rpc-object "message_id" "<sent-1@example.org>")))
          (should (romacs-mail-tests--wait
                   (lambda () (cl-some (lambda (x) (equal (car x) "Sent")) fake-toasts)))))
        ;; 2. Failure path: toasts Failed: REASON and reopens spooled draft in message-mode.
        (romacs-mail-compose "dest@example.org" "Test Fail")
        (message-goto-body)
        (insert "Retry me.")
        (romacs-mail-send-it)
        (should (romacs-mail-tests--wait (lambda () send-replies)))
        (let* ((req (pop send-replies))
               (req-id (car req)))
          (romacs-agent-rpc-send
           fake-peer
           (romacs-agent-rpc-error req-id -32000 "smtp" "550 Rejected"))
          (should (romacs-mail-tests--wait
                   (lambda ()
                     (and (cl-some (lambda (x) (and (equal (car x) "Failed: 550 Rejected")
                                                    (eq (cdr x) 'error)))
                                   fake-toasts)
                          (cl-some (lambda (b)
                                     (string-prefix-p "*romacs-mail-failed-draft*" (buffer-name b)))
                                   (buffer-list))))))
          (let ((draft (cl-find-if (lambda (b)
                                     (string-prefix-p "*romacs-mail-failed-draft*" (buffer-name b)))
                                   (buffer-list))))
            (should draft)
            (with-current-buffer draft
              (should (derived-mode-p 'message-mode))
              (should (eq message-send-mail-function #'romacs-mail-send-it))
              (should (string-match-p "Retry me\\." (buffer-string))))))))))

(ert-deftest romacs-mail-test-materialized-search-refreshes-on-changed ()
  "Materialized search buffers re-run `search' with `replace' on `changed'."
  (let ((search-calls nil))
    (romacs-mail-tests--with-daemon
        (lambda (method params id)
          (pcase method
            ("search"
             (push (list (gethash "query" params) (gethash "replace" params)) search-calls)
             (romacs-agent-rpc-result
              id (romacs-agent-rpc-object
                  "from" "threads" "where" :null "args" [] "search" 42)))
            (_ (romacs-mail-tests--default-handler method params id))))
      (save-window-excursion
        (romacs-mail-search "from:alice")
        (should (romacs-mail-tests--wait (lambda () (= (length search-calls) 1))))
        (should (equal (car search-calls) '("from:alice" nil)))
        (let ((buf (get-buffer "*romacs-mail-search: from:alice*")))
          (should (romacs-mail-tests--wait
                   (lambda () (with-current-buffer buf (eq romacs-mail-search--search-id 42))))))
        (fake-send-event "changed" (romacs-agent-rpc-object "threads" [1]))
        (should (romacs-mail-tests--wait (lambda () (= (length search-calls) 2))))
        (should (equal (car search-calls) '("from:alice" 42)))))))

(provide 'romacs-mail-tests)
;;; romacs-mail-tests.el ends here
