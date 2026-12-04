;;; romacs-agent-store.el --- One table of the agent sessions, for listing them  -*- lexical-binding: t -*-
;; SPDX-License-Identifier: GPL-3.0-or-later
;; Maintainer: Thanos Apollo <public@thanosapollo.org>

;;; Commentary:
;; sessions.sqlite, in the agents' state root, has one row a session: what
;; a list of the sessions shows (its harness, provider and model, title,
;; directory, parent, state, last activity, cost) and the path of the
;; harness's own transcript.  It is a cache: made again from the sessions'
;; records whenever it is gone, deleting it loses nothing but speed.
;; Each row is replaced in place, one statement at a time, in WAL mode.
;;
;; A loaded session's row is written each time its state is kept
;; (`romacs-agent--keep', through `romacs-agent-kept-functions').  A
;; session no process has loaded gets its row from its manifest and kept
;; state (`romacs-agent-store-fill'), no journal read: a batch process
;; does it once (`romacs-agent-store-fill-soon').

;;; Code:

(require 'cl-lib)
(require 'romacs-agent)
(require 'romacs-agent-writer)

(declare-function romacs-agent-history--get "romacs-agent-history" (harness key))

(defconst romacs-agent-store--columns
  '(id dir harness provider model title cwd parent state last_time cost transcript
       input_seq done_seq seen_seq settled_seq attention
       effort plan permission_mode context_used context_window resume_time seq request failed plan_offer)
  "The table's columns, in order.")

(defconst romacs-agent-store--schema
  '("create table if not exists sessions (
       id text primary key, dir text not null, harness text, provider text, model text,
       title text, cwd text, parent text, state text, last_time real, cost real, transcript text,
       input_seq integer, done_seq integer, seen_seq integer, settled_seq integer,
       attention integer, effort text, plan integer, permission_mode text, context_used integer,
       context_window integer, resume_time real, seq integer, request text, failed integer,
       plan_offer integer)"
    "create index if not exists sessions_state on sessions (state)"
    "create index if not exists sessions_recent on sessions (last_time desc)"
    "create index if not exists sessions_cwd on sessions (cwd)"
    "create index if not exists sessions_parent on sessions (parent, request)"
    "create table if not exists board_folds (project text primary key)"
    "create table if not exists queued (session text not null, id text not null, position real not null,
       item text not null, primary key (session, id))"
    "create table if not exists commands (key text primary key, digest text not null, outcome text not null,
       at real not null)"
    "create index if not exists commands_at on commands (at)")
  "The table and its indexes, made when the database is opened.")

