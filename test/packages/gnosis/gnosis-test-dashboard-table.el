;;; gnosis-test-dashboard-table.el --- Native dashboard table tests -*- lexical-binding: t; -*-

;; Copyright (C) 2026 Free Software Foundation, Inc.

;; Author: Thanos Apollo <public@thanosapollo.org>

;;; Commentary:

;; Compare visible cells across native, incremental, replacement and Lisp rows.

;;; Code:

(require 'ert)
(require 'gnosis-dashboard-table)
(require 'gnosis-test-helpers)
(require 'gnosis-dashboard)
(require 'hl-line)
(defvar hl-line-overlay)

(defun gnosis-test-dashboard-table--snapshot ()
  "Return row text, tail display column and per-character semantic properties."
  (list (buffer-substring-no-properties (point-min) (point-max))
        (save-excursion
          (goto-char (point-min))
          (search-forward "TAIL")
          (current-column))
        (cl-loop for pos from (point-min) below (point-max)
                 ;; C `format' can extend a cell's face into its padding;
                 ;; compare content faces, not generated blank decoration.
                 collect (mapcar (lambda (property)
                                   (unless (and (eq (char-after pos) ?\s)
                                                (memq property '(face help-echo)))
                                     (get-text-property pos property)))
                                 '(tabulated-list-id tabulated-list-entry
                                   tabulated-list-column-name face help-echo)))))

(defun gnosis-test-dashboard-table--lisp (entry)
  "Draw ENTRY at point the way GNU does, in Lisp alone."
  (let ((inhibit-read-only t) (tabulated-list--native nil))
    (tabulated-list-print-entries (list entry) nil nil nil)))

(defun gnosis-test-dashboard-table--shown (&optional pos)
  "The line at POS as it shows: elided text as its ellipsis, aligned
blanks as the columns they reach."
  (save-excursion
    (when pos (goto-char pos))
    (let ((at (pos-bol)) (end (pos-eol)) (shown ""))
      (while (< at end)
        (let ((next (next-single-property-change at 'display nil end))
              (display (get-text-property at 'display)))
          (setq shown (concat shown
                              (pcase display
                                ((pred stringp) display)
                                (`(space :align-to ,(and (pred integerp) col))
                                 (make-string (max 0 (- col (string-width shown))) ?\s))
                                (_ (buffer-substring-no-properties at next))))
                at next)))
      shown)))

