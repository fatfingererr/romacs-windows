;;; romacs-agent-index.el --- Session summary rows from ring status and SQLite -*- lexical-binding: t; -*-
;; SPDX-License-Identifier: GPL-3.0-or-later
;; Maintainer: Thanos Apollo <public@thanosapollo.org>

;;; Commentary:
;; Reads session summary rows under one exact two-source rule:
;; - Validated ring sessions (`status.json' matching `manifest.json' harness and
;;   `host.json' hostRun) come directly from disk via Rust `romacs--agent-rows-*'
;;   primitives, with zero SQLite reads.
;; - Every other session (Codex, agy, pre-ring legacy, or stale ring status)
;;   comes from its SQLite `sessions' row through `romacs-agent-store'.
;;
;; Initial unfiltered board opens use `romacs-agent-index-window', which returns
;; every row needing attention (plus its ancestors, even settled) followed by the
;; newest LIMIT non-settled roots from both sources.

;;; Code:

(require 'cl-lib)
(require 'romacs-agent)
(require 'romacs-agent-store)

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

(defun romacs-agent-index--loaded-ids ()
  "The list of session ids currently loaded in this process."
  (hash-table-keys romacs-agent--sessions))

(defun romacs-agent-index--sort-desc (rows)
  "Return ROWS sorted newest first by `last_time' (column 9), breaking ties by id."
  (sort (copy-sequence rows)
        (lambda (a b)
          (let ((ta (or (nth 9 a) 0)) (tb (or (nth 9 b) 0)))
            (if (= ta tb) (string> (car a) (car b)) (> ta tb))))))

(defun romacs-agent-index--add-ancestors (ids seen rows)
  "Resolve ancestor chains starting at parent IDS into ROWS, tracking SEEN."
  (dolist (start ids)
    (let ((pid start))
      (while (and pid (not (gethash pid romacs-agent--sessions)) (not (gethash pid seen)))
        (if-let* ((row (romacs-agent-index-one pid)))
            (progn (puthash pid t seen)
                   (push row rows)
                   (setq pid (romacs-agent-store-row-parent row)))
          (setq pid nil)))))
  rows)

(defun romacs-agent-index-one (id)
  "Session ID's 23-element row: validated ring from disk, else SQLite."
  (if-let* ((row (romacs--agent-rows-one (romacs-agent--state-root) id)))
      (romacs-agent-store--as-asked row)
    (romacs-agent-store-row id)))

(defun romacs-agent-index-session (id)
  "The `romacs-agent' record for unloaded session ID, or nil."
  (when-let* ((row (romacs-agent-index-one id)))
    (romacs-agent-store--row-of row)))

(defun romacs-agent-index-window (limit &optional include-children include-settled)
  "Read attention rows (plus ancestors) and newest LIMIT matching roots.
Ring rows come from disk (0 SQLite when no legacy rows exist); legacy rows
come from `romacs-agent-store-window-rows'.  Return (:rows :more :total
:scanned-files)."
  (let* ((res (romacs--agent-rows-window
               (romacs-agent--state-root) limit (romacs-agent-index--loaded-ids)
               include-children include-settled))
         (disk (mapcar #'romacs-agent-store--as-asked (plist-get res :rows)))
         (legacy (or (plist-get res :legacy-count) 0))
         (missing (plist-get res :missing-parents))
         (more (or (plist-get res :more) 0)))
    (if (and (eql legacy 0) (null missing))
        (list :rows disk :more more :total (plist-get res :total)
              :scanned-files (plist-get res :scanned-files))
      (let* ((seen (make-hash-table :test #'equal :size (+ (length disk) limit)))
             (rows nil))
        (dolist (row disk) (puthash (car row) t seen) (push row rows))
        (setq rows (romacs-agent-index--add-ancestors missing seen rows))
        (when (> legacy 0)
          (pcase-let ((`(,sql-rows . ,sql-more)
                       (romacs-agent-store-window-rows limit seen include-children include-settled)))
            (let (sql-parents)
              (dolist (row sql-rows)
                (unless (gethash (car row) seen)
                  (puthash (car row) t seen)
                  (push row rows)
                  (when-let* ((pid (romacs-agent-store-row-parent row)))
                    (push pid sql-parents))))
              (setq rows (romacs-agent-index--add-ancestors sql-parents seen rows)))
            (when sql-more (setq more (max 1 (1+ more))))))
        (list :rows (romacs-agent-index--sort-desc rows) :more more
              :total (plist-get res :total) :scanned-files (plist-get res :scanned-files))))))

(defun romacs-agent-index-unloaded (&optional parent)
  "All unloaded session rows newest first; with PARENT, only its children."
  (let* ((res (romacs--agent-rows-all (romacs-agent--state-root) parent
                                      (romacs-agent-index--loaded-ids)))
         (disk (mapcar #'romacs-agent-store--as-asked (plist-get res :rows)))
         (legacy (or (plist-get res :legacy-count) 0)))
    (if (eql legacy 0)
        disk
      (let ((seen (make-hash-table :test #'equal :size (length disk)))
            (rows (nreverse disk)))
        (dolist (row rows) (puthash (car row) t seen))
        (dolist (row (romacs-agent-store-unloaded-rows parent))
          (unless (gethash (car row) seen)
            (puthash (car row) t seen)
            (push row rows)))
        (romacs-agent-index--sort-desc rows)))))

(defun romacs-agent-index-unloaded-sessions (&optional parent)
  "All unloaded `romacs-agent' records newest first; with PARENT, its children."
  (mapcar #'romacs-agent-store--row-of (romacs-agent-index-unloaded parent)))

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

(defun romacs-agent-index--sqlite-stamp ()
  "Modification-time pair of `sessions.sqlite' and its WAL file, or nil."
  (let* ((file (romacs-agent-store--file))
         (a (file-attributes file))
         (w (and a (file-attributes (concat file "-wal")))))
    (when a
      (cons (file-attribute-modification-time a)
            (and w (file-attribute-modification-time w))))))

(defun romacs-agent-index-since (place)
  "(IDS . NEXT-PLACE): ids whose disk files (`status.json', `manifest.json',
`stopped', `cancelled') or SQLite row advanced past PLACE.
Avoids opening `sessions.sqlite' unless it is already open or its mtime changed."
  (let* ((disk-place (car place))
         (sql-state (cdr place))
         (disk-res (romacs--agent-rows-since (romacs-agent--state-root) disk-place))
         (stamp (romacs-agent-index--sqlite-stamp))
         (sql-res
          (cond
           ((null stamp) nil)
           ((null place)
            (when (cdr romacs-agent-store--db)
              (romacs-agent-store-rows-since nil)))
           ((equal stamp (car sql-state))
            (cons nil (cdr sql-state)))
           (t
            (romacs-agent-store-rows-since (cdr sql-state)
                                           (when (consp disk-place) (- (car disk-place) 2))))))
         (ids (delete-dups (append (car disk-res) (car sql-res)))))
    (cons ids (cons (cdr disk-res) (and stamp (cons stamp (cdr sql-res)))))))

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
     (t (romacs-agent-store-quiet-p dir)))))

(setq romacs-agent-listed-p #'romacs-agent-index-listed-p
      romacs-agent-prefixed-ids #'romacs-agent-index-prefixed-ids
      romacs-agent-rows-since #'romacs-agent-index-since
      romacs-agent-listed-ids #'romacs-agent-index-ids
      romacs-agent-quiet-p #'romacs-agent-index-quiet-p)
(add-hook 'romacs-agent-requested-functions #'romacs-agent-index-requested)

(provide 'romacs-agent-index)
;;; romacs-agent-index.el ends here
