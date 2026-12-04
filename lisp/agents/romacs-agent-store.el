;;; romacs-agent-store.el --- Per-session queued prompts and shared SQLite store open  -*- lexical-binding: t -*-
;; SPDX-License-Identifier: GPL-3.0-or-later
;; Maintainer: Thanos Apollo <public@thanosapollo.org>

;;; Commentary:
;; Per-session atomic JSON persistence (`DIR/queued.json') for queued user
;; drafts (with one-time lazy migration from the legacy SQLite `queued'
;; table), shared SQLite open/writer plumbing (`sessions.sqlite' in WAL mode)
;; for the remaining tables (`events' and `turns'), plus pure row-tuple
;; helpers over the 23-element rows returned by `romacs-agent-index'.

;;; Code:

(require 'cl-lib)
(require 'romacs-agent)
(require 'romacs-agent-writer)

(declare-function romacs--agent-owner-lock "crates/romacs-vm/src/prims/agent_log.rs" (root action))

(defun romacs-agent-store--ensure-owner ()
  "Acquire exclusive ownership of `STATE-ROOT/owner.lock' if free.
Return non-nil when held by this process."
  (romacs--agent-owner-lock (romacs-agent--state-root) 'acquire))

(defun romacs-agent-store--require-owner ()
  "Ensure this process owns `STATE-ROOT/owner.lock', or signal an error."
  (or (romacs-agent-store--ensure-owner)
      (error "Agents state root is owned by another process (owner.lock held): %s"
             (romacs-agent--state-root))))

(defun romacs-agent-store--release-owner ()
  "Release this process's exclusive lock on `STATE-ROOT/owner.lock'."
  (romacs--agent-owner-lock (romacs-agent--state-root) 'release))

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
          (if (< (caar (sqlite-select db "select count(*) from sqlite_master where type = 'table' and name in ('events', 'turns')"))
                 2)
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

(defun romacs-agent-store--row-of (row)
  "The `romacs-agent' record constructed from session ROW alone."
  (pcase-let* ((`(,id ,dir ,harness ,provider ,model ,title ,cwd ,parent ,state ,last ,cost ,input ,done ,seen ,settled
                  ,effort ,plan ,mode ,used ,window ,resume ,failed ,offer . ,_)
                row)
               (harness (intern (if (and (stringp harness) (not (string-empty-p harness))) harness "unknown"))))
    (romacs-agent--make :id id :dir dir :harness harness :provider provider :model model
                        :title title :cwd cwd
                        :options (append (and parent (list :parent parent)) (and effort (list :effort effort))
                                         (and (eql plan 1) (list :plan t)) (and resume (list :resume-at resume)))
                        :state (intern (or state "detached")) :last-time last :cost cost
                        :input-seq input :done-seq (or done 0) :seen-seq seen :settled-seq settled
                        :failed (eql failed 1) :permission-mode mode :context-used used
                        :context-window window :plan-offer offer)))

(defun romacs-agent-store--row-settled-p (row)
  "Whether 23-element ROW is settled."
  (when-let* ((settled (nth 14 row)))
    (or (eql settled romacs-agent--inactive-settlement)
        (>= settled (max (or (nth 11 row) 0) (or (nth 12 row) 0))))))

;;; Messages waiting in a session's queue (romacs#287)

(defun romacs-agent-store--queued-file (id)
  "Path to session ID's kept queued messages file (`DIR/queued.json')."
  (expand-file-name "queued.json" (expand-file-name id (romacs-agent--state-root))))

(defun romacs-agent-store--item-object (item)
  "Encode queued ITEM as a JSON-serializable hash table."
  (romacs-mcp--object "id" (romacs-agent-item-id item)
                      "position" (romacs-agent-item-position item)
                      "text" (romacs-agent-item-text item)
                      "images" (vconcat (romacs-agent-item-images item))
                      "messages" (vconcat (mapcar #'romacs-agent--message-json (romacs-agent-item-messages item)))
                      "own" (or (romacs-agent-item-own item) :null)
                      "user" (if (romacs-agent-item-user item) t :false)))

(defun romacs-agent-store--item-from-object (id position object)
  "Decode a queued item from ID, POSITION, and parsed JSON OBJECT strictly."
  (let ((text (gethash "text" object))
        (user (gethash "user" object))
        (own (gethash "own" object))
        (images (gethash "images" object))
        (messages (gethash "messages" object)))
    (unless (and (stringp id) (not (string-empty-p id)))
      (error "queued.json entry missing string id"))
    (unless (numberp position)
      (error "queued.json entry missing numeric position"))
    (unless (stringp text)
      (error "queued.json entry missing string text"))
    (unless (memq user '(t :false))
      (error "queued.json entry missing boolean user owner"))
    (unless (or (null own) (eq own :null) (stringp own))
      (error "queued.json entry has invalid own field"))
    (unless (or (null images) (vectorp images))
      (error "queued.json entry has invalid images field"))
    (unless (or (null messages) (vectorp messages))
      (error "queued.json entry has invalid messages field"))
    (romacs-agent-item text
                       :images (append images nil)
                       :messages (mapcar (lambda (kept)
                                           (let ((message (romacs-agent--message-of kept)))
                                             (if (equal (plist-get message :text) "")
                                                 (plist-put message :text nil)
                                               message)))
                                         messages)
                       :kind 'next :own (romacs-agent--value own)
                       :user (eq user t)
                       :id id :position position :kept t)))

(defun romacs-agent-store--queued-write-file (file items)
  "Atomically write ITEMS sorted by position to FILE (`DIR/queued.json')."
  (let ((sorted (sort (copy-sequence items)
                      (lambda (a b) (< (or (romacs-agent-item-position a) 0)
                                       (or (romacs-agent-item-position b) 0))))))
    (make-directory (file-name-directory file) t)
    (romacs-agent--write-json file (vconcat (mapcar #'romacs-agent-store--item-object sorted)))))

(defun romacs-agent-store--queued-read-file (id file)
  "Read and decode session ID's queued items from FILE.
Signals `romacs-agent-store-unread' if FILE cannot be read or parsed."
  (condition-case err
      (let ((raw (with-temp-buffer
                   (let ((coding-system-for-read 'utf-8)) (insert-file-contents file))
                   (json-parse-buffer :object-type 'hash-table :null-object :null :false-object :false))))
        (unless (vectorp raw)
          (error "queued.json is not a JSON array"))
        (let ((items (mapcar (lambda (obj)
                               (unless (hash-table-p obj) (error "queued.json entry is not an object"))
                               (romacs-agent-store--item-from-object
                                (gethash "id" obj) (gethash "position" obj) obj))
                             raw)))
          (sort items (lambda (a b) (< (or (romacs-agent-item-position a) 0)
                                       (or (romacs-agent-item-position b) 0))))))
    (error (signal 'romacs-agent-store-unread (list id (error-message-string err))))))

(defun romacs-agent-store--legacy-rows (table sql &optional args)
  "Query legacy SQLite TABLE with SQL and ARGS if `sessions.sqlite' has it.
Leaves the table untouched.  Signals on I/O or SQLite error."
  (let ((db-file (romacs-agent-store--file)))
    (when (and (file-attributes db-file) (fboundp 'sqlite-available-p) (sqlite-available-p))
      (let* ((cached (and (equal (caar romacs-agent-store--db) db-file) (cdr romacs-agent-store--db)))
             (db (or cached (let ((handle (or (sqlite-open db-file t)
                                              (error "Cannot open legacy store %s" db-file))))
                              (sqlite-pragma handle (format "busy_timeout = %d" romacs-agent-store-patience))
                              handle))))
        (unwind-protect
            (when (sqlite-select db "select 1 from sqlite_master where type = 'table' and name = ?" (list table))
              (sqlite-select db sql args))
          (unless cached (ignore-errors (sqlite-close db))))))))

(defun romacs-agent-store--legacy-queued (id file)
  "Migrate legacy queued rows for session ID from `sessions.sqlite' into FILE
once, leaving the SQLite table untouched.  Acquires ownership first and
re-checks FILE under ownership so a stale snapshot never revives deleted rows."
  (condition-case err
      (when (file-attributes (romacs-agent-store--file))
        (let ((owned (romacs-agent-store--ensure-owner)))
          (if (file-attributes file)
              (romacs-agent-store--queued-read-file id file)
            (let ((items (mapcar (lambda (row)
                                   (romacs-agent-store--item-from-object
                                    (nth 0 row) (nth 1 row) (json-parse-string (nth 2 row))))
                                 (romacs-agent-store--legacy-rows
                                  "queued" "select id, position, item from queued where session = ? order by position"
                                  (list id)))))
              (when (and items owned)
                (romacs-agent-store--queued-write-file file items))
              items))))
    (error (signal 'romacs-agent-store-unread (list id (error-message-string err))))))

(defun romacs-agent-store-queued (id)
  "The messages kept waiting for the session ID names, in order; none when
there are none.  Reads `DIR/queued.json'; when absent, migrates any legacy
rows from `sessions.sqlite' once.  Signals `romacs-agent-store-unread' on error."
  (let* ((file (romacs-agent-store--queued-file id))
         (exists (condition-case err (and (file-attributes file) t)
                   (error (signal 'romacs-agent-store-unread (list id (error-message-string err)))))))
    (if exists
        (romacs-agent-store--queued-read-file id file)
      (romacs-agent-store--legacy-queued id file))))

(defun romacs-agent-store--queued-mutate (id fn &optional done skip-when-missing)
  "Acquire `STATE-ROOT/owner.lock', load session ID's queued items under it,
transform via FN, and write atomically.  When SKIP-WHEN-MISSING is non-nil
and the state root does not exist yet, return `(ok t)' without creating it.
Calls DONE with `(ok t)' or `(error ERR)'."
  (let ((answer
         (if (and skip-when-missing (not (file-directory-p (romacs-agent--state-root))))
             '(ok t)
           (condition-case err
               (progn
                 (romacs-agent-store--require-owner)
                 (let* ((file (romacs-agent-store--queued-file id))
                        (items (romacs-agent-store-queued id))
                        (next (funcall fn items file)))
                   (unless (eq next :skip)
                     (romacs-agent-store--queued-write-file file next))
                   '(ok t)))
             (error (list 'error err))))))
    (when done (funcall done answer))
    answer))

(defun romacs-agent-store-queued-put (id item &optional done)
  "Keep ITEM, waiting in the queue of the session ID names, in `DIR/queued.json'."
  (romacs-agent-store--queued-mutate
   id
   (lambda (items _file)
     (let ((item-id (romacs-agent-item-id item)))
       (append (cl-remove-if (lambda (row) (equal (romacs-agent-item-id row) item-id)) items)
               (list item))))
   done))

(defun romacs-agent-store--queued-places (id places)
  "Move each kept item of session ID in PLACES, (ITEM-ID . POSITION), to its
new position in `DIR/queued.json'."
  (romacs-agent-store--queued-mutate
   id
   (lambda (items file)
     (if (and (null items) (not (file-exists-p file)))
         :skip
       (dolist (row items)
         (when-let* ((place (assoc (romacs-agent-item-id row) places)))
           (setf (romacs-agent-item-position row) (cdr place))))
       items))
   nil t))

(defun romacs-agent-store-queued-reorder (id items)
  "Move the kept entries of ITEMS for session ID to their current positions."
  (when items
    (romacs-agent-store--queued-places
     id (mapcar (lambda (item) (cons (romacs-agent-item-id item) (romacs-agent-item-position item))) items))))

(defun romacs-agent-store-queued-delete (id item-id &optional done)
  "Let go of kept message ITEM-ID of session ID in `DIR/queued.json'."
  (romacs-agent-store--queued-mutate
   id
   (lambda (items file)
     (let ((remaining (cl-remove-if (lambda (row) (equal (romacs-agent-item-id row) item-id)) items)))
       (if (or items (file-exists-p file)) remaining :skip)))
   done t))

(defun romacs-agent-store-queued-clear (id)
  "Let go of every message kept for session ID in `DIR/queued.json'."
  (romacs-agent-store--queued-mutate
   id (lambda (items file) (if (or items (file-exists-p file)) nil :skip)) nil t))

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