(defun gnosis-test-dashboard-table--stops (&optional pos)
  "The `:align-to' columns of the line at POS, in order."
  (save-excursion
    (when pos (goto-char pos))
    (let ((at (pos-bol)) (stops nil))
      (while (< at (pos-eol))
        (pcase (get-text-property at 'display)
          (`(space :align-to ,col) (push col stops)))
        (setq at (next-single-property-change at 'display nil (pos-eol))))
      (nreverse stops))))

(ert-deftest gnosis-test-dashboard-table-render-path-parity ()
  "Native, appended, replaced and Lisp rows have identical text and geometry."
  (dolist (text '("abc" "abcdefghijk" "界界界界界界" "éééééé" ""))
    (dolist (width '(4 5 10))
      (dolist (padding '(0 1 2))
        (dolist (right-align '(nil t))
          (dolist (truncate-string-ellipsis '("..." "…"))
            (ert-info ((format "%S width=%s padding=%s right=%s ellipsis=%S"
                               text width padding right-align truncate-string-ellipsis))
              (with-temp-buffer
                (tabulated-list-mode)
                (setq tabulated-list-format
                      (vector (list "Value" width t :right-align right-align)
                              '("Tail" 4 t))
                      tabulated-list-padding padding)
                (let* ((cols (vector (propertize text 'face 'warning
                                                 'help-echo "Full value")
                                     "TAIL"))
                       (original (copy-sequence (aref cols 0)))
                       (entry (list 91 cols)))
                  (setq tabulated-list-entries (list entry))
                  (gnosis-dashboard-table-print)
                  (let ((full (gnosis-test-dashboard-table--snapshot)))
                    (gnosis-dashboard-table-replace 91 cols)
                    (should (equal full (gnosis-test-dashboard-table--snapshot)))
                    (let ((inhibit-read-only t)) (erase-buffer))
                    (gnosis-dashboard-table-append (list entry))
                    (should (equal full (gnosis-test-dashboard-table--snapshot)))
                    (let ((inhibit-read-only t)) (erase-buffer))
                    (gnosis-test-dashboard-table--lisp entry)
                    (should (equal full (gnosis-test-dashboard-table--snapshot)))
                    (should (equal "Tail" (get-text-property
                                           (- (point-max) 2)
                                           'tabulated-list-column-name)))
                    (should (equal-including-properties original
                                                        (aref cols 0)))))))))))))

(ert-deftest gnosis-test-dashboard-table-control-characters ()
  "Cells with tabs and control characters keep one line per row.
Views make their cells single-line (`gnosis-dashboard--text-cell')."
  (dolist (text '("a\tb" "a\001b" "a\177b"))
    (with-temp-buffer
      (tabulated-list-mode)
      (setq tabulated-list-format [("Value" 6 t) ("Tail" 4 t)]
            tabulated-list-padding 2
            tabulated-list-entries (list (list 91 (vector text "TAIL"))))
      (gnosis-dashboard-table-print)
      (should (= 1 (count-lines (point-min) (point-max))))
      (should (= 91 (tabulated-list-get-id)))
      (let ((full (buffer-substring-no-properties (point-min) (point-max))))
        (let ((inhibit-read-only t)) (erase-buffer))
        (gnosis-test-dashboard-table--lisp (car tabulated-list-entries))
        (should (equal full (buffer-substring-no-properties (point-min) (point-max))))))))

(ert-deftest gnosis-test-dashboard-table-visible-column-boundaries ()
  "Wide truncation shows its ellipsis in the column; right alignment is honored."
  (let ((truncate-string-ellipsis "..."))
    (dolist (case '(("界界界界" nil "...  TAIL" 4)
                    ("2" t "    2 TAIL" 5)))
      (with-temp-buffer
        (tabulated-list-mode)
        (setq tabulated-list-format
              (vector (list "Value" (nth 3 case) t :right-align (cadr case))
                      '("Tail" 4 t))
              tabulated-list-padding 0
              tabulated-list-entries (list (list 91 (vector (car case) "TAIL"))))
        (gnosis-dashboard-table-print)
        (should (equal (nth 2 case) (gnosis-test-dashboard-table--shown (point-min))))
        (search-forward "TAIL")
        (should (= (+ (nth 3 case) 5) (current-column)))))))

(ert-deftest gnosis-test-dashboard-table-dashboard-suspend ()
  "Suspension leaves unchanged visible columns aligned with adjacent rows."
  (gnosis-test-with-db
    (let ((gnosis-dashboard-buffer-name "*Gnosis formatting test*")
          (gnosis-dashboard-render-chunk-size 100)
          (gnosis-dashboard--history nil)
          (truncate-string-ellipsis "..."))
      (unwind-protect
          (save-window-excursion
            (dolist (id '(9071 9072))
              (gnosis-add-thema-fields "basic" (make-string 40 ?界)
                                       '("HINT") '("ANSWER") "" '("test")
                                       0 nil nil id))
            (cl-letf (((symbol-function 'window-width) (lambda (&rest _) 80)))
              (gnosis-dashboard-output-themata '(9071 9072)))
            (with-current-buffer gnosis-dashboard-buffer-name
              (goto-char (point-min))
              (let ((before (save-excursion (search-forward "HINT")
                                           (current-column)))
                    (prefix (save-excursion
                              (search-forward "basic")
                              (buffer-substring-no-properties (point-min) (point)))))
                ;; Exercise the actual collection binding, not a formatter.
                (should (eq (key-binding (kbd "s")) 'gnosis-dashboard-suspend-thema))
                (cl-letf (((symbol-function 'y-or-n-p) (lambda (&rest _) t)))
                  (call-interactively (key-binding (kbd "s"))))
                (should (gnosis-suspended-p 9071))
                (should-not (gnosis-suspended-p 9072))
                (goto-char (point-min))
                (search-forward "HINT")
                (should (= before (current-column)))
                (search-forward "basic")
                (should (equal prefix (buffer-substring-no-properties
                                       (point-min) (point))))
                (forward-line 1)
                (search-forward "HINT")
                (should (= before (current-column))))))
        (when-let* ((buffer (get-buffer gnosis-dashboard-buffer-name)))
          (kill-buffer buffer))))))

(ert-deftest gnosis-test-dashboard-table-dashboard-edit-and-link ()
  "Save and bulk-link refreshes keep unchanged cells at their bulk positions."
  (dolist (operation '(save bulk-link))
    (gnosis-test-with-db
      (let ((gnosis-dashboard-buffer-name "*Gnosis formatting update test*")
            (gnosis-dashboard-render-chunk-size 100)
            (gnosis-dashboard--history nil)
            (truncate-string-ellipsis "...")
            (gnosis-nodes-dir gnosis-dir)
            (gnosis-journal-dir (expand-file-name "journal" gnosis-dir))
            (org-id-track-globally nil)
            (register-alist nil))
        (unwind-protect
            (save-window-excursion
              (gnosis-add-thema-fields "basic" (make-string 40 ?界)
                                       '("HINT") '("ANSWER") "" '("test")
                                       0 nil nil 9071)
              (let ((file (expand-file-name "source.org" gnosis-dir)))
                (with-temp-file file
                  (insert "#+title: Source\n* Source\n:PROPERTIES:\n"
                          ":ID: formatting-source\n:END:\n"))
                (gnosis-nodes-update-file file))
              (cl-letf (((symbol-function 'window-width) (lambda (&rest _) 80)))
                (gnosis-dashboard-output-themata '(9071)))
              (let ((before (save-excursion (search-forward "HINT")
                                           (current-column))))
                (pcase operation
                  ('save
                   (gnosis-edit-thema 9071)
                   (goto-char (point-min))
                   (search-forward "** Parathema")
                   (forward-line 1)
                   (insert "Updated explanation\n")
                   (call-interactively (key-binding (kbd "C-c C-c")))
                   (should (equal "Updated explanation"
                                  (gnosis-get 'parathema 'extras '(= id 9071)))))
                  ('bulk-link
                   (cl-letf (((symbol-function 'read-string)
                              (lambda (&rest _) "界"))
                             ((symbol-function 'gnosis-completing-read)
                              (lambda (&rest _) "Source"))
                             ((symbol-function 'y-or-n-p) (lambda (&rest _) t)))
                     (call-interactively (key-binding (kbd "b"))))
                   (should (string-match-p
                            (regexp-quote "[[id:formatting-source][界]]")
                            (gnosis-get 'keimenon 'themata '(= id 9071))))))
                (should (equal (buffer-name) gnosis-dashboard-buffer-name))
                (goto-char (point-min))
                (search-forward "HINT")
                (should (= before (current-column)))))
          (dolist (name (list gnosis-dashboard-buffer-name "*Gnosis Edit*"))
            (when-let* ((buffer (get-buffer name)))
              (kill-buffer buffer))))))))

(ert-deftest gnosis-test-dashboard-table-native-sorter-characterization ()
  "Keep guarded native comparison, ties and caller-owned lists unchanged."
  (let* ((rows '((1 ["λ" "2"]) (2 [("Alpha" help-echo "a") "10"])
                 (3 ["Alpha" "10"]) (4 ["Zulu" "1"])))
         (before (copy-tree rows t)))
    (with-temp-buffer
      (tabulated-list-mode)
      (setq tabulated-list-format
            [("Name" 12 t)
             ("Number" 4 (lambda (a b)
                           (< (string-to-number (aref (cadr a) 1))
                              (string-to-number (aref (cadr b) 1)))))
             ("Unsortable" 3 nil)])
      (dolist (key '(nil (nil) ("Unsortable") ("Unsortable" . t)))
        (setq tabulated-list-sort-key key)
        (should-not (tabulated-list--get-sorter)))
      (setq tabulated-list-sort-key '("Missing"))
      (should-error (tabulated-list--get-sorter))
      (dolist (case '((("Name") 2 3 4 1)
                      (("Name" . t) 1 4 2 3)
                      (("Number") 4 1 2 3)
                      (("Number" . t) 2 3 1 4)))
        (setq tabulated-list-sort-key (car case))
        (should (equal (cdr case)
                       (mapcar #'car (sort (copy-sequence rows)
                                           (tabulated-list--get-sorter)))))
        (should (equal before rows))))))

(ert-deftest gnosis-test-dashboard-table-wide-glyph-alignment ()
  "Every column starts at an `:align-to' stop, so a glyph drawn wider
than `char-width' (U+2026 in some fonts) never shifts the next column."
  (let ((truncate-string-ellipsis "…"))
    (with-temp-buffer
      (tabulated-list-mode)
      (setq tabulated-list-format
            [("Keimenon" 47 t) ("Hypothesis" 22 t) ("Answer" 24 t) ("Due" 10 t)]
            tabulated-list-padding 2
            tabulated-list-entries
            (list
             (list 1 (vector "Plain ASCII row with normal characters" "" "Lasix" "2026-12-01"))
             (list 2 (vector "Greek α and β match cell width" "" "μ" "2026-12-02"))
             (list 3 (vector (propertize "Murmur of aortic stenosis radiates to the…?"
                                         'face 'gnosis-dashboard-dim)
                             "" "carotids" "2026-12-01"))
             (list 4 (vector "Murmur of aortic stenosis radiates to the…? [variant 1]"
                             "" "carotids" "2027-02-13"))))
      (gnosis-dashboard-table-print)
      (gnosis-dashboard-table-replace
       1 (vector "Murmur of aortic stenosis radiates to the…?" "" "replaced" "2026-12-09"))
      (gnosis-dashboard-table-append
       (list (list 5 (vector "Appended with …?" "" "appended" "2026-12-10"))))
      (goto-char (point-min))
      (dotimes (row 5)
        (ert-info ((format "row %d" (1+ row)))
          (should (equal '(50 73 98) (gnosis-test-dashboard-table--stops)))
          ;; Each column's first character follows the stop it starts at.
          (dolist (stop '(("Hypothesis" . 50) ("Answer" . 73) ("Due" . 98)))
            (let ((at (cl-loop for at from (pos-bol) below (pos-eol)
                               when (equal (car stop) (get-text-property
                                                       at 'tabulated-list-column-name))
                               return at)))
              (should (equal `(space :align-to ,(cdr stop))
                             (get-text-property (1- at) 'display))))))
        (forward-line 1))
      ;; A cell's own face is kept on the wide-glyph row.
      (goto-char (point-min))
      (forward-line 2)
      (should (= 3 (tabulated-list-get-id)))
      (should (eq 'gnosis-dashboard-dim (get-text-property (+ (pos-bol) 2) 'face))))))

(ert-deftest gnosis-test-dashboard-table-no-stacked-ellipses ()
  "A cut cell shows no dots or ellipses stacked before its ellipsis."
  (let ((truncate-string-ellipsis "..."))
    (with-temp-buffer
      (tabulated-list-mode)
      (setq tabulated-list-format [("Keimenon" 18 t) ("Tail" 4 t)]
            tabulated-list-padding 2
            tabulated-list-entries
            (list (list 1 (vector "Radiates to the...? [v1]" "TAIL"))
                  (list 2 (vector "Ends with dot. and more text" "TAIL"))
                  (list 3 (vector "Already fits..." "TAIL"))))
      (gnosis-dashboard-table-print)
      (goto-char (point-min))
      (let ((shown (gnosis-test-dashboard-table--shown)))
        (should (string-prefix-p "  Radiates to the..." shown))
        (should-not (string-search "...?..." shown))
        (should-not (string-search "...." shown))
        (should (= 21 (string-search "TAIL" shown))))
      (forward-line 1)
      (let ((shown (gnosis-test-dashboard-table--shown)))
        (should-not (string-search "...." shown))
        (should (= 21 (string-search "TAIL" shown))))
      ;; An uncut cell keeps its own dots.
      (forward-line 1)
      (should (string-prefix-p "  Already fits..." (gnosis-test-dashboard-table--shown))))))

(ert-deftest gnosis-test-dashboard-table-resize-uses-displayed-column ()
  "Widening or narrowing on Answer resizes Answer, even when Keimenon is truncated."
  (gnosis-test-with-db
    (let ((gnosis-dashboard-buffer-name "*Gnosis resize test*")
          (gnosis-dashboard-render-chunk-size 100)
          (gnosis-dashboard--history nil)
          (truncate-string-ellipsis "..."))
      (unwind-protect
          (save-window-excursion
            (gnosis-add-thema-fields
             "basic"
             (concat "A very long clinical vignette that far exceeds the displayed "
                     "Keimenon column width so GNU tabulated-list-widen-current-column "
                     "would misattribute Answer to Keimenon.")
             '("HINT") '("pericardiocentesis") "" '("cardiology") 0 nil nil 9091)
            (cl-letf (((symbol-function 'window-width) (lambda (&rest _) 100)))
              (gnosis-dashboard-output-themata '(9091)))
            (with-current-buffer gnosis-dashboard-buffer-name
              (goto-char (point-min))
              (let ((keimenon-before (cadr (aref tabulated-list-format 0)))
                    (answer-before (cadr (aref tabulated-list-format 2))))
                (search-forward "pericardio")
                (goto-char (match-beginning 0))
                (should (equal "Answer" (get-text-property (point) 'tabulated-list-column-name)))
                (call-interactively (key-binding (kbd "}")))
                (should (= keimenon-before (cadr (aref tabulated-list-format 0))))
                (should (= (1+ answer-before) (cadr (aref tabulated-list-format 2))))
                (call-interactively (key-binding (kbd "{")))
                (should (= keimenon-before (cadr (aref tabulated-list-format 0))))
                (should (= answer-before (cadr (aref tabulated-list-format 2))))
                ;; Point in the left padding margin still resizes column 0.
                (goto-char (pos-bol))
                (should-not (get-text-property (point) 'tabulated-list-column-name))
                (call-interactively (key-binding (kbd "}")))
                (should (= (1+ keimenon-before) (cadr (aref tabulated-list-format 0))))
                (should (= answer-before (cadr (aref tabulated-list-format 2)))))))
        (when-let* ((buffer (get-buffer gnosis-dashboard-buffer-name)))
          (kill-buffer buffer))))))

(ert-deftest gnosis-test-dashboard-table-goto-equal-ids ()
  "Rows are found by `equal' IDs: integers, strings and conses alike."
  (with-temp-buffer
    (tabulated-list-mode)
    (setq tabulated-list-format [("Name" 8 t)]
          tabulated-list-entries
          (list (list 7 ["seven"]) (list "tag" ["tag"])
                (list (cons 'practice "s1") ["session"])))
    (gnosis-dashboard-table-print)
    (dolist (case `((7 . "seven") (,(copy-sequence "tag") . "tag")
                    (,(cons 'practice (copy-sequence "s1")) . "session")))
      (goto-char (point-max))
      (should (gnosis-dashboard-table-goto (car case)))
      (should (equal (cdr case) (aref (tabulated-list-get-entry) 0))))
    (should-not (gnosis-dashboard-table-goto 8))
    (should-not (gnosis-dashboard-table-goto "missing"))
    (gnosis-dashboard-table-replace "tag" ["renamed"])
    (gnosis-dashboard-table-delete 7)
    (should (equal '("tag" (practice . "s1"))
                   (mapcar (lambda (row) (plist-get row :id)) (romacs-list-shown-rows))))
    (gnosis-dashboard-table-goto "tag")
    (should (equal ["renamed"] (tabulated-list-get-entry)))))

(defmacro gnosis-test-dashboard-table--with-themata (count &rest body)
  "Run BODY in a themata view of COUNT literal rows, all but two pending."
  (declare (indent 1) (debug t))
  `(with-temp-buffer
     (gnosis-dashboard-themata-mode)
     (setq tabulated-list-format [("Keimenon" 20 t) ("Due" 10 t)])
     (let ((gnosis-dashboard-render-chunk-size 2))
       (cl-letf (((symbol-function 'run-with-timer) #'ignore))
         (gnosis-dashboard--progressive-render
          (cl-loop for id from 1 to ,count
                   collect (list id (vector (format "Question %d" id) "New")))
          gnosis-dashboard--load-generation)))
     ,@body))

(defun gnosis-test-dashboard-table--marked ()
  "IDs of the rows marked in the current view, in order."
  (save-excursion
    (goto-char (point-min))
    (cl-loop until (eobp)
             when (seq-some (lambda (overlay) (overlay-get overlay 'gnosis-mark))
                            (overlays-at (point)))
             collect (tabulated-list-get-id)
             do (forward-line 1))))

(ert-deftest gnosis-test-dashboard-table-mark-face ()
  "A mark has a face of its own over its whole line, not the row at point's."
  (should (eq 'romacs-ui-row-marked (face-attribute 'gnosis-dashboard-mark :inherit)))
  (should (eq t (face-attribute 'gnosis-dashboard-mark :extend)))
  (gnosis-test-dashboard-table--with-themata 2
    (gnosis-dashboard-table-goto 1)
    (gnosis-dashboard-mark-toggle)
    (gnosis-dashboard-table-goto 1)
    (let ((mark (seq-find (lambda (overlay) (and (overlay-get overlay 'gnosis-mark)
                                                 (overlay-get overlay 'face)))
                          (overlays-at (point)))))
      (should (eq 'gnosis-dashboard-mark (overlay-get mark 'face)))
      (should-not (eq 'gnosis-dashboard-mark (bound-and-true-p hl-line-face)))
      ;; Its newline too, so the mark reaches the window's edge.
      (should (= (overlay-end mark) (1+ (pos-eol)))))
    ;; A native print, as sorting makes, draws the mark again.
    (tabulated-list-sort 0)
    (should (equal '(1) (gnosis-test-dashboard-table--marked)))))

(ert-deftest gnosis-test-dashboard-table-filter-settles-streamed-rows ()
  "The filter key draws the rows still streaming in before filtering;
marking all then marks only the rows the filter shows."
  (gnosis-test-dashboard-table--with-themata 5
    (should gnosis-dashboard--pending-entries)
    (should (eq 'gnosis-dashboard--filter (key-binding (kbd "/"))))
    (let (seen)
      (cl-letf (((symbol-function 'romacs-list-read-filter)
                 (lambda (_initial show)
                   (setq seen (list gnosis-dashboard--pending-entries
                                    (length tabulated-list-entries)
                                    (count-lines (point-min) (point-max))))
                   (funcall show "Question 4"))))
        (call-interactively (key-binding (kbd "/"))))
      (should (equal '(nil 5 5) seen)))
    (should (equal '((:id 4 :kind entry)) (romacs-list-shown-rows)))
    (gnosis-dashboard-mark-all)
    (should (equal '(4) gnosis-dashboard--selected-ids))
    (should (equal '(4) (gnosis-test-dashboard-table--marked)))))

(ert-deftest gnosis-test-dashboard-table-targets-only-drawn-rows ()
  "With no marks, acting on all acts on the rows drawn, never on those
still streaming in; marks on no drawn row refuse."
  (gnosis-test-dashboard-table--with-themata 5
    (should (equal '(3 4 5) (mapcar #'car gnosis-dashboard--pending-entries)))
    (should (equal '(1 2) (gnosis-dashboard--target-ids t)))
    (setq gnosis-dashboard--selected-ids '(4 5))
    (should-error (gnosis-dashboard--target-ids t) :type 'user-error)
    (setq gnosis-dashboard--selected-ids '(5 2))
    (should (equal '(2) (gnosis-dashboard--target-ids t)))))

;;; Marks a filter hides, rows it hides

(defun gnosis-test-dashboard-table--mark-overlays ()
  "The mark overlays on the line at point."
  (seq-filter (lambda (overlay) (overlay-get overlay 'gnosis-mark))
              (overlays-in (pos-bol) (1+ (pos-eol)))))

(ert-deftest gnosis-test-dashboard-table-mark-gutter-glyph ()
  "A marked row shows a glyph in its gutter, its text unchanged, and the
row at point is drawn over its band, the glyph still showing."
  (gnosis-test-dashboard-table--with-themata 2
    (let ((text (buffer-string)))
      (gnosis-dashboard-table-goto 1)
      (gnosis-dashboard-mark-toggle)
      (should (equal text (buffer-string)))
      (gnosis-dashboard-table-goto 1)
      (let* ((marks (gnosis-test-dashboard-table--mark-overlays))
             (glyph (seq-find (lambda (overlay) (overlay-get overlay 'display)) marks))
             (band (seq-find (lambda (overlay) (overlay-get overlay 'face)) marks))
             (shown (overlay-get glyph 'display)))
        ;; Replaces only the first padding space (1 cell) so column 0 aligns with unmarked rows.
        (should (= (overlay-start glyph) (pos-bol)))
        (should (= (overlay-end glyph) (1+ (pos-bol))))
        (should (equal "•" (substring-no-properties shown)))
        (should (= 1 (string-width shown)))
        (should (eq 'gnosis-dashboard-mark-indicator (get-text-property 0 'face shown)))
        ;; Point's row is drawn over the band.
        (hl-line-highlight)
        (should (> (overlay-get hl-line-overlay 'priority) (overlay-get band 'priority))))
      (gnosis-dashboard-unmark-all)
      (should-not (gnosis-test-dashboard-table--marked))
      ;; Marking all puts the glyph in every row's gutter.
      (gnosis-dashboard-mark-all)
      (goto-char (point-min))
      (dotimes (_ 2)
        (should (seq-some (lambda (overlay) (overlay-get overlay 'display))
                          (gnosis-test-dashboard-table--mark-overlays)))
        (forward-line 1)))))

(ert-deftest gnosis-test-dashboard-table-a-filter-keeps-streamed-rows-out ()
  "Rows streaming in under a filter, as a refresh redraws a filtered
view, print only when the filter shows them."
  (with-temp-buffer
    (gnosis-dashboard-themata-mode)
    (setq tabulated-list-format [("Keimenon" 20 t) ("Due" 10 t)]
          tabulated-list--filter "Question 4")
    (let ((gnosis-dashboard-render-chunk-size 2) (callbacks nil))
      (cl-letf (((symbol-function 'run-with-timer)
                 (lambda (_delay _repeat function &rest args)
                   (setq callbacks (append callbacks (list (cons function args)))))))
        (gnosis-dashboard--progressive-render
         (cl-loop for id from 1 to 5
                  collect (list id (vector (format "Question %d" id) "New")))
         gnosis-dashboard--load-generation)
        (should-not (romacs-list-shown-rows))
        (while callbacks
          (let ((callback (pop callbacks))) (apply (car callback) (cdr callback))))))
    (should (= 5 (length tabulated-list-entries)))
    (should (equal '((:id 4 :kind entry)) (romacs-list-shown-rows)))
    (gnosis-dashboard-mark-all)
    (should (equal '(4) gnosis-dashboard--selected-ids))))

(defmacro gnosis-test-dashboard-table--with-two (&rest body)
  "Run BODY in a themata view of two themata, 9081 Alpha and 9082 Bravo."
  (declare (indent 0) (debug t))
  `(gnosis-test-with-db
     (let ((gnosis-dashboard-buffer-name "*Gnosis filter test*")
           (gnosis-dashboard--history nil))
       (unwind-protect
           (save-window-excursion
             (gnosis-test--add-basic-thema "Alpha" "Answer" nil nil 9081)
             (gnosis-test--add-basic-thema "Bravo" "Answer" nil nil 9082)
             (gnosis-dashboard-output-themata '(9081 9082))
             (with-current-buffer gnosis-dashboard-buffer-name
               (cl-letf (((symbol-function 'y-or-n-p) (lambda (&rest _) t)))
                 ,@body)))
         (when-let* ((buffer (get-buffer gnosis-dashboard-buffer-name)))
           (kill-buffer buffer))))))

(ert-deftest gnosis-test-dashboard-table-hidden-marks-are-never-acted-on ()
  "Deleting or suspending with a marked row the filter hides refuses
rather than act on it, and acts on the marked rows shown alone."
  (gnosis-test-dashboard-table--with-two
    (gnosis-dashboard-table-goto 9081)
    (gnosis-dashboard-mark-toggle)
    (tabulated-list--set-filter "Bravo")
    (should (equal '((:id 9082 :kind entry)) (romacs-list-shown-rows)))
    (gnosis-dashboard-table-goto 9082)
    (should-error (call-interactively (key-binding (kbd "d"))) :type 'user-error)
    (should-error (call-interactively (key-binding (kbd "s"))) :type 'user-error)
    (should (= 2 (length (gnosis-dashboard--output-themata '(9081 9082)))))
    (should-not (gnosis-suspended-p 9081))
    ;; Both marked, one shown: that one alone.
    (gnosis-dashboard-mark-toggle)
    (should (= 2 (length gnosis-dashboard--selected-ids)))
    (call-interactively (key-binding (kbd "s")))
    (should (gnosis-suspended-p 9082))
    (should-not (gnosis-suspended-p 9081))))

(ert-deftest gnosis-test-dashboard-table-an-edit-redraws-the-filter ()
  "Unsuspending a row a filter for Suspended shows hides it, the row
updated in the collection."
  (gnosis-test-dashboard-table--with-two
    (gnosis-dashboard-table-goto 9081)
    (call-interactively (key-binding (kbd "s")))
    (should (gnosis-suspended-p 9081))
    (tabulated-list--set-filter "Suspended")
    (should (equal '((:id 9081 :kind entry)) (romacs-list-shown-rows)))
    (gnosis-dashboard-table-goto 9081)
    (call-interactively (key-binding (kbd "s")))
    (should-not (gnosis-suspended-p 9081))
    (should-not (romacs-list-shown-rows))
    (should (= 2 (length tabulated-list-entries)))
    (should-not (equal "Suspended"
                       (substring-no-properties
                        (aref (cadr (assoc 9081 tabulated-list-entries)) 5))))))

(provide 'gnosis-test-dashboard-table)
;;; gnosis-test-dashboard-table.el ends here
