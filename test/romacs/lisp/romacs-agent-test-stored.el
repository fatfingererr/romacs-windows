;;; romacs-agent-test-stored.el --- Sessions as a chat finds them, for tests -*- lexical-binding: t; -*-
;; SPDX-License-Identifier: GPL-3.0-or-later
;; Maintainer: Thanos Apollo <public@thanosapollo.org>

;;; Commentary:
;; A chat draws a session from SQLite: its records there and its
;; finished turns' rows written, as the move to SQLite and the workers
;; that write turn rows leave it.  Tests that write a session's journal
;; make it so before its chat is drawn.

;;; Code:

(require 'cl-lib)
(require 'romacs-agent)
(require 'romacs-agent-events)
(require 'romacs-agent-turns)

(defmacro romacs-agent-test-with-store (&rest body)
  "BODY with a sessions database of its own, in a state root of its own:
no session's records or turns seen before it are taken for its own."
  (declare (indent 0))
  `(let* ((store-root (file-name-as-directory (make-temp-file "romacs-store-" t)))
          (process-environment (cons (concat "XDG_STATE_HOME=" store-root) process-environment))
          (romacs-agent-store--db nil) (romacs-agent-turns--made nil)
          (romacs-agent-events--made nil) (romacs-agent-events--imported (make-hash-table :test #'equal)))
     (unwind-protect (progn ,@body)
       (when (cdr romacs-agent-store--db) (ignore-errors (sqlite-close (cdr romacs-agent-store--db))))
       (delete-directory store-root t))))

(defun romacs-agent-test-stored (session)
  "Make SESSION as a chat finds it: its journal's records in SQLite (the
journal kept) and its finished turns' rows written, as a worker writes
them.  Non-nil when its records are in SQLite."
  ;; Its id may have been another test's session's, imported elsewhere.
  (remhash (romacs-agent-id session) romacs-agent-events--imported)
  (when (romacs-agent-events-import session t)
    ;; Its disk row, which a chat restored shows it from.
    (romacs-agent-test-write-row session)
    (romacs-agent-turns-fill session)
    t))

(defun romacs-agent-test-write-row (session &optional state)
  "Write `manifest.json' and `status.json' for SESSION into its state directory.
Creates the directory if absent; STATE overrides SESSION's state when non-nil."
  (let* ((id (romacs-agent-id session))
         (dir (expand-file-name id (romacs-agent--state-root)))
         (options (romacs-agent-options session))
         (opts (make-hash-table :test #'equal))
         (manifest (make-hash-table :test #'equal))
         (status (make-hash-table :test #'equal))
         (st (or state (romacs-agent-state session) 'idle)))
    (make-directory dir t)
    (setf (romacs-agent-dir session) dir)
    (when-let* ((v (plist-get options :parent))) (puthash "parent" v opts))
    (when-let* ((v (plist-get options :effort))) (puthash "effort" v opts))
    (when-let* ((v (plist-get options :model))) (puthash "model" v opts))
    (when-let* ((v (plist-get options :request))) (puthash "request" v opts))
    (when (plist-get options :plan) (puthash "plan" t opts))
    (puthash "id" id manifest)
    (puthash "harness" (symbol-name (or (romacs-agent-harness session) 'claude)) manifest)
    (puthash "provider" (or (romacs-agent-provider session)
                            (symbol-name (or (romacs-agent-harness session) 'claude)))
             manifest)
    (when-let* ((v (romacs-agent-title session))) (puthash "title" v manifest))
    (when-let* ((v (romacs-agent-cwd session))) (puthash "cwd" v manifest))
    (when-let* ((v (romacs-agent-seen-seq session))) (puthash "seenSeq" v manifest))
    (when-let* ((v (romacs-agent-settled-seq session))) (puthash "settledSeq" v manifest))
    (when-let* ((v (plist-get options :resume-at))) (puthash "resumeAt" v manifest))
    (puthash "options" opts manifest)
    (romacs-agent--write-json (expand-file-name "manifest.json" dir) manifest)
    (puthash "state" (pcase st ('waiting-approval "ask") ('ended "exited") (_ (symbol-name st))) status)
    (puthash "harness" (symbol-name (or (romacs-agent-harness session) 'claude)) status)
    (puthash "hostRun" "test-run" status)
    (puthash "seq" (or (romacs-agent-input-seq session) (romacs-agent-done-seq session) 0) status)
    (when-let* ((v (romacs-agent-input-seq session))) (puthash "turnSeq" v status))
    (puthash "doneSeq" (or (romacs-agent-done-seq session) 0) status)
    (when-let* ((v (romacs-agent-model session))) (puthash "model" v status))
    (when-let* ((v (romacs-agent-last-time session))) (puthash "updated" v status))
    (when-let* ((v (romacs-agent-cost session))) (puthash "cost" v status))
    (when-let* ((v (romacs-agent-permission-mode session))) (puthash "permissionMode" v status))
    (when-let* ((v (romacs-agent-context-used session))) (puthash "contextUsed" v status))
    (when-let* ((v (romacs-agent-context-window session))) (puthash "contextWindow" v status))
    (when-let* ((v (romacs-agent-plan-offer session))) (puthash "planOffer" v status))
    (puthash "failed" (if (romacs-agent-failed session) "failed" :null) status)
    (romacs-agent--write-json (expand-file-name "host.json" dir)
                              (romacs-mcp--object "ring" t "hostRun" "test-run"))
    (romacs-agent--write-json (expand-file-name "status.json" dir) status)
    dir))

(provide 'romacs-agent-test-stored)
;;; romacs-agent-test-stored.el ends here
