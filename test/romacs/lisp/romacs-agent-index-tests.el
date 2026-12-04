;;; romacs-agent-index-tests.el --- Single-resolver session row readers (ring + SQLite) -*- lexical-binding: t; -*-
;; SPDX-License-Identifier: GPL-3.0-or-later
;; Maintainer: Thanos Apollo <public@thanosapollo.org>

;;; Commentary:
;; Verifies the single keyed resolver (`romacs-agent-index-one') and ID-only
;; window selection (`romacs-agent-index-window'):
;; - Validated ring sessions (`host.json' `ring: true', non-`notesOnly',
;;   matching `hostRun' and `harness') read from disk with 0 SQLite calls.
;; - Non-ring, legacy, notes-only, and switched sessions fall back to SQLite
;;   with exact parity, covering-index top-N plans, and one Lisp ancestor walk.
;; - Window filling continues past settled slices until LIMIT visible rows.

;;; Code:

(require 'ert)
(require 'cl-lib)
(require 'romacs-agent)
(require 'romacs-agent-store)
(require 'romacs-agent-index)
(require 'romacs-agent-summary)
(require 'romacs-agent-board)
(require 'romacs-agent-service)
(require 'romacs-agent-tools)
(require 'romacs-mcp)
(require 'romacs-test-socket)

(defmacro romacs-agent-index-tests--with-no-sqlite (&rest body)
  "Run BODY in an isolated state root where any SQLite call fails the test."
  (declare (indent 0))
  `(let* ((root (file-name-as-directory (make-temp-file "romacs-index-" t)))
          (romacs-agent--sessions (make-hash-table :test #'equal))
          (romacs-agent--children (make-hash-table :test #'equal))
          (romacs-agent--summaries (make-hash-table :test #'equal))
          (romacs-agent--requests (make-hash-table :test #'equal))
          (romacs-agent-ui--unloaded-waiting (make-hash-table :test #'equal))
          (romacs-agent-watch--watches (make-hash-table :test #'equal))
          (romacs-agent-history--listing nil)
          (romacs-agent-board-source romacs-agent-log-local)
          (romacs-agent-event-functions nil))
     (cl-letf (((symbol-function 'romacs-agent--state-root) (lambda () root))
               ((symbol-function 'romacs-agent--runtime-root)
                (lambda () (file-name-as-directory (expand-file-name "run" root))))
               ((symbol-function 'sqlite-open)
                (lambda (&rest _) (ert-fail "Unexpected sqlite-open on ring disk rows path")))
               ((symbol-function 'sqlite-select)
                (lambda (&rest _) (ert-fail "Unexpected sqlite-select on ring disk rows path"))))
       (unwind-protect (progn ,@body)
         (delete-directory root t)))))

(defmacro romacs-agent-index-tests--with-store (&rest body)
  "Run BODY in an isolated state root with SQLite enabled."
  (declare (indent 0))
  `(let* ((root (file-name-as-directory (make-temp-file "romacs-index-store-" t)))
          (run (romacs-test-socket-directory "idxst"))
          (romacs-agent--sessions (make-hash-table :test #'equal))
          (romacs-agent--children (make-hash-table :test #'equal))
          (romacs-agent--summaries (make-hash-table :test #'equal))
          (romacs-agent-ui--unloaded-waiting (make-hash-table :test #'equal))
          (romacs-agent-watch--watches (make-hash-table :test #'equal))
          (romacs-agent-history--listing nil)
          (romacs-agent-history--made nil)
          (romacs-agent-store--db nil)
          (romacs-agent-store--settlements (make-hash-table :test #'equal))
          (romacs-agent-writer-queued nil)
          (romacs-agent-events-store nil)
          (romacs-agent-board-source romacs-agent-log-local)
          (romacs-agent-board-window-limit 64))
     (unwind-protect
         (cl-letf (((symbol-function 'romacs-agent--state-root) (lambda () root))
                   ((symbol-function 'romacs-agent--runtime-root) (lambda () run)))
           ,@body)
       (when (cdr romacs-agent-store--db) (ignore-errors (sqlite-close (cdr romacs-agent-store--db))))
       (delete-directory root t)
       (delete-directory run t))))

(defun romacs-agent-index-tests--id (n)
  "Deterministic UUID for fixture index N."
  (format "%08x-1111-4111-8111-%012x" n n))

(cl-defun romacs-agent-index-tests--seed
    (root n harness state &key id (at 1700000000) stamp project title parent request
          status marker journal failed (seen 6) (done 6) settled (input 5) numbered (sqlite t))
  "Seed session N (or ID) in ROOT on disk and optionally in SQLite."
  (let* ((id (or id (romacs-agent-index-tests--id n)))
         (dir (expand-file-name id root))
         (cwd (concat "/work/" (or project "same")))
         (home (expand-file-name (symbol-name harness) root))
         (title (or title (format "Session %s" n)))
         (opts (make-hash-table :test #'equal))
         (path (expand-file-name "manifest.json" dir))
         (session (romacs-agent--make :id id :dir dir :title title :harness harness
                                      :provider (symbol-name harness)
                                      :config-dir home :cwd cwd :state state
                                      :options (append (and parent (list :parent parent))
                                                       (and request (list :request request)))
                                      :input-seq input :seen-seq seen :done-seq done
                                      :settled-seq settled :last-time (float at)
                                      :failed failed)))
    (make-directory dir t)
    (when parent (puthash "parent" parent opts))
    (when request (puthash "request" request opts))
    (romacs-agent--write-json
     path (romacs-mcp--object "id" id "harness" (symbol-name harness) "provider" (symbol-name harness)
                              "configDir" home "cwd" cwd "title" title "seenSeq" (or seen :null)
                              "settledSeq" (or settled :null) "argv" [] "options" opts))
    (set-file-times path (seconds-to-time (or stamp at)))
    (when status
      (let ((file (expand-file-name "status.json" dir))
            (run (format "fixture-host-%s" (or n id))))
        (romacs-agent--write-json (expand-file-name "host.json" dir)
                                  (romacs-mcp--object "ring" (if (eq harness 'claude) t :false)
                                                      "hostRun" run))
        (romacs-agent--write-json file (romacs-mcp--object
                                        "harness" "claude" "hostRun" run
                                        "state" status "seq" (or numbered (max input done))
                                        "turnSeq" input "doneSeq" done
                                        "attention" (if (equal status "ask") 1 0)
                                        "failed" (if failed "fixture failure" :null)
                                        "updated" (float at)))
        (set-file-times file (seconds-to-time (or stamp at)))))
    (when journal
      (let ((file (expand-file-name "journal.jsonl" dir)))
        (write-region (format "{\"seq\":1,\"t\":%s,\"note\":{\"type\":\"run\",\"harness\":\"%s\"}}\n"
                              at harness)
                      nil file nil 'silent)
        (set-file-times file (seconds-to-time at))))
    (pcase marker
      ((or 'stopped 'reaped) (romacs-agent--set-stopped session (if (eq marker 'reaped) 'reaped t)))
      ('cancelled (with-temp-file (expand-file-name "cancelled" dir))))
    (when sqlite (should (romacs-agent-store--put session nil)))
    session))

(defun romacs-agent-index-tests--socket (session)
  "Create a live host socket server for SESSION."
  (let ((socket (romacs-agent--host-socket (romacs-agent-id session))))
    (make-directory (file-name-directory socket) t)
    (make-network-process :name (concat "idx-test-" (romacs-agent-id session))
                          :family 'local :server t :service socket :noquery t)))

(ert-deftest romacs-agent-index-reads-ring-sessions-without-sqlite ()
  "Validated ring sessions (including markers and settled) read with 0 SQLite."
  (romacs-agent-index-tests--with-no-sqlite
    (romacs-agent-index-tests--seed root 1 'claude 'waiting-approval :id "s-ask" :title "Ring ask"
                                    :at 1700000100.5 :status "ask" :input 3 :done 4 :failed t :sqlite nil)
    (romacs-agent-index-tests--seed root 2 'claude 'idle :id "s-settled" :at 1700000030 :settled -1
                                    :status "idle" :done 2 :sqlite nil)
    (romacs-agent-index-tests--seed root 3 'claude 'ended :id "s-reaped" :at 1700000020 :marker 'reaped
                                    :status "exited" :done 2 :sqlite nil)
    (romacs-agent-index-tests--seed root 4 'claude 'running :id "s-stopped" :at 1700000010 :marker 'stopped
                                    :status "running" :done 2 :sqlite nil)
    (let ((ask (romacs-agent-get "s-ask" t))
          (settled (romacs-agent-get "s-settled" t))
          (reaped (romacs-agent-get "s-reaped" t))
          (stopped (romacs-agent-get "s-stopped" t)))
      (should (eq (romacs-agent-state ask) 'detached))
      (should (romacs-agent-failed ask))
      (should (= (romacs-agent-input-seq ask) 3))
      (should (= (romacs-agent-done-seq ask) 4))
      (should (romacs-agent-settled-p settled))
      (should (eq (romacs-agent-state reaped) 'idle))
      (should (eq (romacs-agent-state stopped) 'ended))
      (should (= 4 (length (romacs-agent-summary nil)))))))

(ert-deftest romacs-agent-index-board-window-and-auto-grow-without-sqlite ()
  "Initial board paint stays bounded with no `more-sessions' row and auto-grows near end."
  (romacs-agent-index-tests--with-no-sqlite
    (dotimes (i 20)
      (romacs-agent-index-tests--seed
       root i 'claude 'idle :project (format "proj-%02d" i)
       :title (if (= i 1) "needle-oldest-active" (format "Session %02d" i))
       :at (+ 1700000000.0 (* i 60.0)) :status "idle" :done 2 :sqlite nil))
    (let ((romacs-agent-board-window-limit 4) (resolved 0))
      (cl-letf* ((orig (symbol-function 'romacs--agent-rows-one))
                 ((symbol-function 'romacs--agent-rows-one)
                  (lambda (&rest args) (cl-incf resolved) (apply orig args))))
        (with-temp-buffer
          (romacs-agent-board-mode)
          (romacs-agent-board--redraw t)
          (should (and (> resolved 0) (<= resolved 12)))
          (should (> romacs-agent-board--more-sessions 0))
          (should (= 4 (length (romacs-list-shown-rows))))
          (should-not (romacs-list--find 'more-sessions))
          (goto-char (point-max))
          (forward-line -1)
          (let ((this-command 'romacs-list-next))
            (romacs-agent-board--maybe-grow))
          (should (= 8 romacs-agent-board--window-size))
          (should (= 8 (length (romacs-list-shown-rows))))
          (setq romacs-agent-board--words '("needle-oldest-active"))
          (romacs-agent-board--redraw)
          (should (romacs-list--find (romacs-agent-index-tests--id 1))))))))

(ert-deftest romacs-agent-index-ids-since-requested-quiet-and-settle ()
  "Statx ids/prefix/since, requested lookup, ring quiet-p, and settle work with 0 SQLite."
  (romacs-agent-index-tests--with-no-sqlite
    (let* ((s1 (romacs-agent-index-tests--seed
                root 1 'claude 'idle :id "aa000001-0000-4000-8000-000000000001"
                :at 1700000010 :status "idle" :done 7 :numbered 7 :sqlite nil))
           (s2 (romacs-agent-index-tests--seed
                root 2 'claude 'idle :id "bb000002-0000-4000-8000-000000000002"
                :parent "aa000001-0000-4000-8000-000000000001" :request "req-77"
                :at 1700000020 :status "idle" :done 3 :numbered 3 :sqlite nil))
           (d1 (romacs-agent-dir s1)) (d2 (romacs-agent-dir s2)))
      (should (= 2 (hash-table-count (romacs-agent-index-ids))))
      (should (equal (romacs-agent-index-prefixed-ids "bb00") '("bb000002-0000-4000-8000-000000000002")))
      (should (equal (romacs-agent-index-requested "aa000001-0000-4000-8000-000000000001" "req-77")
                     "bb000002-0000-4000-8000-000000000002"))
      (should (eql (romacs-agent-index-quiet-p d1) 7))
      (should (romacs-agent-settle-recorded "aa000001-0000-4000-8000-000000000001"))
      (should (eq (romacs-agent-index-quiet-p d1) 'settled))
      (let* ((place (cdr (romacs-agent-index-since nil))) (disk-sec (caar place)))
        (should-not (car (romacs-agent-index-since place)))
        (set-file-times (expand-file-name "status.json" d2) (seconds-to-time (+ disk-sec 10)))
        (should (equal (car (romacs-agent-index-since place))
                       '("bb000002-0000-4000-8000-000000000002")))))))

(ert-deftest romacs-agent-index-parity-across-ring-and-legacy-matrix ()
  "Two-source rows match SQLite parity across ring, Codex, agy, legacy, and harness switches."
  (romacs-agent-index-tests--with-store
    (let* ((matrix (list
                    (list 'ring-running (romacs-agent-index-tests--seed root 1 'claude 'running :status "running"))
                    (list 'ring-ask (romacs-agent-index-tests--seed root 2 'claude 'waiting-approval :status "ask"))
                    (list 'ring-idle (romacs-agent-index-tests--seed root 3 'claude 'idle :status "idle"))
                    (list 'ring-ended (romacs-agent-index-tests--seed root 4 'claude 'ended :status "exited"))
                    (list 'ring-failed (romacs-agent-index-tests--seed root 5 'claude 'idle :status "idle" :failed t :seen 6 :done 8))
                    (list 'ring-settled (romacs-agent-index-tests--seed root 6 'claude 'idle :status "idle" :settled -1))
                    (list 'ring-stopped (romacs-agent-index-tests--seed root 7 'claude 'running :status "running" :marker 'stopped))
                    (list 'ring-reaped (romacs-agent-index-tests--seed root 8 'claude 'ended :status "exited" :marker 'reaped))
                    (list 'codex-ask (romacs-agent-index-tests--seed root 9 'codex 'waiting-approval :journal t :parent (romacs-agent-index-tests--id 3)))
                    (list 'codex-ended (romacs-agent-index-tests--seed root 10 'codex 'ended :journal t))
                    (list 'codex-idle (romacs-agent-index-tests--seed root 11 'codex 'idle :journal t))
                    (list 'agy-failed (romacs-agent-index-tests--seed root 12 'agy 'idle :journal t :failed t :seen 6 :done 8))
                    (list 'agy-ended (romacs-agent-index-tests--seed root 13 'agy 'ended :journal t))
                    (list 'agy-settled (romacs-agent-index-tests--seed root 14 'agy 'idle :journal t :settled -1))
                    (list 'legacy-unstarted (romacs-agent-index-tests--seed root 15 'claude 'unstarted :seen nil))
                    (list 'legacy-stopped (romacs-agent-index-tests--seed root 16 'claude 'idle :journal t :marker 'stopped))
                    (list 'legacy-reaped (romacs-agent-index-tests--seed root 17 'claude 'ended :journal t :marker 'reaped))
                    (list 'legacy-cancelled (romacs-agent-index-tests--seed root 18 'claude 'ended :journal t :marker 'cancelled))
                    (list 'codex-after-switch (romacs-agent-index-tests--seed root 19 'codex 'waiting-approval :journal t :status "exited"))
                    (list 'ring-legacy-settled (romacs-agent-index-tests--seed root 23 'claude 'idle :status "idle" :settled 6 :numbered 12))))
           (procs (mapcar (lambda (k) (romacs-agent-index-tests--socket (cadr (assq k matrix))))
                          '(ring-running ring-ask codex-ask codex-after-switch)))
           (bad nil))
      (unwind-protect
          (dolist (entry matrix)
            (pcase-let* ((`(,name ,source) entry)
                         (id (romacs-agent-id source))
                         (s (romacs-agent-summary id))
                         (row (romacs-agent-get id t))
                         (actual (list (romacs-agent-state row) (romacs-agent-summary-state-key s)
                                       (romacs-agent-tools--status s) (romacs-agent-summary-title s)
                                       (romacs-agent-summary-last-time s)))
                         (old (romacs-agent-store-row-session id))
                         (os (romacs-agent-summary--of nil old (and (plist-get (romacs-agent-options old) :parent) t)))
                         (expected (list (romacs-agent-state old) (romacs-agent-summary-state-key os)
                                         (romacs-agent-tools--status os) (romacs-agent-summary-title os)
                                         (romacs-agent-summary-last-time os))))
              (unless (equal actual expected) (push (list name actual expected) bad))))
        (mapc #'delete-process procs))
      (should-not bad))))

(ert-deftest romacs-agent-index-order-follows-activity-after-rename ()
  "Renaming an older non-ring thread does not reorder it ahead of newer activity."
  (romacs-agent-index-tests--with-store
    (let* ((old (romacs-agent-index-tests--seed root 20 'codex 'idle :journal t :at 1700000001 :project "old"))
           (_new (romacs-agent-index-tests--seed root 21 'agy 'idle :journal t :at 1700001000 :project "new")))
      (puthash (romacs-agent-id old) old romacs-agent--sessions)
      (romacs-agent-rename (romacs-agent-id old) "Renamed without new work")
      (remhash (romacs-agent-id old) romacs-agent--sessions)
      (with-temp-buffer
        (romacs-agent-board-mode)
        (romacs-agent-board--redraw t)
        (should (equal (cl-loop for row in (romacs-list-shown-rows)
                                when (eq (plist-get row :kind) 'project) collect (plist-get row :cwd))
                       '("/work/new" "/work/old")))))))

(ert-deftest romacs-agent-index-window-keeps-waiting-child-and-older-waiting-root ()
  "Attention-first window keeps waiting children under settled parents and older waiting roots."
  (romacs-agent-index-tests--with-store
    (let* ((parent (romacs-agent-index-tests--seed root 30 'claude 'idle :settled -1 :status "idle" :project "waiting"))
           (child (romacs-agent-index-tests--seed root 31 'claude 'waiting-approval :status "ask" :project "waiting"
                                                  :parent (romacs-agent-id parent)))
           (ask (romacs-agent-index-tests--seed root 32 'claude 'waiting-approval :status "ask" :project "needs-approval"
                                                :at 1699999000))
           (procs (list (romacs-agent-index-tests--socket child) (romacs-agent-index-tests--socket ask))))
      (unwind-protect
          (progn
            (dotimes (i 65)
              (romacs-agent-index-tests--seed root (+ i 100) 'claude 'idle :status "idle"
                                              :project "recent" :at (+ 1700000100 i)))
            (with-temp-buffer
              (romacs-agent-board-mode)
              (romacs-agent-board--redraw t)
              (let ((waiting (cl-find "/work/waiting" (romacs-list-shown-rows)
                                      :key (lambda (r) (plist-get r :id)) :test #'equal))
                    (order (cl-loop for row in (romacs-list-shown-rows)
                                    when (eq (plist-get row :kind) 'project) collect (plist-get row :cwd))))
                (should (memq 'approval (plist-get waiting :keys)))
                (should (member "/work/needs-approval" (seq-take order 2))))))
        (mapc #'delete-process procs)))))

(ert-deftest romacs-agent-index-watcher-and-archive-gate ()
  "Polling detects external stop markers; ordinary board skips archive and SQLite."
  (romacs-agent-index-tests--with-store
    (let* ((s (romacs-agent-index-tests--seed root 33 'claude 'idle :status "idle"))
           (id (romacs-agent-id s))
           (romacs-agent-service--list (romacs-agent-service--list-make))
           (romacs-agent-service--dirty nil) (romacs-agent-service--peers nil)
           (romacs-agent-service--store-place nil) (romacs-agent-service--whole-at (float-time))
           (romacs-agent-service--refresh-timer nil))
      (romacs-agent-service--catch-up)
      (let ((romacs-agent-event-functions nil)
            (romacs-agent--summaries (make-hash-table :test #'equal)))
        (romacs-agent-stop s))
      (cl-letf (((symbol-function 'romacs-agent-service--listening-p) (lambda () t)))
        (unwind-protect
            (progn
              (romacs-agent-service--poll)
              (romacs-agent-service--refresh)
              (should (equal (gethash "state" (gethash id (romacs-agent-service--list-rows romacs-agent-service--list)))
                             "ended")))
          (when (timerp romacs-agent-service--refresh-timer)
            (cancel-timer romacs-agent-service--refresh-timer))))))
  (romacs-agent-index-tests--with-store
    (let ((romacs-agent-history--listing
           (list (list :path (expand-file-name "external.jsonl" root) :harness 'claude :config-dir root
                       :id (romacs-agent-index-tests--id 99) :title "External" :cwd "/work/old" :mtime 1700000000)))
          (count 0) (open (symbol-function 'sqlite-open)))
      (cl-letf (((symbol-function 'sqlite-open) (lambda (&rest args) (cl-incf count) (apply open args))))
        (with-temp-buffer (romacs-agent-board-mode) (romacs-agent-board--redraw t)))
      (should (= count 0)))))

(ert-deftest romacs-agent-index-notes-only-and-missing-host-fall-back ()
  "BR2-01: notesOnly or missing host.json invalidates stale ring approval and reads SQLite."
  (romacs-agent-index-tests--with-store
    (let* ((s (romacs-agent-index-tests--seed root 302 'claude 'idle :status "ask"))
           (id (romacs-agent-id s))
           (hpath (expand-file-name "host.json" (romacs-agent-dir s)))
           (proc (romacs-agent-index-tests--socket s)))
      (unwind-protect
          (progn
            (romacs-agent--write-json hpath (romacs-mcp--object "notesOnly" t))
            (should-not (romacs--agent-rows-one root id))
            (should (eq (romacs-agent-state (romacs-agent-get id t)) 'idle))
            (delete-file hpath)
            (should-not (romacs--agent-rows-one root id))
            (should (eq (romacs-agent-state (romacs-agent-get id t)) 'idle)))
        (delete-process proc)))))

(ert-deftest romacs-agent-index-mixed-window-single-resolver-authority ()
  "BR2-02: mixed window agrees with `romacs-agent-index-one' on ring, ancestor, and switched rows."
  (romacs-agent-index-tests--with-store
    (let* ((old-ring (romacs-agent-index-tests--seed root 305 'claude 'waiting-approval
                                                     :status "idle" :project "authoritative-ring"))
           (rparent (romacs-agent-index-tests--seed root 488 'claude 'idle
                                                    :status "idle" :settled -1 :title "Old SQLite title"))
           (lchild (romacs-agent-index-tests--seed root 489 'codex 'waiting-approval
                                                   :parent (romacs-agent-id rparent)))
           (switched (romacs-agent-index-tests--seed root 490 'codex 'waiting-approval
                                                     :status "exited" :project "switched"))
           (procs (mapcar #'romacs-agent-index-tests--socket (list old-ring lchild switched))))
      (unwind-protect
          (progn
            (let* ((mp (expand-file-name "manifest.json" (romacs-agent-dir rparent)))
                   (m (romacs-agent--read-json mp)))
              (puthash "title" "Current ring title" m)
              (romacs-agent--write-json mp m))
            (dotimes (i 65)
              (romacs-agent-index-tests--seed root (+ i 400) 'claude 'idle
                                              :status "idle" :at (+ 1700000010 i)))
            (let ((rows (plist-get (romacs-agent-index-window 64) :rows)))
              (should (equal (nth 5 (assoc (romacs-agent-id rparent) rows)) "Current ring title"))
              (should (equal (nth 8 (assoc (romacs-agent-id switched) rows)) "waiting-approval")))
            (with-temp-buffer
              (romacs-agent-board-mode)
              (romacs-agent-board--redraw t)
              (let ((ring-row (cl-find "/work/authoritative-ring" (romacs-list-shown-rows)
                                       :key (lambda (r) (plist-get r :id)) :test #'equal))
                    (sw-row (cl-find "/work/switched" (romacs-list-shown-rows)
                                     :key (lambda (r) (plist-get r :id)) :test #'equal)))
                (should-not (memq 'approval (plist-get ring-row :keys)))
                (should (memq 'approval (plist-get sw-row :keys))))))
        (mapc #'delete-process procs)))))

(ert-deftest romacs-agent-index-window-fills-past-settled-slice ()
  "BR2-03: window keeps filling past >3*limit settled rows so first paint is non-empty."
  (romacs-agent-index-tests--with-store
    (romacs-agent-index-tests--seed root 560 'claude 'idle :status "idle" :project "older-unsettled")
    (dotimes (i 193)
      (romacs-agent-index-tests--seed root (+ 600 i) 'claude 'idle :status "idle" :settled -1
                                      :at (+ 1700000100 i)))
    (with-temp-buffer
      (romacs-agent-board-mode)
      (romacs-agent-board--redraw t)
      (should (cl-find "/work/older-unsettled" (romacs-list-shown-rows)
                       :key (lambda (r) (plist-get r :cwd)) :test #'equal)))))

(ert-deftest romacs-agent-index-sql-window-uses-covering-indexes-at-2500 ()
  "BR2-04: SQLite attention and recent window queries use covering indexes with no SCAN or TEMP B-TREE."
  (romacs-agent-index-tests--with-store
    (let* ((db (romacs-agent-store--open))
           (orig (symbol-function 'romacs-agent-store--select))
           (plans nil))
      (sqlite-execute
       db (concat "with recursive n(i) as (select 1 union all select i+1 from n where i<2500)"
                  " insert into sessions(id,dir,harness,provider,title,state,last_time)"
                  " select printf('s%d', i), '/scratch', 'codex', 'codex', 'Title',"
                  " case when i=1 then 'waiting-approval' else 'idle' end, i from n"))
      (cl-letf (((symbol-function 'romacs-agent-store--select)
                 (lambda (db query &optional values)
                   (let ((plan (mapcar (lambda (r) (car (last r)))
                                       (sqlite-select db (concat "explain query plan " query) values))))
                     (push plan plans)
                     (funcall orig db query values)))))
        (should (= 65 (length (car (romacs-agent-store-window-rows 64))))))
      (should plans)
      (should-not (cl-some (lambda (p) (member "SCAN sessions" p)) plans))
      (should-not (cl-some (lambda (p) (cl-some (lambda (s) (string-search "TEMP B-TREE" s)) p)) plans)))))

(provide 'romacs-agent-index-tests)
;;; romacs-agent-index-tests.el ends here
