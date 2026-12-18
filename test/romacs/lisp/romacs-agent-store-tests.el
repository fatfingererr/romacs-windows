;;; romacs-agent-store-tests.el --- Tests for shared SQLite store and row helpers -*- lexical-binding: t; -*-
;; SPDX-License-Identifier: GPL-3.0-or-later
;; Maintainer: Thanos Apollo <public@thanosapollo.org>

;;; Commentary:
;; Tests the read-only SQLite store plumbing (`queued', `commands', open
;; and WAL bounds) and pure row-projection / startup-mark helpers.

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



)
     (cl-letf (((symbol-function 'romacs-agent--state-root) (lambda () root))
               ((symbol-function 'romacs-agent--runtime-root) (lambda () run)))
       (unwind-protect (progn ,@body)
         (when (cdr romacs-agent-store--db)
           (ignore-errors (sqlite-close (cdr romacs-agent-store--db))))
         (delete-directory root t)
         (delete-directory run t)))))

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
          (should restored)
          ;; A supervisor's endpoint alone does it too, by whatever name this system gives it.
          (delete-directory (romacs-agent--marks-dir) t)
          (setq restored nil)
          (let* ((id "aaaaaaaa-0000-4000-8000-000000000001") (endpoint (romacs-agent--host-socket id)))
            (make-directory (file-name-directory endpoint) t)
            (write-region "" nil endpoint nil 'silent)
            (romacs-agent--restore-at-startup)
            (should restored)
            (should (gethash id (romacs-agent--live-ids (list id))))))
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

(ert-deftest romacs-agent-store-reads-a-store-a-writer-left-open ()
  ;; A store an earlier build's writer still held, or left when killed:
  ;; its -wal not checkpointed, no -shm beside it.  Opened to read, its
  ;; rows in the -wal are read.
  (skip-unless (and (fboundp 'sqlite-available-p) (sqlite-available-p)))
  (let* ((from (make-temp-file "romacs-store-wal-" t))
         (to (make-temp-file "romacs-store-left-" t))
         (writer (sqlite-open (expand-file-name "sessions.sqlite" from))))
    (unwind-protect
        (progn
          (sqlite-pragma writer "journal_mode = WAL")
          (sqlite-pragma writer "wal_autocheckpoint = 0")
          (sqlite-execute writer "create table imported (session text primary key, at real) without rowid")
          (sqlite-execute writer "insert into imported values ('s', 1.0)")
          (dolist (name '("sessions.sqlite" "sessions.sqlite-wal"))
            (copy-file (expand-file-name name from) (expand-file-name name to)))
          (should-not (file-exists-p (expand-file-name "sessions.sqlite-shm" to)))
          (let ((db (sqlite-open (expand-file-name "sessions.sqlite" to) t)))
            (unwind-protect (should (equal (sqlite-select db "select session from imported") '(("s"))))
              (sqlite-close db))))
      (sqlite-close writer)
      (delete-directory from t)
      (delete-directory to t))))

(provide 'romacs-agent-store-tests)
;;; romacs-agent-store-tests.el ends here
