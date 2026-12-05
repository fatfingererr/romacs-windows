;;; gnosis-dashboard-table.el --- Native rows for dashboard tables  -*- lexical-binding: t; -*-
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

;; Draw `tabulated-list' entries with `romacs-insert-rows': a table's rows
;; inserted as one change, their text and properties made natively.  A row
;; the primitive leaves (a cell that takes Lisp to print) is drawn in Lisp
;; with the same geometry, which is also the table's `tabulated-list-printer',
;; so native commands that redraw (widening a column) draw it the same.
;;
;; Geometry: `tabulated-list-padding' blank columns, then each column of
;; `tabulated-list-format', one space between.  A cell longer than its
;; column is cut to end in `truncate-string-ellipsis', a shorter one padded
;; (on the left for :right-align).  The last column is neither cut nor
;; padded.  Each line carries `tabulated-list-id', `tabulated-list-entry'
;; and the `romacs-list-row' of `tabulated-list-print-entry'; each cell's
;; text its `tabulated-list-column-name'.

;;; Code:

(require 'cl-lib)
(require 'seq)
(require 'tabulated-list)
(require 'romacs-truncate)

(defvar gnosis-dashboard-table-after-insert-functions nil
  "Hook run with the bounds of rows just drawn.
Use buffer-local functions for view decorations, such as marks.")

(defconst gnosis-dashboard-table--properties
  '((tabulated-list-id . 0) (tabulated-list-entry . 1) (romacs-list-row . 2))
  "Whole-line properties of a row, as `romacs-insert-rows' takes them.")

;;; Rows and columns

