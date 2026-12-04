;;; romacs-agent-index.el --- Session summary rows read from disk without SQLite -*- lexical-binding: t; -*-
;; SPDX-License-Identifier: GPL-3.0-or-later
;; Maintainer: Thanos Apollo <public@thanosapollo.org>

;;; Commentary:
;; Reads session summary rows directly from session directories
;; (`manifest.json' plus optional `status.json' and `cancelled'/`journal.jsonl')
;; through the Rust `romacs--agent-rows-*' primitives, with no SQLite on the
;; board, summary, service, or tools read paths.
;;
;; Initial unfiltered board opens use `romacs-agent-index-window', which orders
;; session directories by `statx' mtime (`status.json' falling back to
;; `manifest.json') and reads manifests only for the visible window.

;;; Code:

(require 'cl-lib)
(require 'romacs-agent)

(declare-function romacs--agent-rows-window "crates/romacs-vm/src/prims/agent_log.rs"
                  (root limit exclude include-children include-settled))
(declare-function romacs--agent-rows-all "crates/romacs-vm/src/prims/agent_log.rs"
                  (root parent exclude))
(declare-function romacs--agent-rows-one "crates/romacs-vm/src/prims/agent_log.rs"
                  (root id))
(declare-function romacs--agent-rows-ids "crates/romacs-vm/src/prims/agent_log.rs"
                  (root prefix))
(declare-function romacs--agent-rows-since "crates/romacs-vm/src/prims/agent_log.rs"
                  (root place))
(declare-function romacs--agent-rows-requested "crates/romacs-vm/src/prims/agent_log.rs"
                  (root parent request exclude))
(declare-function romacs-agent-store-quiet-p "romacs-agent-store" (dir))

(defvar romacs-agent-store--settlements)

(defun romacs-agent-index-parent (row)
  "The id of the session that delegated the one ROW represents, or nil."
  (nth 7 row))

(defun romacs-agent-index--unsupervised-p (row)
  "Whether ROW claims an active supervisor whose socket is gone."
  (and (member (nth 8 row) '("starting" "running" "waiting-approval"))
       (not (gethash (car row) romacs-agent--sessions))
       (not (file-exists-p (romacs-agent--host-socket (car row))))))

(defun romacs-agent-index--as-asked (row)
  "ROW with any pending in-memory settlement overlaid."
  (if-let* (((boundp 'romacs-agent-store--settlements))
            (fields (gethash (car row) romacs-agent-store--settlements)))
      (let ((copy (copy-sequence row)))
        (pcase-let ((`(,seen ,settled ,resume) fields))
          (setf (nth 13 copy) seen (nth 14 copy) settled (nth 20 copy) resume))
        copy)
    row))

