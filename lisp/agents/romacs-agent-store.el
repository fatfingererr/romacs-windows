;;; romacs-agent-store.el --- SQLite tables for queued prompts, commands, and shared store open  -*- lexical-binding: t -*-
;; SPDX-License-Identifier: GPL-3.0-or-later
;; Maintainer: Thanos Apollo <public@thanosapollo.org>

;;; Commentary:
;; Shared SQLite open/writer plumbing (`sessions.sqlite' in WAL mode) for the
;; remaining tables (`queued', `commands', and the sibling tables owned by
;; `romacs-agent-events', `romacs-agent-turns', and `romacs-agent-history')
;; plus pure row-tuple helpers over the 23-element rows returned by
;; `romacs-agent-index'.  Session rows themselves live on disk
;; (`manifest.json' + `status.json' + `host.json') and are never read from or
;; written to SQLite.

;;; Code:

(require 'cl-lib)
(require 'romacs-agent)
(require 'romacs-agent-writer)

(defconst romacs-agent-store--schema
  '("create table if not exists queued (session text not null, id text not null, position real not null,
       item text not null, primary key (session, id))"
    "create table if not exists commands (key text primary key, digest text not null, outcome text not null,
       at real not null)"
    "create index if not exists commands_at on commands (at)")
  "The tables and indexes made when the database is opened to write.")

(defvar romacs-agent-store--db nil
  "The open database, as ((FILE . QUEUED) . DB), or nil: QUEUED when it
was opened to read, its writes queued to the writer.")

(defun romacs-agent-store--file ()
  "Path to the shared SQLite file under the agents' state root."
  (expand-file-name "sessions.sqlite" (romacs-agent--state-root)))

(defvar romacs-agent-store--readonly nil
  "Whether this process's connection only reads: the editor's, whose
writes go to the writer (`romacs-agent-writer-queued-p').  Its tables are
the writer's to make.")

(defun romacs-agent-store-readonly-p ()
  "Whether this process only reads the store (`romacs-agent-store--readonly')."
  romacs-agent-store--readonly)

(defun romacs-agent-store--open ()
  "The database of the current state root, opened and made once; nil when
this build has no SQLite or it cannot be opened.  In the editor, whose
writes are queued to the writer, it is opened to read, once the writer
has made it."
  (let* ((file (romacs-agent-store--file)) (queued (romacs-agent-writer-queued-p))
         ;; Opened as this process writes: one opened to write before its
         ;; writes were queued (early in a start) is opened again, to read.
         (key (cons file queued)))
    (if (equal (car romacs-agent-store--db) key) (cdr romacs-agent-store--db)
      (when (cdr romacs-agent-store--db) (ignore-errors (sqlite-close (cdr romacs-agent-store--db))))
      (setq romacs-agent-store--db nil)
      (if queued (romacs-agent-store--open-to-read file) (romacs-agent-store--open-to-write file)))))

