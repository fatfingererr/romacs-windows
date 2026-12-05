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
  "Draw ENTRY at point with the Lisp row printer alone."
  (let ((inhibit-read-only t))
    (insert (gnosis-dashboard-table--line (gnosis-dashboard-table--row entry)
                                          (gnosis-dashboard-table--columns)))))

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
                (gnosis-dashboard-table-setup)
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
                    (let ((inhibit-read-only t)) (erase-buffer))
                    (tabulated-list-print)
                    (should (equal full (gnosis-test-dashboard-table--snapshot)))
                    (should (equal "Tail" (get-text-property
                                           (- (point-max) 2)
                                           'tabulated-list-column-name)))
                    (should (equal-including-properties original
                                                        (aref cols 0)))))))))))))

(ert-deftest gnosis-test-dashboard-table-control-characters ()
  "Cells with tabs, newlines and control characters keep one line per row."
  (dolist (text '("a\tb" "a\nb" "a\001b" "a\177b"))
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
  "Wide truncation fills the gap and ASCII right alignment is honored."
  (let ((truncate-string-ellipsis "..."))
    (dolist (case '(("界界界界" nil "...  TAIL\n" 4)
                    ("2" t "    2 TAIL\n" 5)))
      (with-temp-buffer
        (tabulated-list-mode)
        (setq tabulated-list-format
              (vector (list "Value" (nth 3 case) t :right-align (cadr case))
                      '("Tail" 4 t))
              tabulated-list-padding 0
              tabulated-list-entries (list (list 91 (vector (car case) "TAIL"))))
        (gnosis-dashboard-table-print)
        (should (equal (nth 2 case) (buffer-substring-no-properties (point-min) (point-max))))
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
        (should-not (gnosis-dashboard-table--sorter)))
      (setq tabulated-list-sort-key '("Missing"))
      (should-error (gnosis-dashboard-table--sorter))
      (dolist (case '((("Name") 2 3 4 1)
                      (("Name" . t) 1 4 2 3)
                      (("Number") 4 1 2 3)
                      (("Number" . t) 2 3 1 4)))
        (setq tabulated-list-sort-key (car case))
        (should (equal (cdr case)
                       (mapcar #'car (sort (copy-sequence rows)
                                           (gnosis-dashboard-table--sorter)))))
        (should (equal before rows))))))

(provide 'gnosis-test-dashboard-table)
;;; gnosis-test-dashboard-table.el ends here
