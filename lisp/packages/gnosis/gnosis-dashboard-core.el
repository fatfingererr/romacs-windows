;;; gnosis-dashboard-core.el --- Shared machinery of Gnosis dashboard views  -*- lexical-binding: t; -*-
;; Maintainer: Thanos Apollo <public@thanosapollo.org>

;; Copyright (C) 2023-2026  Free Software Foundation, Inc.

;; Author: Thanos Apollo <public@thanosapollo.org>
;; Keywords: extensions
;; URL: https://thanosapollo.org/projects/gnosis

;; This program is free software; you can redistribute it and/or modify
;; it under the terms of the GNU General Public License as published by
;; the Free Software Foundation, either version 3 of the License, or
;; (at your option) any later version.

;; This program is distributed in the hope that it will be useful,
;; but WITHOUT ANY WARRANTY; without even the implied warranty of
;; MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.  See the
;; GNU General Public License for more details.

;; You should have received a copy of the GNU General Public License
;; along with this program.  If not, see <https://www.gnu.org/licenses/>.

;;; Commentary:

;; Buffer ownership, command guards, navigation history, marks and the
;; native table plumbing shared by every dashboard view.

;;; Code:

(require 'gnosis)
(require 'gnosis-db)
(require 'gnosis-logical-day)
(require 'gnosis-tags)
(require 'gnosis-links)
(require 'gnosis-tl)
(require 'gnosis-nodes)
(require 'gnosis-study)
(require 'keymap-popup)

(declare-function gnosis-dashboard "gnosis-dashboard" ())
(declare-function gnosis-dashboard-history "gnosis-dashboard" (&optional history))
(declare-function gnosis-dashboard-output-themata "gnosis-dashboard-themata"
                  (thema-ids &optional restore-id))
(declare-function gnosis-dashboard--output-themata "gnosis-dashboard-themata" (thema-ids))
(declare-function gnosis-dashboard-output-tags "gnosis-dashboard-tags" (&optional tags))
(declare-function gnosis-dashboard-output-nodes "gnosis-dashboard-nodes" (&optional node-ids))
(declare-function gnosis-dashboard-nodes--data "gnosis-dashboard-nodes" (&optional node-ids))

(defvar gnosis-dashboard-timer-delay 0.01)

(defvar gnosis-dashboard-buffer-name "*Gnosis Dashboard*"
  "Name of gnosis-dashboard buffer.")

(defvar-local gnosis-dashboard--buffer-owner nil
  "Kind of view owning this buffer, or nil for an unrelated buffer.")

(defun gnosis-dashboard--buffer (&optional history)
  "Return the owned dashboard buffer, or the history buffer if HISTORY.
Refuse to reuse unrelated or file-visiting buffers with the same name."
  (let* ((name (if history "*Gnosis History*" gnosis-dashboard-buffer-name))
         (buffer (get-buffer name)))
    (when (and buffer
               (not (with-current-buffer buffer
                      (and (not buffer-file-name)
                           (eq gnosis-dashboard--buffer-owner
                               (if history 'history 'dashboard))
                           (if history
                               (memq major-mode '(tabulated-list-mode
                                                  gnosis-dashboard-history-mode))
                             (memq major-mode
                                   '(gnosis-dashboard-mode
                                     gnosis-dashboard-themata-mode
                                     gnosis-dashboard-tags-mode
                                     gnosis-dashboard-nodes-mode)))))))
      (user-error "Buffer %s is not a Gnosis view; rename it first" name))
    (or buffer (generate-new-buffer name))))

(defvar-local gnosis-dashboard--current
  '(:type nil)
  "Current dashboard view to return to after edits.")

(defvar-local gnosis-dashboard--selected-ids nil
  "Selected IDs in this dashboard buffer.")



(defvar-local gnosis-dashboard--history nil
  "Stack of previous views owned by this dashboard buffer.")
(put 'gnosis-dashboard--history 'permanent-local t)

(defvar-local gnosis-dashboard-themata-current-ids nil
  "Current thema IDs, including rows awaiting progressive rendering.")

(defvar-local gnosis-dashboard-nodes-current-ids nil
  "Current list of node IDs being displayed.")

(defvar-local gnosis-dashboard-tags-current nil
  "Current list of tags being displayed.")

(defvar-local gnosis-dashboard--link-issues nil
  "Count of link issues, computed on dashboard load.")

(defvar-local gnosis-dashboard--link-audit nil
  "Private builder owned by the current automatic link audit.")

(defvar-local gnosis-dashboard--load-generation 0
  "Generation counter to cancel stale work in this buffer.")
(put 'gnosis-dashboard--load-generation 'permanent-local t)

(defvar-local gnosis-dashboard--timer nil
  "Timer owned by the current dashboard view.")

(defvar-local gnosis-dashboard--pending-entries nil
  "Unrendered suffix of this view's collection.
The rendered prefix is `tabulated-list-entries'.  Callbacks never retain
mutable tails of that prefix.  Mutations settle this suffix first.")

(defvar-local gnosis-dashboard--database nil
  "Database connection that produced the current view.")


(defun gnosis-dashboard--push-current-view (&optional view)
  "Push VIEW or the current list view onto navigation history."
  (let* ((snapshot (or view
                       (pcase major-mode
                         ('gnosis-dashboard-themata-mode
                          (cons 'themata gnosis-dashboard-themata-current-ids))
                         ('gnosis-dashboard-nodes-mode
                          (cons 'nodes gnosis-dashboard-nodes-current-ids))
                         ('gnosis-dashboard-tags-mode
                          (cons 'tags gnosis-dashboard-tags-current)))))
         (items (cdr snapshot)))
    ;; Global searches may start in an obsolete collection.  Do not retain
    ;; its IDs as a route back into the replacement database.
    (when (and (or view items)
               (or view (eq gnosis-dashboard--database gnosis-db)))
      (push (list :type (car snapshot)
                  :database gnosis-db
                  :id (when (derived-mode-p 'tabulated-list-mode)
                        (tabulated-list-get-id))
                  :items (copy-sequence items))
            gnosis-dashboard--history))))

(defun gnosis-dashboard--goto-id (id)
  "Move point to dashboard row ID when it is present."
  (when id
    (goto-char (point-min))
    (while (and (not (eobp))
                (not (equal (tabulated-list-get-id) id)))
      (forward-line 1))
    (equal (tabulated-list-get-id) id)))

(defun gnosis-dashboard--restore-view (view)
  "Restore dashboard VIEW from navigation history."
  (unless (eq (plist-get view :database) gnosis-db)
    (user-error "Dashboard history belongs to another database"))
  (let ((id (plist-get view :id))
        (items (plist-get view :items)))
    (pcase-exhaustive (plist-get view :type)
      ('themata (gnosis-dashboard-output-themata items id))
      ('nodes
       (gnosis-dashboard-output-nodes items)
       (gnosis-dashboard--goto-id id))
      ('tags
       (gnosis-dashboard-output-tags items)
       (gnosis-dashboard--goto-id id)))))

(defun gnosis-dashboard--back ()
  "Restore the previous dashboard view, or open the main dashboard."
  (gnosis-dashboard--command-owner)
  (if gnosis-dashboard--history
      (let ((view (car gnosis-dashboard--history)))
        (gnosis-dashboard--restore-view view)
        (setq gnosis-dashboard--history (cdr gnosis-dashboard--history)))
    (gnosis-dashboard)))

(defun gnosis-dashboard-return (&optional current-values)
  "Return to the current dashboard view.
When non-nil, CURRENT-VALUES is a plist whose `:type' selects the view."
  (interactive)
  (let ((current-values (or current-values gnosis-dashboard--current)))
    (pcase (plist-get current-values :type)
      ('themata
       (gnosis-dashboard-output-themata
        gnosis-dashboard-themata-current-ids))
      ('tags
       (gnosis-dashboard-output-tags))
      ('history
       (gnosis-dashboard-history)))))

(defun gnosis-dashboard--command-owner (&optional owner)
  "Capture the current row command owner, or revalidate OWNER.
An owner is (BUFFER MODE GENERATION DATABASE).  Refuse stale projections
without opening a replacement database or changing the view."
  (let ((owner (or owner
                   (list (current-buffer) major-mode
                         gnosis-dashboard--load-generation
                         gnosis-dashboard--database))))
    (unless (and (not buffer-file-name)
                 (eq (car owner) (current-buffer))
                 (memq major-mode '(gnosis-dashboard-themata-mode
                                    gnosis-dashboard-tags-mode
                                    gnosis-dashboard-nodes-mode))
                 (eq (nth 1 owner) major-mode)
                 (eql (nth 2 owner) gnosis-dashboard--load-generation)
                 (eq (nth 3 owner) gnosis-dashboard--database)
                 (eq gnosis-dashboard--database gnosis-db)
                 (gnosis-sqlite-live-p gnosis-db))
      (user-error "Dashboard view changed; refresh before retrying"))
    owner))

(defvar-keymap gnosis-dashboard-table-map
  :doc "Native table commands guarded by the collection lifetime."
  :parent tabulated-list-mode-map
  "<remap> <tabulated-list-sort>" #'gnosis-dashboard--sort
  "<remap> <tabulated-list-col-sort>" #'gnosis-dashboard--col-sort
  "<remap> <tabulated-list-widen-current-column>" #'gnosis-dashboard--widen-column
  "<remap> <tabulated-list-narrow-current-column>" #'gnosis-dashboard--narrow-column)

(keymap-popup-define gnosis-dashboard-common-map
  :parent gnosis-dashboard-table-map
  :group "Common"
  "g" ("Refresh" gnosis-dashboard-return :stay-open t)
  :group "Mark"
  "m" ("Toggle mark" gnosis-dashboard-mark-toggle :stay-open t)
  "M" ("Mark all" gnosis-dashboard-mark-all :stay-open t)
  "u" ("Unmark" gnosis-dashboard-unmark :stay-open t)
  "U" ("Unmark all" gnosis-dashboard-unmark-all :stay-open t))

(defun gnosis-dashboard--cancel-load (&optional keep-generation)
  "Retire this view's timer and any unrendered entries.
KEEP-GENERATION preserves commands when only completing the same rendering."
  (when (timerp gnosis-dashboard--timer)
    (cancel-timer gnosis-dashboard--timer))
  (setq gnosis-dashboard--timer nil
        gnosis-dashboard--link-audit nil
        gnosis-dashboard--pending-entries nil)
  (unless keep-generation
    (cl-incf gnosis-dashboard--load-generation)))

(defun gnosis-dashboard-sort-total-themata (entry1 entry2)
  "Sort function for the total themata column, for ENTRY1 and ENTRY2."
  (let ((total1 (string-to-number (elt (cadr entry1) 1)))
        (total2 (string-to-number (elt (cadr entry2) 1))))
    (< total1 total2)))

(defun gnosis-dashboard--protect-rendering (kind)
  "Guard native rendering and retained reverts for this view of KIND.
The native groups callback runs before sorting or erasing; return nil to
keep the ordinary ungrouped table.  A row-printer check would be too late."
  (let ((buffer (current-buffer))
        (mode major-mode)
        check)
    (setq check
          (lambda (&rest _)
            (unless (and (eq buffer (current-buffer))
                         (eq mode major-mode)
                         (eq check tabulated-list-groups)
                         (eq kind gnosis-dashboard--buffer-owner)
                         (not buffer-file-name))
              (user-error "Collection view changed; reopen it first"))
            nil))
    (setq-local tabulated-list-groups check)
    (add-function :before (local 'revert-buffer-function) check))
  (add-hook 'after-set-visited-file-name-hook
            #'gnosis-dashboard--retire-file-view nil t))

(defun gnosis-dashboard--check-rendering ()
  "Refuse native commands before they change a retired view's state."
  (unless (functionp tabulated-list-groups)
    (user-error "Open a Gnosis collection first"))
  (funcall tabulated-list-groups))

(defun gnosis-dashboard--sort (&optional column)
  "Sort by native COLUMN, after checking the collection lifetime."
  (interactive "P")
  (gnosis-dashboard--check-rendering)
  (tabulated-list-sort column))

(defun gnosis-dashboard--col-sort (event)
  "Sort the native header at EVENT in its owned window."
  (interactive "e")
  (with-current-buffer (window-buffer (posn-window (event-start event)))
    (gnosis-dashboard--check-rendering)
    (tabulated-list-col-sort event)))

(defun gnosis-dashboard--widen-column (count)
  "Widen the native column by COUNT after checking the view."
  (interactive "p")
  (gnosis-dashboard--check-rendering)
  (tabulated-list-widen-current-column count))

(defun gnosis-dashboard--narrow-column (count)
  "Narrow the native column by COUNT after checking the view."
  (interactive "p")
  (gnosis-dashboard--widen-column (- count)))

(defun gnosis-dashboard--retire-file-view ()
  "Retire collection authority after a visited filename change.
Detaching the file must not revive the former database or selection."
  (gnosis-dashboard--cancel-load)
  (setq gnosis-dashboard--buffer-owner nil
        gnosis-dashboard--database nil
        gnosis-dashboard--selected-ids nil))

(defun gnosis-dashboard--refresh-entries ()
  "Read current collection data before native revert redraws the table.
Preserve the selected membership and sort key.  Retire pending rows only
once the fresh query succeeds, so canceled callbacks cannot append stale data."
  (gnosis-dashboard--check-rendering)
  (let* ((database (gnosis--ensure-db))
         (entries
          (pcase major-mode
            ('gnosis-dashboard-themata-mode
             (gnosis-dashboard--output-themata
              gnosis-dashboard-themata-current-ids))
            ('gnosis-dashboard-tags-mode
             (let ((counts (make-hash-table :test 'equal)))
               (pcase-dolist (`(,tag ,count)
                             (gnosis-sqlite-select
                              database "SELECT tag, COUNT(*) FROM thema_tag GROUP BY tag"))
                 (puthash tag count counts))
               (cl-loop for tag in gnosis-dashboard-tags-current
                        for count = (gethash tag counts)
                        when count
                        collect (list tag (vector tag (number-to-string count))))))
            ('gnosis-dashboard-nodes-mode
             (when gnosis-dashboard-nodes-current-ids
               (gnosis-dashboard-nodes--data gnosis-dashboard-nodes-current-ids)))
            (_ (user-error "Open a Gnosis collection first"))))
         (ids (mapcar #'car entries)))
    (gnosis-dashboard--cancel-load)
    (setq gnosis-dashboard--selected-ids
          (and (eq database gnosis-dashboard--database)
               (seq-intersection gnosis-dashboard--selected-ids ids #'equal))
          gnosis-dashboard--database database
          tabulated-list-entries entries
          tabulated-list--original-order (make-hash-table :test 'eq))
    (cl-loop for entry in entries for rank from 0
             do (puthash entry rank tabulated-list--original-order))
    (pcase major-mode
      ('gnosis-dashboard-themata-mode
       (setq gnosis-dashboard-themata-current-ids ids))
      ('gnosis-dashboard-tags-mode (setq gnosis-dashboard-tags-current ids))
      ('gnosis-dashboard-nodes-mode
       (setq gnosis-dashboard-nodes-current-ids ids)))))

(defun gnosis-dashboard--common-setup ()
  "Common buffer setup for all dashboard views."
  (gnosis-dashboard--cancel-load)
  (setq gnosis-dashboard--buffer-owner 'dashboard)
  (setq gnosis-dashboard--database gnosis-db)
  (setq gnosis-dashboard--history
        (seq-filter (lambda (view) (eq (plist-get view :database) gnosis-db))
                    gnosis-dashboard--history))
  (add-hook 'change-major-mode-hook #'gnosis-dashboard--cancel-load nil t)
  (add-hook 'kill-buffer-hook #'gnosis-dashboard--cancel-load nil t)
  ;; File association keeps the major mode but retires its former work.
  (gnosis-dashboard--protect-rendering 'dashboard)
  (add-hook 'tabulated-list-revert-hook
            #'gnosis-dashboard--refresh-entries nil t)
  (when (fboundp 'keymap-popup-dismiss)
    (keymap-popup-dismiss))
  (setq-local header-line-format nil)
  (setq-local tabulated-list-printer #'gnosis-dashboard--print-entry)
  (add-hook 'gnosis-tl-after-insert-functions
            #'gnosis-dashboard--project-marks nil t)
  (setq-local gnosis-center-content t)
  (setq tabulated-list-padding 2
        tabulated-list-entries nil
	tabulated-list-sort-key nil
	gnosis-dashboard--selected-ids nil)
  (display-line-numbers-mode 0))

(defun gnosis-dashboard--mark-row ()
  "Highlight the row at point without changing selection."
  (let ((overlay (make-overlay (line-beginning-position) (line-end-position))))
    (overlay-put overlay 'face 'highlight)
    (overlay-put overlay 'gnosis-mark t)))

(defun gnosis-dashboard--print-entry (id columns)
  "Print native table entry ID with COLUMNS and project its mark."
  (let ((beg (point)))
    (tabulated-list-print-entry id columns)
    (remove-overlays beg (point) 'gnosis-mark t)
    (when (member id gnosis-dashboard--selected-ids)
      (save-excursion
        (goto-char beg)
        (gnosis-dashboard--mark-row)))))

(defun gnosis-dashboard--project-marks (beg end)
  "Project selected IDs onto newly rendered rows between BEG and END."
  (remove-overlays beg end 'gnosis-mark t)
  (when gnosis-dashboard--selected-ids
    (let ((selected (make-hash-table :test 'equal)))
      (dolist (id gnosis-dashboard--selected-ids) (puthash id t selected))
      (save-excursion
        (goto-char beg)
        (while (< (point) end)
          (when (gethash (tabulated-list-get-id) selected)
            (gnosis-dashboard--mark-row))
          (forward-line 1))))))

(defun gnosis-dashboard-mark-toggle ()
  "Toggle mark on the current item in the tabulated-list."
  (interactive)
  (gnosis-dashboard--check-rendering)
  (let ((inhibit-read-only t)
        (entry (tabulated-list-get-entry))
	(id (tabulated-list-get-id)))
    (if entry
        (let ((beg (line-beginning-position))
              (end (line-end-position)))
          (if (member id gnosis-dashboard--selected-ids)
              (progn
                (remove-overlays beg end 'gnosis-mark t)
		(setq gnosis-dashboard--selected-ids
		      (remove id gnosis-dashboard--selected-ids)))
            (push id gnosis-dashboard--selected-ids)
            (gnosis-dashboard--mark-row))
	  (forward-line))
      (message "No entry at point"))))

(defun gnosis-dashboard-unmark-all ()
  "Unmark all items in the tabulated-list."
  (interactive)
  (gnosis-dashboard--check-rendering)
  (let ((inhibit-read-only t))
    (setq gnosis-dashboard--selected-ids nil)
    (remove-overlays nil nil 'gnosis-mark t)
    (message "All items unmarked")))

(defun gnosis-dashboard-unmark ()
  "Remove the mark from the current row and advance one line."
  (interactive)
  (gnosis-dashboard--check-rendering)
  (if-let* ((id (tabulated-list-get-id)))
      (progn
        (setq gnosis-dashboard--selected-ids
              (remove id gnosis-dashboard--selected-ids))
        (remove-overlays (line-beginning-position) (line-end-position)
                         'gnosis-mark t)
        (forward-line 1))
    (message "No entry at point")))

(defun gnosis-dashboard-mark-all ()
  "Mark all items in the tabulated-list buffer and collect their IDs."
  (interactive)
  (gnosis-dashboard--check-rendering)
  (when (derived-mode-p 'tabulated-list-mode)
    (let ((inhibit-read-only t))
      ;; Clear existing marks
      (remove-overlays (point-min) (point-max) 'gnosis-mark t)
      ;; Apply overlay to the entire buffer at once
      (let ((ov (make-overlay (point-min) (point-max))))
        (overlay-put ov 'face 'highlight)
        (overlay-put ov 'gnosis-mark t))
      ;; Set selected IDs from all entries
      (setq gnosis-dashboard--selected-ids
            (mapcar #'car tabulated-list-entries))
      (message "Marked %d items" (length gnosis-dashboard--selected-ids)))))


(defun gnosis-dashboard-sort-count (entry1 entry2)
  "Sort function for numeric count columns.
Compares ENTRY1 and ENTRY2 by converting string values to numbers."
  (let* ((col-name (car tabulated-list-sort-key))
         (col-index (tabulated-list--column-number col-name)))
    (< (string-to-number (aref (cadr entry1) col-index))
       (string-to-number (aref (cadr entry2) col-index)))))


(provide 'gnosis-dashboard-core)
;;; gnosis-dashboard-core.el ends here