(define-error 'romacs-agent-store-unread "The agents' store could not be read")

(defun romacs-agent-store--readable (what &optional listing)
  "The store opened to read, or nil when there is none.  A store there
that will not open signals `romacs-agent-store-unread' with WHAT, naming
what was read.  For LISTING, one the writer is still to make also signals."
  (or (condition-case err (romacs-agent-store--open)
        (error (signal 'romacs-agent-store-unread (list what (error-message-string err)))))
      (when (or (and listing (romacs-agent-writer-queued-p))
                (condition-case err (file-attributes (romacs-agent-store--file))
                  (error (signal 'romacs-agent-store-unread (list what (error-message-string err))))))
        (signal 'romacs-agent-store-unread (list what "the store could not be opened")))))

(defconst romacs-agent-store-patient 60000
  "The milliseconds a process off the editor waits for the store's lock:
the writer and migration workers wait for each other rather than lose a write.")

(defvar romacs-agent-store-patience 200
  "The milliseconds this process's connection waits for the store's lock,
from its first statement: short in the editor, which must not stall,
`romacs-agent-store-patient' off it.")

(defun romacs-agent-store--open-to-read (file)
  "FILE opened to read, or nil while the writer has not made its tables.
The writer is asked to then, once (`romacs-agent-store--made')."
  (if (not (file-exists-p file))
      (progn (romacs-agent-store--make-soon) nil)
    (condition-case err
        (let ((db (sqlite-open file t)))
          (sqlite-pragma db (format "busy_timeout = %d" romacs-agent-store-patience))
          (if (< (caar (sqlite-select db "select count(*) from sqlite_master where type = 'table' and name in ('queued', 'commands', 'events', 'turns', 'transcripts')"))
                 5)
              (progn (sqlite-close db) (romacs-agent-store--make-soon) nil)
            (setq romacs-agent-store--readonly t)
            (setq romacs-agent-store--db (cons (cons file t) db))
            db))
      (error (message "romacs-agent-store: %s" (error-message-string err)) nil))))

(defvar romacs-agent-store--making nil "Whether the writer is making the store.")

(defvar romacs-agent-store-readable-hook nil
  "Run in the editor once the writer has answered its asking to make the
store (`romacs-agent-store--make-soon'): what waited for the store to be
read here goes on.")

(defun romacs-agent-store--make-soon ()
  "Ask the writer to make the store, once until it has."
  (unless romacs-agent-store--making
    (setq romacs-agent-store--making t)
    (romacs-agent-write 'romacs-agent-store--made nil
                        (lambda (_answer)
                          (setq romacs-agent-store--making nil)
                          (romacs-agent--run-hook 'romacs-agent-store-readable-hook)))))

(defvar romacs-agent-store-made-functions nil
  "Functions that make the tables of the store's other modules, called by
the writer once it has opened it (`romacs-agent-store--made').")

(defun romacs-agent-store--writer-open ()
  "In a writer: the store opened, its directory made first."
  (make-directory (file-name-directory (romacs-agent-store--file)) t)
  (romacs-agent-store--open))

(defun romacs-agent-store--made ()
  "In a writer: the store opened, every module's tables made."
  (when (romacs-agent-store--writer-open) (run-hooks 'romacs-agent-store-made-functions) t))

(defun romacs-agent-store--writer-start ()
  "The writer's start: the store opened, its tables made, its waits long,
its commits not synced one by one (`synchronous=NORMAL')."
  (when-let* ((db (let ((romacs-agent-store-patience romacs-agent-store-patient)) (romacs-agent-store--writer-open))))
    (sqlite-pragma db "synchronous = NORMAL")
    (romacs-agent-store--made)))

(add-hook 'romacs-agent-writer-start-functions #'romacs-agent-store--writer-start)

(defun romacs-agent-store--writer-bindings ()
  "What the writer starts with: the editor's agents' options, registered
driver sources, and the long wait for the store's lock."
  (cons (cons 'romacs-agent-store-patience romacs-agent-store-patient)
        (romacs-agent--fold-bindings (mapcar #'car romacs-agent--drivers))))

(setq romacs-agent-writer-bindings-function #'romacs-agent-store--writer-bindings)

(defconst romacs-agent-store--wal-limit (ash 64 20)
  "The longest the store's WAL file stays once it is reset, in bytes
\(crates/romacs-mcp/src/host.rs says the same).")

(defun romacs-agent-store--open-to-write (file)
  "FILE opened to write and its tables made; nil when it cannot be."
  (setq romacs-agent-store--readonly nil)
  (when (and (fboundp 'sqlite-available-p) (sqlite-available-p)
             (file-directory-p (file-name-directory file)))
    (condition-case err
        (let ((db (sqlite-open file)))
          (sqlite-pragma db (format "busy_timeout = %d" romacs-agent-store-patience))
          (sqlite-pragma db "journal_mode = WAL")
          (sqlite-pragma db (format "journal_size_limit = %d" romacs-agent-store--wal-limit))
          (dolist (statement romacs-agent-store--schema) (sqlite-execute db statement))
          (set-file-modes file #o600)
          (setq romacs-agent-store--db (cons (cons file nil) db))
          db)
      (sqlite-locked-error
       (if (>= romacs-agent-store-patience romacs-agent-store-patient) (signal (car err) (cdr err))
         (message "romacs-agent-store: %s" (error-message-string err))
         nil))
      (error (message "romacs-agent-store: %s" (error-message-string err)) nil))))

(defun romacs-agent-store--last-seq (journal)
  "The seq of JOURNAL's last record, read from its last bytes alone, or nil."
  (let ((size (file-attribute-size (file-attributes journal))))
    (when (and size (> size 0))
      (with-temp-buffer
        (set-buffer-multibyte nil)
        (insert-file-contents-literally journal nil (max 0 (- size 65536)) size)
        (goto-char (point-max))
        ;; A record's line ends with its seq and time, or starts with its seq.
        (and (or (re-search-backward "\"seq\":\\([0-9]+\\),\"t\":[-+.0-9eE]+}$" nil t)
                 (re-search-backward "^{\"seq\":\\([0-9]+\\)," nil t))
             (string-to-number (match-string 1)))))))

;;; Pure 23-element session row projection helpers

(defun romacs-agent-store-row-parent (row)
  "The id of the session that delegated the one ROW is, or nil."
  (nth 7 row))

(defun romacs-agent-store--row-unsupervised-p (row)
  "Whether ROW claims a supervisor that is gone: its state is one a
supervisor gives (starting, running, waiting-approval), its session is
not loaded here, and its supervisor's socket is absent."
  (and (member (nth 8 row) '("starting" "running" "waiting-approval"))
       (not (romacs-agent-loaded (car row)))
       (not (file-exists-p (romacs-agent--host-socket (car row))))))

(defun romacs-agent-store--row-of (row)
  "The `romacs-agent' record constructed from 23-element ROW alone.
A row whose supervisor is gone (`romacs-agent-store--row-unsupervised-p')
reads as `romacs-agent--unsupervised-state' says."
  (pcase-let* ((`(,id ,dir ,harness ,provider ,model ,title ,cwd ,parent ,state ,last ,cost ,input ,done ,seen ,settled
                  ,effort ,plan ,mode ,used ,window ,resume ,failed ,offer)
                row)
               (session (romacs-agent--make :id id :dir dir :harness (intern harness) :provider provider :model model
                                            :title title :cwd cwd
                                            :options (append (and parent (list :parent parent)) (and effort (list :effort effort))
                                                             (and (eql plan 1) (list :plan t)) (and resume (list :resume-at resume)))
                                            :state (intern (or state "detached")) :last-time last :cost cost
                                            :input-seq input :done-seq (or done 0) :seen-seq seen :settled-seq settled
                                            :failed (eql failed 1) :permission-mode mode :context-used used
                                            :context-window window :plan-offer offer)))
    (when (romacs-agent-store--row-unsupervised-p row)
      (setf (romacs-agent-state session) (romacs-agent--unsupervised-state session)))
    session))

(defun romacs-agent-store--row-settled-p (row)
  "Whether 23-element ROW is settled."
  (when-let* ((settled (nth 14 row)))
    (or (eql settled romacs-agent--inactive-settlement)
        (>= settled (max (or (nth 11 row) 0) (or (nth 12 row) 0))))))

;;; The agents service's commands (doc/agent-protocol.org, Commands)

(defun romacs-agent-store-command (key since)
  "The command KEY names, as it was kept since time SINCE: (DIGEST OUTCOME
AT), OUTCOME the JSON of its result, AT when it was kept; nil when none is."
  (when-let* ((db (romacs-agent-store--open)))
    (car (sqlite-select db "select digest, outcome, at from commands where key = ? and at >= ?" (list key since)))))

(defun romacs-agent-store-command-admit (key digest outcome since done)
  "Admit the command KEY names, of params DIGEST, kept as OUTCOME, by the
writer, in one step: DONE called with (ok t) once it is, (ok (DIGEST
OUTCOME AT)) when one of KEY was kept since time SINCE already, or (error ERR)."
  (romacs-agent-write 'romacs-agent-store--command-admitted (list key digest outcome since (float-time)) done
                      (list 'command key)))

(defun romacs-agent-store--command-admitted (key digest outcome since at)
  "Admit command KEY with DIGEST and OUTCOME at AT, pruning entries before SINCE."
  (let ((db (or (romacs-agent-store--open) (error "The agents' store could not be opened"))))
    (sqlite-execute db "delete from commands where key = ? and at < ?" (list key since))
    (if (> (sqlite-execute db "insert or ignore into commands (key, digest, outcome, at) values (?, ?, ?, ?)"
                           (list key digest outcome at))
           0)
        t
      (car (sqlite-select db "select digest, outcome, at from commands where key = ?" (list key))))))

(defun romacs-agent-store-command-put (key digest outcome &optional done at)
  "Keep the command KEY names, of params DIGEST, its OUTCOME the JSON of
its result, as of time AT (now by default), by the writer."
  (romacs-agent-write 'romacs-agent-store--command-row (list key digest outcome (or at (float-time))) done
                      (list 'command key)))

(defun romacs-agent-store--command-row (key digest outcome at)
  "Keep a command's row: t once it is, an error when it is not."
  (let ((db (or (romacs-agent-store--open) (error "The agents' store could not be opened"))))
    (sqlite-execute db "insert or replace into commands (key, digest, outcome, at) values (?, ?, ?, ?)"
                    (list key digest outcome at))
    t))

(defun romacs-agent-store-commands-prune (before most)
  "Let go of the commands kept before time BEFORE, and of all but the
MOST newest, by the writer."
  (romacs-agent-write 'romacs-agent-store--commands-pruned (list before most)))

(defun romacs-agent-store--commands-pruned (before most)
  "Prune commands older than BEFORE and keep at most MOST newest."
  (when-let* ((db (romacs-agent-store--open)))
    (sqlite-execute db "delete from commands where at < ?" (list before))
    (sqlite-execute db (concat "delete from commands where key in (select key from commands"
                               " order by at desc limit -1 offset ?)")
                    (list most))))

;;; Messages waiting in a session's queue (romacs#287)

(defun romacs-agent-store--item-json (item)
  "ITEM, a queued message all data, as the JSON its row keeps."
  (json-serialize
   (romacs-mcp--object "text" (romacs-agent-item-text item)
                       "images" (vconcat (romacs-agent-item-images item))
                       "messages" (vconcat (mapcar #'romacs-agent--message-json (romacs-agent-item-messages item)))
                       "own" (or (romacs-agent-item-own item) :null)
                       "user" (if (romacs-agent-item-user item) t :false))))

(defun romacs-agent-store--item-of (id position json)
  "The queued message a row keeps: ID, POSITION and its JSON."
  (let ((object (json-parse-string json)))
    (romacs-agent-item (gethash "text" object)
                       :images (append (gethash "images" object) nil)
                       :messages (mapcar (lambda (kept)
                                           (let ((message (romacs-agent--message-of kept)))
                                             (if (equal (plist-get message :text) "") (plist-put message :text nil) message)))
                                         (gethash "messages" object))
                       :kind 'next :own (romacs-agent--value (gethash "own" object))
                       :user (eq (gethash "user" object) t)
                       :id id :position position :kept t)))

(defun romacs-agent-store--with-queued-db (fn)
  "Call FN with a writable handle to the agents' store."
  (if (not (romacs-agent-writer-queued-p))
      (funcall fn (or (romacs-agent-store--open)
                      (error "No agents store to keep queued messages in")))
    (let* ((file (romacs-agent-store--file))
           (db (and (fboundp 'sqlite-available-p) (sqlite-available-p)
                    (file-exists-p file) (sqlite-open file))))
      (unless db (error "No agents store to keep queued messages in"))
      (unwind-protect
          (progn
            (sqlite-pragma db (format "busy_timeout = %d" romacs-agent-store-patience))
            (funcall fn db))
        (ignore-errors (sqlite-close db))))))

(defun romacs-agent-store--busy-error-p (err)
  "Non-nil when SQLite error ERR indicates a busy or locked database."
  (or (eq (car err) 'sqlite-locked-error)
      (and (stringp (cadr err)) (string-match-p "locked\\|busy" (cadr err)))))

(defun romacs-agent-store--sync-write (function args &optional done key)
  "Apply FUNCTION to ARGS synchronously; hand off to `romacs-agent-write'
when locked.  DONE receives `(ok VALUE)' or `(error ERR)' on completion."
  (condition-case err
      (let ((answer (list 'ok (apply function args))))
        (when done (funcall done answer))
        answer)
    (error
     (if (and (romacs-agent-writer-queued-p) (romacs-agent-store--busy-error-p err))
         (romacs-agent-write function args done key)
       (let ((answer (list 'error err)))
         (when done (funcall done answer))
         answer)))))

(defun romacs-agent-store-queued-put (id item &optional done)
  "Keep ITEM, waiting in the queue of the session ID names, synchronously;
hands off to the writer on lock contention."
  (romacs-agent-store--sync-write
   #'romacs-agent-store--queued-row
   (list id (romacs-agent-item-id item) (romacs-agent-item-position item)
         (romacs-agent-store--item-json item))
   done (list 'queued id (romacs-agent-item-id item))))

(defun romacs-agent-store-queued-reorder (id items)
  "Move the rows of ITEMS, waiting for the session ID names, to their
positions now, synchronously in one transaction; hands off if locked."
  (when items
    (romacs-agent-store--sync-write
     #'romacs-agent-store--queued-places
     (list id (mapcar (lambda (item) (cons (romacs-agent-item-id item) (romacs-agent-item-position item)))
                      items))
     nil (list 'queued-order id))))

(defun romacs-agent-store--queued-places (id places)
  "Move each row of session ID in PLACES, (ITEM-ID . POSITION), to its
position in one transaction, here."
  (romacs-agent-store--with-queued-db
   (lambda (db)
     (sqlite-execute db "begin immediate")
     (condition-case err
         (progn (pcase-dolist (`(,item-id . ,position) places)
                  (sqlite-execute db "update queued set position = ? where session = ? and id = ?"
                                  (list position id item-id)))
                (sqlite-execute db "commit"))
       (error (ignore-errors (sqlite-execute db "rollback"))
              (signal (car err) (cdr err))))
     t)))

(defun romacs-agent-store-queued-delete (id item-id &optional done)
  "Let go of kept message ITEM-ID of session ID, synchronously; hands off
to the writer if locked."
  (romacs-agent-store--sync-write
   #'romacs-agent-store--queued-row (list id item-id nil nil)
   done (list 'queued id item-id)))

(defun romacs-agent-store-queued-clear (id)
  "Let go of every message kept for session ID, synchronously; hands off if locked."
  (when (file-exists-p (romacs-agent-store--file))
    (romacs-agent-store--sync-write
     #'romacs-agent-store--queued-row (list id nil nil nil)
     nil (list 'queued id))))

(defun romacs-agent-store--queued-row (id item-id position json)
  "Keep the message ITEM-ID of session ID at POSITION as JSON, or delete it."
  (romacs-agent-store--with-queued-db
   (lambda (db)
     (cond (json (sqlite-execute db "insert or replace into queued values (?, ?, ?, ?)" (list id item-id position json)))
           (item-id (sqlite-execute db "delete from queued where session = ? and id = ?" (list id item-id)))
           (t (sqlite-execute db "delete from queued where session = ?" (list id))))
     t)))

(defun romacs-agent-store-queued (id)
  "The messages kept waiting for the session ID names, in order; none when
there is no store.  An unreadable store signals `romacs-agent-store-unread'."
  (when-let* ((db (romacs-agent-store--readable id)))
    (condition-case err
        (mapcar (lambda (row) (apply #'romacs-agent-store--item-of row))
                (sqlite-select db "select id, position, item from queued where session = ? order by position"
                               (list id)))
      (error (signal 'romacs-agent-store-unread (list id (error-message-string err)))))))

(defun romacs-agent-store--unsure-text (id title texts)
  "Warning message for task ID (TITLE) whose kept TEXTS could not be checked."
  (format "Messages queued for task %s (%s) may not have reached it, its records unread: %s.  They wait, unsent, for a later load that can tell whether they were; none is sent twice."
          id title (mapconcat (lambda (text) (format "%S" (car (split-string (or text "") "\n")))) texts ", ")))

(defun romacs-agent-store--sent-of (session kept)
  "What SESSION's records say of KEPT, messages kept for it, as
`romacs-agent--sent-queued' says."
  (let ((found (romacs-agent--sent-queued session (mapcar #'romacs-agent-item-id kept))))
    (when-let* ((unsure (cl-remove-if-not (lambda (item) (member (romacs-agent-item-id item) (cdr found))) kept)))
      (romacs-agent--raise session (list :type 'error :unsure t
                                         :text (romacs-agent-store--unsure-text
                                                (romacs-agent-id session) (romacs-agent-title session)
                                                (mapcar #'romacs-agent-item-text unsure)))))
    found))

(defun romacs-agent-store--requeue (session _manifest)
  "Restore queued messages for loaded SESSION, preserving order."
  (catch 'romacs-agent-store--unread
    (if (romacs-agent-cancelled session)
        (romacs-agent--clear-queue session)
      (let* ((waiting (romacs-agent-queue session))
             (ids (delq nil (mapcar #'romacs-agent-item-id waiting)))
             (kept (cl-remove-if (lambda (item) (member (romacs-agent-item-id item) ids))
                                 (condition-case err (romacs-agent-store-queued (romacs-agent-id session))
                                   (romacs-agent-store-unread
                                    (message "Romacs: %s's queued messages could not be read: %s"
                                             (romacs-agent-id session) (nth 2 err))
                                    (throw 'romacs-agent-store--unread nil)))))
             (found (and kept (romacs-agent-store--sent-of session kept))))
        (dolist (id (car found)) (romacs-agent-store-queued-delete (romacs-agent-id session) id))
        (setq kept (cl-remove-if (lambda (item) (or (member (romacs-agent-item-id item) (car found))
                                                    (member (romacs-agent-item-id item) (cdr found))))
                                 kept))
        (unless (or kept waiting (cdr found))
          (romacs-agent-mark (romacs-agent-id session) 'queued nil))
        (when kept
          (let ((order (let ((cut (1+ (or (cl-position-if #'romacs-agent-item-front waiting :from-end t) -1))))
                         (append (seq-take waiting cut) kept (seq-drop waiting cut)))))
            (setf (romacs-agent-queue session) nil (romacs-agent-queue-tail session) nil
                  (romacs-agent-queue-length session) 0)
            (when waiting
              (let ((place (- (apply #'min (mapcar #'romacs-agent-item-position order)) 1e-3)))
                (dolist (item order)
                  (setf (romacs-agent-item-position item) (setq place (+ place 1e-3))))
                (romacs-agent-store-queued-reorder (romacs-agent-id session)
                                                   (cl-remove-if-not #'romacs-agent-item-kept order))))
            (let ((romacs-agent--queue-quiet t))
              (dolist (item order) (romacs-agent--enqueue session item)))
            (romacs-agent--changed session))
          (romacs-agent--dispatch session)
          (when (cl-find romacs-agent--limit-continue kept :key #'romacs-agent-item-own :test #'equal)
            (romacs-agent--go-on session)))))))

(add-hook 'romacs-agent-loaded-functions #'romacs-agent-store--requeue)
;; A session with messages kept waiting is loaded as a restore runs.
(add-to-list 'romacs-agent-mark-kinds
             (cons 'queued (lambda (dir _manifest)
                             (condition-case nil
                                 (and (romacs-agent-store-queued (file-name-nondirectory (directory-file-name dir))) t)
                               (romacs-agent-store-unread t)))))

(provide 'romacs-agent-store)
;;; romacs-agent-store.el ends here
