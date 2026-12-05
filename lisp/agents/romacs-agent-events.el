;;; romacs-agent-events.el --- Old chats' records in SQLite, read  -*- lexical-binding: t -*-
;; SPDX-License-Identifier: GPL-3.0-or-later
;; Maintainer: Thanos Apollo <public@thanosapollo.org>

;;; Commentary:
;; An earlier build moved sessions' records (what a journal.jsonl holds:
;; the harness's output, what was written to it, Romacs's notes, its
;; exits) into the `events' table of the agents' sessions.sqlite, a row a
;; record: its session, seq, time, kind and the record itself as JSON;
;; those it moved have a row in `imported'.  Nothing writes them now: a
;; session's host writes its journal or keeps a ring, numbering on past
;; them, and this reads what is there, read-only, for the chats that
;; begin in it.  Readers name places in a session's records the same way
;; for a journal and for SQLite: for a journal a byte, for SQLite a seq,
;; FROM inclusive and END exclusive, and pass them on without looking
;; inside.  A read that spans more than one statement is one read
;; transaction, so what it reads does not change under it.

;;; Code:

(require 'cl-lib)
(require 'romacs-agent)
(require 'romacs-agent-store)

(defun romacs-agent-events--db ()
  "The store, opened to read, when it holds imported records; else nil."
  (when-let* ((db (romacs-agent-store--open))
              ((sqlite-select db "select 1 from sqlite_master where type = 'table' and name = 'imported'")))
    db))

(defvar romacs-agent-events--imported (make-hash-table :test #'equal)
  "Each session id known imported, by this process: once it is, it stays.")

(defun romacs-agent-events-p (session)
  "Whether SESSION's records are read from SQLite: it has been imported."
  (let ((id (romacs-agent-id session)))
    (or (gethash id romacs-agent-events--imported)
        (when-let* ((db (romacs-agent-events--db))
                    ((sqlite-select db "select 1 from imported where session = ?" (list id))))
          (puthash id t romacs-agent-events--imported)))))

(defun romacs-agent-events--parse (text)
  (ignore-errors (json-parse-string text :object-type 'hash-table :null-object :null :false-object :false)))

(defmacro romacs-agent-events--reading (db &rest body)
  "BODY in one snapshot of DB's records: a savepoint, so a read within a
read nests."
  (declare (indent 1))
  `(progn (sqlite-execute ,db "savepoint reading")
          (unwind-protect (progn ,@body) (ignore-errors (sqlite-execute ,db "release reading")))))

(defconst romacs-agent-events--page 500 "The records a page of `romacs-agent-events-pager' holds.")

(defun romacs-agent-events-pager (session)
  "SESSION's records a page at a time, all from one snapshot: (FETCH
. CLOSE) as `romacs-agent--journal-pager' says, FETCH's place 0 for the
first page.  The snapshot is a read transaction on a connection of its
own; CLOSE ends it."
  (let ((db (and (file-exists-p (romacs-agent-store--file)) (ignore-errors (sqlite-open (romacs-agent-store--file) t))))
        (id (romacs-agent-id session)))
    (if (not db) (cons #'ignore #'ignore)
      (sqlite-pragma db "busy_timeout = 200")
      (sqlite-execute db "begin")
      ;; Its cursor is the last row read, (SEQ . ROWID): two records of
      ;; one seq are never split from each other by a page's end.
      (cons (lambda (from)
              (let* ((seq (if (consp from) (car from) -1)) (rowid (if (consp from) (cdr from) -1))
                     ;; seq >= ? bounds the index seek: the OR alone reads
                     ;; the session's records from its first on every page.
                     (rows (sqlite-select db (concat "select seq, record, rowid from events where session = ?"
                                                     " and seq >= ? and (seq > ? or (seq = ? and rowid > ?))"
                                                     " order by seq, rowid limit ?")
                                          (list id seq seq seq rowid romacs-agent-events--page))))
                (and rows (cons (mapcar #'cadr rows)
                                (and (= (length rows) romacs-agent-events--page)
                                     (let ((last (car (last rows)))) (cons (nth 0 last) (nth 2 last))))))))
            (lambda () (ignore-errors (sqlite-execute db "commit")) (ignore-errors (sqlite-close db)))))))

;;; Reading

(defun romacs-agent-events-read (session function &optional from end skip)
  "Call FUNCTION with each of SESSION's records, in order, from seq FROM
\(inclusive) to seq END (exclusive) when given, but for those SKIP passes
over (`romacs-agent--read-journal'): with it they are all held at once."
  (when-let* ((db (romacs-agent-events--db)))
    (romacs-agent-events--reading db
      (let ((rows (sqlite-select db "select record from events where session = ? and seq >= ? and seq < ? order by seq, rowid"
                                 (list (romacs-agent-id session) (or from 0) (or end most-positive-fixnum)) 'set)))
        (unwind-protect
            (let (row)
              (if skip
                  (with-temp-buffer
                    (while (setq row (sqlite-next rows)) (insert (car row) "\n"))
                    (romacs-agent--read-lines function skip))
                (while (setq row (sqlite-next rows))
                  (when-let* ((record (romacs-agent-events--parse (car row))))
                    (when (hash-table-p record) (funcall function record))))))
          (sqlite-finalize rows))))))

(defun romacs-agent-events-after (session seq)
  "The place after SESSION's record SEQ, or nil when it has none."
  (when-let* ((db (romacs-agent-events--db))
              ((sqlite-select db "select 1 from events where session = ? and seq = ?" (list (romacs-agent-id session) seq))))
    (1+ seq)))

(defun romacs-agent-events-end (session)
  "The place after SESSION's last record (1 when it has none)."
  (if-let* ((db (romacs-agent-events--db))
            (last (caar (sqlite-select db "select max(seq) from events where session = ?" (list (romacs-agent-id session))))))
      (1+ last)
    1))

(defun romacs-agent-events-last-prompt (session)
  "The seq of SESSION's last prompt, or nil: one indexed query."
  (when-let* ((db (romacs-agent-events--db)))
    (caar (sqlite-select db (concat "select seq from events where session = ? and kind = 'in'"
                                    " and json_extract(record, '$.in.romacsRequest') is not null"
                                    " order by seq desc limit 1")
                         (list (romacs-agent-id session))))))

(defun romacs-agent-events-turns (session)
  "The turns SESSION's records saw end, as `romacs--journal-turn-count'
counts a journal's (crates/romacs-agent-log/src/journal.rs), or nil."
  (when-let* ((db (romacs-agent-events--db)))
    (caar (sqlite-select
           db (concat "select count(*) from events where session = ? and kind = 'out' and ("
                      "instr(record, '\"id\":\"session/prompt:') or instr(record, '\"method\":\"turn/completed\"')"
                      " or instr(record, '\"type\":\"result\"') or instr(record, '\"type\":\"turn.completed\"')"
                      " or instr(record, '\"type\":\"turn.failed\"')"
                      " or (instr(record, '\"id\":\"turn/start:') and instr(record, '\"error\":')))")
           (list (romacs-agent-id session))))))

(defun romacs-agent-events--line-seq (item)
  "The seq of a `journal.jsonl' page ITEM that is a line, or nil."
  (when-let* (((eq (car-safe item) 'line))
              (record (ignore-errors (json-parse-string (nth 3 item))))
              (seq (gethash "seq" record))
              ((integerp seq)))
    seq))

(defun romacs-agent-events-journal-page (session items more)
  "Imported SESSION's journal page ITEMS, MORE when the journal goes on
above them, as (FROM . PAST), or nil when the journal is read alone: a
session not imported, or a journal its import kept that runs on from
SQLite's last record.  Else its journal is read from SQLite's end on
\(`romacs-agent--seq-floor'): what comes before is SQLite's to give, a
copy its import kept that SQLite went on past, or none.  PAST are ITEMS
from there on, FROM the place SQLite's records are drawn up to above
them, or nil while the journal goes on above."
  (when (romacs-agent-events-p session)
    ;; Read back from the page's end as far as the record before them.
    (let ((end (romacs-agent-events-end session)) (back (reverse items)) (past nil) (before nil))
      (while (and back (not before))
        (let ((seq (romacs-agent-events--line-seq (car back))))
          (if (and seq (< seq end)) (setq before seq) (push (car back) past)))
        (setq back (cdr back)))
      (cond
       ((and before (>= before (1- end))) nil)
       ((or before (not more)) (cons end past))
       (t (cons nil past))))))

(defun romacs-agent-events--first-seq (journal)
  "The seq of JOURNAL's first record, read from its first line alone when
that is short, or nil."
  (with-temp-buffer
    (insert-file-contents-literally journal nil 0 65536)
    (goto-char (point-min))
    (when-let* (((search-forward "\n" nil t))
                (record (ignore-errors (json-parse-string (buffer-substring (point-min) (1- (point))))))
                ((hash-table-p record))
                (seq (gethash "seq" record))
                ((integerp seq)))
      seq)))

(defun romacs-agent-events-journal-start (session)
  "The byte imported SESSION's journal is read from: its first record
from SQLite's end on (`romacs-agent-events-journal-page'), or nil when
none is.  A journal begun anew is read whole; else it is read back by
pages from its end as far as the record before: a copy its import kept
is not read.  Signals when the journal is there but cannot be read."
  (let ((journal (expand-file-name "journal.jsonl" (romacs-agent-dir session)))
        (end (romacs-agent-events-end session)))
    (cond
     ((not (file-exists-p journal)) nil)
     ((>= (or (romacs-agent-events--first-seq journal) 0) end) 0)
     (t
      (let ((handle (romacs--harness-log-open (list journal) 'journal)) (at nil))
        (unwind-protect
            (catch 'done
              (while t
                (let ((page (romacs--harness-log-fill handle 'up 64 1048576 4194304)))
                  (dolist (item (reverse (plist-get page :items)))
                    (when (< (or (romacs-agent-events--line-seq item) end) end) (throw 'done nil))
                    (setq at (nth 2 item)))
                  (unless (plist-get page :hole) (throw 'done nil)))))
          (romacs--harness-log-close handle))
        at)))))

(defun romacs-agent-events-journal-turn-p (items)
  "Whether journal page ITEMS hold a prompt: an imported session's first
page read alone shows a turn (`romacs-agent-events-journal-page'), else
SQLite's last turns are read first, then its journal past them."
  (cl-some (lambda (item)
             (and (eq (car-safe item) 'line) (string-search "\"romacsRequest\"" (nth 3 item))
                  (let ((record (ignore-errors (json-parse-string (nth 3 item)))))
                    (and (hash-table-p record) (romacs-agent--record-request record)))))
           items))

(defun romacs-agent-events-notes (session type &optional end)
  "SESSION's notes of TYPE (a string) before place END, oldest first.
Uses the `events_kind' index, bounded by SESSION's note count."
  (when-let* ((db (romacs-agent-events--db)))
    (delq nil (mapcar (lambda (row) (let ((record (romacs-agent-events--parse (car row))))
                                      (and (hash-table-p record) (gethash "note" record))))
                      (sqlite-select db (concat "select record from events indexed by events_kind"
                                                " where session = ? and kind = 'note' and seq < ?"
                                                " and json_extract(record, '$.note.type') = ? order by seq, rowid")
                                     (list (romacs-agent-id session) (or end most-positive-fixnum) type))))))

(defun romacs-agent-events-note-seq (session type end)
  "The seq of SESSION's last note of TYPE (a string) before seq END, or nil."
  (when-let* ((db (romacs-agent-events--db)))
    (caar (sqlite-select db (concat "select max(seq) from events where session = ? and kind = 'note' and seq < ?"
                                    " and json_extract(record, '$.note.type') = ?")
                         (list (romacs-agent-id session) end type)))))

(defun romacs-agent-events-run-harness (session end)
  "The harness SESSION's last run note up to seq END names, a symbol, or
nil when none names one."
  (when-let* ((db (romacs-agent-events--db))
              (name (caar (sqlite-select
                           db (concat "select json_extract(record, '$.note.harness') from events"
                                      " where session = ? and kind = 'note' and seq <= ?"
                                      " and json_extract(record, '$.note.type') = 'run'"
                                      " and json_extract(record, '$.note.harness') is not null"
                                      " order by seq desc limit 1")
                           (list (romacs-agent-id session) end)))))
    (intern name)))

(defun romacs-agent-events-tail (session turns &optional end begin)
  "As `romacs-agent--journal-tail', in places that are seqs: (FROM .
PROMPTS), FROM the seq of a prompt that started its turn with none under
way, at least TURNS back between BEGIN and END, or nil to replay all of
them, which hold PROMPTS prompts."
  (if-let* ((db (romacs-agent-events--db)))
      (romacs-agent-events--reading db
        (let* ((id (romacs-agent-id session)) (probe (romacs-agent--scratch session))
               (end (or end most-positive-fixnum)) (begin (or begin 0))
               (prompts (mapcar #'car (sqlite-select
                                       db (concat "select seq from events where session = ? and kind = 'in' and seq >= ? and seq < ?"
                                                  " and json_extract(record, '$.in.romacsRequest') is not null order by seq desc limit ?")
                                       (list id begin end (+ turns 16)))))
               (seen 0) (found nil))
          (while (and prompts (not found))
            (let ((seq (pop prompts)))
              (setq seen (1+ seen))
              (when (and (>= seen turns)
                         (let ((before (mapcar (lambda (row) (romacs-agent-events--parse (car row)))
                                               (sqlite-select db (concat "select record from events where session = ?"
                                                                         " and seq >= ? and seq < ? order by seq desc limit ?")
                                                              (list id begin seq romacs-agent--turn-free-reach)))))
                           ;; Fewer than it looks at: it reached their start.
                           (romacs-agent--turn-free-records-p
                            session probe before (< (length before) romacs-agent--turn-free-reach))))
                ;; With no prompt before it, it is no cut.
                (setq found (and prompts (cons seq seen))))))
          (or found (cons nil (+ seen (length prompts))))))
    (cons nil 0)))

;; What a journal's readers find from its ends, from SQLite.

(defun romacs-agent-events-last (session needles predicate)
  "As `romacs-agent--journal-last': SESSION's last record that PREDICATE
holds for, only a record holding one of NEEDLES (strings) parsed."
  (when-let* ((db (romacs-agent-events--db)))
    (romacs-agent-events--reading db
      (let ((rows (sqlite-select db (concat "select record from events where session = ? and ("
                                            (mapconcat (lambda (_) "instr(record, ?) > 0") needles " or ")
                                            ") order by seq desc, rowid desc")
                                 (cons (romacs-agent-id session) needles) 'set))
            (found nil))
        (unwind-protect
            (let (row)
              (while (and (not found) (setq row (sqlite-next rows)))
                (let ((record (romacs-agent-events--parse (car row))))
                  (when (and (hash-table-p record) (funcall predicate record)) (setq found record)))))
          (sqlite-finalize rows))
        found))))

(defun romacs-agent-events-head (session &optional end)
  "As `romacs-agent--journal-head', in seqs: the seq of SESSION's first
prompt before END, or END (its end by default) when it has none."
  (let ((end (or end (romacs-agent-events-end session))))
    (or (when-let* ((db (romacs-agent-events--db)))
          (caar (sqlite-select db (concat "select min(seq) from events where session = ? and kind = 'in' and seq < ?"
                                          " and json_extract(record, '$.in.romacsRequest') is not null")
                               (list (romacs-agent-id session) end))))
        end)))

(defun romacs-agent-events-ends (ids)
  "How far the records of the sessions IDS names go, in one read: each
\(ID . PLACE), PLACE the seq after its last (as `romacs-agent-events-end')."
  (when-let* ((db (romacs-agent-events--db)))
    ;; Each session's last seq by its own look into the index, not every
    ;; seq of it (a `group by' reads them all); a query for each 200, well
    ;; inside SQLite's limit on a compound select.
    (romacs-agent-events--reading db
      (mapcan (lambda (chunk)
              (delq nil (mapcar (lambda (row) (and (cadr row) (cons (car row) (1+ (cadr row)))))
                                (sqlite-select db (mapconcat (lambda (_) "select ?, (select max(seq) from events where session = ?)")
                                                             chunk " union all ")
                                               (mapcan (lambda (id) (list id id)) chunk)))))
              (seq-partition ids 200)))))

(provide 'romacs-agent-events)
;;; romacs-agent-events.el ends here
