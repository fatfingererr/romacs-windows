;;; romacs-agent-kept.el --- Kept session state snapshots and restore -*- lexical-binding: t; -*-
;; SPDX-License-Identifier: GPL-3.0-or-later
;; Maintainer: Thanos Apollo <public@thanosapollo.org>

;;; Commentary:
;; Persisted session-state snapshots, bounded journal tail reading, and
;; session reconstruction on startup (`romacs-agent--load').

;;; Code:

(require 'cl-lib)
(require 'json)
(require 'seq)
(require 'romacs-agent)
(require 'romacs-agent-record)

(defvar romacs-agent-loaded-functions)
(declare-function romacs-agent--to-load "romacs-agent-fold" (dirs &optional few))
(declare-function romacs-agent-turns-first-seqs "romacs-agent-turns" (session n &optional before))
(declare-function romacs-agent-events-p "romacs-agent-events" (session))
(declare-function romacs-agent-events--db "romacs-agent-events" ())
(declare-function romacs-agent-events-read "romacs-agent-events" (session function &optional from end skip))
(declare-function romacs-agent-events-end "romacs-agent-events" (session))
(declare-function romacs-agent-events-after "romacs-agent-events" (session seq))
(declare-function romacs-agent-events-head "romacs-agent-events" (session &optional end))
(declare-function romacs-agent-events-notes "romacs-agent-events" (session type &optional end))
(declare-function romacs-agent-events-tail "romacs-agent-events" (session turns &optional end begin))
(declare-function romacs-agent-index-session "romacs-agent-index" (id))
(declare-function romacs--harness-log-open "crates/romacs-vm/src/prims/agent_log.rs" (logs &optional harness))
(declare-function romacs--harness-log-fill "crates/romacs-vm/src/prims/agent_log.rs" (handle direction lines bytes scan))
(declare-function romacs--harness-log-close "crates/romacs-vm/src/prims/agent_log.rs" (handle))

(defun romacs-agent--record-line-end (seq)
  "In the current buffer, bytes of a journal, the end of record SEQ's line
nearest its end, or nil.  A record's line ends with its seq and time (the
supervisor writes its keys sorted), or starts with its seq (written in
their order): either tells which record a line is without parsing it,
and nothing nested can stand at a line's start or end."
  (goto-char (point-max))
  (let ((sorted (format "\"seq\":%d,\"t\":" seq)) (found nil))
    (while (and (not found) (search-backward sorted nil t))
      (when (save-excursion (goto-char (match-end 0)) (looking-at "[-+.0-9eE]+}$"))
        (setq found (line-end-position))))
    (or found
        (progn (goto-char (point-max))
               (and (re-search-backward (format "^{\"seq\":%d," seq) nil t) (line-end-position))))))

(defun romacs-agent--recorded-p (session)
  "Whether SESSION has any record: a supervisor ran it."
  (or (file-exists-p (expand-file-name "status.json" (romacs-agent-dir session)))
      (if (romacs-agent-events-p session) (> (romacs-agent-events-end session) 1)
        (file-exists-p (expand-file-name "journal.jsonl" (romacs-agent-dir session))))))

(defun romacs-agent--journal-end (session)
  "The place after SESSION's last record (`romacs-agent--read-journal')."
  (if (romacs-agent-events-p session) (romacs-agent-events-end session)
    (or (file-attribute-size (file-attributes (expand-file-name "journal.jsonl" (romacs-agent-dir session)))) 0)))

(defun romacs-agent--journal-after (session seq &optional limit)
  "The place after SESSION's record SEQ, or nil when it has none; for a
journal, with LIMIT, as `romacs-agent--journal-file-after' says.  SQLite
finds any seq at once: never `beyond'."
  (if (romacs-agent-events-p session) (romacs-agent-events-after session seq)
    (romacs-agent--journal-file-after session seq limit)))