(defun gnosis-dashboard-table--columns ()
  "The current format as `romacs-insert-rows' columns.
A row is [ID COLS ROW CELL...]; padding is a leading column of no cell.
The last column is drawn whole, unless right aligned: that needs its width."
  (let* ((format tabulated-list-format)
         (last (1- (length format)))
         (padding (max 0 (or tabulated-list-padding 0))))
    (vconcat
     (and (> padding 0) (list (vector (+ 3 (length format)) (1- padding) nil nil)))
     (cl-loop for column across format for i from 0
              for right = (and (plist-get (nthcdr 3 column) :right-align) 'right)
              collect (vector (+ 3 i)
                              (and (or (< i last) right) (nth 1 column))
                              right
                              (list 'tabulated-list-column-name (car column)))))))

(defun gnosis-dashboard-table--row (entry)
  "ENTRY, (ID COLS), as a row of `romacs-insert-rows'."
  (let ((id (car entry)) (cols (cadr entry)))
    (vconcat (list id cols (list :id id :kind 'entry)) cols)))

(defun gnosis-dashboard-table--cell (cell width right name)
  "CELL drawn WIDTH wide, RIGHT aligned, as the primitive draws it.
NAME is the column's name.  A nil WIDTH neither cuts nor pads."
  (let* ((text (cond ((stringp cell) cell) ((null cell) "") (t (format "%s" cell))))
         (text (string-replace "\t" " " (string-replace "\n" " " text)))
         (text (if (and width (> (string-width text) width))
                   (romacs-truncate text width)
                 (copy-sequence text)))
         (pad (make-string (max 0 (- (or width 0) (string-width text))) ?\s)))
    (put-text-property 0 (length text) 'tabulated-list-column-name name text)
    (if right (concat pad text) (concat text pad))))

(defun gnosis-dashboard-table--line (row columns)
  "ROW drawn in Lisp by COLUMNS, as `romacs-insert-rows' draws it."
  (let ((line (concat
               (mapconcat (lambda (column)
                            (let ((name (plist-get (aref column 3) 'tabulated-list-column-name)))
                              (gnosis-dashboard-table--cell
                               (and (< (aref column 0) (length row)) (aref row (aref column 0)))
                               (aref column 1) (aref column 2) name)))
                          columns " ")
               "\n")))
    (pcase-dolist (`(,property . ,index) gnosis-dashboard-table--properties)
      (put-text-property 0 (length line) property (aref row index) line))
    line))

;;; Drawing

(defun gnosis-dashboard-table-insert (entries)
  "Insert ENTRIES at point as table rows; return where they end.
Rows print natively; one the primitive leaves prints in Lisp.  Once the
buffer refuses twice in a row, the rest print in Lisp."
  (let* ((columns (gnosis-dashboard-table--columns))
         (rows (vconcat (mapcar #'gnosis-dashboard-table--row entries)))
         (n (length rows)) (at 0) (misses 0)
         (inhibit-read-only t)
         (inhibit-modification-hooks t))
    (while (< at n)
      (let ((done (if (< misses 2)
                      (romacs-insert-rows rows columns gnosis-dashboard-table--properties
                                          at (- n at) (truncate-string-ellipsis))
                    0)))
        (setq at (+ at done)
              misses (if (> done 0) 0 (1+ misses)))
        (when (< at n)
          (insert (gnosis-dashboard-table--line (aref rows at) columns))
          (setq at (1+ at)))))
    (point)))

(defun gnosis-dashboard-table--drawn (beg end)
  "Run the after-insert hook for the rows drawn between BEG and END."
  (run-hook-with-args 'gnosis-dashboard-table-after-insert-functions beg end))

(defun gnosis-dashboard-table-print-entry (id cols)
  "Insert entry ID with COLS at point: the table's `tabulated-list-printer'."
  (let ((beg (point)))
    (gnosis-dashboard-table--drawn beg (gnosis-dashboard-table-insert (list (list id cols))))))

(defun gnosis-dashboard-table--sorter ()
  "The comparison of `tabulated-list-sort-key', or nil when unsortable."
  (when (and (car tabulated-list-sort-key)
             (nth 2 (aref tabulated-list-format
                          (tabulated-list--column-number (car tabulated-list-sort-key)))))
    (tabulated-list--get-sorter)))

(defun gnosis-dashboard-table-print (&optional remember-pos)
  "Draw `tabulated-list-entries' anew, sorted by `tabulated-list-sort-key'.
As `tabulated-list-print', a function `tabulated-list-groups' is called
first, so a view can refuse; its groups are not drawn.  With REMEMBER-POS,
point stays on its row and column."
  (when (functionp tabulated-list-groups) (funcall tabulated-list-groups))
  (let ((id (and remember-pos (tabulated-list-get-id)))
        (column (current-column))
        (sorter (gnosis-dashboard-table--sorter))
        (inhibit-read-only t))
    (when sorter
      (setq tabulated-list-entries (sort tabulated-list-entries sorter)))
    (erase-buffer)
    (gnosis-dashboard-table--drawn (point-min) (gnosis-dashboard-table-insert tabulated-list-entries))
    (set-buffer-modified-p nil)
    (goto-char (point-min))
    (when (and id (gnosis-dashboard-table-goto id))
      (move-to-column column))
    (romacs-list-highlight)))

(defun gnosis-dashboard-table-append (entries)
  "Draw ENTRIES after the table's last row, leaving point."
  (save-excursion
    (goto-char (point-max))
    (let ((beg (point)))
      (gnosis-dashboard-table--drawn beg (gnosis-dashboard-table-insert entries)))))

;;; Single rows

(defun gnosis-dashboard-table--find (id)
  "Where the row of ID starts, or nil."
  (or (text-property-any (point-min) (point-max) 'tabulated-list-id id)
      (unless (or (symbolp id) (fixnump id))
        (cl-loop for at = (point-min)
                 then (next-single-property-change at 'tabulated-list-id nil (point-max))
                 while (< at (point-max))
                 when (equal (get-text-property at 'tabulated-list-id) id) return at))))

(defun gnosis-dashboard-table-goto (id)
  "Move to the row of ID when it is drawn; return non-nil if so."
  (when-let* ((at (gnosis-dashboard-table--find id)))
    (goto-char at)))

(defun gnosis-dashboard-table-replace (id cols)
  "Draw the row of ID anew with COLS, in place."
  (save-excursion
    (when (gnosis-dashboard-table-goto id)
      (let ((inhibit-read-only t) (beg (pos-bol)))
        (delete-region beg (min (point-max) (1+ (pos-eol))))
        (goto-char beg)
        (gnosis-dashboard-table--drawn beg (gnosis-dashboard-table-insert (list (list id cols))))))))

(defun gnosis-dashboard-table-delete (id)
  "Remove the row of ID."
  (save-excursion
    (when (gnosis-dashboard-table-goto id)
      (let ((inhibit-read-only t))
        (delete-region (pos-bol) (min (point-max) (1+ (pos-eol))))))))

;;; Columns by geometry

;; Only a cell's text names its column: the primitive pads with the row's
;; properties.  Every row has the same fixed columns, so where a column is
;; follows from the format, as for a padded or empty cell.

(defun gnosis-dashboard-table--starts ()
  "Where each column of the format starts, in display columns."
  (let ((x (max 0 (or tabulated-list-padding 0))))
    (cl-loop for column across tabulated-list-format
             collect x do (setq x (+ x (nth 1 column) 1)))))

(defun gnosis-dashboard-table-column-at-point ()
  "The name of the column at point, in its text or its padding."
  (or (get-text-property (point) 'tabulated-list-column-name)
      (let ((x (current-column)))
        (cl-loop for start in (gnosis-dashboard-table--starts)
                 for column across tabulated-list-format
                 with name = nil
                 when (<= start x) do (setq name (car column))
                 finally return name))))

(defun gnosis-dashboard-table-next-column (&optional n)
  "Move to the start of the Nth next column (previous, N negative)."
  (interactive "p")
  (let ((n (or n 1)))
    (dotimes (_ (abs n))
      (let* ((x (current-column))
             (to (if (> n 0)
                     (seq-find (lambda (start) (> start x)) (gnosis-dashboard-table--starts))
                   (seq-find (lambda (start) (< start x))
                             (reverse (gnosis-dashboard-table--starts))))))
        (when to
          (move-to-column to))))))

(defun gnosis-dashboard-table-previous-column (&optional n)
  "Move to the start of the Nth previous column."
  (interactive "p")
  (gnosis-dashboard-table-next-column (- (or n 1))))

;;; Sorting

(defun gnosis-dashboard-table-sort-by (name)
  "Sort by column NAME, again to flip it, as a header click does."
  (when name
    (unless tabulated-list--original-order
      (setq tabulated-list--original-order (make-hash-table :test 'eq))
      (cl-loop for entry in tabulated-list-entries for rank from 0
               do (puthash entry rank tabulated-list--original-order)))
    (if (equal name (car tabulated-list-sort-key))
        (setcdr tabulated-list-sort-key (not (cdr tabulated-list-sort-key)))
      (setq tabulated-list-sort-key (cons name nil)))
    (tabulated-list-init-header)
    (gnosis-dashboard-table-print t)))

(defun gnosis-dashboard-table--restore-order ()
  "Draw the table in its original order."
  (unless tabulated-list--original-order
    (error "Order is already in original order"))
  (setq tabulated-list-entries
        (sort tabulated-list-entries
              (lambda (a b) (< (gethash a tabulated-list--original-order)
                               (gethash b tabulated-list--original-order))))
        tabulated-list-sort-key nil)
  (tabulated-list-init-header)
  (gnosis-dashboard-table-print t))

(defun gnosis-dashboard-table-sort (&optional n)
  "Sort by the column at point, or column N, as `tabulated-list-sort'.
N of -1 restores the original order."
  (interactive "P")
  (when (and n (or (>= n (length tabulated-list-format)) (< n -1)))
    (user-error "Invalid column number"))
  (if (equal n -1)
      (gnosis-dashboard-table--restore-order)
    (let ((name (if n (car (aref tabulated-list-format n))
                  (gnosis-dashboard-table-column-at-point))))
      (unless (nth 2 (assoc name (append tabulated-list-format nil)))
        (user-error "Cannot sort by %s" name))
      (gnosis-dashboard-table-sort-by name))))

(defun gnosis-dashboard-table-revert (&rest _)
  "Run `tabulated-list-revert-hook', then draw the table anew."
  (run-hooks 'tabulated-list-revert-hook)
  (gnosis-dashboard-table-print t))

(defun gnosis-dashboard-table-setup ()
  "Draw the current buffer's table natively on every path."
  (setq-local tabulated-list-printer #'gnosis-dashboard-table-print-entry
              revert-buffer-function #'gnosis-dashboard-table-revert))

(provide 'gnosis-dashboard-table)
;;; gnosis-dashboard-table.el ends here
