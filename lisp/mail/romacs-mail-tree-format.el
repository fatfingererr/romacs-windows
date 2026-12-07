;;; romacs-mail-tree-format.el --- Pure formatting for mail thread trees -*- lexical-binding: t -*-
;; SPDX-License-Identifier: GPL-3.0-or-later

;;; Commentary:
;; Pure reply-graph layout, fixed-slot state cells, and row formatting for
;; `romacs-mail-tree-mode'.  Keeping these pure helpers separate keeps
;; `romacs-mail-tree.el' focused on navigation, filtering, and daemon sync.

;;; Code:

(require 'cl-lib)
(require 'subr-x)
(require 'romacs-mail)
(require 'romacs-mail-find)

(defconst romacs-mail-tree--columns
  '(("State" 1 7) ("Date" 2 6 :align right) ("Author" 3 20) ("Thread" 4 fill))
  "Display columns of `romacs-mail-tree-mode'.")
(defconst romacs-mail-tree--narrow-columns
  '(("State" 1 5) ("Date" 2 6 :align right) ("Author" 3 11) ("Thread" 4 fill))
  "Display columns of a tree narrower than `romacs-mail-tree--narrow-width'.")
(defconst romacs-mail-tree--narrow-width 90
  "Columns under which a tree is narrow: first names and short graphs.")
(defconst romacs-mail-tree--narrow-levels 4
  "Reply levels a narrow tree's graph draws before flattening deeper ones.")
(defconst romacs-mail-tree--max-levels 6
  "Maximum reply levels drawn in a wide tree before flattening deeper ones.")
(defconst romacs-mail-tree--state-tags '("unread" "flagged" "replied" "attachment" "spam")
  "Tags the state column shows as glyphs, never as chips.")

(defun romacs-mail-tree--tags (row)
  "Return the tag strings of tree ROW."
  (let ((tags (gethash "tags" row)))
    (and (vectorp tags) (append tags nil))))

(defun romacs-mail-tree--unread-p (row)
  "Return non-nil when tree ROW is unread."
  (member "unread" (romacs-mail-tree--tags row)))

(defun romacs-mail-tree--depth (row)
  "Return the depth of tree ROW."
  (or (gethash "depth" row) 0))

(defun romacs-mail-tree--name (row)
  "Return the display name of tree ROW's sender."
  (let ((name (gethash "name" row)))
    (if (and (stringp name) (not (string-empty-p name)) (not (equal name "Unknown")))
        name
      (or (gethash "from" row) "?"))))

(defun romacs-mail-tree--common-tags (rows)
  "Return the tags every one of ROWS has."
  (if (= (length rows) 0)
      nil
    (seq-reduce (lambda (common row) (seq-intersection common (romacs-mail-tree--tags row)))
                rows (romacs-mail-tree--tags (aref rows 0)))))

(defun romacs-mail-tree--graphs (rows levels)
  "Return a vector of the reply graph of each of ROWS, capped at LEVELS columns.
Ancestor rails 1..LEVELS-1 stay anchored at fixed columns so vertical bars
never shear.  Replies deeper than LEVELS flatten onto column LEVELS with a
compact depth offset (`├+N' or `╰+N')."
  (let* ((n (length rows))
         (depths (vconcat (mapcar #'romacs-mail-tree--depth rows)))
         (top (if (> n 0) (seq-max depths) 0))
         (flags (make-vector (+ 2 top) nil))
         (later (make-vector n nil))
         (graphs (make-vector n ""))
         (high 0))
    (cl-loop for i from (1- n) downto 0
             for d = (aref depths i)
             do (aset later i (aref flags d))
                (aset flags d t)
                (cl-loop for k from (1+ d) to high do (aset flags k nil))
                (setq high d))
    (let ((rails (make-vector (+ 2 top) nil)) (rhigh 0))
      (dotimes (i n)
        (let ((d (aref depths i)))
          (when (> d 0)
            (let* ((deep (> d levels))
                   (cap (if deep levels d))
                   (cont (or (aref later i)
                             (and deep (cl-loop for k from levels below d thereis (aref rails k)))))
                   (tip (if deep
                            (propertize (format "%s+%d" (if cont "├" "╰") (- d levels))
                                        'help-echo (format "Reply depth %d" d))
                          (if (aref later i) "├─" "╰─"))))
              (aset graphs i
                    (concat (mapconcat (lambda (k) (if (aref rails k) "│ " "  "))
                                       (number-sequence 1 (1- cap)) "")
                            tip))))
          (aset rails d (aref later i))
          (cl-loop for k from (1+ d) to rhigh do (aset rails k nil))
          (setq rhigh (max rhigh d)))))
    graphs))

(defun romacs-mail-tree--secondary-mark (tags)
  "Return the highest-priority secondary state glyph for TAGS, or nil."
  (cond ((member "spam" tags) (romacs-mail-icon 'mail-spam 'romacs-mail-spam-mark))
        ((member "flagged" tags) (romacs-mail-icon 'mail-flag 'romacs-mail-flag-mark))
        ((member "attachment" tags) (romacs-mail-icon 'mail-attach 'romacs-mail-attach-mark))
        ((member "replied" tags) (romacs-mail-glyph 'replied 'romacs-mail-replied-mark))))

(defun romacs-mail-tree--state-cell (tags narrow &optional hit)
  "Return fixed-column state glyphs for TAGS matching `romacs-mail-search'.
Wide uses three invariant slots (7 cols): unread (col 1), secondary mark
(col 3), and match (col 5).  NARROW uses two slots (5 cols)."
  (let ((unread (and (member "unread" tags) (romacs-mail-glyph 'unread 'romacs-mail-unread-mark)))
        (mark (romacs-mail-tree--secondary-mark tags))
        (hit-glyph (and (eq hit 'match) (romacs-mail-glyph 'hit 'romacs-mail-hit-mark))))
    (romacs-mail-state-slots
     (if narrow
         (list unread (or hit-glyph mark))
       (list unread mark hit-glyph)))))

(defun romacs-mail-tree--lead-cell (tags narrow searching context)
  "Return the fixed-column State cell for TAGS, NARROW, SEARCHING and CONTEXT.
State glyphs (unread, flag, attachment, replied) stay full-strength in their
fixed columns even on context rows; only matching rows occupy the hit slot."
  (romacs-mail-tree--state-cell tags narrow (and searching (not context) 'match)))

(defun romacs-mail-tree--highlight (text terms)
  "Return TEXT with each of TERMS in it in `romacs-mail-match'."
  (if (null terms)
      text
    (let ((text (copy-sequence text)) (case-fold-search t))
      (dolist (term terms)
        (let ((start 0))
          (while (string-match (regexp-quote term) text start)
            (add-face-text-property (match-beginning 0) (match-end 0) 'romacs-mail-match nil text)
            (setq start (max (1+ start) (match-end 0))))))
      text)))

(defun romacs-mail-tree--columns-for (narrow &optional _searching)
  "Return the tree's display columns for NARROW or wide layout."
  (if narrow romacs-mail-tree--narrow-columns romacs-mail-tree--columns))

(defun romacs-mail-tree--truncate-faced (text width)
  "Truncate propertized TEXT to WIDTH columns with `»', keeping its face."
  (if (<= (string-width text) width)
      text
    (let ((face (get-text-property 0 'face text)))
      (truncate-string-to-width text width nil nil (propertize "»" 'face face)))))

(defun romacs-mail-tree--thread-cell (lead hit snippet chips room)
  "Format Thread cell with LEAD, HIT or SNIPPET, and right-aligned CHIPS.
Fits within ROOM columns."
  (let* ((room (or room 80))
         (lead-w (string-width lead))
         (chips-w (if (and chips (not (string-empty-p chips))) (string-width chips) 0))
         (show-chips (and (> chips-w 0) (>= (- room lead-w chips-w 2) 14)))
         (body-room (max 8 (- room lead-w (if show-chips (+ chips-w 2) 0))))
         (body (if hit
                   (romacs-mail-find-excerpt hit body-room)
                 (if show-chips (romacs-mail-tree--truncate-faced snippet body-room) snippet))))
    (if (not show-chips)
        (concat lead body)
      (concat lead body (make-string (max 2 (- room lead-w (string-width body) chips-w)) ?\s) chips))))

(defun romacs-mail-tree--fold-mark (hidden)
  "The mark of a row with HIDDEN replies folded under it, or \"\"."
  (if hidden
      (concat (romacs-mail-glyph 'closed 'romacs-mail-count)
              (propertize (format " +%d " hidden) 'face 'romacs-mail-count))
    ""))

(defun romacs-mail-tree--snippet-face (searching context)
  "Return the snippet face for SEARCHING and CONTEXT states."
  (cond (context 'romacs-mail-context) (searching 'default) (t 'romacs-mail-snippet)))

(defun romacs-mail-tree--format-author (row ctx unread)
  "Format the Author column for ROW using CTX and UNREAD."
  (let* ((from (or (gethash "from" row) ""))
         (narrow (plist-get ctx :narrow))
         (author (romacs-mail-author-face from))
         (name (romacs-mail-tree--name row))
         (display (if narrow (romacs-mail-truncate-width (car (split-string name)) 11) name))
         (face (if unread (list 'bold author) author)))
    (romacs-mail-tree--highlight (propertize display 'face face) (plist-get ctx :terms))))

(defun romacs-mail-tree--format-lead (graph hidden subject unread terms)
  "Format the Thread cell lead: GRAPH, HIDDEN fold mark, and changed SUBJECT.
UNREAD controls subject weight; TERMS are highlighted."
  (concat (if (string-empty-p graph) ""
            (concat (propertize graph 'face 'romacs-mail-rail 'romacs-mail-graph t) " "))
          (romacs-mail-tree--fold-mark hidden)
          (if subject
              (concat (romacs-mail-tree--highlight
                       (propertize subject 'face (if unread 'romacs-mail-subject-unread 'romacs-mail-subject))
                       terms)
                      (propertize " · " 'face 'romacs-mail-muted))
            "")))

(defun romacs-mail-tree--format-row (row ctx graph &optional hidden context)
  "Return tree ROW as a list row vector drawn with its reply GRAPH.
CTX is a plist: :now, :narrow, :room, :searching, :terms, :found, :common,
and :root.  HIDDEN counts folded replies; CONTEXT marks non-matching rows."
  (let* ((unread (romacs-mail-tree--unread-p row))
         (tags (romacs-mail-tree--tags row))
         (narrow (plist-get ctx :narrow))
         (terms (plist-get ctx :terms))
         (subject (and (eq (gethash "subject_changed" row) t)
                       (not (eql (gethash "id" row) (plist-get ctx :root)))
                       (let ((s (or (gethash "subject" row) "")))
                         (if (string-empty-p s) "(no subject)" s))))
         (chips (and (not context)
                     (romacs-mail-format-tags-bounded
                      tags (append romacs-mail-tree--state-tags (plist-get ctx :common))
                      (if narrow 12 24))))
         (snippet (or (gethash "snippet" row) ""))
         (found (let ((f (plist-get ctx :found))) (and f (gethash (gethash "id" row) f))))
         (searching (plist-get ctx :searching))
         (snippet-face (romacs-mail-tree--snippet-face searching context))
         (lead (romacs-mail-tree--format-lead graph hidden subject unread terms)))
    (vector
     (gethash "id" row)
     (romacs-mail-tree--lead-cell tags narrow searching context)
     (propertize (romacs-mail-compact-date (gethash "date" row) (plist-get ctx :now))
                 'face (if context 'romacs-mail-rail 'romacs-mail-date))
     (romacs-mail-tree--format-author row ctx unread)
     (romacs-mail-tree--thread-cell
      lead
      (romacs-mail-find-hit-text found snippet-face)
      (romacs-mail-tree--highlight (propertize snippet 'face snippet-face) terms)
      chips
      (plist-get ctx :room)))))

(provide 'romacs-mail-tree-format)
;;; romacs-mail-tree-format.el ends here
