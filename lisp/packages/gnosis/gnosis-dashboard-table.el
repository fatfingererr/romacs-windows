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

(defun gnosis-dashboard-table--trim-before-ellipsis (prefix)
  "Trim trailing dots or ellipses from PREFIX before appending an ellipsis.
Avoids stacked forms like \"foo....\", \"foo…...\" or \"foo…?...\".
Preserves ordinary trailing punctuation when not following an ellipsis."
  (let ((end (length prefix)))
    (while (and (> end 0)
                (let ((ch (aref prefix (1- end))))
                  (or (memq ch '(?. ?\u2026))
                      (and (memq ch '(?? ?!))
                           (> end 1)
                           (memq (aref prefix (- end 2)) '(?. ?\u2026))))))
      (setq end (1- end)))
    (substring prefix 0 end)))

(defun gnosis-dashboard-table--truncate-clean (text width)
  "Truncate TEXT to display WIDTH, avoiding stacked dots before the ellipsis."
  (let* ((cut (romacs-truncate text width))
         (ellipsis (truncate-string-ellipsis))
         (elen (length ellipsis)))
    (if (and (> elen 0) (string-suffix-p ellipsis cut))
        (let* ((prefix (substring cut 0 (- (length cut) elen)))
               (trimmed (gnosis-dashboard-table--trim-before-ellipsis prefix)))
          (if (= (length trimmed) (length prefix))
              cut
            (concat trimmed ellipsis)))
      cut)))

(defun gnosis-dashboard-table--cell (cell width right name)
  "CELL drawn WIDTH wide, RIGHT aligned, as the primitive draws it.
NAME is the column's name.  A nil WIDTH neither cuts nor pads."
  (let* ((text (cond ((stringp cell) cell) ((null cell) "") (t (format "%s" cell))))
         (text (string-replace "\t" " " (string-replace "\n" " " text)))
         (text (if (and width (> (string-width text) width))
                   (gnosis-dashboard-table--truncate-clean text width)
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

;;; Pixel alignment for glyphs wider than `char-width'

;; `romacs-insert-rows' aligns columns with plain spaces counted by
;; `char-width'.  Some Unicode glyphs (such as U+2026 HORIZONTAL ELLIPSIS in
;; Iosevka) report `char-width' 1 yet render wider than one frame cell,
;; shifting every following column right.  After native insertion, a single
;; fast ASCII skip finds only rows with such glyphs and redraws them with
;; pixel-aware truncation and `:align-to' stops matching the header line.

(defvar gnosis-dashboard-table--pixel-width-cache nil
  "Cache of non-ASCII character pixel widths: (KEY . HASH-TABLE).
KEY identifies the frame's font and character width.")

(defun gnosis-dashboard-table--char-pixels (char)
  "Rendered width of CHAR in pixels in the current graphical frame."
  (string-pixel-width (char-to-string char)))

(defun gnosis-dashboard-table--measure-context ()
  "Return (CHAR-WIDTH . CACHE) when graphical pixel alignment applies."
  (when (display-graphic-p)
    (let ((cw (frame-char-width)))
      (when (> cw 0)
        (let ((key (cons cw (frame-parameter nil 'font))))
          (unless (equal (car gnosis-dashboard-table--pixel-width-cache) key)
            (setq gnosis-dashboard-table--pixel-width-cache
                  (cons key (make-hash-table :test 'eql))))
          (cons cw (cdr gnosis-dashboard-table--pixel-width-cache)))))))

(defun gnosis-dashboard-table--char-px (char cw cache)
  "Cached pixel width of CHAR, given cell width CW and CACHE."
  (if (< char 128)
      (* (char-width char) cw)
    (or (gethash char cache)
        (let ((px (gnosis-dashboard-table--char-pixels char)))
          (puthash char (if (> px 0) px (* (char-width char) cw)) cache)))))

(defun gnosis-dashboard-table--string-px (text cw cache)
  "Rendered width of TEXT in pixels, using CW and CACHE."
  (cl-loop for ch across text
           sum (gnosis-dashboard-table--char-px ch cw cache)))

(defun gnosis-dashboard-table--fit-pixels (text max-px ellipsis ellipsis-px cw cache)
  "Cut TEXT to fit within MAX-PX pixels, ending in ELLIPSIS when cut.
Return (SHOWN . PIXELS), measured with cell width CW and CACHE."
  (let ((total (gnosis-dashboard-table--string-px text cw cache)))
    (if (<= total max-px)
        (cons (copy-sequence text) total)
      (let* ((elide (> max-px ellipsis-px))
             (limit (if elide (- max-px ellipsis-px) max-px))
             (len (length text)) (i 0) (used 0))
        (while (and (< i len)
                    (let ((next (+ used (gnosis-dashboard-table--char-px
                                         (aref text i) cw cache))))
                      (when (<= next limit) (setq used next) t)))
          (setq i (1+ i)))
        (if elide
            (let* ((prefix (substring text 0 i))
                   (trimmed (gnosis-dashboard-table--trim-before-ellipsis prefix))
                   (px (if (= (length trimmed) (length prefix))
                           used
                         (gnosis-dashboard-table--string-px trimmed cw cache))))
              (cons (concat trimmed ellipsis) (+ px ellipsis-px)))
          (cons (substring text 0 i) used))))))

(defun gnosis-dashboard-table--align-spec (target-px cw)
  "An `:align-to' target for TARGET-PX pixels with cell width CW."
  (if (zerop (% target-px cw)) (/ target-px cw) (list target-px)))

(defun gnosis-dashboard-table--pad-aligned (shown px width right name x next-x last-p cw)
  "Pad SHOWN (PX wide) into WIDTH at X..NEXT-X, preserving logical columns.
RIGHT, NAME, LAST-P and CW describe the column and cell width."
  (let ((logical-pad (max 0 (- width (string-width shown)))))
    (cond
     (right
      (let* ((target-px (max (* x cw) (- (* (+ x width) cw) px)))
             (has-lead (> target-px (* x cw)))
             (lead (if has-lead
                       (propertize (make-string (max 1 logical-pad) ?\s)
                                   'display `(space :align-to
                                                    ,(gnosis-dashboard-table--align-spec
                                                      target-px cw)))
                     ""))
             (gap-spaces (if has-lead 1 (max 1 (+ logical-pad 1))))
             (gap (if last-p ""
                    (propertize (make-string gap-spaces ?\s)
                                'display `(space :align-to ,next-x)))))
        (concat lead shown gap)))
     (last-p shown)
     ((not name) (concat shown (make-string (+ logical-pad 1) ?\s)))
     (t (concat shown
                (propertize (make-string (max 1 (+ logical-pad 1)) ?\s)
                            'display `(space :align-to ,next-x)))))))

(defun gnosis-dashboard-table--aligned-cell (cell column x last-p ellipsis ellipsis-px cw cache)
  "Draw CELL of COLUMN at display column X with pixel-aware alignment.
LAST-P, ELLIPSIS, ELLIPSIS-PX, CW and CACHE govern truncation.
Return (STRING . NEXT-X)."
  (let* ((width (aref column 1))
         (right (aref column 2))
         (name (plist-get (aref column 3) 'tabulated-list-column-name))
         (raw (cond ((stringp cell) cell) ((null cell) "") (t (format "%s" cell))))
         (text (string-replace "\t" " " (string-replace "\n" " " raw))))
    (if (not width)
        (let ((shown (copy-sequence text)))
          (when name
            (put-text-property 0 (length shown) 'tabulated-list-column-name name shown))
          (cons (if last-p shown (concat shown " ")) x))
      (let* ((fit (gnosis-dashboard-table--fit-pixels
                   text (* width cw) ellipsis ellipsis-px cw cache))
             (shown (car fit))
             (px (cdr fit))
             (next-x (+ x width (if last-p 0 1))))
        (when name
          (put-text-property 0 (length shown) 'tabulated-list-column-name name shown))
        (cons (gnosis-dashboard-table--pad-aligned
               shown px width right name x next-x last-p cw)
              next-x)))))

(defun gnosis-dashboard-table--aligned-line (row columns cw cache)
  "ROW drawn with pixel-aware truncation and `:align-to' column stops.
COLUMNS, CW and CACHE describe the table format and glyph widths."
  (let* ((ellipsis (truncate-string-ellipsis))
         (ellipsis-px (gnosis-dashboard-table--string-px ellipsis cw cache))
         (n (length columns))
         (x 0)
         (parts nil))
    (dotimes (i n)
      (let* ((column (aref columns i))
             (cell (and (< (aref column 0) (length row)) (aref row (aref column 0))))
             (drawn (gnosis-dashboard-table--aligned-cell
                     cell column x (= i (1- n)) ellipsis ellipsis-px cw cache)))
        (push (car drawn) parts)
        (setq x (cdr drawn))))
    (let ((line (concat (apply #'concat (nreverse parts)) "\n")))
      (pcase-dolist (`(,property . ,index) gnosis-dashboard-table--properties)
        (put-text-property 0 (length line) property (aref row index) line))
      line)))

(defun gnosis-dashboard-table--fix-wide-rows (beg end columns)
  "Redraw rows in BEG..END whose displayed glyphs disagree with `char-width'.
COLUMNS is the `romacs-insert-rows' column vector.  Return the new end."
  (if-let* ((ctx (gnosis-dashboard-table--measure-context)))
      (let ((cw (car ctx))
            (cache (cdr ctx))
            (end-marker (copy-marker end t)))
        (unwind-protect
            (progn
              (save-excursion
                (goto-char beg)
                (while (< (point) end-marker)
                  (skip-chars-forward "\000-\177" end-marker)
                  (when (< (point) end-marker)
                    (let ((ch (char-after)))
                      (if (= (gnosis-dashboard-table--char-px ch cw cache)
                             (* (char-width ch) cw))
                          (forward-char 1)
                        (let* ((bol (pos-bol))
                               (eol (min (marker-position end-marker) (1+ (pos-eol))))
                               (id (get-text-property bol 'tabulated-list-id))
                               (cols (get-text-property bol 'tabulated-list-entry)))
                          (delete-region bol eol)
                          (goto-char bol)
                          (insert (gnosis-dashboard-table--aligned-line
                                   (gnosis-dashboard-table--row (list id cols))
                                   columns cw cache))))))))
              (marker-position end-marker))
          (set-marker end-marker nil)))
    end))

(defun gnosis-dashboard-table--cell-truncated-p (bol col)
  "Return non-nil when column COL on the row at BOL was truncated."
  (let ((entry (get-text-property bol 'tabulated-list-entry))
        (idx (tabulated-list--column-number col)))
    (when (and entry idx (< idx (length entry)))
      (let* ((width (nth 1 (aref tabulated-list-format idx)))
             (cell (aref entry idx))
             (raw (cond ((stringp cell) cell) ((null cell) "") (t (format "%s" cell)))))
        (and width (> (string-width raw) width))))))

(defun gnosis-dashboard-table--trim-ellipsis-at (bol e-start elen col)
  "Trim stacked dots before the ellipsis at E-START in column COL on row BOL.
ELEN is the ellipsis character length.  Replaces removed display width
with spaces on the appropriate side of the cell."
  (let ((trim e-start))
    (while (and (> trim bol)
                (equal (get-text-property (1- trim) 'tabulated-list-column-name) col)
                (let ((ch (char-before trim)))
                  (or (memq ch '(?. ?\u2026))
                      (and (memq ch '(?? ?!))
                           (> trim (1+ bol))
                           (equal (get-text-property (- trim 2) 'tabulated-list-column-name) col)
                           (memq (char-before (1- trim)) '(?. ?\u2026))))))
      (setq trim (1- trim)))
    (when (< trim e-start)
      (let* ((dropped (string-width (buffer-substring-no-properties trim e-start)))
             (pad (make-string dropped ?\s))
             (idx (tabulated-list--column-number col))
             (right (plist-get (nthcdr 3 (aref tabulated-list-format idx)) :right-align)))
        (dolist (prop '(tabulated-list-id tabulated-list-entry romacs-list-row))
          (put-text-property 0 dropped prop (get-text-property bol prop) pad))
        (delete-region trim e-start)
        (if right
            (let ((cstart (previous-single-property-change
                           trim 'tabulated-list-column-name nil bol)))
              (goto-char (or cstart bol))
              (insert pad)
              (goto-char (+ trim elen dropped)))
          (goto-char (+ trim elen))
          (insert pad))))))

(defun gnosis-dashboard-table--clean-ellipses (beg end)
  "Remove stacked dots or ellipses immediately before `truncate-string-ellipsis'.
Scans BEG..END and replaces any trimmed width with spaces so column stops
stay intact; returns the adjusted end position."
  (let* ((ellipsis (truncate-string-ellipsis))
         (elen (length ellipsis))
         (end-marker (copy-marker end t)))
    (unwind-protect
        (progn
          (when (> elen 0)
            (save-excursion
              (goto-char beg)
              (while (search-forward ellipsis end-marker t)
                (let* ((e-start (- (point) elen))
                       (bol (pos-bol))
                       (col (get-text-property e-start 'tabulated-list-column-name)))
                  (when (and col
                             (not (equal (get-text-property (point) 'tabulated-list-column-name) col))
                             (gnosis-dashboard-table--cell-truncated-p bol col))
                    (gnosis-dashboard-table--trim-ellipsis-at bol e-start elen col))))))
          (marker-position end-marker))
      (set-marker end-marker nil))))

;;; Drawing

(defun gnosis-dashboard-table-insert (entries)
  "Insert ENTRIES at point as table rows; return where they end.
Rows print natively; one the primitive leaves prints in Lisp.  Once the
buffer refuses twice in a row, the rest print in Lisp."
  (let* ((columns (gnosis-dashboard-table--columns))
         (rows (vconcat (mapcar #'gnosis-dashboard-table--row entries)))
         (n (length rows)) (at 0) (misses 0)
         (beg (point))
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
    (let* ((end (gnosis-dashboard-table--fix-wide-rows beg (point) columns))
           (end (gnosis-dashboard-table--clean-ellipses beg end)))
      (goto-char end))))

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

(defun gnosis-dashboard-table-resize-column (&optional n)
  "Widen the column at point by N columns (narrow when N is negative).
Uses `gnosis-dashboard-table-column-at-point' so truncated cells never
misattribute the column, clamps width to at least 1, refreshes the
header line and redraws through `gnosis-dashboard-table-print'."
  (interactive "p")
  (when-let* ((name (or (gnosis-dashboard-table-column-at-point)
                        (and (> (length tabulated-list-format) 0)
                             (car (aref tabulated-list-format 0)))))
              (col-nb (tabulated-list--column-number name)))
    (let* ((delta (or n 1))
           (col-width (cadr (aref tabulated-list-format col-nb))))
      (setq tabulated-list-format (copy-tree tabulated-list-format t))
      (setf (cadr (aref tabulated-list-format col-nb))
            (max 1 (+ col-width delta)))
      (tabulated-list-init-header)
      (gnosis-dashboard-table-print t))))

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
