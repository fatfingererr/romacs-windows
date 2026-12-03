;;; romacs-agent-history.el --- The harnesses' own sessions, read and resumed -*- lexical-binding: t; -*-

;; SPDX-License-Identifier: GPL-3.0-or-later
;; Maintainer: Thanos Apollo <public@thanosapollo.org>

;;; Commentary:

;; Each harness driver supplies how to find, describe and read its own
;; transcripts.  This library lists them by provider instance, shows one
;; read-only, and resumes it as a Romacs session.
;;
;; Harness files are only ever read.  Listing is directory metadata; the
;; newest `romacs-agent-history-limit' transcripts of a directory are
;; described from a bounded head of each, cached by size and time, so a
;; redraw reads nothing new.  A view renders the end of a transcript: a
;; page of it (`romacs-agent-history-page') where its harness reads it a
;; page at a time, through `romacs--harness-log-open', pages above it read as
;; the view asks for them; at most `romacs-agent-history-view-bytes' of it
;; otherwise.

;;; Code:

(require 'cl-lib)
(require 'romacs-agent)
(require 'romacs-agent-transcript)
(require 'romacs-agent-ui)

(defcustom romacs-agent-history-limit 50
  "How many of a directory's newest transcripts the home page lists."
  :type 'integer :group 'romacs-agent)

(defcustom romacs-agent-history-per-project 3
  "How many history rows a project shows until `h' shows them all."
  :type 'integer :group 'romacs-agent)

(defcustom romacs-agent-history-view-bytes (* 2 1024 1024)
  "How much of a transcript's end its view renders, in bytes, where its
harness reads it whole: the most of it a handoff reads."
  :type 'integer :group 'romacs-agent)

(defcustom romacs-agent-history-page '(40 262144 4194304)
  "How much of a transcript a view draws at a time, where its harness reads
it a page at a time: about LINES of its lines and BYTES of their text, no
more than SCAN bytes of it read (`romacs--harness-log-fill')."
  :type '(list (natnum :tag "Lines") (natnum :tag "Bytes") (natnum :tag "Bytes read"))
  :group 'romacs-agent)

(declare-function romacs--harness-log-open "crates/romacs-vm/src/prims/agent_log.rs" (logs))
(declare-function romacs--harness-log-fill "crates/romacs-vm/src/prims/agent_log.rs" (handle direction lines bytes scan))
(declare-function romacs--harness-log-close "crates/romacs-vm/src/prims/agent_log.rs" (handle))

(defconst romacs-agent-history--heads '(131072 524288 1048576)
  "The heads read, in turn, until one names its transcript: Codex writes
its instructions before the first prompt.")

(defvar romacs-agent-history--descriptions (make-hash-table :test #'equal)
  "A transcript's path to (SIZE MTIME . DESCRIPTION), DESCRIPTION nil for
one with nothing to resume.")

(defvar romacs-agent-history--listing nil
  "The transcripts the last listing described, newest first per directory.")

;;; Listing

(defun romacs-agent-history--get (harness key)
  "How HARNESS's history is read: its driver's :history KEY."
  (plist-get (plist-get (romacs-agent--driver-of harness) :history) key))

(defun romacs-agent-history--places ()
  "The directories holding history, once per harness: (DIR HARNESS PROVIDER
CONFIG-DIR), every instance's own and its harness's default (under the
first instance of that harness, run with the default directory)."
  (let ((places nil))
    (dolist (provider (romacs-agent-instances))
      (let* ((harness (plist-get provider :harness))
             (default (romacs-agent--home harness nil))
             (config-dir (romacs-agent--config-dir provider)))
        (when (and (plist-get provider :enabled) (plist-get (romacs-agent--driver-of harness) :history))
          (push (list (or config-dir default) harness (plist-get provider :name) config-dir) places)
          (push (list default harness (plist-get provider :name) nil) places))))
    (let ((seen (make-hash-table :test #'equal)))
      (cl-loop for place in (nreverse places)
               for key = (list (car place) (cadr place))
               unless (gethash key seen)
               collect (progn (puthash key t seen) place)))))

(defun romacs-agent-history--describe (path size mtime harness)
  "PATH's description, read from its head once per SIZE and MTIME: from
a longer head while it names no title."
  (let ((cached (gethash path romacs-agent-history--descriptions)))
    (if (and cached (eql (car cached) size) (equal (cadr cached) mtime))
        (cddr cached)
      (let ((description nil) (heads romacs-agent-history--heads))
        (while heads
          (setq description (funcall (romacs-agent-history--get harness :describe)
                                     (romacs-agent-transcript-read path 0 (min size (car heads))
                                                                 (romacs-agent-history--get harness :keep))
                                     path))
          (setq heads (and (not (plist-get description :title)) (> size (car heads)) (cdr heads))))
        (puthash path (cons size (cons mtime description)) romacs-agent-history--descriptions)
        description))))

(declare-function romacs-agent-t3-thread-titles "romacs-agent-t3" (store))
(declare-function romacs-agent-t3-title-key "romacs-agent-t3" (instance native))

(defun romacs-agent-history--scan ()
  "The harnesses' transcripts: the newest of each directory, described
\(from their heads, once per size and time).  A transcript of an
instance T3 Code configures takes the title T3 gave its thread, when T3
ran it: its first prompt is then T3's preamble."
  (cl-loop with from-t3 = (let ((table (make-hash-table :test #'equal)))
                          ;; Each T3 instance's id and thread store, by name.
                          (dolist (i (romacs-agent-instances) table)
                            (when (plist-get i :t3-store)
                              (puthash (plist-get i :name) (cons (plist-get i :t3-id) (plist-get i :t3-store)) table))))
         with stores = (make-hash-table :test #'equal)
         for (dir harness provider config-dir) in (romacs-agent-history--places)
         for t3 = (gethash provider from-t3)
         ;; One read of each store a refresh, failed or not.
         for titles = (and t3 (let ((kept (gethash (cdr t3) stores 'unread)))
                                (if (not (eq kept 'unread)) kept
                                  (require 'romacs-agent-t3)
                                  (puthash (cdr t3) (romacs-agent-t3-thread-titles (cdr t3)) stores))))
         append
         (let ((files (sort (funcall (romacs-agent-history--get harness :files) dir romacs-agent-history-limit)
                            (lambda (a b) (> (nth 2 a) (nth 2 b))))))
           (cl-loop for (path size mtime) in (seq-take files romacs-agent-history-limit)
                    for description = (romacs-agent-history--describe path size mtime harness)
                    when (plist-get description :title)
                    collect (append (let ((title (and titles
                                                      (gethash (romacs-agent-t3-title-key (car t3) (plist-get description :id))
                                                               titles))))
                                      ;; T3's title as T3 shows it, cut to fit.
                                      (and title (not (string-empty-p (string-trim title)))
                                           (list :title (truncate-string-to-width (string-trim title) 60 nil nil t))))
                                    (list :path path :size size :mtime mtime
                                          :provider provider :config-dir config-dir)
                                    description)))))

;;; The listing, as rows

;; The scan reads a head of every new or changed transcript: seconds for
;; a few hundred.  So the listing is rows of the agents' sessions.sqlite,
;; `transcripts', written by a batch process of this build
;; (`romacs-agent-history-index-soon'); a listing reads the rows, and
;; starts the next scan aside.

(defconst romacs-agent-history--schema
  '("create table if not exists transcripts (path text primary key, harness text, provider text,
       config_dir text, id text, cwd text, title text, size integer, mtime real) without rowid")
  "The transcripts' table, made with the database.")

(defvar romacs-agent-history--made nil "The database the transcripts' table was made in.")

(defun romacs-agent-history--db ()
  "The database, its transcripts' table made; nil without SQLite."
  (when-let* ((db (and (fboundp 'romacs-agent-store--open) (romacs-agent-store--open))))
    (unless (or (eq romacs-agent-history--made db) (romacs-agent-store-readonly-p))
      (dolist (statement romacs-agent-history--schema) (sqlite-execute db statement))
      (setq romacs-agent-history--made db))
    db))

(add-hook 'romacs-agent-store-made-functions #'romacs-agent-history--db)

(defun romacs-agent-history-index ()
  "Scan the transcripts (`romacs-agent-history--scan') and make the rows
theirs: one a transcript listed, the others' removed, in one
transaction.  How many rows it holds."
  (let ((items (romacs-agent-history--scan)) (db (romacs-agent-history--db)))
    (when db
      (sqlite-execute db "begin immediate")
      (condition-case err
          (progn
            (sqlite-execute db "delete from transcripts")
            (dolist (item items)
              (sqlite-execute db "insert or replace into transcripts values (?, ?, ?, ?, ?, ?, ?, ?, ?)"
                              (list (plist-get item :path) (symbol-name (plist-get item :harness))
                                    (plist-get item :provider) (plist-get item :config-dir) (plist-get item :id)
                                    (plist-get item :cwd) (plist-get item :title)
                                    (plist-get item :size) (plist-get item :mtime))))
            (sqlite-execute db "commit"))
        (error (ignore-errors (sqlite-execute db "rollback")) (signal (car err) (cdr err))))
      (length items))))

(defvar romacs-agent-store-patience)
(defvar romacs-agent-store-patient)

(defun romacs-agent-history-index-batch ()
  "`romacs-agent-history-index' in a batch process, its count printed.
Off the editor, it waits long for the store's lock, and is done again
until the lock lets it: a listing left unwritten lists nothing."
  (require 'romacs-agent-store)
  (let ((romacs-agent-store-patience romacs-agent-store-patient) (count nil))
    (while (not count)
      (condition-case nil (setq count (or (romacs-agent-history-index) 0))
        (sqlite-locked-error nil)))
    (princ (format "romacs-agent-history: %d transcripts\n" count))))

(defvar romacs-agent-history--indexing nil "The batch process scanning the transcripts, while it runs.")

(defun romacs-agent-history-indexing-p ()
  "Whether a batch process is writing the transcripts' rows anew."
  (process-live-p romacs-agent-history--indexing))

(defvar romacs-agent-history-indexed-hook nil
  "Run once a batch process has written the transcripts' rows anew.")

(defun romacs-agent-history--settings ()
  "The form giving a batch process this editor's settings the scan reads:
its providers, T3's settings file and the listing's size."
  (format "(setq romacs-agent-providers '%S romacs-agent-history-limit %S%s)"
          (romacs-agent--providers) romacs-agent-history-limit
          ;; T3's, when set here: unset, the process keeps its own default.
          (if (boundp 'romacs-agent-t3-settings) (format " romacs-agent-t3-settings %S" romacs-agent-t3-settings) "")))

(defun romacs-agent-history-index-soon ()
  "Write the transcripts' rows anew in a batch process of this build, off
the editor, when none runs; `romacs-agent-history-indexed-hook' runs once
it ends."
  (when (and (not noninteractive) (not (process-live-p romacs-agent-history--indexing)) (romacs-agent-history--db))
    (setq romacs-agent-history--indexing
          (make-process
           :name "romacs-agent-history-index" :noquery t :connection-type 'pipe
           :buffer (generate-new-buffer " *romacs-agent-history-index*" t)
           :command (list (expand-file-name invocation-name invocation-directory) "--batch"
                          "-l" "romacs-agent-history"
                          "--eval" (romacs-agent--driver-batch-form)
                          "--eval" (romacs-agent-history--settings)
                          "-f" "romacs-agent-history-index-batch")
           :sentinel (lambda (process _event)
                       (unless (process-live-p process)
                         (let ((buffer (process-buffer process)))
                           ;; Failed: said, its last line; the rows as they were.
                           (unless (eql (process-exit-status process) 0)
                             (message "romacs-agent-history: listing the transcripts failed: %s"
                                      (if (buffer-live-p buffer)
                                          (with-current-buffer buffer
                                            (car (last (split-string (buffer-string) "\n" t))))
                                        (process-exit-status process))))
                           (when (buffer-live-p buffer) (kill-buffer buffer)))
                         (romacs-agent-history--from-rows)
                         (romacs-agent--run-hook 'romacs-agent-history-indexed-hook)))))))

(defun romacs-agent-history--from-rows ()
  "The listing, from the transcripts' rows: nil without them."
  (when-let* ((db (romacs-agent-history--db)))
    (setq romacs-agent-history--listing
          (mapcar (lambda (row)
                    (pcase-let ((`(,path ,harness ,provider ,config-dir ,id ,cwd ,title ,size ,mtime) row))
                      (list :title title :path path :size size :mtime mtime :provider provider
                            :config-dir config-dir :harness (intern harness) :id id :cwd cwd)))
                  (sqlite-select db (concat "select path, harness, provider, config_dir, id, cwd, title, size, mtime"
                                            " from transcripts where title is not null order by mtime desc"))))))

(defun romacs-agent-history-list (&optional wait)
  "List the harnesses' transcripts: from their rows, the next scan of
them started aside (`romacs-agent-history-index-soon'), which lists them
anew as it ends.  Without the rows' database, or in a batch process,
scanned here (`romacs-agent-history--scan').  WAIT, for a program that
reads the listing at once: list what is on disk now, waiting for a scan
started after this call, up to WAIT seconds (t: 30)."
  (if (and (not noninteractive) (romacs-agent-history--db))
      ;; One running already may have started before what is to be listed
      ;; was written: waited for, then one more.
      (let ((earlier (romacs-agent-history-indexing-p))
            (end (+ (float-time) (if (numberp wait) wait 30))))
        (romacs-agent-history--from-rows)
        (romacs-agent-history-index-soon)
        (when wait
          (dotimes (_ (if earlier 2 1))
            (romacs-agent-history-index-soon)
            (while (and (romacs-agent-history-indexing-p) (< (float-time) end))
              (accept-process-output romacs-agent-history--indexing 0.05)))
          ;; Ended, its sentinel may not have run yet: what it wrote is read
          ;; here, not left to it.
          (romacs-agent-history--from-rows)))
    (setq romacs-agent-history--listing (romacs-agent-history--scan))))

(defun romacs-agent-history-find (harness config-dir id)
  "HARNESS's conversation ID kept in CONFIG-DIR (nil: its default), as
an item of the listing (`romacs-agent-history-list'), the description
nil when its head names no prompt; nil when no transcript has it."
  (let ((path (and (funcall (or (plist-get (romacs-agent--driver-of harness) :native-id-p) #'stringp) id)
                   (funcall (romacs-agent-history--get harness :find) (romacs-agent--home harness config-dir) id))))
    (when path
      (let* ((attributes (file-attributes path))
             (size (file-attribute-size attributes))
             (mtime (float-time (file-attribute-modification-time attributes))))
        (append (list :path path :size size :mtime mtime :harness harness :id id :config-dir config-dir)
                (romacs-agent-history--describe path size mtime harness))))))

(defun romacs-agent-history-items ()
  "The listed transcripts no Romacs session continues, loaded or a row,
newest first."
  (let ((known (make-hash-table :test #'equal)))
    ;; A conversation by its identity: two configuration directories can
    ;; hold the same id.
    (maphash (lambda (_id session)
               (puthash (romacs-agent--native-key (romacs-agent-harness session) (romacs-agent-config-dir session)
                                                  (romacs-agent--native-id session))
                        t known)
               (when-let* ((imported (romacs-agent-imported session))) (puthash (plist-get imported :path) t known)))
             romacs-agent--sessions)
    ;; And a session kept as its row alone (quiet, or ended), by the
    ;; transcript its row names.
    (when-let* ((db (romacs-agent-history--db)))
      (dolist (row (ignore-errors (sqlite-select db "select transcript from sessions where transcript is not null")))
        (puthash (car row) t known)))
    (sort (cl-remove-if (lambda (item)
                          (or (gethash (romacs-agent--native-key (plist-get item :harness) (plist-get item :config-dir)
                                                                 (plist-get item :id))
                                       known)
                              (gethash (plist-get item :path) known)))
                        romacs-agent-history--listing)
          (lambda (a b) (> (plist-get a :mtime) (plist-get b :mtime))))))

;;; The view

(defconst romacs-agent-history--facts
  '((:model . romacs-agent-model) (:permission-mode . romacs-agent-permission-mode)
    (:context-used . romacs-agent-context-used) (:context-window . romacs-agent-context-window))
  "The header's facts a transcript tells, and the session's fields for them.")

(defun romacs-agent-history--keep-facts (session facts)
  "Give SESSION the transcript's last FACTS where it has none of its own:
an imported session's own turns know better."
  (pcase-dolist (`(,key . ,field) romacs-agent-history--facts)
    (when (and (plist-get facts key) (null (funcall field session)))
      (pcase key
        (:model (setf (romacs-agent-model session) (plist-get facts key)))
        (:permission-mode (setf (romacs-agent-permission-mode session) (plist-get facts key)))
        (:context-used (setf (romacs-agent-context-used session) (plist-get facts key)))
        (:context-window (setf (romacs-agent-context-window session) (plist-get facts key))))))
  (romacs-agent--changed session))

(defun romacs-agent-history-first-request (harness imported)
  "The first request of the transcript IMPORTED names, read from its head
by HARNESS's history, or nil."
  (let ((path (plist-get imported :path)))
    (when (file-readable-p path)
      (let ((end (min (or (plist-get imported :size) (file-attribute-size (file-attributes path)) 0) (* 512 1024))))
        (cl-find 'input (funcall (romacs-agent-history--get harness :events)
                                 (romacs-agent-transcript-read path 0 end (romacs-agent-history--get harness :keep)))
                 :key (lambda (event) (plist-get event :type)))))))

(defun romacs-agent-history--called (events)
  "EVENTS but a result whose call is not among them: it shows nothing."
  (let ((started (make-hash-table :test #'equal)))
    (seq-filter (lambda (event)
                  (or (not (eq (plist-get event :type) 'tool))
                      (if (eq (plist-get event :state) 'started) (puthash (plist-get event :id) t started)
                        (gethash (plist-get event :id) started))))
                events)))

(defun romacs-agent-history-paged-p (harness)
  "Whether HARNESS's history reads its transcripts a page at a time."
  (and (romacs-agent-history--get harness :page-events) t))

(declare-function romacs-agent-events-p "romacs-agent-events" (session))
(declare-function romacs-agent-events-first-in "romacs-agent-events" (session))
(declare-function romacs-agent-events-page-ins "romacs-agent-events" (session before limit))
(declare-function romacs-agent-events-page-answers "romacs-agent-events" (session from end))
(declare-function romacs-agent--claude-incoming "romacs-agent-claude" (text))
(declare-function romacs-agent--record-answer "romacs-agent-record" (note))

(defun romacs-agent-history--normalize-prompt (text)
  "Normalize user prompt or incoming arrival TEXT for matching, or nil."
  (when (and (stringp text) (not (string-empty-p (string-trim text))))
    (let* ((incoming (and (fboundp 'romacs-agent--claude-incoming)
                          (romacs-agent--claude-incoming text)))
           (shown (if incoming (plist-get (car incoming) :text) text)))
      (and (stringp shown) (string-trim shown)))))

(defun romacs-agent-history--in-prompt (in)
  "Normalized user prompt text from journal `in' hash table IN, or nil."
  (when (hash-table-p in)
    (let ((raw (cond
                ((stringp (gethash "prompt" in)) (gethash "prompt" in))
                ((equal (gethash "type" in) "user")
                 (when-let* ((msg (gethash "message" in))
                             ((hash-table-p msg)))
                   (let ((content (gethash "content" msg)))
                     (cond ((stringp content) content)
                           ((vectorp content) (romacs-agent--text-of content)))))))))
      (romacs-agent-history--normalize-prompt raw))))

(defun romacs-agent-history--journal-first-prompt (session)
  "Normalized first user prompt in SESSION's journal, or nil.
Uses one indexed SQLite query when imported, or a bounded 512 KiB head
read of `journal.jsonl' otherwise."
  (if (and (fboundp 'romacs-agent-events-p) (romacs-agent-events-p session))
      (when-let* ((record (romacs-agent-events-first-in session)))
        (romacs-agent-history--in-prompt (gethash "in" record)))
    (let ((file (and (romacs-agent-dir session)
                     (expand-file-name "journal.jsonl" (romacs-agent-dir session)))))
      (when (and file (file-readable-p file))
        (let ((end (min (or (file-attribute-size (file-attributes file)) 0) (* 512 1024))))
          (when (> end 0)
            (with-temp-buffer
              (set-buffer-multibyte nil)
              (insert-file-contents-literally file nil 0 end)
              (goto-char (point-min))
              (let ((found nil))
                (while (and (not found) (not (eobp)))
                  (let ((eol (line-end-position)))
                    (when (save-excursion (search-forward "\"in\"" eol t))
                      (when-let* ((record (ignore-errors
                                            (json-parse-string
                                             (decode-coding-region (point) eol 'utf-8 t)
                                             :object-type 'hash-table :null-object :null :false-object :false)))
                                  ((hash-table-p record)))
                        (setq found (romacs-agent-history--in-prompt (gethash "in" record)))))
                    (forward-line 1)))
                found))))))))

(defun romacs-agent-history--log-first-prompt (harness path)
  "Normalized first user prompt in HARNESS log PATH (bounded head read), or nil."
  (when (file-readable-p path)
    (let* ((end (min (or (file-attribute-size (file-attributes path)) 0) (* 512 1024)))
           (events (funcall (romacs-agent-history--get harness :events)
                            (romacs-agent-transcript-read path 0 end (romacs-agent-history--get harness :keep))))
           (first (cl-find-if (lambda (e) (memq (plist-get e :type) '(input arrival))) events)))
      (romacs-agent-history--normalize-prompt (plist-get first :text)))))

(defun romacs-agent-history--verify-legacy-segments (session harness path segments)
  "Verify derived SEGMENTS for legacy SESSION by comparing first prompts.
On match, persist SEGMENTS into `manifest.json' so later opens skip the
check and return non-nil; on mismatch or unreadable data, return nil."
  (let ((journal-first (romacs-agent-history--journal-first-prompt session))
        (log-first (romacs-agent-history--log-first-prompt harness path)))
    (when (and journal-first log-first (equal journal-first log-first))
      (romacs-agent--set-segments session segments)
      (ignore-errors
        (romacs-agent--manifest-put session "segments" (romacs-agent--segments-object segments)))
      t)))

(defun romacs-agent-history-segment-logs (session)
  "Resolved harness log paths for SESSION's segments, oldest first:
\(HARNESS . PATHS) when every segment belongs to one paged harness, every
file is readable on disk, and at least one file holds bytes; nil otherwise.
For a legacy manifest without explicit `segments', verifies the derived
log against the journal's first user prompt once and persists `segments'."
  (let ((explicit (romacs-agent-segments session)))
    (when-let* ((segments (or explicit (romacs-agent--session-segments session)))
                (harness (plist-get (car segments) :harness))
                ((romacs-agent-history-paged-p harness))
                ((cl-every (lambda (seg) (eq (plist-get seg :harness) harness)) segments))
                (finder (romacs-agent-history--get harness :find)))
      (let ((paths nil) (ok t) (bytes 0))
        (dolist (seg segments)
          (let* ((dir (romacs-agent--home harness (plist-get seg :config-dir)))
                 (path (and dir (funcall finder dir (plist-get seg :id))))
                 (size (and path (file-readable-p path) (file-attribute-size (file-attributes path)))))
            (if size
                (progn (push path paths) (setq bytes (+ bytes size)))
              (setq ok nil))))
        (setq paths (nreverse paths))
        (when (and ok (> bytes 0) paths
                   (or explicit
                       (romacs-agent-history--verify-legacy-segments session harness (car paths) segments)))
          (cons harness paths))))))

(defconst romacs-agent-history--journal-window (* 512 1024)
  "Maximum bytes read per page from an unmigrated `journal.jsonl' for turn lookup.")

(defun romacs-agent-history--parse-json-line (start end)
  "Parse UTF-8 JSON object between unibyte positions START and END, or nil."
  (let ((rec (ignore-errors
               (json-parse-string
                (decode-coding-region start end 'utf-8 t)
                :object-type 'hash-table :null-object :null :false-object :false))))
    (and (hash-table-p rec) rec)))

(defun romacs-agent-history--file-page-records (file before)
  "Read user `in' records and `answer' notes from FILE before byte BEFORE.
Reads at most `romacs-agent-history--journal-window' bytes and returns
`(INS . ANSWERS)': INS entries are `(SEQ BYTE-POS . RECORD)' and ANSWERS
entries are `(SEQ . NOTE)', both oldest first."
  (when (and file (file-readable-p file))
    (let* ((size (or (file-attribute-size (file-attributes file)) 0))
           (end (if (integerp before) (min before size) size))
           (beg (max 0 (- end romacs-agent-history--journal-window))))
      (when (> end beg)
        (with-temp-buffer
          (set-buffer-multibyte nil)
          (insert-file-contents-literally file nil beg end)
          (goto-char (point-min))
          (when (> beg 0) (forward-line 1))
          (let ((ins nil) (answers nil))
            (while (not (eobp))
              (let* ((bol (point)) (eol (line-end-position))
                     (has-in (save-excursion (search-forward "\"in\"" eol t)))
                     (has-ans (and (not has-in) (save-excursion (search-forward "\"answer\"" eol t)))))
                (when (or has-in has-ans)
                  (when-let* ((rec (romacs-agent-history--parse-json-line bol eol))
                              (seq (gethash "seq" rec))
                              ((integerp seq)))
                    (cond
                     ((and has-in (romacs-agent-history--in-prompt (gethash "in" rec)))
                      (push (cons seq (cons (+ beg (- bol (point-min))) rec)) ins))
                     ((and has-ans (hash-table-p (gethash "note" rec))
                           (equal (gethash "type" (gethash "note" rec)) "answer"))
                      (push (cons seq (gethash "note" rec)) answers))))))
              (forward-line 1))
            (cons (nreverse ins) (nreverse answers))))))))

(defun romacs-agent-history--match-turns (events ins)
  "Match turn-start events in EVENTS backwards against journal INS.
Each INS entry is `(SEQ POS . RECORD)'.  Returns an alist mapping each
matched event (by `eq') to `(SEQ POS REQUEST)'."
  (let* ((turns (cl-remove-if-not (lambda (e) (memq (plist-get e :type) '(input arrival))) events))
         (rev-ins (nreverse (mapcar (lambda (entry)
                                      (let* ((rec (cddr entry)) (in (gethash "in" rec)))
                                        (list (car entry) (cadr entry)
                                              (romacs-agent-history--in-prompt in)
                                              (romacs-agent--value (gethash "romacsRequest" in)))))
                                    ins)))
         (matches nil))
    (dolist (event (nreverse turns))
      (when-let* ((want (romacs-agent-history--normalize-prompt (plist-get event :text))))
        (let ((scan rev-ins) (found nil))
          (while (and scan (not found))
            (if (equal (nth 2 (car scan)) want)
                (setq found (car scan) rev-ins (cdr scan))
              (setq scan (cdr scan))))
          (when found
            (push (cons event (list (nth 0 found) (nth 1 found) (nth 3 found))) matches)))))
    matches))

(defun romacs-agent-history--turn-answers (seq next-seq answers)
  "Decoded `attributed' events from ANSWERS with seq in [SEQ, NEXT-SEQ)."
  (delq nil
        (mapcar (lambda (entry)
                  (when (and (>= (car entry) seq) (< (car entry) next-seq))
                    (romacs-agent--record-answer (cdr entry))))
                answers)))

(defun romacs-agent-history--inject-answers (events matches answers upper)
  "Attach `:request' and insert decoded ANSWERS into EVENTS using MATCHES.
UPPER is the exclusive seq bound after the last matched turn on the page."
  (let* ((ordered (delq nil (mapcar (lambda (e) (assq e matches)) events)))
         (spans (let ((out nil) (rest ordered))
                  (while rest
                    (let* ((cur (car rest))
                           (next (cadr rest))
                           (hi (if next (nth 1 next) upper)))
                      (push (cons (car cur) (romacs-agent-history--turn-answers (nth 1 cur) hi answers)) out))
                    (setq rest (cdr rest)))
                  out))
         (result nil) (pending nil))
    (dolist (event events)
      (cond
       ((memq (plist-get event :type) '(input arrival))
        (when pending
          (dolist (ans pending) (push ans result))
          (setq pending nil))
        (let* ((match (assq event matches))
               (req (and match (nth 3 match))))
          (push (if req (append event (list :request req)) event) result)
          (setq pending (cdr (assq event spans)))))
       ((eq (plist-get event :type) 'done)
        (when pending
          (dolist (ans pending) (push ans result))
          (setq pending nil))
        (push event result))
       (t (push event result))))
    (when pending
      (dolist (ans pending) (push ans result)))
    (nreverse result)))

(defun romacs-agent-history-enrich-page (session events cursor)
  "Enrich harness-log page EVENTS for SESSION before journal CURSOR.
Attaches Romacs `:request' ids to turn prompts and inserts journal
`answer' attribution notes via indexed page-sized queries (never a full
scan).  Returns `(ENRICHED-EVENTS . NEXT-CURSOR)'."
  (let ((turns (cl-count-if (lambda (e) (memq (plist-get e :type) '(input arrival))) events)))
    (if (zerop turns)
        (cons events cursor)
      (if (and (fboundp 'romacs-agent-events-p) (romacs-agent-events-p session))
          (let* ((before (if (integerp cursor) cursor most-positive-fixnum))
                 (ins (mapcar (lambda (x) (cons (car x) (cons (car x) (cdr x))))
                              (romacs-agent-events-page-ins session before (max (* 2 turns) (+ turns 4)))))
                 (matches (romacs-agent-history--match-turns events ins)))
            (if (not matches)
                (cons events cursor)
              (let* ((min-seq (apply #'min (mapcar #'cadr matches)))
                     (answers (romacs-agent-events-page-answers session min-seq before)))
                (cons (romacs-agent-history--inject-answers events matches answers before) min-seq))))
        (let* ((file (and (romacs-agent-dir session)
                          (expand-file-name "journal.jsonl" (romacs-agent-dir session))))
               (read (romacs-agent-history--file-page-records file cursor))
               (matches (and (car read) (romacs-agent-history--match-turns events (car read)))))
          (if (not matches)
              (cons events cursor)
            (let* ((min-seq (apply #'min (mapcar #'cadr matches)))
                   (min-pos (apply #'min (mapcar #'caddr matches)))
                   (answers (cl-remove-if (lambda (a) (< (car a) min-seq)) (cdr read))))
              (cons (romacs-agent-history--inject-answers events matches answers most-positive-fixnum)
                    min-pos))))))))

(defun romacs-agent-history-page (harness handle &optional budget below)
  "The page above what is drawn of HANDLE's transcript, read by HARNESS's
history within BUDGET (`romacs-agent-history-page' by default), BELOW
when the transcript's lines below it are drawn: (EVENTS . MORE), MORE
whether some of it is unread still."
  (let* ((page (apply #'romacs--harness-log-fill handle 'up (or budget romacs-agent-history-page)))
         (more (plist-get page :hole)))
    (cons (funcall (romacs-agent-history--get harness :page-events) (plist-get page :items) more below)
          more)))

(defun romacs-agent-history-open-logs (harness logs &optional budget)
  "The last page of HARNESS's LOGS (each PATH or (PATH . END), oldest
first), read within BUDGET: (EVENTS . HANDLE), HANDLE naming the unread
rest for `romacs-agent-history-page' and `romacs--harness-log-close', nil
when read whole."
  (if-let* ((handle (romacs--harness-log-open logs)))
      (let ((keep nil))
        (unwind-protect
            (let ((page (romacs-agent-history-page harness handle budget)))
              (setq keep (and (cdr page) handle))
              (cons (car page) keep))
          (unless keep (romacs--harness-log-close handle))))
    (list nil)))

(defun romacs-agent-history-open-page (harness imported &optional budget)
  "The last page of the transcript IMPORTED names (:path, and :size, how
much of it was the harness's before Romacs went on with it), read by
HARNESS's history within BUDGET: (EVENTS . HANDLE), HANDLE naming the
rest of it, for `romacs-agent-history-page' and then
`romacs--harness-log-close', nil when it was read whole; nil when the file
is gone."
  (let ((path (plist-get imported :path)))
    (when (file-readable-p path)
      (romacs-agent-history-open-logs harness (list (cons path (plist-get imported :size))) budget))))

(defun romacs-agent-history--window (harness imported)
  "The transcript IMPORTED names read whole by HARNESS's history: its last
`romacs-agent-history-view-bytes', from a prompt on.  Return (EVENTS .
CUT), CUT whether earlier turns were left out; nil when the file is gone."
  (let* ((path (plist-get imported :path))
         (end (or (plist-get imported :size) (file-attribute-size (file-attributes path)) 0))
         (beg (max 0 (- end romacs-agent-history-view-bytes))))
    (when (file-readable-p path)
      (let ((events (funcall (romacs-agent-history--get harness :events)
                             (romacs-agent-transcript-read path beg end (romacs-agent-history--get harness :keep)))))
        ;; Cut: from the first prompt on.
        (when (> beg 0)
          (while (and events (not (memq (plist-get (car events) :type) '(input arrival)))) (pop events)))
        (cons (romacs-agent-history--called events) (> beg 0))))))

(defun romacs-agent-history-events (harness imported)
  "The events of the transcript IMPORTED names (:path, and :size, how much
of it was the harness's before Romacs went on with it), read by HARNESS's
history: its last `romacs-agent-history-view-bytes', from a prompt on
where HARNESS reads it whole, its page of that many bytes otherwise.
Return (EVENTS . CUT), CUT whether earlier turns were left out; nil when
the file is gone."
  (if (romacs-agent-history-paged-p harness)
      (when-let* ((read (romacs-agent-history-open-page
                         harness imported
                         (list most-positive-fixnum romacs-agent-history-view-bytes romacs-agent-history-view-bytes))))
        (unwind-protect (cons (car read) (and (cdr read) t))
          (when (cdr read) (romacs--harness-log-close (cdr read)))))
    (romacs-agent-history--window harness imported)))

(defun romacs-agent-history-draw (session imported)
  "Draw the transcript IMPORTED names (:path, and :size, how much of it
was the harness's before Romacs went on with it) into the current view,
for SESSION: its end, from a prompt on."
  (let ((facts nil))
    (dolist (event (romacs-agent-log-draw-imported session imported))
      (pcase-dolist (`(,key . ,_) romacs-agent-history--facts)
        (when (plist-get event key) (setq facts (plist-put facts key (plist-get event key))))))
    (romacs-agent-history--keep-facts session facts)))

(defvar-local romacs-agent-history--item nil "The transcript this view shows.")

(defvar-keymap romacs-agent-history-text-map
  :doc "Keys of a harness transcript's text: a chat's, but read-only."
  :parent romacs-agent-log-transcript-map
  "<remap> <self-insert-command>" #'undefined
  "?" #'describe-mode
  "g" #'undefined
  "u" #'undefined
  "D" #'undefined
  "q" #'quit-window
  "r" #'romacs-agent-history-resume-this)

(defvar-keymap romacs-agent-history-mode-map
  :doc "Keys of a harness transcript's view: its text's, wherever point is."
  :parent romacs-agent-history-text-map)

(define-derived-mode romacs-agent-history-mode special-mode "Agent history"
  "A harness's own transcript, read-only, drawn as a chat's transcript
\(romacs-agent-log.el) with no composer, so none of a chat's composing
commands applies: \\[romacs-agent-history-resume-this] goes on with it.
\\{romacs-agent-history-text-map}"
  :interactive nil
  (setq-local truncate-lines nil word-wrap t)
  (setq-local header-line-format "")
  ;; As a chat's: its bars never in what one copies.
  (add-function :filter-return (local 'filter-buffer-substring-function) #'romacs-agent-log--undecorated)
  (setq romacs-agent-log--text-map romacs-agent-history-text-map))

;;;###autoload
(defun romacs-agent-history-open (item &optional action)
  "Show the transcript ITEM (one of `romacs-agent-history-items') read-only,
as `romacs-agent-display' does with ACTION."
  (let ((buffer (cl-find-if (lambda (buffer) (equal (plist-get (buffer-local-value 'romacs-agent-history--item buffer) :path)
                                                    (plist-get item :path)))
                            (buffer-list))))
    (unless buffer
      (let ((ready nil))
        (setq buffer (generate-new-buffer (format "*history: %s*" (plist-get item :title))))
        (unwind-protect
            (progn
              (with-current-buffer buffer
                (romacs-agent-history-mode)
                (setq romacs-agent-history--item item
                      romacs-agent-log--session (romacs-agent--make
                                                 :id (plist-get item :id) :harness (plist-get item :harness)
                                                 :provider (plist-get item :provider) :config-dir (plist-get item :config-dir)
                                                 :cwd (plist-get item :cwd) :title (plist-get item :title) :state 'history
                                                 :tools (make-hash-table :test #'equal) :streamed (make-hash-table :test #'equal))
                      romacs-agent-ui--session romacs-agent-log--session
                      ;; No composer: the transcript is the whole buffer.
                      romacs-agent-log--end (point-max-marker))
                (set-marker-insertion-type romacs-agent-log--end t))
              ;; Shown first: its rules fit its window.
              (romacs-agent-display buffer action)
              (with-current-buffer buffer
                (romacs-agent-history-draw romacs-agent-log--session (list :path (plist-get item :path)))
                (romacs-agent-log--header-show))
              (setq ready t))
          (unless ready
            (when (buffer-live-p buffer) (kill-buffer buffer))))))
    (romacs-agent-display buffer action)
    ;; On its last entry, its end in view: nothing here is typed at.
    (goto-char (point-max))
    (romacs-agent-log-previous 1)
    (recenter -1)
    buffer))

(defun romacs-agent-history-resume (item &optional action)
  "Go on with the transcript ITEM as a Romacs session, through its
harness's own resume, and show its chat, as `pop-to-buffer' does with
ACTION: the session already going on with it, when there is one,
attached or resumed."
  (let* ((id (plist-get item :id))
         (known (romacs-agent--native-session (plist-get item :harness) (plist-get item :config-dir) id))
         (session (if known (romacs-agent--continue known)
                    (romacs-agent-import (plist-get item :harness) id (plist-get item :path)
                                         (plist-get item :cwd) (plist-get item :title)
                                         (plist-get item :provider) (plist-get item :config-dir)))))
    (romacs-agent-ui--batch)
    (romacs-agent-show session action)))

(defun romacs-agent-history-resume-this ()
  "Go on with this transcript as a Romacs session."
  (interactive nil romacs-agent-history-mode)
  (let ((item romacs-agent-history--item) (view (current-buffer)))
    (romacs-agent-history-resume item)
    (kill-buffer view)))

(provide 'romacs-agent-history)
;;; romacs-agent-history.el ends here
