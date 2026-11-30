;;; romacs-agent-fold.el --- Background journal folding and session loading -*- lexical-binding: t; -*-
;; SPDX-License-Identifier: GPL-3.0-or-later
;; Maintainer: Thanos Apollo <public@thanosapollo.org>

;;; Commentary:
;; Background worker folding of long journals, lazy session loading
;; (`romacs-agent-get'), startup restoration, and relay attachment.

;;; Code:

(require 'cl-lib)
(require 'json)
(require 'seq)
(require 'romacs-agent)
(require 'romacs-agent-kept)
(require 'romacs-agent-queue)
(require 'romacs-agent-writer)

(declare-function romacs-agent-store-row-session "romacs-agent-store" (id))
(declare-function romacs-agent-events-p "romacs-agent-events" (session))
(declare-function romacs-agent-events-over-p "romacs-agent-events" (session from limit))

;;; A long journal folded aside

(declare-function isolate-spawn "isolate" (function &rest args))
(declare-function isolate-on-done "isolate" (future callback))
(declare-function isolate-await "isolate" (future &optional timeout))
(declare-function isolate-main-p "isolate" ())

(defcustom romacs-agent-fold-bytes 1048576
  "A recorded session with more than this of its journal to fold, past
the kept state this build reads or from its start, is folded by a worker
VM instead of the editor's: tens of megabytes fold for many seconds.  nil
folds every journal in the editor."
  :type '(choice (const :tag "Always in the editor" nil) integer)
  :group 'romacs-agent)

(defcustom romacs-agent-fold-jobs (max 4 (- (num-processors) 4))
  "How many journals worker VMs fold at once: by default all but four of
this machine's processors, at least four."
  :type 'natnum
  :group 'romacs-agent)

(defvar romacs-agent--folding (make-hash-table :test #'equal)
  "The id of each session a worker VM folds now or will, to (SESSION .
MANIFEST).")

(defvar romacs-agent--fold-queue nil
  "The folds waiting for a worker, each (SESSION . MANIFEST), in order.")

(defvar romacs-agent--fold-running 0
  "How many fold jobs workers run now.")

(defconst romacs-agent--fold-batch '(8 . 33554432)
  "How much one fold job takes: (SESSIONS . BYTES), at most SESSIONS and,
past its first, journals of at most BYTES in all.  Each job costs the
editor a worker's start and end, a few hundred milliseconds under load.")

(defvar romacs-agent--fold-loading nil
  "Sessions a worker folded, waiting to load on here, each (SESSION
MANIFEST FAILURE), FAILURE why its job failed, or nil.")

(defvar romacs-agent--fold-load-timer nil
  "The timer of the next `romacs-agent--fold-load-step', or nil.")

(defvar romacs-agent--fold-here nil
  "Non-nil while every journal is folded in this VM: a restore that ends
at once (`romacs-agent-restore').")

(defun romacs-agent--fold-aside-p (session from)
  "Whether a worker VM folds SESSION's records from place FROM, where its
kept state ends (nil: its start): more than `romacs-agent-fold-bytes' of
them are left to read."
  (and romacs-agent-fold-bytes (not romacs-agent--fold-here)
       (fboundp 'isolate-spawn) (isolate-main-p)
       (if (romacs-agent-events-p session) (romacs-agent-events-over-p session from romacs-agent-fold-bytes)
         (> (- (or (file-attribute-size (file-attributes (expand-file-name "journal.jsonl" (romacs-agent-dir session))))
                   0)
               (or from 0))
            romacs-agent-fold-bytes))))

(defun romacs-agent--fold-aside (session manifest)
  "Have a worker VM fold SESSION's journal and write its kept state;
SESSION, made from MANIFEST, loads on from it once that is done
\(`romacs-agent--folded').  Until then it is known, unattached, its
journal unread here."
  (puthash (romacs-agent-id session) (cons session manifest) romacs-agent--folding)
  (setq romacs-agent--fold-queue (append romacs-agent--fold-queue (list (cons session manifest))))
  (romacs-agent--fold-next))

(defun romacs-agent--fold-next ()
  "Give waiting folds to worker VMs, a batch a job
\(`romacs-agent--fold-batch'), while fewer than `romacs-agent-fold-jobs'
run."
  (while (and romacs-agent--fold-queue (< romacs-agent--fold-running (max 1 romacs-agent-fold-jobs)))
    (let ((batch nil) (bytes 0) (size nil))
      ;; A journal past the bound goes alone, as a batch's first.
      (while (and romacs-agent--fold-queue (< (length batch) (car romacs-agent--fold-batch))
                  ;; One something waits for goes alone, and first.
                  (not (and batch (or (gethash (romacs-agent-id (car (car batch))) romacs-agent--fold-waiters)
                                      (gethash (romacs-agent-id (car (car romacs-agent--fold-queue))) romacs-agent--fold-waiters))))
                  (setq size (or (file-attribute-size
                                  (file-attributes (expand-file-name "journal.jsonl"
                                                                     (romacs-agent-dir (car (car romacs-agent--fold-queue))))))
                                 0))
                  (or (null batch) (<= (+ bytes size) (cdr romacs-agent--fold-batch))))
        (push (pop romacs-agent--fold-queue) batch)
        (cl-incf bytes size))
      (setq batch (nreverse batch))
      (cl-incf romacs-agent--fold-running)
      (let ((future (condition-case err
                        (isolate-spawn 'romacs-agent--fold-job (mapcar (lambda (entry) (romacs-agent-dir (car entry))) batch)
                                       ;; All a fold loads: a worker that loads more is
                                       ;; ended after its job, which waits for its exit.
                                       :name "romacs-agent fold" :require '(romacs-agent cl-extra help-mode)
                                       ;; Every driver: a session's records may be of
                                       ;; more than one harness (`romacs-agent-switch-harness').
                                       :bindings (romacs-agent--fold-bindings (mapcar #'car romacs-agent--drivers)))
                      (error (list 'error err)))))
        (if (eq (car-safe future) 'error)
            (romacs-agent--folded batch future)
          (isolate-on-done future (lambda (done) (romacs-agent--folded batch done))))))))

(defvar romacs-agent--fold-drivers nil
  "The driver sources the editor gives a background journal reader.")

(defun romacs-agent--fold-bindings (&optional harnesses)
  "This editor's values of the agents' options, which a worker's fold reads
as the editor's own would (an approval policy, its preambles); one no
worker can be given, a function made here, is left out.  HARNESSES names
the drivers the worker will use to decode records, when it reads any."
  (let ((options
         (cl-loop for (symbol kind) in (get 'romacs-agent 'custom-group)
                  when (and (eq kind 'custom-variable) (boundp symbol)
                            (let ((value (symbol-value symbol))) (not (and (functionp value) (not (symbolp value))))))
                  collect (cons symbol (symbol-value symbol)))))
    (if harnesses
        (cons (cons 'romacs-agent--fold-drivers (romacs-agent--driver-sources harnesses)) options)
      options)))

(defun romacs-agent--fold-job (dirs)
  "In a worker VM: fold the journals of the sessions recorded in DIRS and
write their kept states.  The seqs they are kept at, each or nil."
  (let ((load-path load-path))
    (romacs-agent--load-driver-sources romacs-agent--fold-drivers)
    (mapcar #'romacs-agent--fold-one dirs)))

(defun romacs-agent--fold-one (dir)
  "Fold the journal of the session recorded in DIR and write its kept
state.  The seq it is kept at, or nil."
  (when-let* ((manifest (romacs-agent--read-json (expand-file-name "manifest.json" dir)))
              (session (romacs-agent--of-manifest dir manifest)))
    ;; A worker folds one journal after another: nothing of one stays.
    (let ((romacs-agent--sessions (make-hash-table :test #'equal))
          (romacs-agent--kept (make-hash-table :test #'eq :weakness 'key))
          (romacs-agent-event-functions nil))
      (puthash (romacs-agent-id session) session romacs-agent--sessions)
      (romacs-agent--read-journal session (lambda (record) (romacs-agent--record session record))
                                  (romacs-agent--restore-kept session))
      (romacs-agent--keep session)
      (gethash session romacs-agent--kept))))

(defun romacs-agent--folded (batch done)
  "A worker's fold of BATCH, (SESSION . MANIFEST) entries, ended, DONE its
future (or (error ERR) when none started): its sessions load on here from
the kept states it wrote, a turn's worth at a time."
  (cl-decf romacs-agent--fold-running)
  (let ((failure (if (eq (car-safe done) 'error)
                     ;; No worker could start: folded here, as with none.
                     (list 'no-worker (error-message-string (cadr done)))
                   (condition-case err (progn (isolate-await done) nil) (error (error-message-string err))))))
    (setq romacs-agent--fold-loading
          (append romacs-agent--fold-loading (mapcar (lambda (entry) (list (car entry) (cdr entry) failure)) batch))))
  (romacs-agent--fold-next)
  (romacs-agent--fold-load-soon))

(defun romacs-agent--fold-load-soon ()
  "Load on the folded sessions waiting from the command loop, one timer
for all."
  (unless romacs-agent--fold-load-timer
    (setq romacs-agent--fold-load-timer (run-at-time 0 nil #'romacs-agent--fold-load-step))))

(defun romacs-agent--fold-load-step ()
  "Load on folded sessions, `romacs-agent--restore-turn' seconds of them;
the rest a turn later.  Run by its timer alone (`romacs-agent--fold-load-soon')."
  (setq romacs-agent--fold-load-timer nil)
  (let ((until (+ (float-time) romacs-agent--restore-turn)))
    (while (when-let* ((entry (pop romacs-agent--fold-loading)))
             (apply #'romacs-agent--folded-one entry)
             (< (float-time) until))))
  (if romacs-agent--fold-loading (romacs-agent--fold-load-soon) (romacs-agent--restore-finish)))

(defconst romacs-agent--fold-retries 2
  "How many times a fold that kept no state is given to a worker again
before its session is said unfolded.")

(defvar romacs-agent--fold-tries (make-hash-table :test #'equal)
  "Each session id whose fold kept no state to the times it was retried.")

(defvar romacs-agent--fold-waiters (make-hash-table :test #'equal)
  "Each session id a worker folds to the functions waiting for its fold,
oldest first (`romacs-agent--when-folded').")

(defvar romacs-agent--fold-parked (make-hash-table :test #'equal)
  "Each session id a worker folds to the messages sent to it meanwhile,
waiting in its queue for the fold (`romacs-agent-send').")

(defun romacs-agent--folded-one (session manifest failure)
  "SESSION, made from MANIFEST, folded by a worker (FAILURE, why its job
failed, or nil): it loads on from the kept state written, and what waits
for it goes on.  With none kept, it is given to a worker again, a few
times (`romacs-agent--fold-retries'), then said unfolded: a long journal
is folded here only when no worker could start (FAILURE `no-worker').
One that cannot be loaded on is said unfolded too, and what waits for it
is dropped: nothing goes on from a state its records did not make."
  ;; One acted on meanwhile was folded here already (`romacs-agent--fold-now').
  (when (and (eq (car (gethash (romacs-agent-id session) romacs-agent--folding)) session)
             (eq (gethash (romacs-agent-id session) romacs-agent--sessions) session))
    (let* ((id (romacs-agent-id session)) (from (romacs-agent--restore-kept session)))
      (cond
       ((or from (eq (car-safe failure) 'no-worker))
        (remhash id romacs-agent--folding)
        (remhash id romacs-agent--fold-tries)
        (when from (setf (romacs-agent-journal-start session) from))
        (if-let* ((unread (condition-case err (progn (romacs-agent--load-rest session manifest) nil)
                            (error (format "loading it: %s" (error-message-string err))))))
            (romacs-agent--fold-failed session unread)
          (romacs-agent--fold-waited session)))
       ((< (gethash id romacs-agent--fold-tries 0) romacs-agent--fold-retries)
        (puthash id (1+ (gethash id romacs-agent--fold-tries 0)) romacs-agent--fold-tries)
        (setq romacs-agent--fold-queue (cons (cons session manifest) romacs-agent--fold-queue))
        (romacs-agent--fold-next))
       (t
        (remhash id romacs-agent--folding)
        (remhash id romacs-agent--fold-tries)
        (romacs-agent--fold-failed session failure))))))

(defun romacs-agent--fold-failed (session failure)
  "SESSION's records were not read (FAILURE why, or nil): what waits for
its fold is dropped, never called, and SESSION says so."
  (let* ((id (romacs-agent-id session))
         (waiting (length (gethash id romacs-agent--fold-waiters))))
    (remhash id romacs-agent--fold-waiters)
    ;; Its messages dropped with them, out of its queue, but its
    ;; user's: accepted, they wait, kept, for a load that reads it.
    (let ((kept 0))
      (dolist (item (gethash id romacs-agent--fold-parked))
        (if (romacs-agent-item-user item) (cl-incf kept) (romacs-agent--dequeue session item)))
      (remhash id romacs-agent--fold-parked)
      (romacs-agent--raise session (list :type 'error
                                         :text (format "Its records could not be read by a worker (%s): %s%s"
                                                       (or failure "it kept no state")
                                                       (if (> waiting 0) (format "%d action(s) on it dropped" waiting)
                                                         "it is left unread")
                                                       (if (> kept 0)
                                                           (format "; %d message(s) of its user wait in its queue for a load that reads it" kept)
                                                         "")))))))

(defun romacs-agent--fold-waited (session)
  "What waits for SESSION's fold goes on, oldest first; an error in one
is said on SESSION."
  (let ((thens (gethash (romacs-agent-id session) romacs-agent--fold-waiters)))
    (remhash (romacs-agent-id session) romacs-agent--fold-waiters)
    (dolist (then thens)
      (condition-case err (funcall then)
        (error (romacs-agent--raise session (list :type 'error :text (error-message-string err))))))))

(defun romacs-agent--folding-p (session)
  "Whether a worker VM folds SESSION still (`romacs-agent--fold-aside')."
  (eq (car (gethash (romacs-agent-id session) romacs-agent--folding)) session))

(defun romacs-agent--when-folded (sessions then)
  "Call THEN once no worker VM folds any of SESSIONS (a session or a list)
any more: at once when none does.  A fold waited for goes first, alone
in its job.  An action on a session is never made before its fold, nor
by folding a long journal here."
  (if-let* ((session (seq-find #'romacs-agent--folding-p (ensure-list sessions))))
      (let ((id (romacs-agent-id session)))
        (puthash id (append (gethash id romacs-agent--fold-waiters)
                            (list (lambda () (romacs-agent--when-folded sessions then))))
                 romacs-agent--fold-waiters)
        (when-let* ((entry (assq session romacs-agent--fold-queue)))
          (setq romacs-agent--fold-queue (cons entry (delq entry romacs-agent--fold-queue)))
          (romacs-agent--fold-next)))
    (funcall then)))

(defun romacs-agent--fold-now (session)
  "SESSION, when a worker folds it still, folded here at once: something
acts on it at once (a line written, a launch), which its folded state must
come before.  What the worker answers later is let go.  An action waits
for the worker instead (`romacs-agent--when-folded'), so this reads on
only from the state a worker kept, `romacs-agent-fold-bytes' of it at
most; past that, as a restore that ends at once does
\(`romacs-agent-restore'), it folds the journal here, and says so in the
usage log."
  (when-let* ((entry (gethash (romacs-agent-id session) romacs-agent--folding))
              ((eq (car entry) session)))
    (let ((bounded (and (not romacs-agent--fold-here)
                        (romacs-agent--restore-kept session (and (romacs-agent--fold-aside-p session 0) romacs-agent-fold-bytes)))))
      (remhash (romacs-agent-id session) romacs-agent--folding)
      (setq romacs-agent--fold-queue (cl-remove session romacs-agent--fold-queue :key #'car)
            romacs-agent--fold-loading (cl-remove session romacs-agent--fold-loading :key #'car))
      (if (and (integerp bounded) (not (romacs-agent--fold-aside-p session bounded)))
          (setf (romacs-agent-journal-start session) bounded)
        (unless romacs-agent--fold-here
          (when (fboundp 'romacs-usage-log-note)
            (romacs-usage-log-note "agent-fold-on-main" :session (romacs-agent-id session))))
        (when-let* ((from (if (integerp bounded) bounded (romacs-agent--restore-kept session))))
          (setf (romacs-agent-journal-start session) from)))
      (romacs-agent--load-rest session (cdr entry))
      (romacs-agent--fold-waited session)
      (romacs-agent--restore-finish))))

(defun romacs-agent--fold-all-now ()
  "Every session a worker folds still, folded here at once."
  (dolist (entry (hash-table-values romacs-agent--folding)) (romacs-agent--fold-now (car entry))))

;;;###autoload
(defvar romacs-agent-restored-hook nil
  "Run after `romacs-agent-restore' has loaded every recorded session.")

(defvar romacs-agent-loaded-functions nil
  "Functions called with each session a server loads and its manifest (a
hash table), once it is known: what is kept there besides the session's
own fields is taken back.")

(defvar romacs-agent--restored nil
  "The session table (`romacs-agent--sessions') the recorded sessions were
restored into (`romacs-agent-restore'), once: another table, as a test
binds, is restored anew.")

(defvar romacs-agent-listed-p nil
  "When non-nil, a function of a session's directory saying whether a
listing has it (romacs-agent-store): such a session with no kept state
and no supervisor running is left unloaded, its journal unread, until it
is asked for (`romacs-agent-get').")

(defvar romacs-agent-mark-kinds nil
  "What can wait on a session left unloaded, so a restore loads it: a list
of (KIND . FUNCTION), FUNCTION of a session's directory and its manifest
\(a table) saying whether KIND waits on it (a watch kept, a resume due).
Each is asked of a session's own files only while the marks are not
known whole (`romacs-agent--marked'); the code that makes or ends one
says so meanwhile (`romacs-agent-mark').")

;; What waits on a session is marked in one directory, a file a mark, so
;; a start knows which to load by listing it: never a session's own
;; directory, however many sessions are recorded.

(defun romacs-agent-mark (id kind on)
  "Mark that KIND waits on the session ID names, ON, or no longer."
  (let ((file (expand-file-name (format "%s.%s" id kind) (romacs-agent--marks-dir))))
    (if on
        (unless (file-exists-p file)
          (make-directory (file-name-directory file) t)
          (write-region "" nil file nil 'silent))
      (when (file-exists-p file) (delete-file file)))))

(defun romacs-agent--marked (&optional any)
  "The ids of the sessions something waits on, as a table, from one
listing of the marks; nil while they are not known whole, before a
store's fill has reconciled them (`romacs-agent--marks-reconcile'),
unless ANY: then those marked so far."
  (let ((dir (romacs-agent--marks-dir)))
    (when (if any (file-directory-p dir) (file-exists-p (expand-file-name ".complete" dir)))
      (let ((table (make-hash-table :test #'equal)))
        (dolist (file (romacs-agent--mark-files dir))
          (puthash (file-name-sans-extension file) t table))
        table))))

(defun romacs-agent--marks-known ()
  "Every session's marks are known: a start lists them, not reads them."
  (make-directory (romacs-agent--marks-dir) t)
  (write-region "" nil (expand-file-name ".complete" (romacs-agent--marks-dir)) nil 'silent))

(defun romacs-agent--waits-on (dir)
  "The kinds of what waits on the session recorded in DIR, from its own
files (`romacs-agent-mark-kinds')."
  (let ((manifest (or (romacs-agent--read-json (expand-file-name "manifest.json" dir)) (make-hash-table))))
    (cl-loop for (kind . waiting) in romacs-agent-mark-kinds
             when (funcall waiting dir manifest) collect kind)))

(defun romacs-agent--waiting-p (dir)
  "Whether anything waits on the session recorded in DIR, from its own files."
  (and (romacs-agent--waits-on dir) t))

(defun romacs-agent--marks-reconcile ()
  "Mark every session whose own files say something waits on it, then say
the marks are known: off the editor, at each start (a store's fill), so
a fact an older build wrote, or one whose mark a stop cut short, is
marked.  A mark is never removed here: one too many only loads a session
nothing waits on, while one removed as its fact is written meanwhile
would lose it; the code ending a fact removes its mark.  The ids newly
marked, for the editor to load."
  (let ((root (romacs-agent--state-root)) (marked (make-hash-table :test #'equal)) (new nil))
    (when (file-directory-p (romacs-agent--marks-dir))
      (dolist (file (directory-files (romacs-agent--marks-dir) nil "\\`[0-9a-f]"))
        (puthash file t marked)))
    (dolist (dir (and (file-directory-p root) (directory-files root t "\\`[0-9a-f]\\{8\\}-")))
      (let ((id (file-name-nondirectory dir)) (on (romacs-agent--waits-on dir)))
        (dolist (kind on)
          (unless (gethash (format "%s.%s" id kind) marked)
            (romacs-agent-mark id kind t)
            (cl-pushnew id new :test #'equal)))))
    (romacs-agent--marks-known)
    new))

(defvar romacs-agent-listed-ids nil
  "When non-nil, a function of no arguments: the ids of the sessions a
listing has (`romacs-agent-listed-p'), as a table, in one asking.")

(defvar romacs-agent-prefixed-ids nil
  "When non-nil, a function of an id's short form (`romacs-agent--short'):
the ids with a row that begin with it.")

(defvar romacs-agent-rows-since nil
  "When non-nil, a function of a place in the listing (nil for its end now):
\(IDS . PLACE), the ids of the sessions whose rows were written after the
place, and the place after them; nil when there is no listing to ask.")

(defun romacs-agent--live-at-start ()
  "The ids of the sessions whose supervisor's socket is there, from one
listing of the runtime directory: each socket's directory names an id's
short form and its digest (`romacs-agent--key'), its ids found among the
rows that begin so, or, with no such row (its session's row not written
yet), among the recorded sessions' directories, listed once for all of
those sockets."
  (let ((root (romacs-agent--runtime-root)) (ids nil) (unmatched nil))
    (when (file-directory-p root)
      (dolist (key (directory-files root nil "-[0-9a-f]\\{8\\}\\'"))
        (when (file-exists-p (expand-file-name "host.sock" (expand-file-name key root)))
          (let ((found (seq-filter (lambda (id) (equal (romacs-agent--key id) key))
                                   (and romacs-agent-prefixed-ids
                                        (funcall romacs-agent-prefixed-ids (substring key 0 -9))))))
            (if found (setq ids (append found ids)) (push key unmatched))))))
    (when (and unmatched (file-directory-p (romacs-agent--state-root)))
      (let ((keys (make-hash-table :test #'equal)) (shorts (make-hash-table :test #'equal)))
        (dolist (key unmatched)
          (puthash key t keys)
          (puthash (substring key 0 -9) t shorts))
        ;; A name's digest only when its short form is one of theirs.
        (dolist (name (directory-files (romacs-agent--state-root) nil "\\`[0-9a-f]\\{8\\}-"))
          (when (and (gethash (romacs-agent--short name) shorts) (gethash (romacs-agent--key name) keys))
            (push name ids)))))
    ids))

(defvar romacs-agent--rows-seen nil
  "(SESSIONS . PLACE): for the session table SESSIONS, the place in the
listing its sessions were last looked for up to (`romacs-agent-rows-since').")

(defun romacs-agent--start-quick ()
  "Whether an editor's start may ask only of the marked and the live
sessions (`romacs-agent--start-dirs'): its marks known and the listing
answering; then the listing's place now."
  (and (not noninteractive)
       (romacs-agent--marked)
       romacs-agent-prefixed-ids romacs-agent-rows-since
       (funcall romacs-agent-rows-since nil)))

(defun romacs-agent--start-choice ()
  "(DIRS . QUICK): the directories a start asks of
\(`romacs-agent--start-dirs'), and whether it took the quick way, decided
once, for `romacs-agent--to-load' to know."
  (let ((quick (romacs-agent--start-quick)))
    (cons (romacs-agent--start-dirs quick) (and quick t))))

(defun romacs-agent--start-dirs (quick)
  "The session directories an editor's start asks whether to load
\(`romacs-agent--to-load').  Its marks known, only those something waits
on and those whose supervisor's socket is there: every other one with a
row is left unloaded, and one with neither a row nor a supervisor is the
start's fill's to find (`romacs-agent-store--load-missing').  Else every
session recorded (`romacs-agent--new-session-dirs').  QUICK is
`romacs-agent--start-quick''s answer."
  (if-let* ((since quick)
            (marked (romacs-agent--marked)))
      (let ((dirs nil))
        ;; Every session recorded by now chosen among: a view's later look
        ;; asks only of those whose rows were written since.
        (setq romacs-agent--rows-seen (cons romacs-agent--sessions (cdr since)))
        (dolist (id (delete-dups (append (hash-table-keys marked) (romacs-agent--live-at-start))) dirs)
          (let ((dir (expand-file-name id (romacs-agent--state-root))))
            (unless (or (gethash id romacs-agent--sessions) (not (file-directory-p dir)))
              (push dir dirs)))))
    (romacs-agent--new-session-dirs)))

(defun romacs-agent--recorded-since ()
  "(DIRS . FEW): the directories of the sessions recorded since this
session table's last look, not known: those whose rows were written
since, from the listing, few; at its first look, a start's
\(`romacs-agent--start-choice')."
  (let* ((seen (and (eq (car romacs-agent--rows-seen) romacs-agent--sessions) (cdr romacs-agent--rows-seen)))
         (since (and seen romacs-agent-rows-since (funcall romacs-agent-rows-since seen))))
    (when since (setq romacs-agent--rows-seen (cons romacs-agent--sessions (cdr since))))
    (if (not since)
        ;; Its first look, or no listing: as a start's.
        (romacs-agent--start-choice)
      (cons (delq nil (mapcar (lambda (id) (unless (gethash id romacs-agent--sessions)
                                             (expand-file-name id (romacs-agent--state-root))))
                              (delete-dups (car since))))
            t))))

(defun romacs-agent--live-ids (ids)
  "Those of IDS whose supervisor's socket is there, as a table: from one
listing of the runtime directory, where each has a directory named by its
key (`romacs-agent--key'); a socket's path made, and asked of, only for an
id whose short form one is named by, never every session's."
  (let ((root (romacs-agent--runtime-root)) (shorts (make-hash-table :test #'equal))
        (live (make-hash-table :test #'equal)))
    (when (file-directory-p root)
      (dolist (key (directory-files root nil "-[0-9a-f]\\{8\\}\\'"))
        (puthash (substring key 0 -9) t shorts)))
    (dolist (id ids)
      (when (and (gethash (romacs-agent--short id) shorts) (file-exists-p (romacs-agent--host-socket id)))
        (puthash id t live)))
    live))

(defvar romacs-agent-quiet-p nil
  "Called with a session's directory: when its row says it wants nothing
now (idle, nothing asked of the user, no error, nothing owed to its
parent) and nothing came since its state was kept, the place its records
were found to end at, or `settled' when explicitly settled; else nil.
Nil: none is.")

(defun romacs-agent--unloaded-p (dir &optional listed marked live)
  "Whether the session recorded in DIR is left unloaded at a start: listed,
nothing waiting on it (`romacs-agent-mark-kinds'), and either no
supervisor's socket or its row quiet (`romacs-agent-quiet-p').  A quiet
session whose supervisor runs attaches when first asked for or when its
supervisor writes more (`romacs-agent--quiet-watch').  An explicitly
settled session is left until asked for unless it has work marked.
LISTED, MARKED and LIVE, tables of ids, answer for every session at once
\(`romacs-agent--to-load'); without them DIR's own files are asked."
  (let* ((id (file-name-nondirectory dir))
         (live (if live (gethash id live) (file-exists-p (romacs-agent--host-socket id))))
         (quiet nil))
    (and romacs-agent-listed-p
         (or (and listed (gethash id listed)) (funcall romacs-agent-listed-p dir))
         (not (if marked (gethash id marked) (romacs-agent--waiting-p dir)))
         (or (not live)
             (when (and romacs-agent-quiet-p (setq quiet (funcall romacs-agent-quiet-p dir)))
               (unless (eq quiet 'settled)
                 (romacs-agent--quiet-watch dir quiet))
               t)))))

(defun romacs-agent--to-load (dirs &optional few)
  "Those of the session directories DIRS a start loads: not left unloaded
\(`romacs-agent--unloaded-p'), asked of the listing, the marks and the
runtime directory once for them all, so a start costs the sessions it
loads, not those recorded.  FEW: DIRS are a quick start's, their rows
asked of one at a time, never every row."
  (let* (;; Every row asked at once for many; a row each for few.
         (listed (and romacs-agent-listed-ids (not few) (> (length dirs) 64) (funcall romacs-agent-listed-ids)))
         (marked (romacs-agent--marked))
         (live (romacs-agent--live-ids (mapcar #'file-name-nondirectory dirs)))
         (load (seq-remove (lambda (dir) (romacs-agent--unloaded-p dir listed marked live)) dirs)))
    load))

;; A quiet session whose supervisor runs is left a row; what its supervisor
;; writes meanwhile (a message come in, a task's end, an ask) is seen in its
;; records, and loads it: attached, it reads them as it would have live.  A
;; timer looks while any is left, one query for every quiet session in
;; SQLite (a file's size for one still in a journal), and stops when none
;; is: the editor at rest does nothing.  (A watch on the database's log was
;; tried instead: this build delivered it no file-notify event in a batch
;; process, so the timer is what can be relied on.)

(defvar romacs-agent--quiet (make-hash-table :test #'equal)
  "The quiet sessions left unloaded whose supervisor runs: id to how far
their records went then (`romacs-agent--journal-end').")

(defvar romacs-agent--quiet-timer nil "The timer looking at the quiet sessions' records.")

(defconst romacs-agent--quiet-every 2 "Seconds between looks at the quiet sessions' records.")

(declare-function romacs-agent-events-ends "romacs-agent-events" (ids))

(defun romacs-agent--quiet-session (dir)
  "A session record for DIR, to ask its records about: no state read."
  (romacs-agent--make :id (file-name-nondirectory dir) :dir dir))

(defun romacs-agent--quiet-watch (dir mark)
  "Look at the records of the session recorded in DIR, left unloaded with
its supervisor running, until it is loaded or its supervisor ends: from
MARK, the place they were found quiet to end at, so a record written
since is new."
  (let ((id (file-name-nondirectory dir)))
    (unless (gethash id romacs-agent--quiet)
      (puthash id mark romacs-agent--quiet))
    (unless (timerp romacs-agent--quiet-timer)
      (setq romacs-agent--quiet-timer
            (run-with-timer romacs-agent--quiet-every romacs-agent--quiet-every #'romacs-agent--quiet-tick)))))

(defun romacs-agent--quiet-ends ()
  "How far each quiet session's records go now, id to place: one query
for those in SQLite, a journal's size for the others."
  (let ((ends (make-hash-table :test #'equal)) (in-sqlite nil))
    (maphash (lambda (id _mark)
               (let ((session (romacs-agent--quiet-session (expand-file-name id (romacs-agent--state-root)))))
                 (if (romacs-agent-events-p session) (push id in-sqlite)
                   (puthash id (romacs-agent--journal-end session) ends))))
             romacs-agent--quiet)
    (when in-sqlite
      (pcase-dolist (`(,id . ,end) (romacs-agent-events-ends in-sqlite)) (puthash id end ends)))
    ends))

(defun romacs-agent--quiet-tick ()
  "Load each quiet session whose supervisor wrote more since it was left:
attached, it reads what came.  One loaded otherwise, or whose supervisor
ended, is no longer looked at; with none left, the timer stops."
  (let ((ends (romacs-agent--quiet-ends)) (due nil))
    (maphash (lambda (id mark)
               ;; Wrote more, or its supervisor ended (it writes its exit,
               ;; then lets its socket go): loaded, so what came, its exit
               ;; too, is read.
               (cond ((gethash id romacs-agent--sessions) (push (cons id nil) due))
                     ((or (> (or (gethash id ends) mark) mark)
                          (not (file-exists-p (romacs-agent--host-socket id))))
                      (push (cons id t) due))))
             romacs-agent--quiet)
    (pcase-dolist (`(,id . ,load) due)
      (remhash id romacs-agent--quiet)
      (when load
        (with-demoted-errors "romacs-agent: loading a quiet session: %S" (romacs-agent-load-session id)))))
  (when (zerop (hash-table-count romacs-agent--quiet)) (romacs-agent--quiet-stop)))

(defun romacs-agent--quiet-stop ()
  "Nothing is quiet: no timer."
  (when (timerp romacs-agent--quiet-timer) (cancel-timer romacs-agent--quiet-timer))
  (setq romacs-agent--quiet-timer nil))

(defun romacs-agent--restore-load (dir)
  "Load the session recorded in DIR as a restore does: its directory was
chosen to (`romacs-agent--to-load')."
  (romacs-agent--load dir))

(defun romacs-agent--load-new (&optional strict)
  "Load each session recorded since this process knew the others: a
directory named by no known session's id, its records not read for one
that is, and none left unloaded (`romacs-agent--unloaded-p').  Non-nil
when any was loaded.  The store not read yet: none loaded now, a later
view asks again; STRICT, `romacs-agent-store-unread' says so."
  (let ((loaded nil))
    (dolist (dir (condition-case err
                     (pcase-let ((`(,dirs . ,few) (romacs-agent--recorded-since))) (romacs-agent--to-load dirs few))
                   (romacs-agent-store-unread (when strict (signal (car err) (cdr err))))))
      (romacs-agent--load dir)
      (when (gethash (file-name-nondirectory dir) romacs-agent--sessions) (setq loaded t)))
    loaded))

(defun romacs-agent-know-sessions ()
  "Know every recorded session, cheaply after the first time: restored
\(attached, swept) once in this process, then only those recorded since
loaded, none attached again.  What a view of the sessions calls as it
opens."
  (cond
   ;; A restore under way: the sessions known so far, the rest as they load
   ;; (a view refreshes as each changes).
   (romacs-agent--restoring)
   ((not (eq romacs-agent--restored romacs-agent--sessions)) (romacs-agent-restore))
   ;; A session recorded since is known as a restore knows one: its
   ;; watches, missed wakes and the rest (`romacs-agent-restored-hook').
   ((let ((romacs-agent--fold-here t)) (romacs-agent--load-new)) (run-hooks 'romacs-agent-restored-hook))))

(declare-function romacs-startup-progress "animate.rs" (stage &optional label state))

(defconst romacs-agent--restore-turn 0.05
  "Seconds of loading `romacs-agent-restore-soon' does in one turn of the
command loop, past the turn's first session: short enough that a key
waits for no step.")

(defvar romacs-agent--restore-pending nil
  "The session directories `romacs-agent-restore-soon' has still to load.")

(defvar romacs-agent--restore-count 0
  "How many sessions the running `romacs-agent-restore-soon' loads in all.")

(defvar romacs-agent--restoring nil
  "Non-nil from a `romacs-agent-restore-soon''s start until its tail.")

(defun romacs-agent--new-session-dirs ()
  "The directories of the recorded sessions this process does not know yet."
  (and (file-directory-p (romacs-agent--state-root))
       (cl-remove-if (lambda (dir) (gethash (file-name-nondirectory dir) romacs-agent--sessions))
                     (directory-files (romacs-agent--state-root) t "\\`[0-9a-f]\\{8\\}-"))))

(defun romacs-agent-restore ()
  "Know every recorded session, and attach to those whose supervisor runs.
A server runs this at its start, so sessions survive it; a restore
`romacs-agent-restore-soon' began ends here, at once."
  (let ((pending romacs-agent--restore-pending) (romacs-agent--fold-here t) (unread nil))
    ;; Its tail tells what loads now, late loads too: once.
    (setq romacs-agent--restore-pending nil romacs-agent--restoring nil romacs-agent--late-loads nil)
    (if pending (mapc #'romacs-agent--restore-load pending)
      (condition-case nil (romacs-agent--load-new t)
        (romacs-agent-store-unread (setq unread t))))
    (if unread
        ;; Not restored: the store read, it goes on (`romacs-agent--restore-later').
        (romacs-agent--restore-later)
      (romacs-agent--fold-all-now)
      (romacs-agent--restore-tail)
      (when pending (romacs-agent--restore-progress 'done)))))

(defun romacs-agent-restore-soon ()
  "`romacs-agent-restore' from the command loop, `romacs-agent--restore-turn'
seconds of it a turn: a server's start answers its socket and shows its
window first, and the editor answers between turns however many sessions
are recorded.  Its progress is the `agents' stage of
`romacs-startup-progress', a session at a time.  A server runs this at its
start, so sessions survive it."
  (unless romacs-agent--restore-pending
    ;; Restoring as the sessions to load are chosen: one with no row yet
    ;; is listed while a start's fill runs (`romacs-agent-listed-p').
    (setq romacs-agent--restoring t)
    (pcase (condition-case err (pcase-let ((`(,dirs . ,quick) (romacs-agent--start-choice)))
                                 (cons 'chosen (romacs-agent--to-load dirs quick)))
             ;; Not chosen: no start under way, so the next view's asks again.
             ;; The store not read yet (the writer making it again for this
             ;; build) is no rows unknown: chosen once it is, never every
             ;; session loaded as unlisted.
             (romacs-agent-store-unread
              (setq romacs-agent--restoring nil romacs-agent--rows-seen nil)
              (romacs-agent--restore-later)
              nil)
             (error (setq romacs-agent--restoring nil romacs-agent--rows-seen nil)
                    (signal (car err) (cdr err))))
      (`(chosen . ,(and dirs (pred consp)))
       (setq romacs-agent--restore-pending dirs romacs-agent--restore-count (length dirs))
       (romacs-agent--restore-progress 'running)
       (run-at-time 0 nil #'romacs-agent--restore-step))
      ;; Its tail waits for sessions loaded earlier and folded aside still.
      (`(chosen . ,_) (romacs-agent--restore-finish)))))

(defvar romacs-agent-store-readable-hook)

(defvar romacs-agent--restore-retry nil
  "The timer trying a start's restore again, held by an unread store.")

(defconst romacs-agent--restore-retry-after 10
  "Seconds after which a restore an unread store held is tried again.")

(defun romacs-agent--restore-later ()
  "Restore once the store is read: when its writer says so, or, a read
that failed for a moment having no writer to answer it, a while later,
whichever comes first."
  (add-hook 'romacs-agent-store-readable-hook #'romacs-agent--restore-when-readable)
  (unless (timerp romacs-agent--restore-retry)
    (setq romacs-agent--restore-retry
          (run-at-time romacs-agent--restore-retry-after nil #'romacs-agent--restore-when-readable))))

(defun romacs-agent--restore-when-readable ()
  "The store is read now, or a while has passed: the start's restore it
held goes on, once, unless one ran meanwhile."
  (remove-hook 'romacs-agent-store-readable-hook #'romacs-agent--restore-when-readable)
  (when (timerp romacs-agent--restore-retry) (cancel-timer romacs-agent--restore-retry))
  (setq romacs-agent--restore-retry nil)
  (unless (or romacs-agent--restoring romacs-agent--restore-pending
              (eq romacs-agent--restored romacs-agent--sessions))
    (romacs-agent-restore-soon)))

(defun romacs-agent--restore-step ()
  "Load the next turn's sessions of a `romacs-agent-restore-soon'; the last
turn ends it.  A session that fails to load is reported and the others go
on."
  (when romacs-agent--restore-pending
    (let ((until (+ (float-time) romacs-agent--restore-turn)))
      (while (when-let* ((dir (pop romacs-agent--restore-pending)))
               (with-demoted-errors "romacs-agent: loading a session: %S" (romacs-agent--restore-load dir))
               (< (float-time) until))))
    ;; Said once a turn, not a session at a time.  Sessions loaded later
    ;; (`romacs-agent-store--load-missing') are no start's progress.
    (when romacs-agent--restoring (romacs-agent--restore-progress 'running))
    (if romacs-agent--restore-pending
        (run-at-time 0 nil #'romacs-agent--restore-step)
      (romacs-agent--restore-finish))))

(defvar romacs-agent--late-loads nil
  "Non-nil while sessions found after a start's restore ended load
\(`romacs-agent-store--load-missing'): known as a restore knows them once
they have (`romacs-agent-restored-hook').")

(defun romacs-agent--restore-finish ()
  "A `romacs-agent-restore-soon' with nothing left to load, nor folded
aside, ends: its tail runs, and its progress says done.  Sessions loaded
after it ended are known as it knows them: its hook runs again."
  (when (and romacs-agent--late-loads (not romacs-agent--restoring) (null romacs-agent--restore-pending)
             ;; Their records read: a worker folding one still calls this.
             (zerop (hash-table-count romacs-agent--folding)))
    (setq romacs-agent--late-loads nil)
    (run-hooks 'romacs-agent-restored-hook))
  (when romacs-agent--restoring
    (if (or romacs-agent--restore-pending (> (hash-table-count romacs-agent--folding) 0))
        (romacs-agent--restore-progress 'running)
      (setq romacs-agent--restoring nil)
      (romacs-agent--restore-tail)
      (romacs-agent--restore-progress 'done))))

(defun romacs-agent--restore-progress (status)
  "Say where a `romacs-agent-restore-soon' is, its STATUS `running' or `done'."
  (let ((done (max 0 (- romacs-agent--restore-count (length romacs-agent--restore-pending)
                        (hash-table-count romacs-agent--folding)))))
    (romacs-startup-progress 'agents (format "Agent sessions %d/%d" done romacs-agent--restore-count)
                             (list :status status :done done :of romacs-agent--restore-count))))

(defun romacs-agent-load-session (id)
  "The session ID names, loaded from its record when this editor does not
know it yet, without loading every other one; attached when its
supervisor listens (one a start left a row, quiet: its first use)."
  (or (gethash id romacs-agent--sessions)
      (and (stringp id) (string-match-p "\\`[0-9a-f]\\{8\\}-[^/]*\\'" id)
           (let ((dir (expand-file-name id (romacs-agent--state-root))))
             (when-let* (((file-directory-p dir)) (session (romacs-agent--load dir)))
               (romacs-agent--attach-listening session)
               session)))))

(defun romacs-agent--attach-listening (session)
  "Attach SESSION when it is detached and its supervisor listens."
  (when (and (romacs-agent-p session) (eq (romacs-agent-state session) 'detached) (not (romacs-agent-cancelled session))
             (not (process-live-p (romacs-agent-connection session)))
             (not (gethash (romacs-agent-id session) romacs-agent--folding))
             (file-exists-p (romacs-agent-host-socket session)))
    (remhash session romacs-agent--reattaching)
    (romacs-agent--attach session 0)))

(defun romacs-agent--restore-tail ()
  "Every recorded session is known: attach to the supervisors still
listening, serve their relays, sweep what ended processes left, and say so."
  ;; Known and detached, its supervisor still listening: attached again.
  ;; One folded aside attaches once its kept state is back.
  (dolist (session (hash-table-values romacs-agent--sessions))
    (romacs-agent--attach-listening session))
  ;; A session whose supervisor runs may call a tool any moment, a quiet
  ;; one left a row too: the endpoint listens now, where its relay looks.
  (when (or (> (hash-table-count romacs-agent--quiet) 0)
            (cl-some (lambda (session) (file-exists-p (romacs-agent-host-socket session)))
                     (hash-table-values romacs-agent--sessions)))
    (romacs-agent--endpoint))
  (romacs-agent--sweep)
  (setq romacs-agent--restored romacs-agent--sessions)
  (run-hooks 'romacs-agent-restored-hook))

(defun romacs-agent-sessions ()
  "Every known session, newest first."
  (sort (hash-table-values romacs-agent--sessions)
        (lambda (a b) (string> (or (romacs-agent-dir a) "") (or (romacs-agent-dir b) "")))))

(defun romacs-agent-get (id &optional row-only)
  "The session ID names, loaded from its record the first time it is asked
for when this process does not have it loaded yet (one a start left a row,
or has not reached): every caller that names a session by its id gets it.
With ROW-ONLY, read the store's row for an unloaded session without
loading its records or attaching.  Nil when none is recorded."
  (or (gethash id romacs-agent--sessions)
      (if row-only (romacs-agent-store-row-session id) (romacs-agent-load-session id))))

(defun romacs-agent-loaded (id)
  "The session ID names when this process has it loaded, else nil: for a
check of whether a session in hand is the registered one, and for labels
that should not load a session to be drawn.  `romacs-agent-get' is the
lookup that finds any session."
  (gethash id romacs-agent--sessions))

(put 'romacs-agent-loaded 'romacs-lint-hint
     "only a session already loaded: for identity checks and labels; `romacs-agent-get' finds any session, loading a row")

(autoload 'romacs-agent-summary "romacs-agent-summary"
  "Session ID's state as plain data, what its views read of it.

\(fn ID &optional SOURCE)")

(defvar romacs-agent--requests (make-hash-table :test #'equal)
  "A delegating session's id and a client request id, to the session it
started: a request repeated after a lost reply finds its session.")

(defvar romacs-agent--children (make-hash-table :test #'equal)
  "A session's id to the sessions delegated from it.")

(defun romacs-agent-children (session)
  "The sessions SESSION delegated."
  (cl-remove-if-not (lambda (child) (eq (romacs-agent-loaded (romacs-agent-id child)) child))
                    (gethash (romacs-agent-id session) romacs-agent--children)))

(defun romacs-agent--index (session)
  (let ((options (romacs-agent-options session)))
    (when-let* ((parent (plist-get options :parent)))
      (push session (gethash parent romacs-agent--children)))
    (when (plist-get options :request)
      (puthash (cons (plist-get options :parent) (plist-get options :request))
               (romacs-agent-id session) romacs-agent--requests))))

(defvar romacs-agent-requested-functions nil
  "Functions called with a parent's id and a client request id for the id
of the session it started so, when no loaded session is indexed by them:
one a start left a row (`romacs-agent-store-requested').")

(defun romacs-agent-requested (parent request)
  "The session PARENT started with client request id REQUEST, or nil;
loaded if a start left it a row."
  (when-let* ((id (or (gethash (cons parent request) romacs-agent--requests)
                      (run-hook-with-args-until-success 'romacs-agent-requested-functions parent request))))
    (romacs-agent-get id)))

(defun romacs-agent--ensure-attached (id)
  "Attach session ID to its supervisor if available.
Return non-nil if there is an attachment connection after the attempt."
  (when-let* ((session (romacs-agent-loaded id)))
    (and (not (romacs-agent-cancelled session))
         (file-exists-p (romacs-agent-host-socket session))
         (processp (romacs-agent--attach session 0)))))

(provide 'romacs-agent-fold)
;;; romacs-agent-fold.el ends here