(defconst romacs-agent-store--version 7
  "The table's form (`user_version'): a database of another has its table
made in this form, its rows kept (`romacs-agent-store--reform').")

(defvar romacs-agent-store--db nil
  "The open database, as ((FILE . QUEUED) . DB), or nil: QUEUED when it
was opened to read, its writes queued to the writer.")

(defun romacs-agent-store--file ()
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
that will not open (of another version until the writer makes it again,
a lock timed out) signals `romacs-agent-store-unread' with WHAT, naming
what was read: unread rows are never taken for no rows.  For a LISTING
(which sessions have rows), so does one the editor's writer is still to
make: absent there is not yet, not none, and a start waits for it."
  (or (condition-case err (romacs-agent-store--open)
        (error (signal 'romacs-agent-store-unread (list what (error-message-string err)))))
      ;; There unless known absent: a link to one out of reach is there; a
      ;; lookup that fails is no proof of absence.
      (when (or (and listing (romacs-agent-writer-queued-p))
                (condition-case err (file-attributes (romacs-agent-store--file))
                  (error (signal 'romacs-agent-store-unread (list what (error-message-string err))))))
        (signal 'romacs-agent-store-unread (list what "the store could not be opened")))))

(defconst romacs-agent-store-patient 60000
  "The milliseconds a process off the editor waits for the store's lock:
the writer, a migration worker, a batch fill wait for each other rather
than lose a write.")

(defvar romacs-agent-store-patience 200
  "The milliseconds this process's connection waits for the store's lock,
from its first statement: short in the editor, which must not stall,
`romacs-agent-store-patient' off it.  A reader waits too: a WAL read is
refused a moment while another connection checkpoints or vacuums.")

(defun romacs-agent-store--open-to-read (file)
  "FILE opened to read, or nil while the writer has not made it as this
build reads it: not there yet, or of another version.  The writer is
asked to then, once (`romacs-agent-store--made').  A WAL snapshot read
never waits on a writer."
  (if (not (file-exists-p file))
      (progn (romacs-agent-store--make-soon) nil)
    (condition-case err
        (let ((db (sqlite-open file t)))
          (sqlite-pragma db (format "busy_timeout = %d" romacs-agent-store-patience))
          (if (not (and (equal (caar (sqlite-select db "pragma user_version")) romacs-agent-store--version)
                        ;; Every module's tables made: a store the writer is
                        ;; making this moment is not read yet.
                        (= (caar (sqlite-select db "select count(*) from sqlite_master where name in ('sessions', 'events', 'turns', 'transcripts')"))
                           4)))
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
  "In a writer: the store opened, its directory made first.  The writer
makes the store, in a home where no agent has run yet as well: nothing
else may have made the state directory."
  (make-directory (file-name-directory (romacs-agent-store--file)) t)
  (romacs-agent-store--open))

(defun romacs-agent-store--made ()
  "In a writer: the store opened, every module's tables made."
  (when (romacs-agent-store--writer-open) (run-hooks 'romacs-agent-store-made-functions) t))

(defun romacs-agent-store--writer-start ()
  "The writer's start: the store opened, its tables made, its waits long,
its commits not synced one by one (`synchronous=NORMAL', as a supervisor's
are): what a crash may lose of them is the writer's queue's window."
  ;; Its connection waits long; the editor, which runs this when it ends
  ;; with no writer (`romacs-agent-writer--here'), keeps its own short.
  (when-let* ((db (let ((romacs-agent-store-patience romacs-agent-store-patient)) (romacs-agent-store--writer-open))))
    (sqlite-pragma db "synchronous = NORMAL")
    (romacs-agent-store--made)))

(add-hook 'romacs-agent-writer-start-functions #'romacs-agent-store--writer-start)
(defun romacs-agent-store--writer-bindings ()
  "What the writer starts with: the editor's agents' options, registered
driver sources, and the long wait for the store's lock, every connection
of its life."
  (cons (cons 'romacs-agent-store-patience romacs-agent-store-patient)
        (romacs-agent--fold-bindings (mapcar #'car romacs-agent--drivers))))

(setq romacs-agent-writer-bindings-function #'romacs-agent-store--writer-bindings)

(defun romacs-agent-store--backfill-turn-failures (db)
  "Fill DB's unknown failure flags from the last turns through `done_seq'."
  (when (sqlite-select db "select 1 from sqlite_master where type = 'table' and name = 'turns'")
    (let ((columns (mapcar #'cadr (sqlite-select db "pragma table_info(turns)"))))
      (when (and (member "session" columns) (member "status" columns) (member "first_seq" columns))
        (sqlite-execute db "update sessions_reformed set failed = (
          select status = 'failed' from turns
          where session = sessions_reformed.id and first_seq <= sessions_reformed.done_seq
          order by first_seq desc limit 1)
          where failed is null")))))

(defun romacs-agent-store--reform (db)
  "Make DB's sessions table, of another version, in this one's form, every
row kept with the columns both forms have, in one transaction: a row lost
hides its session until a fill writes it again.  A row the new form
refuses (a column it needs, missing) is left out."
  (sqlite-execute db "begin immediate")
  (condition-case err
      (progn
        (when (sqlite-select db "select 1 from sqlite_master where type = 'table' and name = 'sessions'")
          (sqlite-execute db "drop table if exists sessions_reformed")
          (sqlite-execute db (string-replace "create table if not exists sessions ("
                                             "create table sessions_reformed ("
                                             (car romacs-agent-store--schema)))
          (let* ((new (mapcar #'cadr (sqlite-select db "pragma table_info(sessions_reformed)")))
                 (old (mapcar #'cadr (sqlite-select db "pragma table_info(sessions)")))
                 (both (string-join (seq-filter (lambda (column) (member column old)) new) ", ")))
            (sqlite-execute db (format "insert or ignore into sessions_reformed (%s) select %s from sessions" both both)))
          (romacs-agent-store--backfill-turn-failures db)
          (sqlite-execute db "drop table sessions")
          (sqlite-execute db "alter table sessions_reformed rename to sessions"))
        (sqlite-pragma db (format "user_version = %d" romacs-agent-store--version))
        (sqlite-execute db "commit"))
    (error (ignore-errors (sqlite-execute db "rollback")) (signal (car err) (cdr err)))))

(defconst romacs-agent-store--wal-limit (ash 64 20)
  "The longest the store's WAL file stays once it is reset, in bytes: it
grows past this while a reader holds its frames, and the last
connection's close pays for its length (crates/romacs-mcp/src/host.rs
says the same).")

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
          (unless (equal (caar (sqlite-select db "pragma user_version")) romacs-agent-store--version)
            (romacs-agent-store--reform db))
          (dolist (statement romacs-agent-store--schema) (sqlite-execute db statement))
          (set-file-modes file #o600)
          (setq romacs-agent-store--db (cons (cons file nil) db))
          db)
      ;; Off the editor a lock is waited out by the caller, never read
      ;; as no store.
      (sqlite-locked-error
       (if (>= romacs-agent-store-patience romacs-agent-store-patient) (signal (car err) (cdr err))
         (message "romacs-agent-store: %s" (error-message-string err))
         nil))
      (error (message "romacs-agent-store: %s" (error-message-string err)) nil))))

(defvar romacs-agent-store--transcripts nil
  "While a fill runs, each harness home's transcripts, listed once: a table
from (HARNESS . HOME) to a table from conversation id to path.")

(defun romacs-agent-store--listed (harness home)
  "HOME's transcripts of HARNESS by conversation id, listed once a fill."
  (let ((key (cons harness home)))
    (or (gethash key romacs-agent-store--transcripts)
        (puthash key (let ((table (make-hash-table :test #'equal)))
                       (pcase-dolist (`(,path . ,_) (ignore-errors (funcall (romacs-agent-history--get harness :files)
                                                                           home most-positive-fixnum)))
                         ;; Claude's file is named by the id; Codex's rollout ends with it.
                         (when (string-match "\\([0-9a-f]\\{8\\}-[0-9a-f-]\\{27\\}\\)\\.jsonl\\'" path)
                           (puthash (match-string 1 path) path table)))
                       table)
                 romacs-agent-store--transcripts))))

(defun romacs-agent-store--transcript (harness config-dir native)
  "The path of HARNESS's own transcript of conversation NATIVE, kept in
CONFIG-DIR (nil: its default), or nil."
  (when (stringp native)
    (require 'romacs-agent-history)
    (let ((home (romacs-agent--home harness config-dir)))
      (ignore-errors
        (if romacs-agent-store--transcripts
            (gethash native (romacs-agent-store--listed harness home))
          (funcall (romacs-agent-history--get harness :find) home native))))))

(defun romacs-agent-store-write (row &optional absent)
  "Put ROW, a plist of the columns' values (`romacs-agent-store--columns',
as keywords), in place of its session's, or only when it has none with
ABSENT; non-nil when it was written or queued to the writer, quietly nil
when the database cannot be written."
  (romacs-agent-written-p
   (romacs-agent-write 'romacs-agent-store--write-values (list (romacs-agent-store--row-values row) absent)
                       nil (list 'row (plist-get row :id)))))

(defun romacs-agent-store--row-values (row)
  "ROW, a plist of the columns' values, as the columns' values in order."
  (mapcar (lambda (column) (plist-get row (intern (format ":%s" column)))) romacs-agent-store--columns))

(defun romacs-agent-store--write-values (values absent)
  "Put VALUES, a row's columns in order, in place of its session's, or only
when it has none with ABSENT; non-nil when it was written.  A failure
signals: the writer sees it."
  (let ((db (or (romacs-agent-store--open) (error "No agents store to write a row in"))))
    (> (sqlite-execute db (format "insert or %s into sessions values (%s)" (if absent "ignore" "replace")
                                  (mapconcat (lambda (_) "?") romacs-agent-store--columns ","))
                       values)
       0)))

(defun romacs-agent-store-put (session &optional state again)
  "Write SESSION's row, its state STATE when given (as its records left it);
one that cannot be written now (the database busy) is tried once more a
moment later, unless AGAIN says this is that try."
  (unless (or (romacs-agent-store--put session state) again (not (romacs-agent-store--open)))
    (run-with-idle-timer 1 nil #'romacs-agent-store-put session state t)))

(defun romacs-agent-store--put (session state)
  "Write SESSION's row, with its stop marker taking precedence over STATE.
Return non-nil when written."
  (romacs-agent-store-write
   (list :id (romacs-agent-id session) :dir (romacs-agent-dir session)
         :harness (symbol-name (romacs-agent-harness session)) :provider (romacs-agent-provider session)
         :model (romacs-agent-model session) :title (romacs-agent-title session) :cwd (romacs-agent-cwd session)
         :parent (plist-get (romacs-agent-options session) :parent)
         :state (symbol-name (or (romacs-agent--stopped-state (romacs-agent-dir session))
                                 state (romacs-agent-state session) 'detached))
         :last_time (romacs-agent-last-time session) :cost (romacs-agent-cost session)
         :transcript (romacs-agent-store--transcript (romacs-agent-harness session) (romacs-agent-config-dir session)
                                                     (romacs-agent-harness-session session))
         :input_seq (romacs-agent-input-seq session) :done_seq (romacs-agent-done-seq session)
         :seen_seq (romacs-agent-seen-seq session) :settled_seq (romacs-agent-settled-seq session)
         :failed (if (romacs-agent-failed session) 1 0)
         ;; Wanting the user or its parent: its last turn failed, or a task
         ;; holding ends its parent may not have had yet.
         :attention (if (or (romacs-agent-failed session)
                            (and (plist-get (romacs-agent-options session) :parent) (romacs-agent-ends session)))
                        1 0)
         ;; What its chat's header says of it, from its row alone.
         :effort (plist-get (romacs-agent-options session) :effort)
         :plan (if (plist-get (romacs-agent-options session) :plan) 1 0)
         :permission_mode (and (romacs-agent-permission-mode session) (format "%s" (romacs-agent-permission-mode session)))
         :context_used (romacs-agent-context-used session) :context_window (romacs-agent-context-window session)
         :resume_time (and (fboundp 'romacs-agent-resume-time) (romacs-agent-resume-time session))
         ;; The last record its kept state folded.
         :seq (romacs-agent-seq session)
         :request (plist-get (romacs-agent-options session) :request)
         :plan_offer (romacs-agent-plan-offer session))))

;;; Filling it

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

(defun romacs-agent-store--read-fold (dir &optional text)
  "Read a saved fold from TEXT or the older state file in DIR."
  (let* ((file (expand-file-name "state.eld" dir))
         (source (or text (and (file-readable-p file)
                               (with-temp-buffer
                                 (let ((coding-system-for-read 'utf-8)) (insert-file-contents file))
                                 (buffer-string))))))
    (and source (ignore-errors (car (read-from-string source))))))

(defun romacs-agent-store--recorded-state (dir id state)
  "Read the state of session ID recorded in DIR, whose kept state is STATE."
  (or (romacs-agent--stopped-state dir)
      (cond ((file-exists-p (expand-file-name "cancelled" dir)) 'ended)
            ((and state (or (not (memq state '(running starting waiting-approval)))
                            (file-exists-p (romacs-agent--host-socket id))))
             state)
            (t 'detached))))

(defun romacs-agent-store--recorded-row (dir)
  "The row of the session recorded in DIR, from its manifest and its kept
state (`romacs-agent--kept-text'); no journal is read.  Nil with no
manifest."
  (when-let* ((manifest (romacs-agent--read-json (expand-file-name "manifest.json" dir))))
    (let* ((state (romacs-agent-store--read-fold
                   dir (and (fboundp 'romacs-agent-turns-fold) (romacs-agent-turns-fold (gethash "id" manifest)))))
           (kept (plist-get state :fields))
           (field (lambda (slot) (cdr (assq slot kept))))
           (options (gethash "options" manifest))
           (harness (gethash "harness" manifest))
           (transcript (romacs-agent-store--transcript (intern harness) (gethash "configDir" manifest)
                                                       (gethash "harnessSession" manifest)))
           (journal (expand-file-name "journal.jsonl" dir)))
      (list :id (gethash "id" manifest) :dir dir :harness harness
            :provider (or (gethash "provider" manifest) harness)
            :model (or (funcall field 'model) (and (hash-table-p options) (romacs-agent--value (gethash "model" options))))
            :title (or (funcall field 'title) (gethash "title" manifest)) :cwd (gethash "cwd" manifest)
            :parent (and (hash-table-p options) (romacs-agent--value (gethash "parent" options)))
            :request (and (hash-table-p options) (romacs-agent--value (gethash "request" options)))
            :state (symbol-name
                    (romacs-agent-store--recorded-state dir (gethash "id" manifest) (funcall field 'state)))
            :last_time (or (funcall field 'last-time)
                           (let ((file (or transcript journal)))
                             (and (file-exists-p file)
                                  (float-time (file-attribute-modification-time (file-attributes file))))))
            :cost (funcall field 'cost) :plan_offer (funcall field 'plan-offer) :transcript transcript
            ;; With no kept state, its activity is at most its last record:
            ;; settled only when settled since that.
            :input_seq (if kept (funcall field 'input-seq) (romacs-agent-store--last-seq journal))
            :done_seq (if kept (funcall field 'done-seq) (romacs-agent-store--last-seq journal))
            :seen_seq (let ((seen (gethash "seenSeq" manifest))) (and (integerp seen) seen))
            :settled_seq (let ((settled (gethash "settledSeq" manifest))) (and (integerp settled) settled))
            :failed (and kept (if (funcall field 'failed) 1 0))
            ;; Its last turn failed, or a task's ends for its parent, as
            ;; kept; unknown with no kept state, so wanted.
            :attention (if (or (funcall field 'failed)
                               (and (hash-table-p options) (romacs-agent--value (gethash "parent" options))
                                    (or (not kept) (funcall field 'ends))))
                           1 0)
            :effort (and (hash-table-p options) (romacs-agent--value (gethash "effort" options)))
            :plan (if (and (hash-table-p options) (eq (gethash "plan" options) t)) 1 0)
            :permission_mode (let ((mode (funcall field 'permission-mode))) (and mode (format "%s" mode)))
            :context_used (funcall field 'context-used) :context_window (funcall field 'context-window)
            :resume_time (let ((at (gethash "resumeAt" manifest))) (and (numberp at) at))
            :seq (let ((seq (plist-get state :seq))) (and (integerp seq) seq))))))

(defun romacs-agent-store--missing ()
  "The directories of recorded sessions that have no row.  A store that
cannot be read signals `romacs-agent-store-unread': its rows unknown,
none is taken for missing."
  (let ((rows (make-hash-table :test #'equal)))
    (when-let* ((db (romacs-agent-store--readable 'missing t)))
      (dolist (row (sqlite-select db "select id from sessions")) (puthash (car row) t rows)))
    (cl-remove-if (lambda (dir) (gethash (file-name-nondirectory dir) rows))
                  (and (file-directory-p (romacs-agent--state-root))
                       (directory-files (romacs-agent--state-root) t "\\`[0-9a-f]\\{8\\}-")))))

(defun romacs-agent-store--repair-stopped (db)
  "Refresh active rows in DB whose session has a stop marker.
Skip rows written since the listing, which have a different rowid."
  (pcase-dolist (`(,rowid ,id ,dir)
                 (sqlite-select db "select rowid, id, dir from sessions
                                   where state in ('running', 'starting', 'waiting-approval')"))
    (when-let* ((state (romacs-agent--stopped-state dir)))
      (sqlite-execute db "update sessions set state = ?, rowid = (select max(rowid) + 1 from sessions)
                         where rowid = ? and id = ?"
                      (list (symbol-name state) rowid id)))))

(defun romacs-agent-store-fill ()
  "Repair stopped sessions' rows and fill missing rows from their records.
Return how many missing rows were written."
  (let ((count 0) (db nil) (missing nil)
        (romacs-agent-store--transcripts (make-hash-table :test #'equal)))
    ;; Opened and asked what is missing until the lock lets it, as a chunk
    ;; is written (`romacs-agent-store--fill-chunk').
    (while (condition-case nil
               (progn
                 (setq db (romacs-agent-store--open))
                 (when db
                   (romacs-agent-store--repair-stopped db)
                   (setq missing (romacs-agent-store--missing)))
                 nil)
             (sqlite-locked-error t)))
    ;; Written only where no row is (a loaded session's own, written
    ;; meanwhile, is newer), fifty rows a short transaction that takes the
    ;; write lock as it begins.
    (when db
      (dolist (dirs (seq-partition missing 50))
        (cl-incf count (romacs-agent-store--fill-chunk db dirs)))
      count)))

(defun romacs-agent-store--fill-chunk (db dirs)
  "Write in DB the rows of the sessions recorded in DIRS, where none is;
how many were written.  The lock held by another past this connection's
wait, anywhere in it, it is all tried again until done: a row missing
hides its session from the board.  A session whose row cannot be made
otherwise is said and left out; a chunk that fails otherwise is said and
left to the next fill, the rows being a cache of records."
  (catch 'done
    (while t
      (condition-case err
          ;; Made first, the files read: the lock is held for the writes alone.
          (let ((rows (delq nil (mapcar (lambda (dir)
                                          (condition-case err (romacs-agent-store--recorded-row dir)
                                            (sqlite-locked-error (signal (car err) (cdr err)))
                                            (error (message "romacs-agent-store: %s: %s" dir (error-message-string err)) nil)))
                                        dirs)))
                (written 0))
            (when rows
              (sqlite-execute db "begin immediate")
              ;; Written here, in this transaction: a row that fails fails
              ;; the chunk.
              (dolist (row rows)
                (when (romacs-agent-store--write-values (romacs-agent-store--row-values row) t) (cl-incf written)))
              (sqlite-execute db "commit"))
            (throw 'done written))
        (sqlite-locked-error (ignore-errors (sqlite-execute db "rollback")))
        (error (ignore-errors (sqlite-execute db "rollback"))
               (message "romacs-agent-store: %d rows not written, left to the next fill: %s"
                        (length dirs) (error-message-string err))
               (throw 'done 0))))))

(defvar romacs-agent-events-store)

(declare-function romacs-agent--marks-reconcile "romacs-agent-fold" ())
(declare-function romacs-agent--marked "romacs-agent-fold" (&optional any))

(defun romacs-agent-store-fill-batch ()
  "`romacs-agent-store-fill' in a batch process, its count printed, and
every session's marks made what its files say
\(`romacs-agent--marks-reconcile'), each newly marked id printed for the
editor to load.  It moves no session's records to SQLite: the editor
alone does."
  ;; Every kind of what can wait on a session, its files asked.
  (require 'romacs-agent-watch)
  (let ((romacs-agent-events-store nil) (romacs-agent-store-patience romacs-agent-store-patient))
    (princ (format "romacs-agent-store: filled %d\n" (romacs-agent-store-fill)))
    ;; Still with no row: the editor loads them, as it does the marked.
    (dolist (dir (romacs-agent-store--missing))
      (princ (format "romacs-agent-store: missing %s\n" (file-name-nondirectory dir))))
    (dolist (id (romacs-agent--marks-reconcile))
      (princ (format "romacs-agent-store: marked %s\n" id)))
    ;; Its report whole: the editor takes it for all there is.
    (princ "romacs-agent-store: done\n")))

(defvar romacs-agent-store--filling nil "The batch process filling the database, while it runs.")

(defvar romacs-agent-store--filled nil "Non-nil once a batch process has filled the database.")

(defvar romacs-agent-store-filled-hook nil
  "Run once a batch process has filled the database.")

(defun romacs-agent-store-fill-soon ()
  "Fill the database in a batch process of this build, off the editor, when
no fill runs; `romacs-agent-store-filled-hook' runs once it ends."
  (when (and (not noninteractive) (not (process-live-p romacs-agent-store--filling)) (romacs-agent-store--open))
    (setq romacs-agent-store--filling
          (make-process
           :name "romacs-agent-store-fill" :noquery t :connection-type 'pipe
           :buffer (generate-new-buffer " *romacs-agent-store-fill*" t)
           :command (list (expand-file-name invocation-name invocation-directory) "--batch"
                          "-l" "romacs-agent-store" "-f" "romacs-agent-store-fill-batch")
           :sentinel (lambda (process _event)
                       (unless (process-live-p process)
                         (romacs-agent-store--filled
                          (when (buffer-live-p (process-buffer process))
                            (prog1 (with-current-buffer (process-buffer process) (buffer-string))
                              (kill-buffer (process-buffer process))))
                          (process-exit-status process))
                         (romacs-agent--run-hook 'romacs-agent-store-filled-hook)))))))

(defun romacs-agent-store--filled (output &optional status)
  "A fill ended with STATUS (0 by default), saying OUTPUT: the sessions it
left with no row and those it newly marked as waited on are loaded, none
of the rows asked here, when it ended well and its report is whole;
else every session with no row and every marked one, asked here."
  (setq romacs-agent-store--filled t)
  (if (and output (eql (or status 0) 0) (string-match-p "^romacs-agent-store: done$" output))
      (romacs-agent-store--load-missing (romacs-agent-store--said-ids "missing\\|marked" output) t)
    ;; What it said lost or cut short: asked here, the rows missing and
    ;; every marked session, one it marked before it stopped among them.
    (romacs-agent-store--load-missing
     (append (mapcar #'file-name-nondirectory
                     ;; Unread: none taken for missing, the marked alone.
                     (ignore-error romacs-agent-store-unread (romacs-agent-store--missing)))
             ;; Its marks so far, known whole or not.
             (when-let* ((marked (romacs-agent--marked t))) (hash-table-keys marked)))
     t)))

(defun romacs-agent-store--said-ids (what output)
  "The ids a fill's OUTPUT names on its lines of WHAT (a regexp)."
  (let ((ids nil) (start 0) (line (format "^romacs-agent-store: \\(?:%s\\) \\([0-9a-f][^ \n]*\\)$" what)))
    (while (string-match line output start)
      (push (match-string 1 output) ids)
      (setq start (match-end 0)))
    ids))

(defun romacs-agent-store--marked-ids (output)
  "The ids a fill's OUTPUT says it newly marked."
  (romacs-agent-store--said-ids "marked" output))

(defun romacs-agent-store--load-missing (&optional ids said)
  "Load, a turn at a time as a start's restore does, each session IDS
names that this process does not know: as a fill says, those it left
with no row (a start left them to it, `romacs-agent-store-listed-p', and
with none one is shown only once loaded) and those it newly marked as
waited on (`romacs-agent--marks-reconcile').  Not SAID, every recorded
session with no row, asked here."
  (let ((idle (null romacs-agent--restore-pending)))
    (dolist (dir (if said (mapcar (lambda (id) (expand-file-name id (romacs-agent--state-root))) ids)
                   (ignore-error romacs-agent-store-unread (romacs-agent-store--missing))))
      ;; One gone (a mark it left): nothing to load, nor to know as loaded.
      (unless (or (gethash (file-name-nondirectory dir) romacs-agent--sessions)
                  (not (file-directory-p dir))
                  (member dir romacs-agent--restore-pending))
        (setq romacs-agent--restore-pending (append romacs-agent--restore-pending (list dir)))))
    (when (and idle romacs-agent--restore-pending)
      ;; After a start's restore: known as it knows sessions once loaded.
      (unless romacs-agent--restoring (setq romacs-agent--late-loads t))
      (run-at-time 0 nil #'romacs-agent--restore-step))))

;;; Listing

(defun romacs-agent-store-listed-p (dir)
  "Whether the session recorded in DIR is listed from its row: it has one,
or, as an editor's start restores (`romacs-agent-restore-soon'), one is
coming, a batch fill running (`romacs-agent-store-fill-soon', started
here the first time a row is missing).  A start with no rows then loads
only the live and waiting sessions, the others shown as their rows land;
one still missing a row after a fill is loaded as it is.  A store that
cannot be read signals `romacs-agent-store-unread': a start then waits
for it, never loading every session as unlisted."
  (when-let* ((db (romacs-agent-store--readable dir t)))
    (or (and (sqlite-select db "select 1 from sessions where id = ?" (list (file-name-nondirectory dir))) t)
        (and romacs-agent--restoring (not noninteractive)
             (progn (unless (or romacs-agent-store--filled (process-live-p romacs-agent-store--filling))
                      (with-demoted-errors "romacs-agent-store: filling: %S" (romacs-agent-store-fill-soon)))
                    (process-live-p romacs-agent-store--filling))))))

(defconst romacs-agent-store--quiet-states '("idle" "detached" "unstarted")
  "The states a session's row may be in for it to want nothing now.")

(declare-function romacs-agent-events--db "romacs-agent-events" ())

(defun romacs-agent-store-quiet-p (dir)
  "Whether the session recorded in DIR wants nothing now, as its row or
ring-host `status.json' says: idle (or detached, unstarted), so nothing
asked of the user, no error nor anything owed to its parent
\(`romacs-agent-quiet-p'), and nothing came since its state was kept.
Return the place its records were found to end at (a ring host's
`status.json' seq, or the seq after the kept one in SQLite), or
`settled' if the user explicitly put it aside."
  (let ((status (romacs-agent--dir-status dir)))
    (cond
     ((and status (romacs-agent--status-active-p status)) nil)
     ((and status (equal (gethash "state" status) "idle"))
      (when-let* (((fboundp 'romacs-agent-events--db))
                  (db (romacs-agent-events--db))
                  (id (file-name-nondirectory dir))
                  (row (car (sqlite-select db "select settled_seq from sessions where id = ?" (list id)))))
        (if (eql (car row) romacs-agent--inactive-settlement)
            'settled
          (or (gethash "seq" status) 0))))
     (status nil)
     (t
      (when-let* (((fboundp 'romacs-agent-events--db))
                  ;; Its records' tables, made with the database.
                  (db (romacs-agent-events--db))
                  (id (file-name-nondirectory dir))
                  (row (car (sqlite-select db (concat "select state, attention, seq, settled_seq,"
                                                      " (select 1 from imported where imported.session = sessions.id),"
                                                      " (select max(seq) from events where events.session = sessions.id)"
                                                      " from sessions where id = ?")
                                           (list id)))))
        (pcase-let ((`(,state ,attention ,seq ,settled ,imported ,last) row))
          (cond ((eql settled romacs-agent--inactive-settlement) 'settled)
                ((and (member state romacs-agent-store--quiet-states) (eql attention 0)
                      imported (integerp seq) (or (null last) (<= last seq)))
                 (1+ seq)))))))))

(defconst romacs-agent-store--row-columns
  "id, dir, harness, provider, model, title, cwd, parent, state, last_time, cost, input_seq, done_seq,
 seen_seq, settled_seq, effort, plan, permission_mode, context_used, context_window, resume_time, failed,
 plan_offer"
  "The columns a session is made from its row alone (`romacs-agent-store--row-of').")

(defun romacs-agent-store-row-parent (row)
  "The id of the session that delegated the one ROW
\(`romacs-agent-store--row-columns') is, or nil."
  (nth 7 row))

(defun romacs-agent-store--row-unsupervised-p (row)
  "Whether ROW (`romacs-agent-store--row-columns') claims a supervisor that
is gone: its state one a supervisor gives (starting, running, waiting on
an approval), its session not loaded here, and its supervisor's socket
not there.  A session loaded here is its own word: a launch here writes
its starting row before its supervisor binds a socket."
  (and (member (nth 8 row) '("starting" "running" "waiting-approval"))
       (not (romacs-agent-loaded (car row)))
       (not (file-exists-p (romacs-agent--host-socket (car row))))))

(defun romacs-agent-store--row-of (row)
  "The session ROW (`romacs-agent-store--row-columns') says, made from it
alone: one projection, whoever reads rows.  Its row keeps the state its
records left; one whose supervisor is gone
\(`romacs-agent-store--row-unsupervised-p') reads as
`romacs-agent--unsupervised-state' says."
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

(defvar romacs-agent-store--settlements (make-hash-table :test #'equal)
  "Each session id to the settlement (SEEN SETTLED RESUME) the writer was
asked to put in its row and has not yet: its rows read here say it
meanwhile, so no view draws one older than what the user just did.")

(defun romacs-agent-store--as-asked (row)
  "ROW (`romacs-agent-store--row-columns') as this editor last asked the
writer to make it: a settlement still on its way to it read in."
  (if-let* ((fields (gethash (car row) romacs-agent-store--settlements)))
      (let ((row (copy-sequence row)))
        (pcase-let ((`(,seen ,settled ,resume) fields))
          (setf (nth 13 row) seen (nth 14 row) settled (nth 20 row) resume))
        row)
    row))

(defun romacs-agent-store-row (id)
  "Session ID's row (`romacs-agent-store--row-columns'), or nil."
  (when-let* ((db (romacs-agent-store--open))
              (row (car (sqlite-select db (concat "select " romacs-agent-store--row-columns
                                                  " from sessions where id = ?")
                                       (list id)))))
    (romacs-agent-store--as-asked row)))

(defun romacs-agent-store-row-session (id)
  "The session ID names, made from its row alone (none of its kept state
read, nor its records): what a chat shows of it before it is used, its
header's facts too.  Nil with no row.  Acting on it loads it
\(`romacs-agent-load-session')."
  (when-let* ((row (romacs-agent-store-row id)))
    (romacs-agent-store--row-of row)))

(defvar romacs-agent-store--require-readable nil
  "Signal on an unreadable store when listing unloaded sessions.")

(defun romacs-agent-store--select (db query &optional values)
  "Read QUERY with VALUES from DB, signaling step errors for strict reads."
  (let ((rows (funcall (if romacs-agent-store--require-readable #'sqlite-execute #'sqlite-select)
                       db query values)))
    (and (consp rows) rows)))

(defun romacs-agent-store--row-settled-p (row)
  "Whether ROW (`romacs-agent-store--row-columns') is settled."
  (when-let* ((settled (nth 14 row)))
    (or (eql settled romacs-agent--inactive-settlement)
        (>= settled (max (or (nth 11 row) 0) (or (nth 12 row) 0))))))

(defun romacs-agent-store--window-ancestors (db rows seen skip-ids)
  "Fetch SQLite ancestor rows in DB for ROWS, skipping loaded, SEEN, and SKIP-IDS."
  (let (ancestors)
    (dolist (row rows)
      (let ((pid (romacs-agent-store-row-parent row)))
        (while (and pid (not (gethash pid romacs-agent--sessions))
                    (not (gethash pid seen))
                    (not (and skip-ids (gethash pid skip-ids))))
          (if-let* ((parent (car (romacs-agent-store--select
                                  db (concat "select " romacs-agent-store--row-columns
                                             " from sessions where id = ?")
                                  (list pid)))))
              (let ((parent (romacs-agent-store--as-asked parent)))
                (puthash pid t seen)
                (push parent ancestors)
                (setq pid (romacs-agent-store-row-parent parent)))
            (setq pid nil)))))
    (nreverse ancestors)))

(defun romacs-agent-store--window-keep-p (row seen skip-ids)
  "Whether SQLite ROW should be kept given SEEN and SKIP-IDS."
  (let ((id (car row)))
    (and (not (gethash id romacs-agent--sessions))
         (not (gethash id seen))
         (not (and skip-ids (gethash id skip-ids))))))

(defun romacs-agent-store-window-rows (limit &optional skip-ids include-children include-settled)
  "Read SQLite attention rows (plus ancestors) and up to LIMIT newest matching
unloaded rows, skipping ids in hash table SKIP-IDS.  Return (ROWS . MORE-P)."
  (when-let* ((db (if romacs-agent-store--require-readable (romacs-agent-store--readable 'sessions)
                    (romacs-agent-store--open))))
    (let* ((seen (make-hash-table :test #'equal))
           (attn-sql (concat "select " romacs-agent-store--row-columns " from sessions"
                             " where (state in ('starting', 'running', 'waiting-approval')"
                             "        or failed = 1 or plan_offer is not null)"
                             "   and (settled_seq is null or settled_seq != ?)"))
           (attn (cl-loop for row in (romacs-agent-store--select db attn-sql (list romacs-agent--inactive-settlement))
                          when (romacs-agent-store--window-keep-p row seen skip-ids)
                          do (puthash (car row) t seen)
                          and collect (romacs-agent-store--as-asked row)))
           (ancestors (romacs-agent-store--window-ancestors db attn seen skip-ids))
           (fetch (+ limit (hash-table-count romacs-agent--sessions) (hash-table-count seen)
                     (if skip-ids (hash-table-count skip-ids) 0)
                     (hash-table-count romacs-agent-store--settlements) 1))
           (recent-sql (concat "select " romacs-agent-store--row-columns " from sessions where 1=1"
                               (unless include-children " and parent is null")
                               (unless include-settled
                                 " and (settled_seq is null or (settled_seq != ? and settled_seq < max(coalesce(input_seq, 0), coalesce(done_seq, 0))))")
                               " order by last_time desc limit ?"))
           (params (append (unless include-settled (list romacs-agent--inactive-settlement)) (list fetch)))
           (recent nil) (count 0) (more nil))
      (dolist (raw (romacs-agent-store--select db recent-sql params))
        (when (romacs-agent-store--window-keep-p raw seen skip-ids)
          (let ((row (romacs-agent-store--as-asked raw)))
            (when (or include-settled (not (romacs-agent-store--row-settled-p row)))
              (if (< count limit)
                  (progn (puthash (car row) t seen) (push row recent) (cl-incf count))
                (setq more t))))))
      (cons (append attn ancestors (nreverse recent)) more))))

(defun romacs-agent-store-unloaded-rows (&optional parent)
  "The rows (`romacs-agent-store--row-columns') of the sessions not loaded,
newest first; with PARENT, only its direct children's."
  (when-let* ((db (if romacs-agent-store--require-readable (romacs-agent-store--readable 'sessions)
                   (romacs-agent-store--open))))
    (cl-loop for row in (romacs-agent-store--select
                         db (concat "select " romacs-agent-store--row-columns
                                    " from sessions" (and parent " where parent = ?")
                                    " order by last_time desc")
                         (and parent (list parent)))
             unless (romacs-agent-loaded (car row))
             collect (romacs-agent-store--as-asked row))))

(defun romacs-agent-store-unloaded (&optional parent)
  "The sessions that have a row but are not loaded, newest first, each a
session record made from its row alone: to show, not to act on (acting
on one loads it, `romacs-agent-get').  With PARENT, only its direct children."
  (mapcar #'romacs-agent-store--row-of (romacs-agent-store-unloaded-rows parent)))

;;; The agents service's commands (doc/agent-protocol.org, Commands)

(defun romacs-agent-store-command (key since)
  "The command KEY names, as it was kept since time SINCE: (DIGEST OUTCOME
AT), OUTCOME the JSON of its result, AT when it was kept; nil when none is."
  ;; A read that fails is said, never taken for no command.
  (when-let* ((db (romacs-agent-store--open)))
    (car (sqlite-select db "select digest, outcome, at from commands where key = ? and at >= ?" (list key since)))))

(defun romacs-agent-store-command-admit (key digest outcome since done)
  "Admit the command KEY names, of params DIGEST, kept as OUTCOME, by the
writer, in one step: DONE called with (ok t) once it is, (ok (DIGEST
OUTCOME AT)) when one of KEY was kept since time SINCE already, as it
was, or (error ERR).  One of KEY kept before SINCE has expired: let go of."
  (romacs-agent-write 'romacs-agent-store--command-admitted (list key digest outcome since (float-time)) done
                      (list 'command key)))

(defun romacs-agent-store--command-admitted (key digest outcome since at)
  (let ((db (or (romacs-agent-store--open) (error "The agents' store could not be opened"))))
    (sqlite-execute db "delete from commands where key = ? and at < ?" (list key since))
    (if (> (sqlite-execute db "insert or ignore into commands (key, digest, outcome, at) values (?, ?, ?, ?)"
                           (list key digest outcome at))
           0)
        t
      (car (sqlite-select db "select digest, outcome, at from commands where key = ?" (list key))))))

(defun romacs-agent-store-command-put (key digest outcome &optional done at)
  "Keep the command KEY names, of params DIGEST, its OUTCOME the JSON of
its result, as of time AT (now by default), by the writer: DONE, when
given, called with (ok VALUE) or (error ERR) once it is kept, or not."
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
  "The queued message a row keeps: ID, POSITION and its JSON.  A steer
comes back as a turn of its own: the turn it steered is no next run's.
A message whose text was its item's (a task's send) is kept with text
\"\" (`romacs-agent--message-json'): it comes back naming none, so its
item's text goes in its envelope, not an empty body."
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
  "Call FN with a writable handle to the agents' store.
When other writes are queued to the writer, opens a short-lived writable
handle so queued-prompt changes commit synchronously without waiting on an
exit drain."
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
hands off to the writer on lock contention.  DONE receives `(ok VALUE)'
or `(error ERR)'."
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
position in one transaction, here: a row let go meanwhile (sent,
cleared) stays gone.  A failure signals, none of them moved."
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
to the writer if locked.  DONE receives `(ok VALUE)' or `(error ERR)'."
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
  "Keep the message ITEM-ID of session ID at POSITION as JSON, or with
none let it go (ITEM-ID nil: every one of ID's), here.  A failure signals."
  (romacs-agent-store--with-queued-db
   (lambda (db)
     (cond (json (sqlite-execute db "insert or replace into queued values (?, ?, ?, ?)" (list id item-id position json)))
           (item-id (sqlite-execute db "delete from queued where session = ? and id = ?" (list id item-id)))
           (t (sqlite-execute db "delete from queued where session = ?" (list id))))
     t)))

(defun romacs-agent-store-queued (id)
  "The messages kept waiting for the session ID names, in order; none when
there is no store.  A store that cannot be read signals
`romacs-agent-store-unread': unread rows are never taken for no rows."
  (when-let* ((db (romacs-agent-store--readable id)))
    (condition-case err
        (mapcar (lambda (row) (apply #'romacs-agent-store--item-of row))
                (sqlite-select db "select id, position, item from queued where session = ? order by position"
                               (list id)))
      (error (signal 'romacs-agent-store-unread (list id (error-message-string err)))))))

(defun romacs-agent-store--unsure-text (id title texts)
  "What task ID (TITLE) is told of TEXTS, messages kept for it whose
records could not be read to say whether they were sent: never sent
again unread, they wait for a load that can tell."
  (format "Messages queued for task %s (%s) may not have reached it, its records unread: %s.  They wait, unsent, for a later load that can tell whether they were; none is sent twice."
          id title (mapconcat (lambda (text) (format "%S" (car (split-string (or text "") "\n")))) texts ", ")))

(defun romacs-agent-store--sent-of (session kept)
  "What SESSION's records say of KEPT, messages kept for it, as
`romacs-agent--sent-queued' says; those it cannot tell of are said on
SESSION, an error its parent is told too (`romacs-agent-tools')."
  (let ((found (romacs-agent--sent-queued session (mapcar #'romacs-agent-item-id kept))))
    (when-let* ((unsure (cl-remove-if-not (lambda (item) (member (romacs-agent-item-id item) (cdr found))) kept)))
      (romacs-agent--raise session (list :type 'error :unsure t
                                         :text (romacs-agent-store--unsure-text
                                                (romacs-agent-id session) (romacs-agent-title session)
                                                (mapcar #'romacs-agent-item-text unsure)))))
    found))

(defun romacs-agent-store--requeue (session _manifest)
  "SESSION, loaded: what was kept waiting in its queue waits there again,
in order with what was sent to it while it loaded, sent once its harness
may take it.  A move's continuation among them goes on, its harness the
move stopped started for it (`romacs-agent--go-on'); nothing else starts
one.  A cancelled task's is let go."
  (catch 'romacs-agent-store--unread
  (if (romacs-agent-cancelled session)
      (romacs-agent--clear-queue session)
    (let* ((waiting (romacs-agent-queue session))
           (ids (delq nil (mapcar #'romacs-agent-item-id waiting)))
           (kept (cl-remove-if (lambda (item) (member (romacs-agent-item-id item) ids))
                               (condition-case err (romacs-agent-store-queued (romacs-agent-id session))
                                 ;; Unread: nothing is touched, its mark kept;
                                 ;; the next load reads them again.
                                 (romacs-agent-store-unread
                                  (message "Romacs: %s's queued messages could not be read: %s"
                                           (romacs-agent-id session) (nth 2 err))
                                  (throw 'romacs-agent-store--unread nil)))))
           ;; Sent already (an editor that ended before its row went): let
           ;; go.  Its lookup failed: kept for the next load, not sent now.
           (found (and kept (romacs-agent-store--sent-of session kept))))
      (dolist (id (car found)) (romacs-agent-store-queued-delete (romacs-agent-id session) id))
      (setq kept (cl-remove-if (lambda (item) (or (member (romacs-agent-item-id item) (car found))
                                                  (member (romacs-agent-item-id item) (cdr found))))
                               kept))
      ;; Nothing kept, nothing waiting: a mark an earlier removal left (its
      ;; store read before a pending delete) goes now.
      (unless (or kept waiting (cdr found))
        (romacs-agent-mark (romacs-agent-id session) 'queued nil))
      (when kept
        ;; What was sent as it loaded goes after what was kept, but what
        ;; was put first: placed by its order, not by the clock, and its
        ;; place kept for a restart after.
        (let ((order (let ((cut (1+ (or (cl-position-if #'romacs-agent-item-front waiting :from-end t) -1))))
                       ;; Kept ones after the last put first, the order
                       ;; of those waiting as it stands (a user may have
                       ;; moved one past another).
                       (append (seq-take waiting cut) kept (seq-drop waiting cut)))))
          (setf (romacs-agent-queue session) nil (romacs-agent-queue-tail session) nil
                (romacs-agent-queue-length session) 0)
          (when waiting
            (let ((place (- (apply #'min (mapcar #'romacs-agent-item-position order)) 1e-3)))
              (dolist (item order)
                (setf (romacs-agent-item-position item) (setq place (+ place 1e-3))))
              ;; In one transaction: an end part way never leaves two out of order.
              (romacs-agent-store-queued-reorder (romacs-agent-id session) (cl-remove-if-not #'romacs-agent-item-kept order))))
          ;; Its views told once, the queue whole.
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
                             ;; Unread: loaded, so its queue is read again then.
                             (condition-case nil
                                 (and (romacs-agent-store-queued (file-name-nondirectory (directory-file-name dir))) t)
                               (romacs-agent-store-unread t)))))

(defvar romacs-agent-store--titles (make-hash-table :test #'equal)
  "Each session id to the title its row was last asked to say.")

(defun romacs-agent-store-title (id title &optional then again)
  "Keep TITLE as what the row of the session ID names says, by the writer:
a rename reaches the row at once, whatever state its session keeps.
THEN, when given, is called once it is written, for the views that read
the row; one that fails is tried once more a moment later, unless AGAIN
says this is that try (as `romacs-agent-store-put') or a later rename
was asked for meanwhile."
  (unless again (puthash id title romacs-agent-store--titles))
  (when (equal (gethash id romacs-agent-store--titles) title)
    (romacs-agent-write 'romacs-agent-store--title-row (list id title)
                        (lambda (answer)
                          (cond ((eq (car answer) 'ok) (when then (funcall then)))
                                ((not again) (run-with-idle-timer 1 nil #'romacs-agent-store-title id title then t))))
                        (list 'title id))))

(defun romacs-agent-store--title-row (id title)
  "Set the title in the row of the session ID names to TITLE, here, and
nothing else of it.  A failure signals."
  (let ((db (or (romacs-agent-store--open) (error "No agents store to keep a title in"))))
    (sqlite-execute db "update sessions set rowid = (select max(rowid) + 1 from sessions),
                       title = ? where id = ?" (list title id))
    t))

(defun romacs-agent-store--settlement (dir)
  "The settlement fields in DIR's manifest, or nil if gone."
  (when-let* ((manifest (romacs-agent--read-json (expand-file-name "manifest.json" dir))))
    (list (romacs-agent--value (gethash "seenSeq" manifest))
          (romacs-agent--value (gethash "settledSeq" manifest))
          (romacs-agent--value (gethash "resumeAt" manifest)))))

(defun romacs-agent-store--settlement-row (id dir)
  "Project ID's settlement from DIR, preserving the rest of its row."
  (when-let* ((fields (romacs-agent-store--settlement dir))
              (db (or (romacs-agent-store--open) (error "No agents store to keep settlement"))))
    (sqlite-execute db "update sessions set rowid = (select max(rowid) + 1 from sessions),
                       seen_seq = ?, settled_seq = ?, resume_time = ? where id = ?"
                    (append fields (list id)))
    fields))

(defun romacs-agent-store-project-settlement (session &optional then)
  "Project SESSION's saved settlement into its row, then call THEN.
Until the writer has, this editor's reads of the row say it."
  (let* ((id (romacs-agent-id session)) (dir (romacs-agent-dir session))
         (asked (romacs-agent-store--settlement dir)))
    (when asked (puthash id asked romacs-agent-store--settlements))
    (romacs-agent-write
     'romacs-agent-store--settlement-row (list id dir)
     (lambda (answer)
       (when (eq (car answer) 'ok)
         (when (equal (gethash id romacs-agent-store--settlements) (cadr answer))
           (remhash id romacs-agent-store--settlements))
         (when (equal (cadr answer) (romacs-agent-store--settlement dir))
           (romacs-agent-mark id 'settlement nil)
           (when then (funcall then)))
         (unless (gethash id romacs-agent--sessions)
           (romacs-agent--raise session (list :type 'settled)))
         (romacs-agent--run-hook 'romacs-agent-store-settlement-hook)))
     (list 'settlement id))))

(defvar romacs-agent-store-settlement-hook nil
  "Run after the writer projects a settlement into the store.")

(defun romacs-agent-store--settlement-pending-p (dir)
  "Whether the editor still owes DIR's saved settlement to the store."
  (and dir (file-exists-p (expand-file-name (concat (file-name-nondirectory (directory-file-name dir)) ".settlement")
                                           (romacs-agent--marks-dir)))))

(defun romacs-agent-store--restore-settlement (session _manifest)
  "Finish projecting SESSION's settlement if a previous editor stopped first."
  (when (romacs-agent-store--settlement-pending-p (romacs-agent-dir session))
    (romacs-agent-store-project-settlement session)))

(add-hook 'romacs-agent-loaded-functions #'romacs-agent-store--restore-settlement)
(add-to-list 'romacs-agent-mark-kinds
             (cons 'settlement (lambda (dir _manifest) (romacs-agent-store--settlement-pending-p dir))))

(defun romacs-agent-store-requested (parent request)
  "The id of the session PARENT (nil: no session) started with client
request id REQUEST: from its row; while a fill still writes the rows (a
start just after the table was made again), from the manifests of the
sessions not loaded, which a start may have left as rows to come."
  (or (when-let* ((db (romacs-agent-store--open)))
        (caar (sqlite-select db "select id from sessions where parent is ? and request = ? limit 1" (list parent request))))
      (and (process-live-p romacs-agent-store--filling)
           (romacs-agent-store--requested-recorded parent request))))

(defun romacs-agent-store--requested-recorded (parent request)
  "The id of the session not loaded whose manifest says PARENT started it
with REQUEST, or nil."
  (catch 'found
    (dolist (dir (and (file-directory-p (romacs-agent--state-root))
                      (directory-files (romacs-agent--state-root) t "\\`[0-9a-f]\\{8\\}-")))
      (let ((id (file-name-nondirectory dir)))
        (unless (romacs-agent-loaded id)
          (when-let* ((manifest (romacs-agent--read-json (expand-file-name "manifest.json" dir)))
                      (options (gethash "options" manifest))
                      ((hash-table-p options))
                      ((equal (romacs-agent--value (gethash "request" options)) request))
                      ((equal (romacs-agent--value (gethash "parent" options)) parent)))
            (throw 'found id)))))
    nil))

(add-hook 'romacs-agent-kept-functions #'romacs-agent-store-put)
;; `romacs-agent-index' owns listing, prefix, mtime-watermark, requested, and
;; ring quiet checks without SQLite; `romacs-agent-store-*' helpers remain for
;; legacy callers and Step 5 retirement.
(defun romacs-agent-store--fill-at-restore ()
  "Fill the store once this process, at its first restore."
  (unless romacs-agent-store--filled (romacs-agent-store-fill-soon)))

(defun romacs-agent-store-listed-ids ()
  "The ids of the sessions with a row, as a table: one query, however many.
A store that cannot be read signals `romacs-agent-store-unread'."
  (let ((table (make-hash-table :test #'equal)))
    (when-let* ((db (romacs-agent-store--readable 'listed (not romacs-agent-store--require-readable))))
      (dolist (row (romacs-agent-store--select db "select id from sessions")) (puthash (car row) t table)))
    table))

(defun romacs-agent-store-prefixed-ids (short)
  "The ids with a row that begin with SHORT: the primary key's range."
  (when-let* ((db (romacs-agent-store--open)))
    (mapcar #'car (sqlite-select db "select id from sessions where id >= ? and id < ?"
                                 (list short (concat short "\uffff"))))))

(defun romacs-agent-store-rows-since (place &optional since-time)
  "(IDS . PLACE): the ids of the sessions whose rows were written after
PLACE, and the place after them.  Inserts, replacements and updates
take a new rowid.  Nil PLACE starts at the end (or returns rows with
`last_time' >= SINCE-TIME when given); nil result means no listing."
  (when-let* ((db (romacs-agent-store--open)))
    (if (null place)
        (let ((max-id (or (caar (sqlite-select db "select max(rowid) from sessions")) 0))
              (ids (when since-time
                     (mapcar #'car (sqlite-select db "select id from sessions where last_time >= ?"
                                                  (list since-time))))))
          (cons ids max-id))
      (let ((rows (sqlite-select db "select id, rowid from sessions where rowid > ? order by rowid" (list place))))
        (cons (mapcar #'car rows) (if rows (cadr (car (last rows))) place))))))

(provide 'romacs-agent-store)
;;; romacs-agent-store.el ends here