(defun romacs-agent--journal-file-after (session seq &optional limit at)
  "The byte at which SESSION's journal goes on after its record SEQ (with
AT, the byte it begins at), looked for from the journal's end in growing
spans; nil when no line there is record SEQ (`romacs-agent--record-line-end').
With LIMIT, a number of bytes, `beyond' when the journal's last LIMIT bytes
hold no such line: it is further back, if anywhere."
  (let* ((journal (expand-file-name "journal.jsonl" (romacs-agent-dir session)))
         (size (file-attribute-size (file-attributes journal)))
         (span 16384) (found nil))
    (when size
      (with-temp-buffer
        (set-buffer-multibyte nil)
        (while (not found)
          (let ((start (max 0 (- size span))))
            (widen)
            (erase-buffer)
            (insert-file-contents-literally journal nil start size)
            ;; Begun inside a record: its part is no line's start.
            (when (> start 0)
              (goto-char (point-min))
              (narrow-to-region (min (point-max) (1+ (line-end-position))) (point-max)))
            (setq found (let ((end (romacs-agent--record-line-end seq)))
                          (cond (end (min size (if at (+ start (line-beginning-position) -1) (+ start end))))
                                ((= start 0) 'none)
                                ((and limit (<= start (- size limit))) 'beyond))))
            (setq span (* 4 span))))))
    (and (or (integerp found) (eq found 'beyond)) found)))

(defconst romacs-agent--prompt-line-end
  "\"romacsRequest\":[0-9]+\\(?:,\"[A-Za-z]+\":\"[^\"\\\\]*\"\\)*},\"seq\":[0-9]+,\"t\":[-+.0-9eE]+}$"
  "How a prompt's record line ends, whatever its harness: the request id
Romacs sent it under, the `in' object's last key but for plain words
after it (the supervisor writes keys sorted).  No string in a record can
hold it, as its quotes would be escaped there.")

(defun romacs-agent--prompt-lines ()
  "Where the current buffer's prompt lines start, the last first: its
key's text is looked for as a string, forward (a backward search costs
many times more over a journal's megabytes), and the line's end
\(`romacs-agent--prompt-line-end') matched only where it is found."
  (save-excursion
    (goto-char (point-min))
    (let ((starts nil))
      (while (search-forward "\"romacsRequest\":" nil t)
        (let ((at (match-beginning 0)))
          (when (save-excursion (goto-char at) (looking-at-p romacs-agent--prompt-line-end))
            (let ((start (line-beginning-position)))
              (when (save-excursion (goto-char start) (looking-at-p "{\"in\":"))
                (push start starts))))))
      starts)))

(defconst romacs-agent--turn-free-reach 400
  "How many records before a prompt are looked at to tell whether a turn
was under way when it came.")

(defun romacs-agent--turn-free-p (session probe from-start &optional memo base)
  "Whether the records before point (a line's start in a buffer of
SESSION's journal, decoded or bytes) leave no turn under way
\(`romacs-agent--turn-free-records-p'), FROM-START saying the buffer
starts at the journal's start.  MEMO, a table one scan of the journal
keeps, holds each record parsed, by the byte of the journal its line
starts at: point's position byte less one, plus BASE, the byte the
buffer starts at.  A record is parsed once per scan, however many
prompts after it are looked at.  Each walk tells it again, in the
walk's order, since what the harness makes of it depends on what PROBE
was told before; a driver with only the older callbacks is given it
parsed anew (`romacs-agent--record-tell').  The walk back ends at the
first record that tells."
  (let ((memo (or memo (make-hash-table :test #'eql))) (base (or base 0))
        (verdict nil) (driver nil) (looked 0))
    (cl-flet ((driver-at (seq) (or driver (setq driver (romacs-agent--probe-driver session probe seq)))))
      (save-excursion
        (while (and (not verdict) (not (bobp)) (< looked romacs-agent--turn-free-reach))
          (romacs-agent--scan-due)
          (forward-line -1)
          (setq looked (1+ looked))
          (cl-flet ((parse ()
                      (ignore-errors
                        (json-parse-string
                         (let ((line (buffer-substring (point) (line-end-position))))
                           (if enable-multibyte-characters line (decode-coding-string line 'utf-8)))
                         :object-type 'hash-table :null-object :null :false-object :false))))
            (let* ((at (+ base (1- (position-bytes (point)))))
                   (record (gethash at memo :unread)))
              (when (eq record :unread)
                (setq record (puthash at (parse) memo)))
              (setq verdict (romacs-agent--record-tell probe record #'driver-at #'parse)))))
        (eq (or verdict (if (and (bobp) from-start) 'free 'busy)) 'free)))))

(defun romacs-agent--record-tell (probe record driver-at &optional fresh)
  "What RECORD, one before a prompt, tells of a turn under way: `free'
when it ends a turn or its harness, `busy' when it is another prompt or
part of a turn, nil when it tells neither.  PROBE, a scratch copy of the
session (`romacs-agent--scratch'), is what the harness parses it in, by
the driver DRIVER-AT gives for a seq: the run's, the same for every
record after the last renewal, since a walk back stops at that renewal.
FRESH, when given, parses RECORD's line again: a driver's :decode reads
a record and never changes it, but a driver with only the older
callbacks may, so it is given a record of its own when RECORD is shared."
  (when (hash-table-p record)
    (let ((out (gethash "out" record)) (in (gethash "in" record)))
      (cond ((gethash "exit" record) 'free)
            ;; A renewal, a switch to another harness too, begins anew.
            ((romacs-agent--note-p record "renew") 'free)
            ;; Another prompt and no end between: this one came into its turn.
            ((and (hash-table-p in) (gethash "romacsRequest" in)) 'busy)
            ((hash-table-p out)
             (let ((types (mapcar (lambda (event) (plist-get event :type))
                                  (ignore-errors
                                    (let ((driver (funcall driver-at (gethash "seq" record))))
                                      (romacs-agent--decode-driver-record
                                       probe 'out
                                       (if (and fresh (not (plist-get driver :decode)))
                                           (gethash "out" (funcall fresh))
                                         out)
                                       driver))))))
               (cond ((memq 'done types) 'free)
                     ((seq-intersection types '(delta thinking tool message-end approval)) 'busy))))))))

(defun romacs-agent--turn-free-records-p (session probe records all)
  "Whether RECORDS, those before a prompt in SESSION's records, the latest
first, leave no turn under way: the last one telling either ends a turn
or its harness, or none tells and ALL says they are all there are
\(`romacs-agent--record-tell').  PROBE, a scratch copy of SESSION
\(`romacs-agent--scratch'), is what the harness parses them in."
  (let ((verdict nil) (driver nil))
    (cl-flet ((driver-at (seq) (or driver (setq driver (romacs-agent--probe-driver session probe seq)))))
      (while (and (not verdict) records)
        (setq verdict (romacs-agent--record-tell probe (pop records) #'driver-at)))
      (eq (or verdict (if all 'free 'busy)) 'free))))

(defun romacs-agent--probe-driver (session probe seq)
  "The driver of the run SESSION's record SEQ is of, PROBE (a copy) made
to read it: under another harness than the live one, with no conversation
of the live one's."
  (let ((harness (romacs-agent--harness-at session seq)))
    (unless (eq harness (romacs-agent-harness session))
      (setf (romacs-agent-harness-session probe) nil))
    (romacs-agent--driver-of harness)))

(defun romacs-agent--journal-span (journal start end)
  "Put bytes START to END of file JOURNAL in the current buffer, decoded,
in place of what it held, and return where they start: START, or the
next character's first byte when START falls inside one, so each
position's byte is that plus its `position-bytes' less one.  Decoded,
megabytes read many times faster here than as raw bytes; bytes that do
not decode as plain UTF-8 lines (a carriage return, a malformed
sequence) would break that, and are read as raw bytes instead."
  (widen)
  (erase-buffer)
  (set-buffer-multibyte t)
  (let ((start (if (= start 0) 0
                 (let ((head (with-temp-buffer
                               (set-buffer-multibyte nil)
                               (insert-file-contents-literally journal nil start (min end (+ start 4)))
                               (buffer-string))))
                   ;; UTF-8's continuation bytes are #x80 to #xBF.
                   (+ start (or (cl-position-if-not (lambda (byte) (<= #x80 byte #xbf)) head) (length head))))))
        (coding-system-for-read 'utf-8-unix))
    (insert-file-contents journal nil start end)
    ;; Each byte of the file is one of the buffer's, or it is no map.
    (unless (= (1- (position-bytes (point-max))) (- end start))
      (erase-buffer)
      (set-buffer-multibyte nil)
      (insert-file-contents-literally journal nil start end))
    start))

(defconst romacs-agent-journal-tail-bytes (* 3 1024 1024)
  "How far back from a journal's end its tail is looked for: a chat whose
last turns go further back starts at the earliest turn within it, so no
first show reads or replays more; a last turn longer than that is all
read.")

(defun romacs-agent--journal-tail (session turns &optional end begin budget)
  "Where to replay SESSION's records from to draw its last TURNS prompts
between places BEGIN and END: (FROM . PROMPTS), as
`romacs-agent--journal-file-tail' says (BUDGET its), of whichever holds
them.  SQLite's records' last turns, when it has rows for them, are where
its turns' rows say they begin (romacs-agent-turns): no record is read to
find it.  A journal's tail is read from its end, within BUDGET: its rows
would only name a seq to search the same bytes for, further back when
they lag."
  (if (romacs-agent-events-p session)
      (or (and (not begin) (romacs-agent--turns-tail session turns budget end))
          (romacs-agent-events-tail session turns end begin))
    (romacs-agent--journal-file-tail session turns end begin budget)))

(defun romacs-agent-tail-start (session turns records &optional end)
  "Where a reader of SESSION's last TURNS turns before place END, its end
by default, begins: the place of the TURNSth latest turn's start
\(`romacs-agent--journal-tail'), nil for its start; but no more than
RECORDS of SQLite's records before END (`romacs-agent-events-p'), within
a turn longer than that.  A chat begins there, and so does the history
the agents service reads for one."
  (let ((from (car (romacs-agent--journal-tail session turns end))))
    (if-let* (((romacs-agent-events-p session))
              (end (or end (romacs-agent-events-end session)))
              ((> (- end (or from 0)) records)))
        (- end records)
      from)))

(defun romacs-agent--turns-tail (session turns &optional budget before)
  "(FROM . TURNS), FROM the place of SESSION's TURNSth latest turn's first
record, from its turns' rows (those before seq BEFORE when given, of
SQLite's records); nil when it has fewer rows than that, none earlier
\(all of it is then drawn), or for a journal when it begins more than
BUDGET bytes before the journal's end (`romacs-agent-journal-tail-bytes'
by default; `none', no bound)."
  ;; Bounded as the journal's own tail is (`none', not at all): looked for
  ;; only within the bound's bytes.
  (let ((bound (cond ((eq budget 'none) nil) (budget) (t romacs-agent-journal-tail-bytes))))
    (when-let* (((fboundp 'romacs-agent-turns-first-seqs))
                (seqs (romacs-agent-turns-first-seqs session (1+ turns) before))
                ;; One turn more than drawn: what is before it is earlier turns.
                ((> (length seqs) turns))
                (seq (nth (1- turns) seqs))
                (from (if (romacs-agent-events-p session) seq
                        (romacs-agent--journal-file-after session seq bound t)))
                ((integerp from))
                ((or (romacs-agent-events-p session) (not bound)
                     (<= (- (romacs-agent--journal-end session) from) bound))))
      (cons from turns))))

(defvar romacs-agent--scan-deadline nil
  "A `float-time' a scan of a journal for its last turns must end by, or
nil: past it the scan throws `romacs-agent--past-deadline'.  Bound by a
view that must not wait (a chat's preview).")

(defun romacs-agent--scan-due ()
  "Throw `romacs-agent--past-deadline' when past `romacs-agent--scan-deadline'."
  (when (and romacs-agent--scan-deadline (> (float-time) romacs-agent--scan-deadline))
    (throw 'romacs-agent--past-deadline nil)))

(defun romacs-agent--journal-file-tail (session turns &optional end begin budget)
  "Where to replay SESSION's journal from to draw its last TURNS prompts
between bytes BEGIN and END (its start and end by default): (FROM .
PROMPTS), FROM the byte of a prompt that started its turn with none
under way, at least TURNS back, or nil to replay all of it, PROMPTS
then the prompts in the bytes read (all of them when those reach its
start).  Within BUDGET bytes of END (by default
`romacs-agent-journal-tail-bytes'; `none', no bound, for turns asked
for by hand): further back, the earliest such prompt within them, fewer
turns; none within them (one turn longer than that), all of it.
A prompt's record is told from its line's end
\(`romacs-agent--prompt-line-end'), looked for from END in growing
spans, so a long journal is read only as far back as its last turns
go."
  (let* ((journal (expand-file-name "journal.jsonl" (romacs-agent-dir session)))
         (end (or end (file-attribute-size (file-attributes journal))))
         (probe (romacs-agent--scratch session))
         (begin (or begin 0))
         (budget (cond ((eq budget 'none) most-positive-fixnum) (budget) (t romacs-agent-journal-tail-bytes)))
         (span 262144) (found nil)
         ;; Each record parsed, by its byte: one parse a record, across the spans.
         (memo (make-hash-table :test #'eql)))
    (if (not (and end (file-readable-p journal))) (cons nil 0)
      (with-temp-buffer
        (while (not found)
          (let* ((reach (min span budget))
                 (start (romacs-agent--journal-span journal (max begin (- end reach)) end))
                 (last (or (= start begin) (>= reach budget)))
                 (seen 0) (cut nil) (at nil) (earliest nil))
            ;; Begun inside a record: its part is no line's start.
            (when (> start begin)
              (goto-char (point-min))
              (narrow-to-region (min (point-max) (1+ (line-end-position))) (point-max)))
            ;; Back to the TURNSth prompt, then on to one that came with
            ;; no turn under way: a replay from it parses nothing begun
            ;; before it.  With no prompt before it, it is no cut.
            (let ((prompts (romacs-agent--prompt-lines)))
              (while (and prompts (not (and cut (> seen cut))))
                (romacs-agent--scan-due)
                (goto-char (pop prompts))
                (setq seen (1+ seen))
                (when (and (not cut) (>= seen turns) (romacs-agent--turn-free-p session probe (= start begin) memo start))
                  (setq cut seen at (+ start (1- (position-bytes (point))))))
                ;; At the budget, the earliest such prompt within it will do.
                (when (and last (not cut) (> start begin) (romacs-agent--turn-free-p session probe nil memo start))
                  (setq earliest (cons (+ start (1- (position-bytes (point)))) seen)))))
            (setq found (cond ((and cut (> seen cut)) (cons at cut))
                              ((= start begin) (cons nil seen))
                              ;; At the budget, the journal goes on before it.
                              ((and last cut) (cons at cut))
                              (last (or earliest (cons nil seen)))))
            (setq span (* 4 span))))
        found))))

(defun romacs-agent--journal-head (session &optional end)
  "The place at which SESSION's first prompt starts, or END (its end by
default) when it has none before: what comes before a session's first
turn, from SQLite (a seq) or its journal (a byte)."
  (if (romacs-agent-events-p session) (romacs-agent-events-head session end)
    (romacs-agent--journal-file-head session end)))

(defun romacs-agent--journal-file-head (session &optional end)
  "The byte at which SESSION's journal's first prompt starts, or END (its
end by default) when it has none before: what comes before a session's
first turn, read from its start in growing spans."
  (let* ((journal (expand-file-name "journal.jsonl" (romacs-agent-dir session)))
         (end (or end (file-attribute-size (file-attributes journal)) 0))
         (span 65536) (found nil))
    (if (not (file-readable-p journal)) end
      (with-temp-buffer
        (while (not found)
          (let ((to (min end span)))
            (romacs-agent--journal-span journal 0 to)
            (setq found (or (car (last (romacs-agent--prompt-lines)))
                            (and (>= to end) 'none))
                  span (* 4 span))
            (when (integerp found) (setq found (1- (position-bytes found))))))
        (if (integerp found) found end)))))

(defun romacs-agent--journal-notes (session type &optional end)
  "SESSION's notes of TYPE (a string) before place END, oldest first."
  (if (romacs-agent-events-p session) (romacs-agent-events-notes session type end)
    (romacs-agent--journal-file-notes session type end)))

(defun romacs-agent--journal-file-notes (session type &optional end)
  "SESSION's journal's notes of TYPE (a string) before byte END, oldest
first, each a hash table: their lines are found by the type's text, which
no string in a record can hold, and only those are parsed."
  (let ((journal (expand-file-name "journal.jsonl" (romacs-agent-dir session)))
        (key (format "\"type\":%s" (json-serialize type))) (notes nil))
    (when (file-readable-p journal)
      (with-temp-buffer
        (let ((coding-system-for-read 'utf-8)) (insert-file-contents journal nil 0 end))
        (goto-char (point-min))
        (while (search-forward key nil t)
          (let* ((line (buffer-substring (line-beginning-position) (line-end-position)))
                 (record (ignore-errors (json-parse-string line :object-type 'hash-table
                                                           :null-object :null :false-object :false)))
                 (note (and (hash-table-p record) (gethash "note" record))))
            (when (and (hash-table-p note) (equal (gethash "type" note) type)) (push note notes)))
          (forward-line 1))))
    (nreverse notes)))

;;; A new server

(defun romacs-agent--of-manifest (dir manifest)
  "The session MANIFEST, DIR's, records, as nothing of its journal is
folded yet."
  (let ((session
         (romacs-agent--make
          :id (gethash "id" manifest)
          ;; Its records from the first are read under the harness they began
          ;; in; each switch they hold moves it on (`romacs-agent-switch-harness').
          :harness (intern (or (gethash "startHarness" manifest) (gethash "harness" manifest)))
          ;; Sessions recorded before instances ran the harness's default.
          :provider (or (gethash "provider" manifest) (gethash "harness" manifest))
          :config-dir (gethash "configDir" manifest)
          :options (romacs-agent--options-of (gethash "options" manifest))
          :pending-selection (when-let* ((switch (romacs-agent--selection-of (gethash "switch" manifest))))
                               (append (list :state 'armed) switch))
          :imported (let ((imported (gethash "imported" manifest)))
                      (and (hash-table-p imported)
                           (list :path (gethash "path" imported) :size (gethash "size" imported)
                                 :harness (and (stringp (gethash "harness" imported)) (intern (gethash "harness" imported))))))
          :harness-session (gethash "harnessSession" manifest)
          :cancelled (file-exists-p (expand-file-name "cancelled" dir))
          ;; Should attaching fail, the journal is read from its start
          ;; (from where its kept state ends, once that is back).
          :journal-start 0
          :cwd (gethash "cwd" manifest) :title (gethash "title" manifest)
          ;; Earlier records named a session "<dir> <id>": generated.
          :title-auto (let ((auto (gethash "titleAuto" manifest :absent)))
                        (if (eq auto :absent)
                            (string-suffix-p (romacs-agent--short (gethash "id" manifest))
                                             (or (gethash "title" manifest) ""))
                          (eq auto t)))
          :dir dir :unit (gethash "unit" manifest)
          :seen-seq (let ((seen (gethash "seenSeq" manifest))) (and (integerp seen) seen))
          :settled-seq (let ((settled (gethash "settledSeq" manifest))) (and (integerp settled) settled))
          :host-socket (romacs-agent--host-socket (gethash "id" manifest)) :state 'detached)))
    (romacs-agent--set-segments session (romacs-agent--segments-of (gethash "segments" manifest)))
    session))

(defun romacs-agent--load-ring (session manifest)
  "Fast-load SESSION when a live ring supervisor listens."
  (when (and (romacs-agent--supervisor-listens-p session)
             (romacs-agent--ring-host-p session))
    (when-let* ((status (romacs-agent--read-status session)))
      (romacs-agent--apply-status session status t))
    (romacs-agent--load-rest session manifest)
    t))

(defun romacs-agent--load (dir)
  "Load the session recorded in DIR, attaching when its supervisor runs."
  (let ((manifest (romacs-agent--read-json (expand-file-name "manifest.json" dir))))
    (when (and manifest (not (gethash (gethash "id" manifest) romacs-agent--sessions)))
      (let ((session (romacs-agent--of-manifest dir manifest)))
        (setf (romacs-agent-plan-offer session)
              (and-let* ((row (romacs-agent-index-session (romacs-agent-id session))))
                (romacs-agent-plan-offer row)))
        (puthash (romacs-agent-id session) session romacs-agent--sessions)
        (romacs-agent--index session)
        (condition-case err
            (unless (romacs-agent--load-ring session manifest)
              (romacs-agent--load-rest session manifest))
          ((error quit)
           (romacs-agent--unpublish session)
           (signal (car err) (cdr err))))
        session))))

(defun romacs-agent--unpublish (session)
  "Forget SESSION, whose load failed: out of the registry and its indexes."
  (let ((id (romacs-agent-id session)) (options (romacs-agent-options session)))
    (when (eq (gethash id romacs-agent--sessions) session) (remhash id romacs-agent--sessions))
    (when-let* ((parent (plist-get options :parent)))
      (puthash parent (delq session (gethash parent romacs-agent--children)) romacs-agent--children))
    (when-let* ((request (plist-get options :request))
                (key (cons (plist-get options :parent) request))
                ((equal (gethash key romacs-agent--requests) id)))
      (remhash key romacs-agent--requests))))

(defvar romacs-agent-tools--held)

(defun romacs-agent--holds-p (session)
  "Whether SESSION holds anything only memory has: a connection, a chat,
work queued or dispatched, an approval asked, a renewal, a start or a
switch under way, state not yet kept, or an attach or relaunch going."
  (or (process-live-p (romacs-agent-connection session))
      (buffer-live-p (romacs-agent-buffer session))
      (memq (romacs-agent-state session) '(starting running))
      (romacs-agent-queue session) (romacs-agent-dispatch session)
      (> (hash-table-count (romacs-agent-approvals session)) 0)
      (romacs-agent-renewing session) (romacs-agent-startup-pending session)
      (eq (plist-get (romacs-agent-pending-selection session) :state) 'armed)
      (gethash session romacs-agent--reattaching) (gethash session romacs-agent--attempts)
      (gethash session romacs-agent--relaunching)
      (and (boundp 'romacs-agent-tools--held) (gethash session romacs-agent-tools--held))
      (romacs-agent--replay-copy-p session)))

(defun romacs-agent-unload-idle ()
  "Unload every loaded session a start would leave unloaded
\(`romacs-agent--to-load') that holds nothing only memory has
\(`romacs-agent--holds-p'): it is known by its row again, and loads
when next asked for.  Return how many were unloaded."
  (interactive)
  (let* ((idle (seq-remove #'romacs-agent--holds-p (hash-table-values romacs-agent--sessions)))
         (load (make-hash-table :test #'equal)))
    (dolist (dir (romacs-agent--to-load (mapcar #'romacs-agent-dir idle)))
      (puthash dir t load))
    (let ((gone (seq-remove (lambda (session) (gethash (romacs-agent-dir session) load)) idle)))
      (dolist (session gone)
        (romacs-agent--unpublish session)
        (remhash (romacs-agent-id session) romacs-agent--summaries))
      (when (called-interactively-p 'interactive)
        (message "Unloaded %d idle sessions, %d loaded" (length gone) (hash-table-count romacs-agent--sessions)))
      (length gone))))

(defun romacs-agent--unsupervised (session)
  "SESSION has no supervisor to attach to: unless its records' state
stands, it gives way to `romacs-agent--unsupervised-state''s, and its
views are told.  What is kept stays its records' state
\(`romacs-agent--keep-soon')."
  (when-let* ((state (romacs-agent--unsupervised-state session)))
    (setf (romacs-agent-state session) state)
    (romacs-agent--changed session)))

(defun romacs-agent--load-journal-tail (session manifest)
  "Restore ended SESSION from `journal.jsonl' via the Rust journal pager.
Reads the whole file when <= 256 KiB and only the last turn when larger.
Signals on an unreadable journal; returns non-nil when handled."
  (when-let* ((dir (romacs-agent-dir session))
              (journal (expand-file-name "journal.jsonl" dir))
              ((file-exists-p journal)))
    (let* ((attrs (file-attributes journal))
           (large (and attrs (integerp (file-attribute-size attrs)) (> (file-attribute-size attrs) 262144)))
           (handle (romacs--harness-log-open (list journal) 'journal))
           (romacs-agent-event-functions nil))
      (when handle
        (unwind-protect
            (let ((page (if large
                            (romacs--harness-log-fill handle 'up 2 262144 1048576)
                          (romacs--harness-log-fill handle 'up 100000 524288 1048576))))
              ;; Its turns before this page, or in SQLite, are counted when asked.
              (when (or large (romacs-agent-events-p session))
                (puthash session t romacs-agent--turns-partial))
              (when (and large (hash-table-p manifest) (stringp (gethash "harness" manifest)))
                (setf (romacs-agent-harness session) (intern (gethash "harness" manifest))))
              (dolist (item (plist-get page :items))
                (when (eq (car-safe item) 'line)
                  (when-let* ((rec (ignore-errors
                                     (json-parse-string (nth 3 item) :object-type 'hash-table
                                                        :null-object :null :false-object :false)))
                              ((hash-table-p rec)))
                    (romacs-agent--record session rec)))))
          (romacs--harness-log-close handle))))
    t))

(defconst romacs-agent--events-tail-seqs 500
  "Records past which an ended SQLite-backed session loads from its last
prompt on (`romacs-agent--load-events-tail'), not from its first.")

(defun romacs-agent--load-events-tail (session manifest)
  "Restore ended SQLite-backed SESSION from its last prompt on, when that
is more than `romacs-agent--events-tail-seqs' records in: one indexed
query finds it.  Non-nil when handled."
  (when-let* (((romacs-agent-events-p session))
              (db (romacs-agent-events--db))
              (from (caar (sqlite-select
                           db (concat "select seq from events where session = ? and kind = 'in'"
                                      " and json_extract(record, '$.in.romacsRequest') is not null"
                                      " order by seq desc limit 1")
                           (list (romacs-agent-id session)))))
              ((> from romacs-agent--events-tail-seqs)))
    (puthash session t romacs-agent--turns-partial)
    (when (and (hash-table-p manifest) (stringp (gethash "harness" manifest)))
      (setf (romacs-agent-harness session) (intern (gethash "harness" manifest))))
    (let ((romacs-agent-event-functions nil))
      (romacs-agent-events-read session (lambda (rec) (romacs-agent--record session rec)) from))
    t))

(defun romacs-agent--load-rest (session manifest)
  "SESSION, made from MANIFEST and its kept state back: attached when its
supervisor runs, else its journal read on here."
  (if (romacs-agent--supervisor-listens-p session)
      (romacs-agent--attach session 0)
    ;; No supervisor: what the journal says is all there is, kept once
    ;; read.  Read or not, its state is not a supervisor's.
    (unwind-protect
        (progn
          (cond
           ((when-let* (((romacs-agent--ring-host-p session))
                        (status (romacs-agent--read-status session)))
              (let ((st (romacs-agent--apply-status session status)))
                (setf (romacs-agent-state session)
                      (if (or (eq st 'ended) (romacs-agent--host-pid-gone-p session))
                          'ended
                        (or st 'detached)))
                t)))
           ((romacs-agent--load-journal-tail session manifest))
           ((romacs-agent--load-events-tail session manifest))
           (t
            (let ((romacs-agent-event-functions nil))
              (romacs-agent--read-journal session (lambda (record) (romacs-agent--record session record))
                                          (romacs-agent-journal-start session))))))
      (romacs-agent--unsupervised session))
    ;; A cancelled or settled one's goes nowhere.
    ;; Nor one a journaled renewal, a switch to another harness say, replaces.
    (when (and (romacs-agent-pending-selection session) (not (romacs-agent-renewing session))
               (romacs-agent--goes-on-p session))
      (romacs-agent--settle session)))
  ;; Replayed already, unless attached (its replay ends `attached').
  (unless (romacs-agent-connection session) (romacs-agent--seen-caught-up session))
  (run-hook-with-args 'romacs-agent-loaded-functions session manifest))

(provide 'romacs-agent-kept)
;;; romacs-agent-kept.el ends here
