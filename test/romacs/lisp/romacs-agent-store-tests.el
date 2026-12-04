;;; romacs-agent-store-tests.el --- Tests for shared SQLite store and row helpers -*- lexical-binding: t; -*-
;; SPDX-License-Identifier: GPL-3.0-or-later
;; Maintainer: Thanos Apollo <public@thanosapollo.org>

;;; Commentary:
;; Tests the remaining shared SQLite store plumbing (`queued', `commands',
;; writer open/directory/WAL bounds, busy timeout) and pure row-projection /
;; startup-mark helpers after the `sessions' table was retired.

;;; Code:

(require 'ert)
(require 'cl-lib)
(require 'romacs-agent)
(require 'romacs-agent-store)
(require 'romacs-agent-index)
(require 'romacs-agent-fold)
(require 'romacs-agent-events)
(require 'romacs-agent-test-stored)
(require 'romacs-test-socket)

(defmacro romacs-agent-store-tests--with (&rest body)
  "Run BODY in an isolated state/runtime root with fresh store state."
  (declare (indent 0))
  `(let* ((root (file-name-as-directory (make-temp-file "romacs-store-" t)))
          (run (romacs-test-socket-directory "store"))
          (romacs-agent--sessions (make-hash-table :test #'equal))
          (romacs-agent--summaries (make-hash-table :test #'equal))
          (romacs-agent-store--db nil)
          (romacs-agent-store--readonly nil)
          (romacs-agent-store--making nil)
          (romacs-agent-writer-queued nil)
          (romacs-agent-events--made nil)
          (romacs-agent-turns--made nil)
          (romacs-agent-history--made nil))
     (cl-letf (((symbol-function 'romacs-agent--state-root) (lambda () root))
               ((symbol-function 'romacs-agent--runtime-root) (lambda () run)))
       (unwind-protect (progn ,@body)
         (when (cdr romacs-agent-store--db)
           (ignore-errors (sqlite-close (cdr romacs-agent-store--db))))
         (delete-directory root t)
         (delete-directory run t)))))

(ert-deftest romacs-agent-store-schema-excludes-sessions-and-board-folds ()
  (skip-unless (and (fboundp 'sqlite-available-p) (sqlite-available-p)))
  (romacs-agent-store-tests--with
    (let* ((db (romacs-agent-store--open))
           (tables (mapcar #'car (sqlite-select db "select name from sqlite_master where type = 'table'"))))
      (should db)
      (should (member "queued" tables))
      (should (member "commands" tables))
      (should-not (member "sessions" tables))
      (should-not (member "board_folds" tables)))))

(ert-deftest romacs-agent-store-written-to-bounds-its-wal ()
  (skip-unless (and (fboundp 'sqlite-available-p) (sqlite-available-p)))
  (romacs-agent-store-tests--with
    (let ((db (romacs-agent-store--open)))
      (should db)
      (should (eql (caar (sqlite-select db "pragma journal_size_limit"))
                   romacs-agent-store--wal-limit)))))

(ert-deftest romacs-agent-store-the-writer-s-start-leaves-the-editor-s-wait ()
  (skip-unless (and (fboundp 'sqlite-available-p) (sqlite-available-p)))
  (romacs-agent-store-tests--with
    (let ((romacs-agent-store-patience 200))
      (romacs-agent-store--writer-start)
      (should (= romacs-agent-store-patience 200))
      (should (= (caar (sqlite-select (romacs-agent-store--open) "pragma busy_timeout"))
                 romacs-agent-store-patient))
      (should (equal (alist-get 'romacs-agent-store-patience (funcall romacs-agent-writer-bindings-function))
                     romacs-agent-store-patient)))))

(ert-deftest romacs-agent-store-the-writer-makes-its-directory ()
  (skip-unless (and (fboundp 'sqlite-available-p) (sqlite-available-p)))
  (let* ((home (make-temp-file "romacs-store-" t))
         (root nil)
         (romacs-agent-writer-queued nil)
         (romacs-agent-store--db nil))
    (cl-letf (((symbol-function 'romacs-agent--state-root) (lambda () root)))
      (unwind-protect
          (progn
            (setq root (expand-file-name "start/romacs/agents/" home))
            (should-not (file-directory-p root))
            (should (romacs-agent-store--writer-start))
            (should (file-exists-p (romacs-agent-store--file)))
            (setq root (expand-file-name "asked/romacs/agents/" home))
            (should-not (file-directory-p root))
            (should (romacs-agent-store--made))
            (should (file-exists-p (romacs-agent-store--file)))
            (should (romacs-agent-events--mark "aaaaaaaa-0000-4000-8000-000000000001"))
            (should (sqlite-select (romacs-agent-store--open) "select 1 from imported where session = ?"
                                   '("aaaaaaaa-0000-4000-8000-000000000001"))))
        (when (cdr romacs-agent-store--db) (sqlite-close (cdr romacs-agent-store--db)))
        (delete-directory home t)))))

(ert-deftest romacs-agent-store-running-row-with-dead-supervisor-reads-ended ()
  (romacs-agent-store-tests--with
    (let* ((id "aaaaaaaa-0000-4000-8000-000000000101")
           (session (romacs-agent--make :id id :harness 'claude :provider "claude" :state 'running :cwd "/tmp"))
           (dir (romacs-agent-test-write-row session 'running)))
      (romacs-agent--write-json (expand-file-name "host.json" dir)
                                (romacs-mcp--object "ring" t "pid" 999999999 "hostRun" "test-run"))
      (let ((projected (romacs-agent-index-session id)))
        (should projected)
        (should (eq (romacs-agent-state projected) 'ended))))))

(ert-deftest romacs-agent-store-gui-start-restores-marks-without-a-supervisor ()
  (let* ((root (make-temp-file "romacs-cold-start-" t))
         (process-environment (copy-sequence process-environment))
         (noninteractive nil)
         (restored nil))
    (setenv "XDG_STATE_HOME" (expand-file-name "state" root))
    (setenv "XDG_RUNTIME_DIR" (expand-file-name "run" root))
    (unwind-protect
        (cl-letf (((symbol-function 'run-at-time) (lambda (_time _repeat then) (funcall then)))
                  ((symbol-function 'romacs-agent-restore-soon) (lambda () (setq restored t))))
          (romacs-agent--restore-at-startup)
          (should-not restored)
          (romacs-agent-mark "aaaaaaaa-0000-4000-8000-000000000001" 'watches t)
          (romacs-agent--restore-at-startup)
          (should restored))
      (delete-directory root t))))

(ert-deftest romacs-agent-store-settle-recorded-leaves-session-unloaded ()
  (romacs-agent-store-tests--with
    (let* ((id "aaaaaaaa-0000-4000-8000-000000000202")
           (session (romacs-agent--make :id id :harness 'claude :provider "claude" :state 'idle :cwd "/tmp" :done-seq 4)))
      (romacs-agent-test-write-row session 'idle)
      (should (romacs-agent-settle-recorded id))
      (should-not (gethash id romacs-agent--sessions))
      (should (romacs-agent-settled-p (romacs-agent-index-session id)))
      (should (romacs-agent-settle-recorded id t))
      (should-not (romacs-agent-settled-p (romacs-agent-index-session id))))))

(ert-deftest romacs-agent-store-start-asks-of-marked-and-live-alone ()
  (romacs-agent-store-tests--with
    (let* ((ids (cl-loop for i from 1 to 6 collect (format "aaaaaaaa-0000-4000-8000-00000000060%d" i)))
           (romacs-agent--quiet (make-hash-table :test #'equal))
           (romacs-agent--quiet-timer nil)
           (romacs-agent--rows-seen nil)
           (noninteractive nil))
      (cl-flet ((id (n) (nth (1- n) ids))
                (dir (n) (expand-file-name (nth (1- n) ids) root)))
        (dotimes (i 6)
          (let ((s (romacs-agent--make :id (id (1+ i)) :harness 'claude :provider "claude" :state 'idle :cwd "/tmp")))
            (romacs-agent-test-write-row s 'idle)
            (when (memq i '(2 5))
              (let ((sock (romacs-agent--host-socket (id (1+ i)))))
                (make-directory (file-name-directory sock) t)
                (write-region "" nil sock nil 'silent)))))
        (romacs-agent-mark (id 4) 'watches t)
        (cl-letf (((symbol-function 'romacs-agent--read-json) (lambda (&rest _) (error "A manifest read")))
                  ((symbol-function 'romacs-agent--new-session-dirs) (lambda () (error "Every session listed"))))
          (should (equal (sort (car (romacs-agent--start-choice)) #'string<)
                         (list (dir 3) (dir 4) (dir 6)))))))))

(ert-deftest romacs-agent-store-row-without-harness-reads-unknown ()
  ;; A 23-element row with a nil or empty harness must project cleanly
  ;; as `unknown' instead of signaling (wrong-type-argument stringp nil).
  (dolist (raw '(nil ""))
    (let* ((row (list "id-1" "/tmp/id-1" raw "claude" "claude-x" "t" "/tmp" nil "idle"
                      1700000000.0 nil nil 0 nil nil nil nil nil nil nil nil nil nil))
           (session (romacs-agent-store--row-of row)))
      (should (eq (romacs-agent-harness session) 'unknown))
      (should (eq (romacs-agent-state session) 'idle)))))

(provide 'romacs-agent-store-tests)
;;; romacs-agent-store-tests.el ends here
