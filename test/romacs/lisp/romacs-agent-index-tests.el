;;; romacs-agent-index-tests.el --- Two-source session row readers (ring disk + SQLite) -*- lexical-binding: t; -*-
;; SPDX-License-Identifier: GPL-3.0-or-later
;; Maintainer: Thanos Apollo <public@thanosapollo.org>

;;; Commentary:
;; Verifies the two-source session rows rule:
;; - Validated ring sessions (`status.json' matching `manifest.json' harness and
;;   `host.json' hostRun) are read from disk with zero SQLite opens/queries.
;; - Non-ring sessions (Codex, agy, pre-ring legacy, or stale ring status) come
;;   from SQLite with exact parity against `romacs-agent-store'.
;; - Board windowing is attention-first (keeping older waiting roots and settled
;;   parents of waiting children), auto-grows near the end without a
;;   `more-sessions' row, and never touches the archive when Settled is off.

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

(cl-defun romacs-agent-index-tests--make-dir
    (root id &key (harness "claude") (cwd "/work/p0") title parent request
          settled status host cancelled stopped mtime)
  "Create a synthetic ring session directory ID under ROOT."
  (let* ((dir (expand-file-name id root))
         (opts (make-hash-table :test #'equal))
         (manifest (romacs-mcp--object "id" id "harness" harness "provider" harness
                                       "cwd" cwd "title" (or title id) "seenSeq" 2)))
    (make-directory dir t)
    (when parent (puthash "parent" parent opts))
    (when request (puthash "request" request opts))
    (puthash "options" opts manifest)
    (when settled (puthash "settledSeq" settled manifest))
    (let ((mpath (expand-file-name "manifest.json" dir)))
      (romacs-agent--write-json mpath manifest)
      (when mtime (set-file-times mpath (seconds-to-time mtime))))
    (when status
      (let ((spath (expand-file-name "status.json" dir)))
        (romacs-agent--write-json spath status)
        (when mtime (set-file-times spath (seconds-to-time mtime)))))
    (when host
      (let ((hpath (expand-file-name "host.json" dir)))
        (romacs-agent--write-json hpath host)
        (when mtime (set-file-times hpath (seconds-to-time mtime)))))
    (when cancelled (write-region "" nil (expand-file-name "cancelled" dir) nil 'silent))
    (when stopped (write-region stopped nil (expand-file-name "stopped" dir) nil 'silent))
    dir))

(defun romacs-agent-index-tests--id (n)
  "Deterministic UUID for fixture index N."
  (format "%08x-1111-4111-8111-%012x" n n))

(cl-defun romacs-agent-index-tests--seed
    (root n harness state &key (at 1700000000) stamp project title parent
          status marker journal failed (seen 6) (done 6) settled (input 5) numbered)
  "Seed session N in ROOT on disk and in SQLite."
  (let* ((id (romacs-agent-index-tests--id n))
         (dir (expand-file-name id root))
         (cwd (concat "/work/" (or project "same")))
         (home (expand-file-name (symbol-name harness) root))
         (title (or title (format "Session %s" n)))
         (opts (make-hash-table :test #'equal))
         (path (expand-file-name "manifest.json" dir))
         (session (romacs-agent--make :id id :dir dir :title title :harness harness
                                      :provider (symbol-name harness)
                                      :config-dir home :cwd cwd :state state
                                      :options (and parent (list :parent parent))
                                      :input-seq input :seen-seq seen :done-seq done
                                      :settled-seq settled :last-time (float at)
                                      :failed failed)))
    (make-directory dir t)
    (when parent (puthash "parent" parent opts))
    (romacs-agent--write-json
     path (romacs-mcp--object "id" id "harness" (symbol-name harness) "provider" (symbol-name harness)
                              "configDir" home "cwd" cwd "title" title "seenSeq" (or seen :null)
                              "settledSeq" (or settled :null) "argv" [] "options" opts))
    (set-file-times path (seconds-to-time (or stamp at)))
    (when status
      (let ((file (expand-file-name "status.json" dir)))
        (romacs-agent--write-json file (romacs-mcp--object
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
    (should (romacs-agent-store--put session nil))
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
    (romacs-agent-index-tests--make-dir
     root "s-ask" :title "Ring ask" :mtime 1700000100.0
     :status (romacs-mcp--object "state" "ask" "harness" "claude" "hostRun" "1-1"
                                 "seq" 5 "turnSeq" 3 "doneSeq" 4 "failed" "err" "updated" 1700000100.5)
     :host (romacs-mcp--object "ring" t "hostRun" "1-1"))
    (romacs-agent-index-tests--make-dir
     root "s-settled" :title "Ring settled" :mtime 1700000030.0 :settled -1
     :status (romacs-mcp--object "state" "idle" "harness" "claude" "seq" 2 "turnSeq" 2 "doneSeq" 2 "updated" 1700000030.0))
    (romacs-agent-index-tests--make-dir
     root "s-reaped" :stopped "reaped" :mtime 1700000020.0
     :status (romacs-mcp--object "state" "exited" "harness" "claude" "seq" 2 "doneSeq" 2 "updated" 1700000020.0))
    (romacs-agent-index-tests--make-dir
     root "s-stopped" :stopped "" :mtime 1700000010.0
     :status (romacs-mcp--object "state" "running" "harness" "claude" "seq" 2 "doneSeq" 2 "updated" 1700000010.0))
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
      (let ((id (format "%08x-0000-4000-8000-%012x" i i))
            (mtime (+ 1700000000.0 (* i 60.0))))
        (romacs-agent-index-tests--make-dir
         root id :cwd (format "/work/proj-%02d" i)
         :title (if (= i 1) "needle-oldest-active" (format "Session %02d" i))
         :mtime mtime
         :status (romacs-mcp--object "state" "idle" "harness" "claude"
                                     "seq" 2 "turnSeq" 2 "doneSeq" 2 "updated" mtime))))
    (let ((romacs-agent-board-window-limit 4)
          (scanned 0))
      (cl-letf* ((orig (symbol-function 'romacs--agent-rows-window))
                 ((symbol-function 'romacs--agent-rows-window)
                  (lambda (&rest args)
                    (let ((res (apply orig args)))
                      (setq scanned (plist-get res :scanned-files))
                      res))))
        (with-temp-buffer
          (romacs-agent-board-mode)
          (romacs-agent-board--redraw t)
          (should (> scanned 0))
          (should (<= scanned 12))
          (should (> romacs-agent-board--more-sessions 0))
          (should (= 4 (length (romacs-list-shown-rows))))
          (should-not (romacs-list--find 'more-sessions))
          ;; Moving point near the end auto-grows the window to 8 rows.
          (goto-char (point-max))
          (forward-line -1)
          (let ((this-command 'romacs-list-next))
            (romacs-agent-board--maybe-grow))
          (should (= 8 romacs-agent-board--window-size))
          (should (= 8 (length (romacs-list-shown-rows))))
          ;; Filtering upgrades to full read and finds the older session.
          (setq romacs-agent-board--words '("needle-oldest-active"))
          (romacs-agent-board--redraw)
          (should (romacs-list--find (format "%08x-0000-4000-8000-%012x" 1 1))))))))

(ert-deftest romacs-agent-index-ids-since-requested-quiet-and-settle ()
  "Statx ids/prefix/since, requested lookup, ring quiet-p, and settle work with 0 SQLite."
  (romacs-agent-index-tests--with-no-sqlite
    (let ((d1 (romacs-agent-index-tests--make-dir
               root "aa000001-0000-4000-8000-000000000001" :mtime 1700000010.0
               :status (romacs-mcp--object "state" "idle" "harness" "claude" "seq" 7 "doneSeq" 7 "updated" 1700000010.0)))
          (d2 (romacs-agent-index-tests--make-dir
               root "bb000002-0000-4000-8000-000000000002"
               :parent "aa000001-0000-4000-8000-000000000001" :request "req-77"
               :mtime 1700000020.0
               :status (romacs-mcp--object "state" "idle" "harness" "claude" "seq" 3 "doneSeq" 3 "updated" 1700000020.0))))
      (should (= 2 (hash-table-count (romacs-agent-index-ids))))
      (should (equal (romacs-agent-index-prefixed-ids "bb00")
                     '("bb000002-0000-4000-8000-000000000002")))
      (should (equal (romacs-agent-index-requested "aa000001-0000-4000-8000-000000000001" "req-77")
                     "bb000002-0000-4000-8000-000000000002"))
      (should (eql (romacs-agent-index-quiet-p d1) 7))
      (should (romacs-agent-settle-recorded "aa000001-0000-4000-8000-000000000001"))
      (should (eq (romacs-agent-index-quiet-p d1) 'settled))
      (let* ((place (cdr (romacs-agent-index-since nil)))
             (disk-sec (caar place)))
        (should (equal (car (romacs-agent-index-since place)) nil))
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
        (let ((order (cl-loop for row in (romacs-list-shown-rows)
                              when (eq (plist-get row :kind) 'project)
                              collect (plist-get row :cwd))))
          (should (equal order '("/work/new" "/work/old"))))))))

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
                                    when (eq (plist-get row :kind) 'project)
                                    collect (plist-get row :cwd))))
                (should (memq 'approval (plist-get waiting :keys)))
                (should (member "/work/needs-approval" (seq-take order 2))))))
        (mapc #'delete-process procs)))))

(ert-deftest romacs-agent-index-watcher-detects-stop-by-another-owner ()
  "Polling detects a `stopped' marker written by another owner and serves `ended'."
  (romacs-agent-index-tests--with-store
    (let* ((s (romacs-agent-index-tests--seed root 33 'claude 'idle :status "idle"))
           (id (romacs-agent-id s))
           (romacs-agent-service--list (romacs-agent-service--list-make))
           (romacs-agent-service--dirty nil)
           (romacs-agent-service--peers nil)
           (romacs-agent-service--store-place nil)
           (romacs-agent-service--whole-at (float-time))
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
              (let ((row (gethash id (romacs-agent-service--list-rows romacs-agent-service--list))))
                (should (equal (gethash "state" row) "ended"))))
          (when (timerp romacs-agent-service--refresh-timer)
            (cancel-timer romacs-agent-service--refresh-timer)))))))

(ert-deftest romacs-agent-index-ordinary-board-skips-archive-and-sqlite ()
  "Ordinary board redraw with cached archive does not call `romacs-agent-history-items' or open SQLite."
  (romacs-agent-index-tests--with-store
    (let ((romacs-agent-history--listing
           (list (list :path (expand-file-name "external.jsonl" root) :harness 'claude :config-dir root
                       :id (romacs-agent-index-tests--id 99) :title "External" :cwd "/work/old" :mtime 1700000000)))
          (count 0)
          (open (symbol-function 'sqlite-open)))
      (cl-letf (((symbol-function 'sqlite-open)
                 (lambda (&rest args) (cl-incf count) (apply open args))))
        (with-temp-buffer
          (romacs-agent-board-mode)
          (romacs-agent-board--redraw t)))
      (should (= count 0)))))

(provide 'romacs-agent-index-tests)
;;; romacs-agent-index-tests.el ends here
