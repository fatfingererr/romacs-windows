;;; romacs-agent-index-tests.el --- Disk-backed session row readers without SQLite -*- lexical-binding: t; -*-
;; SPDX-License-Identifier: GPL-3.0-or-later
;; Maintainer: Thanos Apollo <public@thanosapollo.org>

;;; Commentary:
;; Verifies that the Rust `romacs--agent-rows-*' primitives and
;; `romacs-agent-index' power the board, summary, service, and tools readers
;; with zero SQLite opens or queries, across Claude ring, Codex, agy, and
;; marker-file sessions, and that board first paint scales with the window.

;;; Code:

(require 'ert)
(require 'cl-lib)
(require 'romacs-agent)
(require 'romacs-agent-index)
(require 'romacs-agent-summary)
(require 'romacs-agent-board)
(require 'romacs-agent-service)
(require 'romacs-agent-tools)
(require 'romacs-mcp)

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
                (lambda (&rest _) (ert-fail "Unexpected sqlite-open on disk rows path")))
               ((symbol-function 'sqlite-select)
                (lambda (&rest _) (ert-fail "Unexpected sqlite-select on disk rows path"))))
       (unwind-protect (progn ,@body)
         (delete-directory root t)))))

(cl-defun romacs-agent-index-tests--make-dir
    (root id &key (harness "claude") (cwd "/work/p0") title parent request
          settled status journal cancelled stopped mtime)
  "Create a synthetic session directory ID under ROOT."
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
    (when journal
      (let ((jpath (expand-file-name "journal.jsonl" dir)))
        (write-region "{\"seq\":2}\n" nil jpath nil 'silent)
        (when mtime (set-file-times jpath (seconds-to-time mtime)))))
    (when cancelled (write-region "" nil (expand-file-name "cancelled" dir) nil 'silent))
    (when stopped (write-region stopped nil (expand-file-name "stopped" dir) nil 'silent))
    dir))

(ert-deftest romacs-agent-index-reads-all-harnesses-without-sqlite ()
  "Claude ring, Codex, agy, cancelled, stopped, and reaped read with 0 SQLite."
  (romacs-agent-index-tests--with-no-sqlite
    (romacs-agent-index-tests--make-dir
     root "s-claude" :harness "claude" :title "Claude ring" :mtime 1700000100.0
     :status (romacs-mcp--object "state" "ask" "seq" 5 "doneSeq" 4 "failed" "err" "updated" 1700000100.5))
    (romacs-agent-index-tests--make-dir
     root "s-codex" :harness "codex" :title "Codex work" :journal t :mtime 1700000050.0)
    (romacs-agent-index-tests--make-dir
     root "s-agy" :harness "agy" :title "Agy work" :mtime 1700000030.0 :settled -1)
    (romacs-agent-index-tests--make-dir
     root "s-reaped" :harness "claude" :stopped "reaped" :mtime 1700000020.0)
    (romacs-agent-index-tests--make-dir
     root "s-stopped" :harness "claude" :stopped "" :mtime 1700000010.0)
    (make-directory (expand-file-name "bad-dir" root) t)
    (write-region "{broken" nil (expand-file-name "bad-dir/manifest.json" root) nil 'silent)
    (let ((claude (romacs-agent-get "s-claude" t))
          (codex (romacs-agent-get "s-codex" t))
          (agy (romacs-agent-get "s-agy" t))
          (reaped (romacs-agent-get "s-reaped" t))
          (stopped (romacs-agent-get "s-stopped" t)))
      ;; Unsupervised ask without socket reads detached; failed + doneSeq preserved.
      (should (eq (romacs-agent-state claude) 'detached))
      (should (romacs-agent-failed claude))
      (should (= (romacs-agent-done-seq claude) 4))
      (should (eq (romacs-agent-harness codex) 'codex))
      (should (eq (romacs-agent-state codex) 'idle))
      (should (eq (romacs-agent-harness agy) 'agy))
      (should (romacs-agent-settled-p agy))
      (should (eq (romacs-agent-state reaped) 'idle))
      (should (eq (romacs-agent-state stopped) 'ended))
      (should-not (romacs-agent-get "bad-dir" t))
      (should (= 5 (length (romacs-agent-summary nil)))))))

(ert-deftest romacs-agent-index-board-window-and-upgrades-without-sqlite ()
  "Initial board paint reads only the visible window; filter/project/more reads all."
  (romacs-agent-index-tests--with-no-sqlite
    (dotimes (i 30)
      (let* ((id (format "%08x-0000-4000-8000-%012x" i i))
             (parent (when (and (> i 0) (= (mod i 3) 2))
                       (format "%08x-0000-4000-8000-%012x" (1- i) (1- i))))
             (settled (when (< i 10) -1))
             (mtime (+ 1700000000.0 (* i 60.0))))
        (romacs-agent-index-tests--make-dir
         root id :harness "claude" :cwd (format "/work/p%d" (mod i 3))
         :title (if (= i 11) "needle-oldest-active" (format "Session %02d" i))
         :parent parent :settled settled :mtime mtime
         :status (romacs-mcp--object "state" "idle" "seq" 2 "doneSeq" 2 "updated" mtime))))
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
          ;; Window read stayed bounded (<= 12 manifests for limit 4) and shows more-sessions row.
          (should (> scanned 0))
          (should (<= scanned 12))
          (should (> romacs-agent-board--more-sessions 0))
          (should (romacs-list--find 'more-sessions))
          ;; Filtering upgrades to full read and finds the older session beyond the window.
          (setq romacs-agent-board--words '("needle-oldest-active"))
          (romacs-agent-board--redraw)
          (should (romacs-list--find (format "%08x-0000-4000-8000-%012x" 11 11)))
          (should-not (romacs-list--find 'more-sessions)))))))

(ert-deftest romacs-agent-index-more-sessions-row-loads-all ()
  "Opening the `more-sessions' row loads all sessions on disk."
  (romacs-agent-index-tests--with-no-sqlite
    (dotimes (i 12)
      (let ((id (format "%08x-0000-4000-8000-%012x" i i))
            (mtime (+ 1700000000.0 (* i 60.0))))
        (romacs-agent-index-tests--make-dir
         root id :cwd (format "/work/proj-%02d" i) :title (format "T%d" i) :mtime mtime
         :status (romacs-mcp--object "state" "idle" "seq" 1 "doneSeq" 1 "updated" mtime))))
    (let ((romacs-agent-board-window-limit 3))
      (with-temp-buffer
        (romacs-agent-board-mode)
        (romacs-agent-board--redraw t)
        (let ((at (romacs-list--find 'more-sessions)))
          (should at)
          (goto-char at)
          (romacs-agent-board-open)
          (should romacs-agent-board--all-sessions)
          (should-not (romacs-list--find 'more-sessions))
          (should (= 12 (length (romacs-list-shown-rows)))))))))

(ert-deftest romacs-agent-index-ids-since-requested-quiet-and-settle ()
  "Statx ids/prefix/since, requested lookup, ring quiet-p, and settle work with 0 SQLite."
  (romacs-agent-index-tests--with-no-sqlite
    (let ((d1 (romacs-agent-index-tests--make-dir
               root "aa000001-0000-4000-8000-000000000001" :mtime 1700000010.0
               :status (romacs-mcp--object "state" "idle" "seq" 7 "doneSeq" 7 "updated" 1700000010.0)))
          (d2 (romacs-agent-index-tests--make-dir
               root "bb000002-0000-4000-8000-000000000002"
               :parent "aa000001-0000-4000-8000-000000000001" :request "req-77"
               :mtime 1700000020.0
               :status (romacs-mcp--object "state" "idle" "seq" 3 "doneSeq" 3 "updated" 1700000020.0))))
      (should (= 2 (hash-table-count (romacs-agent-index-ids))))
      (should (equal (romacs-agent-index-prefixed-ids "bb00")
                     '("bb000002-0000-4000-8000-000000000002")))
      (should (equal (romacs-agent-index-requested "aa000001-0000-4000-8000-000000000001" "req-77")
                     "bb000002-0000-4000-8000-000000000002"))
      (should (eql (romacs-agent-index-quiet-p d1) 7))
      (should (romacs-agent-settle-recorded "aa000001-0000-4000-8000-000000000001"))
      (should (eq (romacs-agent-index-quiet-p d1) 'settled))
      (let* ((place (cdr (romacs-agent-index-since nil))))
        (should (equal (car (romacs-agent-index-since place)) nil))
        (set-file-times (expand-file-name "status.json" d2) (seconds-to-time (+ (car place) 10)))
        (should (equal (car (romacs-agent-index-since place))
                       '("bb000002-0000-4000-8000-000000000002")))))))

(provide 'romacs-agent-index-tests)
;;; romacs-agent-index-tests.el ends here
