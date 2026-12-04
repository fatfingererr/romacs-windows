;;; romacs-agent-index.el --- Session summary rows from ring status and SQLite -*- lexical-binding: t; -*-
;; SPDX-License-Identifier: GPL-3.0-or-later
;; Maintainer: Thanos Apollo <public@thanosapollo.org>

;;; Commentary:
;; One keyed resolver (`romacs-agent-index-one') owns session row authority:
;; - Validated ring sessions (`host.json' with `ring: true', non-`notesOnly',
;;   matching `hostRun', and `status.json' harness matching `manifest.json')
;;   come directly from disk with zero SQLite reads.
;; - Every other session comes from its SQLite `sessions' row.
;;
;; Window selection (`romacs-agent-index-window') collects candidate IDs only
;; (Rust `status.json' sniff + `statx' order, plus SQLite covering indexes when
;; non-ring rows exist), resolves every ID through `romacs-agent-index-one',
;; runs one ancestor walk in Lisp, and fills until LIMIT visible rows or
;; exhaustion.

;;; Code:

(require 'cl-lib)
(require 'romacs-agent)
(require 'romacs-agent-store)

(declare-function romacs--agent-rows-candidates "crates/romacs-vm/src/prims/agent_log.rs"
                  (root exclude offset limit))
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

(defun romacs-agent-index--row-attention-p (row)
  "Whether resolved ROW needs user/board attention."
  (and (not (eql (nth 14 row) romacs-agent--inactive-settlement))
       (or (member (nth 8 row) '("starting" "running" "waiting-approval"))
           (eql (nth 21 row) 1)
           (nth 22 row))))

(defun romacs-agent-index--row-visible-p (row include-children include-settled)
  "Whether resolved ROW counts toward the visible recent window."
  (and (or include-children (null (romacs-agent-store-row-parent row)))
       (or include-settled (not (romacs-agent-store--row-settled-p row)))))

(defun romacs-agent-index-one (id)
  "Session ID's 23-element row: validated ring from disk, else SQLite."
  (if-let* ((row (romacs--agent-rows-one (romacs-agent--state-root) id)))
      (romacs-agent-store--as-asked row)
    (romacs-agent-store-row id)))

(defun romacs-agent-index-session (id)
  "The `romacs-agent' record for unloaded session ID, or nil."
  (when-let* ((row (romacs-agent-index-one id)))
    (romacs-agent-store--row-of row)))

(defun romacs-agent-index--add-ancestors (ids seen rows)
  "Walk ancestor chains starting at parent IDS via `romacs-agent-index-one'."
  (dolist (start ids)
    (let ((pid start))
      (while (and pid (not (gethash pid romacs-agent--sessions)) (not (gethash pid seen)))
        (if-let* ((row (romacs-agent-index-one pid)))
            (progn (puthash pid t seen)
                   (push row rows)
                   (setq pid (romacs-agent-store-row-parent row)))
          (setq pid nil)))))
  rows)

(defun romacs-agent-index--window-attention (ids seen)
  "Resolve attention candidate IDS via `romacs-agent-index-one' plus ancestors."
  (let ((rows nil) (parents nil) (checked (make-hash-table :test #'equal)))
    (dolist (id ids)
      (unless (or (gethash id romacs-agent--sessions) (gethash id checked))
        (puthash id t checked)
        (when-let* ((row (romacs-agent-index-one id))
                    ((romacs-agent-index--row-attention-p row)))
          (puthash id t seen)
          (push row rows)
          (when-let* ((pid (romacs-agent-store-row-parent row)))
            (push pid parents)))))
    (romacs-agent-index--add-ancestors parents seen rows)))

(defun romacs-agent-index--window-fill (root loaded limit first include-children include-settled seen rows)
  "Merge disk and SQLite recent ID streams until LIMIT visible rows or exhaustion."
  (let* ((batch (max (* limit 2) 32))
         (disk-buf (plist-get first :recent))
         (disk-off (length disk-buf))
         (disk-more (or (plist-get first :more) 0))
         (use-sql (plist-get first :has-non-ring))
         (sql-res (and use-sql (romacs-agent-store-recent-ids batch include-children include-settled)))
         (sql-buf (car sql-res)) (sql-more (cdr sql-res))
         (sql-last (car (last sql-buf)))
         (visible 0))
    (while (< visible limit)
      (when (and (null disk-buf) (> disk-more 0))
        (let ((next (romacs--agent-rows-candidates root loaded disk-off batch)))
          (setq disk-buf (plist-get next :recent)
                disk-off (+ disk-off (length disk-buf))
                disk-more (or (plist-get next :more) 0))))
      (when (and (null sql-buf) sql-more sql-last)
        (let ((next (romacs-agent-store-recent-ids
                     batch include-children include-settled (cdr sql-last) (car sql-last))))
          (setq sql-buf (car next) sql-more (cdr next) sql-last (car (last sql-buf)))))
      (let ((id (cond ((and disk-buf sql-buf)
                       (if (>= (cdar disk-buf) (cdar sql-buf)) (car (pop disk-buf)) (car (pop sql-buf))))
                      (disk-buf (car (pop disk-buf)))
                      (sql-buf (car (pop sql-buf))))))
        (if (null id)
            (setq visible limit)
          (unless (or (gethash id romacs-agent--sessions) (gethash id seen))
            (puthash id t seen)
            (when-let* ((row (romacs-agent-index-one id))
                        ((romacs-agent-index--row-visible-p row include-children include-settled)))
              (push row rows)
              (cl-incf visible))))))
    (cons rows (if (or disk-buf (> disk-more 0) sql-buf sql-more) 1 0))))

(defun romacs-agent-index-window (limit &optional include-children include-settled)
  "Read attention rows (plus ancestors) and LIMIT visible newest roots through
the single keyed resolver `romacs-agent-index-one'.  Return (:rows :more :total)."
  (let* ((root (romacs-agent--state-root))
         (loaded (romacs-agent-index--loaded-ids))
         (batch (max (* limit 2) 32))
         (first (romacs--agent-rows-candidates root loaded 0 batch))
         (seen (make-hash-table :test #'equal :size batch))
         (attn-ids (append (plist-get first :attention)
                           (when (plist-get first :has-non-ring)
                             (romacs-agent-store-attention-ids))))
         (attn-rows (romacs-agent-index--window-attention attn-ids seen)))
    (pcase-let ((`(,rows . ,more)
                 (romacs-agent-index--window-fill
                  root loaded limit first include-children include-settled seen attn-rows)))
      (list :rows (romacs-agent-index--sort-desc rows)
            :more more
            :total (or (plist-get first :total) 0)))))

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
            (when-let* ((resolved (if parent (romacs-agent-index-one (car row)) row))
                        ((or (null parent) (equal (romacs-agent-store-row-parent resolved) parent))))
              (push resolved rows))))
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