(defun romacs-agent-index--session (row)
  "The `romacs-agent' record projected from 23-element ROW alone."
  (pcase-let* ((`(,id ,dir ,harness ,provider ,model ,title ,cwd ,parent ,state ,last ,cost
                  ,input ,done ,seen ,settled ,effort ,plan ,mode ,used ,window ,resume
                  ,failed ,offer)
                row)
               (session (romacs-agent--make
                         :id id :dir dir :harness (intern harness) :provider provider
                         :model model :title title :cwd cwd
                         :options (append (and parent (list :parent parent))
                                          (and effort (list :effort effort))
                                          (and (eql plan 1) (list :plan t))
                                          (and resume (list :resume-at resume)))
                         :state (intern (or state "detached")) :last-time last :cost cost
                         :input-seq input :done-seq (or done 0) :seen-seq seen
                         :settled-seq settled :failed (eql failed 1) :permission-mode mode
                         :context-used used :context-window window :plan-offer offer)))
    (when (romacs-agent-index--unsupervised-p row)
      (setf (romacs-agent-state session) (romacs-agent--unsupervised-state session)))
    session))

(defun romacs-agent-index--loaded-ids ()
  "The list of session ids currently loaded in this process."
  (hash-table-keys romacs-agent--sessions))

(defun romacs-agent-index-one (id)
  "Session ID's 23-element row read from disk, or nil when absent."
  (when-let* ((row (romacs--agent-rows-one (romacs-agent--state-root) id)))
    (romacs-agent-index--as-asked row)))

(defun romacs-agent-index-session (id)
  "The `romacs-agent' record for unloaded session ID from disk, or nil."
  (when-let* ((row (romacs-agent-index-one id)))
    (romacs-agent-index--session row)))

(defun romacs-agent-index-window (limit &optional include-children include-settled)
  "Scan the newest LIMIT matching unloaded rows ordered by `statx' mtime.
Returns (:rows ROWS :more N :total TOTAL :scanned-files M)."
  (let* ((res (romacs--agent-rows-window
               (romacs-agent--state-root) limit (romacs-agent-index--loaded-ids)
               include-children include-settled))
         (rows (mapcar #'romacs-agent-index--as-asked (plist-get res :rows))))
    (plist-put (copy-sequence res) :rows rows)))

(defun romacs-agent-index-unloaded (&optional parent)
  "All unloaded session rows newest first; with PARENT, only its children."
  (mapcar #'romacs-agent-index--as-asked
          (romacs--agent-rows-all (romacs-agent--state-root) parent
                                  (romacs-agent-index--loaded-ids))))

(defun romacs-agent-index-unloaded-sessions (&optional parent)
  "All unloaded `romacs-agent' records newest first; with PARENT, its children."
  (mapcar #'romacs-agent-index--session (romacs-agent-index-unloaded parent)))

(defun romacs-agent-index-ids ()
  "Hash table of all recorded session ids on disk, using `statx' only."
  (let* ((ids (romacs--agent-rows-ids (romacs-agent--state-root) nil))
         (table (make-hash-table :test #'equal :size (length ids))))
    (dolist (id ids) (puthash id t table))
    table))

(defun romacs-agent-index-listed-p (dir)
  "Whether session directory DIR has a readable `manifest.json'."
  (file-readable-p (expand-file-name "manifest.json" dir)))

(defun romacs-agent-index-prefixed-ids (short)
  "Recorded session ids on disk beginning with SHORT, using `statx' only."
  (romacs--agent-rows-ids (romacs-agent--state-root) short))

(defun romacs-agent-index-since (place)
  "(IDS . NEXT-PLACE): ids whose `status.json' or `manifest.json' mtime
advanced past PLACE, using `statx' only."
  (romacs--agent-rows-since (romacs-agent--state-root) place))

(defun romacs-agent-index-requested (parent request)
  "Id of the newest unloaded session matching PARENT and REQUEST, or nil."
  (romacs--agent-rows-requested (romacs-agent--state-root) parent request
                                (romacs-agent-index--loaded-ids)))

(defun romacs-agent-index-quiet-p (dir)
  "Whether DIR's session wants nothing now: `status.json' plus `manifest.json'
for ring hosts (no SQLite), delegating to `romacs-agent-store-quiet-p' for
non-ring sessions."
  (let ((status (romacs-agent--dir-status dir)))
    (cond
     ((and status (romacs-agent--status-active-p status)) nil)
     ((and status (equal (gethash "state" status) "idle"))
      (let* ((manifest (romacs-agent--read-json (expand-file-name "manifest.json" dir)))
             (settled (and manifest (gethash "settledSeq" manifest))))
        (if (eql settled romacs-agent--inactive-settlement)
            'settled
          (or (gethash "seq" status) 0))))
     (status nil)
     ((fboundp 'romacs-agent-store-quiet-p)
      (romacs-agent-store-quiet-p dir)))))

(setq romacs-agent-listed-p #'romacs-agent-index-listed-p
      romacs-agent-prefixed-ids #'romacs-agent-index-prefixed-ids
      romacs-agent-rows-since #'romacs-agent-index-since
      romacs-agent-listed-ids #'romacs-agent-index-ids
      romacs-agent-quiet-p #'romacs-agent-index-quiet-p)
(add-hook 'romacs-agent-requested-functions #'romacs-agent-index-requested)

(provide 'romacs-agent-index)
;;; romacs-agent-index.el ends here
